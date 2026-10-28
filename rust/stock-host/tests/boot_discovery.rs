//! Golden: a runner boot decides on the daily breakout its history holds
//! (`composition::runner` "Boot" step 6, `composition::truth`
//! `with_derived_facts`), 2026-09-28 — the first KR Shadow session opened
//! with no candidate: the daily facts every boot derives were never served
//! (a derived route waited for the provider's two-fact streak, and a daily
//! fact is published once per daily bar), and a restarted runner never
//! handed the views its boot drained to the discovery planner, so nothing
//! was discovered until the next daily bar.
//!
//! The deployment is the production one in miniature: the packaged S04
//! (`strategies/packages/S04_SWING_BREAKOUT/1.0.0`, its discovery rule
//! `D1_BREAKOUT_DETECTORS_V1` and its swing factory), the lake's daily
//! provider `LAKE_D1` (hysteresis 2) for the daily bars and the facts
//! derived from them, the discovery planner. One instrument's 260 daily bars
//! — `gen_breakout_parity.py` `momentum_base`, a 52-week breakout on its last
//! bar, Wednesday 2026-09-23 — are the boot's backfill, and the last three of
//! them are the daily feed's facts, each received at 16:05 of its day. A boot
//! applies every fact due by its instant before its first tick
//! (`Runner::seed_today`; runtime generation 29 keeps no journal), so the
//! runner boots at 16:00, after the close and before the breakout day's fact.
//!
//! Pinned:
//!
//! * the uninterrupted runner discovers the breakout at the tick the breakout
//!   day's fact arrives — the breakout derived once is served at once — and a
//!   restart, which applies the day's facts again before its first tick, holds
//!   the same candidate, discovering nothing again;
//! * a runner that discovered nothing that evening (booted without the
//!   planner) discovers it at the first tick after a restart, from the views
//!   its boot drained, with no fact arriving; the candidate is `OBSERVING`
//!   and makes HOT demand; a further restart creates no second candidate;
//! * a history without a live detection discovers nothing at a boot.

#[path = "support/world.rs"]
mod world;

#[path = "support/kr_status.rs"]
mod kr_status;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone, Weekday};
use rusqlite::Connection;
use serde_json::json;
use stock_data::cost::KrCostModel;
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::CandidateState;
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money};
use stock_domain::quality::Quality;
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterId};
use stock_domain::time::Clock as Freshness;
use stock_execution::{AccountKey, FeeSchedule};
use stock_host::composition::derive::{ATR_14, BREAKOUT};
use stock_host::composition::discovery::DiscoveryPlanner;
use stock_host::composition::hot_set;
use stock_host::composition::runner::{
    DailyBackfill, DecisionInputs, Derivations, NamedSource, NoDecisionInputs, NoQuotes,
    PinnedBoot, Runner, RunnerAccount, RunnerConfig, TickBudget, TickReport, TrialProvenance,
};
use stock_host::composition::{
    Admitted, BarStore, BootDocument, BootInputs, CalendarInput, IngestClock, KrCalendarInput,
    MarketSource, RuntimeInput, SourceError, SourceProvenance, session_revision,
};
use stock_host::packages::{self, Member};
use stock_host::service::{Clock, HostService, Result as HostResult, Time};
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_runtime::lifecycle::ServiceKind;
use stock_strategy::registry::capability::CapabilityId;
use stock_stream::facts::NormalizedFact;
use world::{Temp, clock_policy, synchronized};

// ── the fixture ─────────────────────────────────────────────────────────────

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

const S04: &str = "S04_SWING_BREAKOUT";
const INSTRUMENT: &str = "KRX:068930";
const ACCOUNT: &str = "KR-BOOT-1";
const RELEASE: &str = "release-boot-discovery";
/// The boot's queue capacity: one tick's input bound.
const BUDGET: usize = 512;
/// The last bar of the history: the 52-week breakout's day.
const BREAKOUT_DAY: &str = "2026-09-23";
/// How many of the last bars the evening's daily feed delivers.
const FED: usize = 3;

/// Route, capability, provider, freshness (session time) of every binding —
/// the production deployment's, `C:/stock/etc/deploy.toml`.
const ROUTES: [(&str, &str, &str, i64); 10] = [
    ("kr-s1", "OHLCV.S1", "KIS_WS", 300 * NS),
    ("kr-m15", "OHLCV.M15", "KIS_WS", 1_350 * NS),
    ("kr-m30", "OHLCV.M30", "KIS_WS", 2_700 * NS),
    ("kr-h1", "OHLCV.H1", "KIS_WS", 5_400 * NS),
    ("kr-d1", "OHLCV.D1", "LAKE_D1", 35_100 * NS),
    ("kr-w1", "OHLCV.W1", "LAKE_D1", 175_500 * NS),
    ("kr-zones", "STRUCTURE.ZONES", "LAKE_D1", 5_400 * NS),
    ("kr-activity", "SESSION.ACTIVITY", "KIS_WS", 1_350 * NS),
    ("kr-atr", ATR_14, "LAKE_D1", 35_100 * NS),
    ("kr-breakout", BREAKOUT, "LAKE_D1", 35_100 * NS),
];

fn kst(date: NaiveDate, h: u32, m: u32, s: u32) -> i64 {
    FixedOffset::east_opt(9 * 3600)
        .expect("KST")
        .with_ymd_and_hms(date.year(), date.month(), date.day(), h, m, s)
        .single()
        .expect("a KST instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

/// The breakout day at `h:m:s` KST.
fn evening(h: u32, m: u32, s: u32) -> i64 {
    kst(date(BREAKOUT_DAY), h, m, s)
}

fn time(unix_ns: i64) -> Time {
    Time {
        unix_ns,
        monotonic_ns: unix_ns - kst(date("2026-09-20"), 0, 0, 0),
    }
}

fn provider(id: &str) -> ProviderId {
    ProviderId::new(id).expect("provider id")
}

fn fixed(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("fixed")
}

fn account() -> AccountKey {
    AccountKey::new(ACCOUNT, MarketId::Kr).expect("account")
}

/// Every weekday of 2024–2026.
fn open_days() -> BTreeSet<NaiveDate> {
    let mut open = BTreeSet::new();
    let mut cursor = date("2024-01-01");
    while cursor <= date("2026-12-31") {
        if !matches!(cursor.weekday(), Weekday::Sat | Weekday::Sun) {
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
            "revision_policy": "append_revision", "unit": "KRW",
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
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-boot-discovery-v1".into(),
            start: date("2024-01-01"),
            end: date("2026-12-31"),
            open_days: open_days(),
        },
        us_revision: "nyse-boot-discovery-v1".into(),
        us: None,
    };
    let bindings = ROUTES
        .iter()
        .map(|(route, capability, _, freshness_ns)| CapabilityBinding {
            route: (*route).into(),
            capability: (*capability).into(),
            market: MarketId::Kr,
            freshness_ns: *freshness_ns,
            freshness_clock: Freshness::Event,
            conflict_tolerance: fixed(0),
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

// ── the history ─────────────────────────────────────────────────────────────

/// `[open, high, low, close, volume]`.
type Row = [i64; 5];

/// `gen_breakout_parity.py` `bar_row`.
fn bar_row(open: i64, close: i64, wick: i64, volume: i64) -> Row {
    [
        open,
        open.max(close) + wick,
        open.min(close) - wick,
        close,
        volume,
    ]
}

/// `gen_breakout_parity.py` `momentum_base` (`tests/derive.rs`): a rise with
/// one 10,000 spike, a tight 30-bar base and a bullish three-times-volume
/// close of 9,950 — the 52-week detector fires on its last bar (260 bars).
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
    rows
}

/// The same bars whose last day closes back inside the base on ordinary
/// volume: no detector fires on any day of the live window.
fn no_breakout() -> Vec<Row> {
    let mut rows = momentum_base();
    let last = rows.len() - 1;
    rows[last] = [9_800, 9_830, 9_770, 9_800, 100_000];
    rows
}

/// The `n` trading days ending on the breakout day, oldest first.
/// Each with its session's completion on the boot calendar (an exchange
/// holiday of the calendar is no session, a shortened day ends early).
fn days_ending(n: usize) -> Vec<(NaiveDate, i64)> {
    let boot = BootInputs::load(&pinned_boot().bytes, &pinned_boot().sha256).expect("boot");
    let calendar = boot.calendar_handle(MarketId::Kr);
    let mut days = Vec::with_capacity(n);
    let mut cursor = date(BREAKOUT_DAY);
    while days.len() < n {
        if let Some(interval) =
            session_interval(Timeframe::D1, calendar.as_ref(), cursor).expect("a known day")
        {
            days.push((cursor, interval.end_ns));
        }
        cursor = cursor.pred_opt().expect("a day before");
    }
    days.reverse();
    days
}

/// One day's `D1` fact: labelled at its session's completion, received at
/// 16:05.
fn daily_fact(
    (day, end_ns): (NaiveDate, i64),
    [open, high, low, close, volume]: Row,
) -> NormalizedFact {
    let received = kst(day, 16, 5, 0).max(end_ns + MINUTE);
    NormalizedFact {
        provider: provider("LAKE_D1"),
        route: "kr-d1".into(),
        instrument: INSTRUMENT.into(),
        market: MarketId::Kr,
        occurred_at_ns: end_ns,
        available_at_ns: received,
        ingested_at_ns: received + NS,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([
            ("open".to_string(), fixed(open)),
            ("high".to_string(), fixed(high)),
            ("low".to_string(), fixed(low)),
            ("close".to_string(), fixed(close)),
            ("volume".to_string(), fixed(volume)),
            // The board's official traded value (`ACC_TRDVAL`), stated
            // twice `close × volume`: the breakout day's 59.7억 clears the
            // owner's fixed 10억 floor (§2, 2026-10-12).
            ("turnover".to_string(), fixed(2 * close * volume)),
        ]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

fn history(series: &[Row]) -> Vec<NormalizedFact> {
    days_ending(series.len())
        .into_iter()
        .zip(series.iter().copied())
        .map(|(day, row)| daily_fact(day, row))
        .collect()
}

/// The provider's daily history, as the lake backfill admits it: every bar
/// received by the instant it is asked to reach.
struct Backfill(Vec<NormalizedFact>);

impl DailyBackfill for Backfill {
    fn backfill(&mut self, bars: &mut BarStore, until_ns: i64) -> HostResult<usize> {
        let capability = CapabilityId("OHLCV.D1".into());
        let mut admitted = 0;
        for fact in self.0.iter().filter(|fact| fact.ingested_at_ns <= until_ns) {
            assert_eq!(
                bars.admit(&capability, fact, until_ns),
                Ok(Admitted::Appended)
            );
            admitted += 1;
        }
        Ok(admitted)
    }
}

/// The evening's daily feed: the last [`FED`] bars, each due at its ingest.
struct Feed {
    facts: VecDeque<NormalizedFact>,
    rows: usize,
}

impl Feed {
    fn new(series: &[Row]) -> Feed {
        let all = history(series);
        let facts: VecDeque<NormalizedFact> = all[all.len() - FED..].to_vec().into();
        Feed {
            rows: facts.len(),
            facts,
        }
    }
}

impl MarketSource for Feed {
    fn next(&mut self, upto: Time) -> Result<Option<RuntimeInput>, SourceError> {
        match self.facts.front() {
            Some(fact) if fact.ingested_at_ns <= upto.unix_ns => {}
            _ => return Ok(None),
        }
        Ok(self
            .facts
            .pop_front()
            .map(|fact| RuntimeInput::Fact { fact }))
    }

    fn provenance(&self) -> SourceProvenance {
        SourceProvenance {
            kind: "TEST_DAILY",
            dataset: "bars".into(),
            partition: "market=KR/tf=D1/period=2026-09".into(),
            generation: 1,
            schema_version: "daily.v1".into(),
            committed_at_ns: 0,
            ingest_clock: IngestClock::Row,
            route: "kr-d1".into(),
            provider: provider("LAKE_D1"),
            rows: self.rows,
            quarantined: Vec::new(),
            universe: None,
        }
    }
}

fn config(series: &[Row], inputs: Box<dyn DecisionInputs>, dir: &Path) -> RunnerConfig {
    // What the §2 universe gate and the A16 gate read (`tests/support/
    // kr_status.rs`): the symbol master in a canonical lake, the board cap,
    // a clear designation observed the morning of the breakout day.
    let canonical = dir.join("lake");
    std::fs::create_dir_all(&canonical).expect("canonical lake");
    let (analysis, features) = kr_status::kr_universe(
        &canonical,
        &[INSTRUMENT],
        date("2026-09-14"),
        &[date(BREAKOUT_DAY)],
    );
    RunnerConfig {
        boot: pinned_boot(),
        accounts: vec![RunnerAccount {
            key: account(),
            fees: FeeSchedule::Kr(KrCostModel::default_2026().expect("KR fees")),
        }],
        quote_max_age_ns: 30 * NS,
        lake_root: Some(canonical),
        feeds: Vec::new(),
        tails: Vec::new(),
        daily_feeds: Vec::new(),
        history: Vec::new(),
        sources: vec![NamedSource {
            name: "daily".into(),
            source: Box::new(Feed::new(series)),
        }],
        bar_lanes: None,
        derivations: Derivations {
            weekly_from_daily: true,
            facts: vec![ATR_14, BREAKOUT],
            tape_from_ns: evening(8, 40, 0),
            benchmarks: Vec::new(),
            board_benchmarks: Vec::new(),
            acc_inputs: None,
            analysis_lake: Some(analysis),
            features_lake: Some(features),
            regime_basis: None,
            setup_priority: None,
            regular_cache: None,
        },
        release_identity: RELEASE.into(),
        mode: ExecutionMode::Shadow,
        trial: TrialProvenance {
            universe_snapshot: "universe-boot-discovery".into(),
            corporate_action_revision: "ca-boot-discovery".into(),
            execution_model_version: "realistic_fill.v3".into(),
            preregistered_change_axis: "NONE".into(),
        },
        inputs,
        quotes: Box::new(NoQuotes),
        daily: Some(Box::new(Backfill(history(series)))),
    }
}

fn planner() -> Box<dyn DecisionInputs> {
    Box::new(DiscoveryPlanner)
}

fn nothing() -> Box<dyn DecisionInputs> {
    Box::new(NoDecisionInputs)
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
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml")
}

/// A state directory with the packaged S04 active and the account opened.
/// Field order is drop order.
struct Rig {
    runner: Option<Runner>,
    runtime: Option<HostService>,
    clock: Script,
    series: Vec<Row>,
    dir: Temp,
}

impl Rig {
    fn new(series: Vec<Row>) -> Rig {
        let dir = Temp::new();
        let start = evening(15, 0, 0);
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
        packages::register(&dir.0, &[s04_source()], &At(start + NS), "boot-discovery")
            .expect("S04 registers");
        packages::activate(
            &dir.0,
            &[Member::parse(&format!("{S04}@1.0.0")).expect("member")],
            0,
            &At(start + 2 * NS),
            "boot-discovery",
        )
        .expect("S04 activates");
        let mut rig = Rig {
            runner: None,
            runtime: None,
            clock: Script(time(start + 3 * NS)),
            series,
            dir,
        };
        rig.open_runtime(start + 3 * NS);
        rig.runtime()
            .initialize_execution_account(
                &account(),
                Money::new(20_000_000, 0).expect("money"),
                time(start + 3 * NS),
            )
            .expect("the account opens");
        rig
    }

    fn open_runtime(&mut self, at: i64) {
        let now = time(at);
        let mut runtime = HostService::open(
            &self.dir.0,
            ServiceKind::Runtime,
            "boot-discovery",
            now,
            lease(),
            DAY,
        )
        .expect("the runtime opens");
        runtime.note_clock_sync(Ok(synchronized(now)), &clock_policy(), now);
        self.runtime = Some(runtime);
    }

    fn runtime(&mut self) -> &mut HostService {
        self.runtime.as_mut().expect("runtime")
    }

    fn runner(&self) -> &Runner {
        self.runner.as_ref().expect("runner")
    }

    /// Boots a runner at `at` with `inputs` as its producer, a new process
    /// when one ran before.
    fn boot(&mut self, at: i64, inputs: Box<dyn DecisionInputs>) {
        if self.runner.take().is_some() {
            drop(self.runtime.take());
            self.open_runtime(at);
        }
        let config = config(&self.series, inputs, &self.dir.0);
        let runtime = self.runtime.as_mut().expect("runtime");
        self.runner = Some(Runner::boot(runtime, config, time(at + NS)).expect("the runner boots"));
    }

    fn tick(&mut self, at: i64) -> TickReport {
        self.clock.0 = time(at);
        let runtime = self.runtime.as_mut().expect("runtime");
        let runner = self.runner.as_mut().expect("runner");
        let report = runner
            .tick(runtime, &mut self.clock, TickBudget { inputs: BUDGET })
            .unwrap_or_else(|error| panic!("the tick at {at} failed: {error:?}"));
        assert!(
            report.refused.is_none() && report.refusals.is_empty(),
            "{:?} {:?}",
            report.refused,
            report.refusals
        );
        report
    }

    /// The candidates the runner holds: id, state, detection instant.
    fn candidates(&self) -> Vec<(String, CandidateState, i64)> {
        self.runner()
            .scan()
            .candidates()
            .iter()
            .map(|record| {
                (
                    record.id().as_str().to_string(),
                    record.state(),
                    record.created().occurred_at_ns(),
                )
            })
            .collect()
    }

    /// The committed candidate rows: id, state, creation instant.
    fn rows(&self) -> Vec<(String, String, i64)> {
        let db = Connection::open(self.dir.0.join(packages::RUNTIME_DATABASE)).expect("db");
        let mut stmt = db
            .prepare(
                "SELECT candidate_id, state, created_at_ns FROM candidate_record \
                 ORDER BY candidate_id",
            )
            .expect("query");
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("candidate rows")
    }

    /// The HOT demand the runner would publish now.
    fn demand(&self, at: i64) -> Vec<String> {
        let runner = self.runner();
        let market_of = |instrument: &str| runner.instrument_market(instrument);
        let (entries, unplaced) = hot_set::demand(
            runner.scan(),
            runner.manage(),
            &market_of,
            at,
            &mut BTreeMap::new(),
        );
        assert!(unplaced.is_empty(), "{unplaced:?}");
        entries
            .into_iter()
            .map(|entry| format!("{}:{}", entry.instrument_id, entry.reason.code()))
            .collect()
    }
}

/// The session completion of the breakout day: the detection's instant.
fn detected_at() -> i64 {
    days_ending(1)[0].1
}

// ── the goldens ─────────────────────────────────────────────────────────────

/// The uninterrupted runner discovers the breakout at the tick its daily
/// facts arrive (the breakout derived once is served), and a restart holds
/// the same candidate, discovering nothing again.
#[test]
fn a_restarted_runner_holds_the_candidate_the_uninterrupted_one_discovered() {
    let run = |restart: bool| {
        let mut rig = Rig::new(momentum_base());
        rig.boot(evening(16, 0, 0), planner());
        let arrival = rig.tick(evening(20, 0, 0));
        assert_eq!(
            arrival.inputs, 1,
            "the breakout day's fact: the two before it and the session close were due at the boot"
        );
        let discovered = rig.candidates();
        assert_eq!(discovered.len(), 1, "{discovered:?}");
        assert_eq!(discovered[0].1, CandidateState::Observing);
        assert_eq!(discovered[0].2, detected_at());
        if restart {
            rig.boot(evening(20, 10, 0), planner());
        }
        let later = rig.tick(evening(20, 10, 5));
        assert_eq!(later.inputs, 0);
        if restart {
            assert_eq!(
                later.boot_views, 0,
                "the one instrument has an open candidate"
            );
        }
        // runner.rs "Scenario follow-up" (lead 46 decision a): the
        // instrument whose candidate turned OBSERVING is owed one view to the
        // discovery planner at the next deciding tick — after the discovery
        // tick, and after a boot alike. The fixture holds no trigger-timeframe
        // close, so the planner waits: the candidate stays OBSERVING.
        assert_eq!(later.followup_views, 1, "the scenario follow-up");
        assert_eq!(rig.candidates(), discovered, "nothing discovered again");
        (rig.rows(), rig.demand(evening(20, 10, 5)))
    };
    let (continuous, demand) = run(false);
    let (restarted, restarted_demand) = run(true);
    assert_eq!(continuous.len(), 1);
    assert_eq!(restarted, continuous);
    assert_eq!(demand, [format!("{INSTRUMENT}:ENTRY_NEAR_CANDIDATE")]);
    assert_eq!(restarted_demand, demand);
}

/// A runner that discovered nothing when the daily facts arrived discovers
/// the live breakout at the first tick after a restart, with no new fact:
/// the views its boot drained are decided on. A further restart creates no
/// second candidate.
#[test]
fn a_boot_decides_on_the_live_breakout_its_history_holds() {
    let mut rig = Rig::new(momentum_base());
    rig.boot(evening(16, 0, 0), nothing());
    assert_eq!(rig.tick(evening(20, 0, 0)).inputs, 1);
    assert!(rig.candidates().is_empty());
    assert!(rig.demand(evening(20, 0, 0)).is_empty());

    rig.boot(evening(20, 10, 0), planner());
    let first = rig.tick(evening(20, 10, 5));
    assert_eq!(first.inputs, 0, "no fact arrives");
    assert_eq!(first.views, 0);
    assert_eq!(first.boot_views, 1);
    assert!(first.tick_seq.is_some(), "the discovery is committed");
    let discovered = rig.candidates();
    assert_eq!(discovered.len(), 1, "{discovered:?}");
    assert_eq!(discovered[0].1, CandidateState::Observing);
    assert_eq!(discovered[0].2, detected_at(), "the detection's instant");
    assert_eq!(
        rig.demand(evening(20, 10, 5)),
        [format!("{INSTRUMENT}:ENTRY_NEAR_CANDIDATE")]
    );
    let second = rig.tick(evening(20, 10, 10));
    assert_eq!(second.boot_views, 0, "the boot's views are decided once");
    // Decision a: the candidate the first tick turned OBSERVING is owed its
    // follow-up now, and only now.
    assert_eq!(first.followup_views, 0, "nothing was observing before");
    assert_eq!(second.followup_views, 1, "the scenario follow-up");
    let third = rig.tick(evening(20, 10, 15));
    assert_eq!(third.followup_views, 0, "owed once");
    let rows = rig.rows();
    assert_eq!(rows.len(), 1);

    rig.boot(evening(20, 20, 0), planner());
    let again = rig.tick(evening(20, 20, 5));
    assert_eq!(again.boot_views, 0, "its instrument has an open candidate");
    assert_eq!(
        again.followup_views, 1,
        "a boot owes the follow-up to every OBSERVING candidate's instrument"
    );
    assert_eq!(rig.candidates(), discovered);
    assert_eq!(rig.rows(), rows, "no second candidate");
}

/// 2026-10-28 (install 20261028g): S04 re-versioned — 1.0.0 held `NO_NEW` beside a new 2.0.0
/// member, the instrument holding 1.0.0's open candidate. The boot's view is taken all the same
/// (the held version's candidate is no member's) and 2.0.0 discovers the live breakout on it at the
/// first tick, the held candidate kept as it was; a further restart takes no view (2.0.0's own
/// candidate is open) and discovers nothing again. (Here the held candidate stays `OBSERVING` —
/// the fixture holds no trigger close — so before the fix its follow-up view would have carried
/// the instrument too; a held `SCENARIO_READY` candidate, the production case, owes none: the
/// boot's view is the only one.)
#[test]
fn a_boot_discovers_for_the_new_version_beside_a_held_versions_open_candidate() {
    let mut rig = Rig::new(momentum_base());
    rig.boot(evening(16, 0, 0), planner());
    assert_eq!(rig.tick(evening(20, 0, 0)).inputs, 1);
    let held = rig.candidates();
    assert_eq!(held.len(), 1, "{held:?}");
    assert!(held[0].0.contains(&format!("{S04}@1.0.0")), "{held:?}");

    // The platform stops; S04 2.0.0 registers and the set re-versions S04 with 1.0.0 held.
    let stop = evening(20, 15, 0);
    rig.runner.take();
    rig.runtime()
        .release_offline(time(stop))
        .expect("the stopped platform releases");
    drop(rig.runtime.take());
    let v2 = rig.dir.0.join("s04-v2.toml");
    let text = std::fs::read_to_string(s04_source()).expect("the package");
    let renamed = text.replacen("version = \"1.0.0\"", "version = \"2.0.0\"", 1);
    assert_ne!(renamed, text);
    std::fs::write(&v2, renamed).expect("S04 2.0.0 written");
    packages::register(&rig.dir.0, &[v2], &At(stop + NS), "boot-discovery")
        .expect("S04 2.0.0 registers");
    packages::activate(
        &rig.dir.0,
        &[
            Member::parse(&format!("{S04}@1.0.0=NO_NEW")).expect("member"),
            Member::parse(&format!("{S04}@2.0.0")).expect("member"),
        ],
        1,
        &At(stop + 2 * NS),
        "boot-discovery",
    )
    .expect("S04 re-versioned, 1.0.0 held");

    let boot = stop + 3 * NS;
    rig.open_runtime(boot);
    rig.boot(boot, planner());
    let first = rig.tick(boot + 5 * NS);
    assert_eq!(first.inputs, 0, "no fact arrives");
    assert_eq!(
        first.boot_views, 1,
        "the held version's candidate keeps no boot view from the new member"
    );
    assert_eq!(
        first.followup_views, 0,
        "the boot's view carries the instrument"
    );
    let candidates = rig.candidates();
    assert_eq!(candidates.len(), 2, "{candidates:?}");
    assert!(
        candidates.contains(&held[0]),
        "the held candidate as it was"
    );
    let new = candidates
        .iter()
        .find(|candidate| candidate.0.contains(&format!("{S04}@2.0.0")))
        .expect("2.0.0 discovered");
    assert_eq!(new.1, CandidateState::Observing);
    assert_eq!(new.2, detected_at(), "the detection's instant");
    let rows = rig.rows();
    assert_eq!(rows.len(), 2, "{rows:?}");

    rig.boot(boot + HOUR, planner());
    let again = rig.tick(boot + HOUR + 5 * NS);
    assert_eq!(again.boot_views, 0, "2.0.0's own candidate is open");
    assert_eq!(rig.rows(), rows, "nothing discovered again");
}

/// A history without a live detection: the boot's views are decided on and
/// nothing is discovered.
#[test]
fn a_boot_without_a_live_detection_discovers_nothing() {
    let mut rig = Rig::new(no_breakout());
    rig.boot(evening(16, 0, 0), nothing());
    assert_eq!(rig.tick(evening(20, 0, 0)).inputs, 1);
    rig.boot(evening(20, 10, 0), planner());
    let first = rig.tick(evening(20, 10, 5));
    assert_eq!(first.boot_views, 1);
    assert!(rig.candidates().is_empty());
    assert!(rig.rows().is_empty());
    assert!(rig.demand(evening(20, 10, 5)).is_empty());
}
