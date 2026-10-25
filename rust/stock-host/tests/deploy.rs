//! Golden for `stockctl deploy init` (`stock_host::deploy`): one operator file
//! over a KR + US lake renders the boot document, the shadow config, the
//! deployment manifest, the collector's venue map and both supervisor files;
//! each loads through the loader that will read it on the cutover, the
//! runner boots on them with S04 and ACC active, and a universe id the lake
//! does not hold or a calendar that does not reach the backfill's first day
//! refuses before anything is written.
//!
//! A `GENERATION_COMMIT` daily bar is knowable from its commit instant — the
//! wall clock when the fixture is written — so the fixture's dates are laid
//! out around today rather than a fixed day.

#[path = "support/deployment.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Datelike, Days, NaiveDate, Weekday};
use serde_json::{Value, json};
use stock_data::calendar::{
    MarketCalendar, TradingDaySet, TradingDayVerdict, UsRuleCalendar, local_datetime, market_tz,
};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_host::composition::BootInputs;
use stock_host::composition::plan::BasisSector;
use stock_host::composition::setup_priority::SetupPriorityTable;
use stock_host::cutover::Deployment;
use stock_host::deploy::{self, DeployError, Generated};
use stock_host::shadow_config::ShadowConfig;
use stock_host::supervisor::config::Config;
use stock_runtime::config::digest;
use stock_runtime::lifecycle::ServiceKind;
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter};

const NS: i64 = 1_000_000_000;
const KR_REVISION: &str = "xkrx-deploy-golden";
const US_REVISION: &str = "nyse-deploy-golden";

/// A directory of its own under the system temp directory, removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-host-deploy-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).expect("temp dir");
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wall_ns() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after the epoch")
            .as_nanos(),
    )
    .expect("in range")
}

fn local(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

fn monday_of(day: NaiveDate) -> NaiveDate {
    day - Days::new(u64::from(day.weekday().num_days_from_monday()))
}

fn days(from: NaiveDate, to: NaiveDate) -> impl Iterator<Item = NaiveDate> {
    from.iter_days().take_while(move |day| *day <= to)
}

/// A KR + US deployment's inputs: the lake, the calendar export, the
/// universe and benchmark files, a clean release bundle and a legacy tree.
struct World {
    root: Temp,
    lake: PathBuf,
    start: NaiveDate,
    end: NaiveDate,
    from: NaiveDate,
    calendar: PathBuf,
    benchmarks: PathBuf,
    us_universe: PathBuf,
    release_bundle: PathBuf,
    legacy: PathBuf,
    /// `paths.analysis_lake`, when the operator names one.
    analysis_lake: Option<PathBuf>,
    /// `paths.regime_basis`, when the operator names one.
    regime_basis: Option<PathBuf>,
    /// ACC_HIDDEN_GEM deployed beside S04 (and its capabilities stated).
    with_acc: bool,
    /// `paths.setup_priority`, when the operator names one.
    setup_priority: Option<PathBuf>,
    /// S03S_SWING_PULLBACK_BUY deployed beside S04 (and `STRUCTURE.SETUPS`
    /// stated).
    with_setups: bool,
}

/// Daily rows of `ids` on every open day of `calendar` in `from..=to`, the
/// provider's label (the regular open), received 35 minutes after the close.
fn daily_rows(
    calendar: &dyn MarketCalendar,
    ids: &[&str],
    from: NaiveDate,
    to: NaiveDate,
    scale: u8,
) -> BTreeMap<String, Vec<BarRow>> {
    let mut months: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
    let market = calendar.market();
    for id in ids {
        for (n, day) in days(from, to).enumerate() {
            let Some(session) = session_interval(Timeframe::D1, calendar, day).expect("a verdict")
            else {
                continue;
            };
            let close = 10_000 + i64::try_from(n % 50).expect("small");
            let received = session.end_ns + 35 * 60 * NS;
            months
                .entry(format!(
                    "market={}/tf=D1/period={:04}-{:02}",
                    market.code(),
                    day.year(),
                    day.month()
                ))
                .or_default()
                .push(BarRow {
                    instrument_id: (*id).to_string(),
                    market: market.code().to_string(),
                    ts_ns: session.start_ns,
                    open: close,
                    high: close + 20,
                    low: close - 20,
                    close,
                    price_scale: scale,
                    volume: 1_000_000,
                    turnover: None,
                    pit_available_at_ns: received,
                    quality: "HEALTHY".to_string(),
                    source_id: "deploy-golden".to_string(),
                    revision: 0,
                    ingested_at_ns: Some(received + NS),
                });
        }
    }
    for rows in months.values_mut() {
        rows.sort_by(|a, b| (&a.instrument_id, a.ts_ns).cmp(&(&b.instrument_id, b.ts_ns)));
    }
    months
}

impl World {
    fn new() -> World {
        let root = Temp::new();
        let today = local(MarketId::Kr, wall_ns());
        let start = monday_of(today - Days::new(150));
        let end = today + Days::new(400);
        let from = start + Days::new(7);

        // The calendar export: KR weekdays less the kernel's ad-hoc closures,
        // US the NYSE rule's sessions and early closes.
        let weekdays: BTreeSet<NaiveDate> = days(start, end)
            .filter(|day| !matches!(day.weekday(), Weekday::Sat | Weekday::Sun))
            .collect();
        let kernel = TradingDaySet::kr(weekdays.clone(), (start, end), KR_REVISION).expect("kr");
        let kr_open: BTreeSet<NaiveDate> = weekdays
            .into_iter()
            .filter(|day| kernel.is_open_day(*day) == Some(true))
            .collect();
        let rule = UsRuleCalendar::nyse(US_REVISION).expect("rule");
        let us_open: BTreeSet<NaiveDate> = days(start, end)
            .filter(|day| rule.is_trading_day(*day).expect("verdict"))
            .collect();
        let us_early: BTreeSet<NaiveDate> = us_open
            .iter()
            .copied()
            .filter(|day| rule.is_early_close_day(*day).expect("verdict"))
            .collect();
        let calendar = root.0.join("calendar.json");
        std::fs::write(
            &calendar,
            serde_json::to_vec(&json!({
                "kr": kr_open, "us": us_open,
                "kr_early_closes": [], "us_early_closes": us_early
            }))
            .expect("json"),
        )
        .expect("calendar written");

        // The lake: two KR tickers and KOSPI, AAPL and SPY, from `from`
        // through the last session before each market's today.
        let lake = root.0.join("lake");
        std::fs::create_dir(&lake).expect("lake dir");
        let kr = TradingDaySet::kr(kr_open, (start, end), KR_REVISION).expect("kr table");
        let now = wall_ns();
        let last = |calendar: &dyn MarketCalendar, market| {
            let mut day = local(market, now);
            loop {
                day = day.pred_opt().expect("a day");
                if session_interval(Timeframe::D1, calendar, day)
                    .expect("a verdict")
                    .is_some()
                {
                    return day;
                }
            }
        };
        let mut writer = LakeWriter::new(lake.clone(), "deploy-golden");
        for months in [
            daily_rows(
                &kr,
                &["005930", "000660", "KOSPI"],
                from,
                last(&kr, MarketId::Kr),
                0,
            ),
            // MSFT is in no universe file of the fixture but one's held lot.
            daily_rows(
                &rule,
                &["AAPL", "MSFT", "SPY"],
                from,
                last(&rule, MarketId::Us),
                4,
            ),
        ] {
            for (partition, rows) in months {
                writer
                    .commit(&CommitUnit {
                        partition,
                        rows,
                        source_revisions: Vec::new(),
                    })
                    .expect("committed");
            }
        }

        let benchmarks = root.0.join("benchmarks.v1.json");
        std::fs::write(
            &benchmarks,
            serde_json::to_vec(&json!({
                "schema": "stockbot_benchmarks.v1", "version": "1.0.0",
                "benchmarks": [
                    {"market": "KR", "instrument_id": "KOSPI"},
                    {"market": "US", "instrument_id": "SPY"}
                ]
            }))
            .expect("json"),
        )
        .expect("benchmarks written");
        let us_universe = World::universe(&root.0, "us-universe.json", "AAPL");
        let release_bundle =
            support::write_release_bundle(&root.0, ("1".repeat(64), "2".repeat(64)));
        let legacy = support::empty_legacy_root(&root.0);
        World {
            lake,
            start,
            end,
            from,
            calendar,
            benchmarks,
            us_universe,
            release_bundle,
            legacy,
            analysis_lake: None,
            regime_basis: None,
            with_acc: true,
            setup_priority: None,
            with_setups: false,
            root,
        }
    }

    /// A one-member US `stockbot_universe.v1` file.
    fn universe(dir: &Path, name: &str, id: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(
            &path,
            serde_json::to_vec(&json!({
                "schema": "stockbot_universe.v1", "universe_id": "GOLDEN", "version": "1.0.0",
                "market": "US", "id_scheme": "raw",
                "members": [{"instrument_id": id, "symbol": "AAPL", "kis_excd": "NAS",
                             "listing_exchange": "NASDAQ", "name": "Apple Inc."}]
            }))
            .expect("json"),
        )
        .expect("universe written");
        path
    }

    fn out(&self) -> PathBuf {
        self.root.0.join("deploy")
    }

    /// The operator file, with `us_universe` and the calendar's first day.
    fn operator(&self, us_universe: &Path, calendar_start: NaiveDate) -> PathBuf {
        let package = |id: &str| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../strategies/packages")
                .join(id)
                .join("1.0.0/strategy.toml")
        };
        let capability = |id: &str, provider: &str, freshness_ns: i64| {
            format!(
                "[capabilities.\"{id}\"]\nprovider = \"{provider}\"\nfreshness_ns = {freshness_ns}\n\
                 freshness_clock = \"EVENT\"\nclass = \"NEW_ENTRY\"\n\
                 budget_priority = \"REQUIRED_LIVE_TRUTH\"\n\
                 timestamp_semantics = \"exchange_event_time\"\n\
                 revision_policy = \"append_revision\"\n"
            )
        };
        let minute = 60 * NS;
        // ACC's own capabilities: stated only when ACC is deployed (the
        // generator refuses an extra one).
        let acc_only = [
            "BENCHMARK.MA50_MA200",
            "HIDDEN_GEM.GRADE",
            "CALENDAR.TRADING_DAYS",
            "THESIS.INVALIDATION",
            "ACCUMULATION.TRANCHE_DUE",
        ];
        let capabilities = [
            capability("OHLCV.S1", "KIS_WS", 5 * minute),
            capability("OHLCV.M15", "KIS_WS", 1_350_000_000_000),
            capability("OHLCV.M30", "KIS_WS", 2_700_000_000_000),
            capability("OHLCV.H1", "KIS_WS", 5_400_000_000_000),
            capability("OHLCV.D1", "LAKE_D1", 35_100_000_000_000),
            capability("OHLCV.W1", "LAKE_D1", 175_500_000_000_000),
            capability("SESSION.ACTIVITY", "KIS_WS", 60 * minute),
            capability("STRUCTURE.ZONES", "LAKE_D1", 5_400_000_000_000),
            capability("STRUCTURE.BREAKOUT", "LAKE_D1", 35_100_000_000_000),
            capability("FEATURE.atr_14", "LAKE_D1", 35_100_000_000_000),
            capability("BENCHMARK.MA50_MA200", "LAKE_D1", 35_100_000_000_000),
            capability("HIDDEN_GEM.GRADE", "LAKE_D1", 35_100_000_000_000),
            capability("CALENDAR.TRADING_DAYS", "LAKE_D1", 35_100_000_000_000),
            capability("THESIS.INVALIDATION", "LAKE_D1", 35_100_000_000_000),
            capability("ACCUMULATION.TRANCHE_DUE", "LAKE_D1", 35_100_000_000_000),
            capability("STRUCTURE.SETUPS", "LAKE_D1", 35_100_000_000_000),
            capability("STRUCTURE.SETUPS_M15", "KIS_WS", 60 * minute),
        ]
        .into_iter()
        .filter(|block| {
            self.with_acc
                || !acc_only
                    .iter()
                    .any(|id| block.starts_with(&format!("[capabilities.\"{id}\"]")))
        })
        // The setup packages' capability: stated only when one is deployed.
        .filter(|block| {
            self.with_setups
                || !(block.starts_with("[capabilities.\"STRUCTURE.SETUPS\"]")
                    || block.starts_with("[capabilities.\"STRUCTURE.SETUPS_M15\"]"))
        })
        .collect::<Vec<_>>()
        .join("\n");
        let path_of = |path: &Path| format!("'{}'", path.display());
        let tape_from =
            chrono::DateTime::from_timestamp_nanos(wall_ns() - 86_400 * NS).to_rfc3339();
        let text = format!(
            r#"schema = "stock_deploy_operator.v1"

[paths]
repo = {repo}
install_dir = {bin}
state_dir = {state}
authority_root = {authority}
lake_root = {lake}
output_dir = {out}
release_bundle = {bundle}
calendar = {calendar}
benchmarks = {benchmarks}
acc_inputs = {acc_inputs}
{analysis_lake}{regime_basis}{setup_priority}collector_env_file = {env}
packages = [{packages}]

[calendar]
start = "{start}"
end = "{end}"
kr_revision = "{KR_REVISION}"
us_revision = "{US_REVISION}"

[boot]
queue_capacity = 512
clock_tolerance_ns = 1000000000

[runner]
quote_max_age_ns = 30000000000
tape_from = "{tape_from}"
corporate_action_revision = "ca-deploy-golden"
preregistered_change_axis = "NONE"

[markets.KR]
account_id = "KR-SHADOW-1"
opening_cash = {{ raw = 20000000, scale = 0 }}
fee_schedule = "KR-CASH-2026-01"
universe = {{ source = "LAKE_D1" }}
daily_history_from = "{from}"

[markets.US]
account_id = "US-SHADOW-1"
opening_cash = {{ raw = 150000000, scale = 4 }}
fee_schedule = "US-CASH-2026-04"
universe = {{ source = "FILE", path = {us_universe} }}
daily_history_from = "{from}"

[providers.KIS_WS]
budget = {{ req_per_sec = 20, concurrent = 1, daily_quota = 100000, monthly_quota = 3000000, monthly_cost_cap = {{ raw = 0, scale = 0 }}, cost_per_request = {{ raw = 0, scale = 0 }} }}
fault = {{ auth = "KEYED", hysteresis_n = 2, requires_resync = true }}

[providers.LAKE_D1]
budget = {{ req_per_sec = 10, concurrent = 1, daily_quota = 10000, monthly_quota = 300000, monthly_cost_cap = {{ raw = 0, scale = 0 }}, cost_per_request = {{ raw = 0, scale = 0 }} }}
fault = {{ auth = "ANONYMOUS", hysteresis_n = 2, requires_resync = false }}

{capabilities}
[identities]
pipe_namespace = "stockbot-golden"
runtime_sid = "S-1-5-21-1-2-3-1001"
execd_sid = "S-1-5-21-1-2-3-1002"
operator_sid = "S-1-5-21-1-2-3-1001"

[deployment]
isolated_service_identity = true
minimum_disk_bytes = 1024
observation_max_age_ns = 60000000000

[supervisor]
restart_limit = 10
restart_reset_after_ms = 600000
log_dir = {logs}
log_keep = 7

[broker_view]
env_file = {toss_env}
salt_file = {toss_salt}
account_seq = 1
"#,
            toss_env = path_of(&self.root.0.join("toss-credentials").join("toss.env")),
            logs = path_of(&self.root.0.join("logs")),
            toss_salt = path_of(&self.root.0.join("toss-credentials").join("toss.salt")),
            repo = path_of(&self.legacy),
            bin = path_of(&self.root.0.join("bin")),
            state = path_of(&self.root.0.join("state")),
            authority = path_of(&self.root.0.join("authority")),
            lake = path_of(&self.lake),
            out = path_of(&self.out()),
            bundle = path_of(&self.release_bundle),
            calendar = path_of(&self.calendar),
            benchmarks = path_of(&self.benchmarks),
            acc_inputs = path_of(&self.root.0.join("acc_inputs")),
            analysis_lake = self
                .analysis_lake
                .as_ref()
                .map_or_else(String::new, |p| format!("analysis_lake = {}\n", path_of(p))),
            regime_basis = self
                .regime_basis
                .as_ref()
                .map_or_else(String::new, |p| format!("regime_basis = {}\n", path_of(p))),
            setup_priority = self
                .setup_priority
                .as_ref()
                .map_or_else(String::new, |p| format!(
                    "setup_priority = {}\n",
                    path_of(p)
                )),
            env = path_of(&self.root.0.join("stream.env")),
            packages = {
                let mut listed = vec![path_of(&package("S04_SWING_BREAKOUT"))];
                if self.with_acc {
                    listed.push(path_of(&package("ACC_HIDDEN_GEM")));
                }
                if self.with_setups {
                    listed.push(path_of(&package("S03S_SWING_PULLBACK_BUY")));
                }
                listed.join(", ")
            },
            start = calendar_start,
            end = self.end,
            from = self.from,
            us_universe = path_of(us_universe),
        );
        let path = self.root.0.join("operator.toml");
        std::fs::write(&path, text).expect("operator written");
        path
    }

    /// Runs after the committed fixture, on its own market day. Advancing a
    /// whole day asks for history the fixture never produced (and fails at a month edge).
    fn init(
        &self,
        us_universe: &Path,
        calendar_start: NaiveDate,
    ) -> Result<Generated, DeployError> {
        self.init_at(us_universe, calendar_start, wall_ns() + NS)
    }

    /// Runs the generator at `at`.
    fn init_at(
        &self,
        us_universe: &Path,
        calendar_start: NaiveDate,
        at: i64,
    ) -> Result<Generated, DeployError> {
        deploy::init(&self.operator(us_universe, calendar_start), at)
    }
}

/// The 2026-09-27 blocker: the lake's history rewritten after the earliest
/// market midnight of the boot's day (the US one, the previous afternoon in
/// Seoul) and before the boot. A first boot replays nothing and holds it; it
/// was deferred to the replay's start, which no daily feed of an older month
/// ever delivers, and the rehearsal reported the empty store as zeros.
#[test]
fn a_first_boot_holds_history_committed_after_the_days_first_midnight() {
    let world = World::new();
    let generated = world
        .init_at(&world.us_universe, world.start, wall_ns() + 3_600 * NS)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    for (market, universe, rectangle_warm, _) in &generated.rehearsal.daily {
        assert_eq!(rectangle_warm, universe, "{market}");
    }
    for (market, _, held) in &generated.rehearsal.benchmarks {
        assert!(*held > 50, "{market}: {held}");
    }
    assert!(generated.rehearsal.without_history.is_empty());
}

/// A market whose every instrument the runner boots without is a refusal
/// that says why — here, the lake committed after the rehearsal instant —
/// never a report of zeros.
#[test]
fn a_market_the_runner_boots_without_is_a_refusal_with_its_reason() {
    let world = World::new();
    let error = world
        .init_at(&world.us_universe, world.start, wall_ns() - 3_600 * NS)
        .expect_err("the lake is not knowable an hour ago");
    let message = error.to_string();
    assert!(
        message.contains("booted holding no") && message.contains("not knowable"),
        "{message}"
    );
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).expect("read")).expect("json")
}

fn args(list: &[String]) -> Vec<&str> {
    list.iter().map(String::as_str).collect()
}

/// The pair `flag value` appears in `list`.
fn has(list: &[String], flag: &str, value: &str) -> bool {
    list.windows(2)
        .any(|pair| pair[0] == flag && pair[1] == value)
}

#[test]
fn one_operator_file_renders_a_kr_and_us_deployment_every_loader_takes_and_the_runner_boots_on() {
    let world = World::new();
    let at = wall_ns() + NS;
    let generated = world
        .init_at(&world.us_universe, world.start, at)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let out = world.out();
    println!("{}", generated.render());

    // The boot document: under its own pin, with every KR binding mirrored
    // for US — the capabilities S04 and ACC need that the host produces,
    // plus the daily ATR the discovery planner and the position manager
    // read — and no US table, so the collector can read its calendar.
    let boot_bytes = std::fs::read(out.join(deploy::BOOT_FILE)).expect("boot.json");
    assert_eq!(digest(&boot_bytes), generated.boot_sha256);
    let boot = BootInputs::load(&boot_bytes, &generated.boot_sha256).expect("BootInputs::load");
    let bound = |market: MarketId| -> Vec<(String, String)> {
        boot.config()
            .bindings
            .iter()
            .filter(|binding| binding.market == market)
            .map(|binding| (binding.capability.clone(), binding.route.clone()))
            .collect()
    };
    let expected = [
        ("OHLCV.S1", "s1"),
        ("OHLCV.M15", "m15"),
        ("OHLCV.M30", "m30"),
        ("OHLCV.H1", "h1"),
        ("OHLCV.D1", "d1"),
        ("OHLCV.W1", "w1"),
        ("FEATURE.atr_14", "feature-atr-14"),
        ("STRUCTURE.BREAKOUT", "structure-breakout"),
        ("STRUCTURE.ZONES", "structure-zones"),
        ("SESSION.ACTIVITY", "session-activity"),
        ("BENCHMARK.MA50_MA200", "benchmark-ma50-ma200"),
        ("HIDDEN_GEM.GRADE", "hidden-gem-grade"),
        ("CALENDAR.TRADING_DAYS", "calendar-trading-days"),
        ("THESIS.INVALIDATION", "thesis-invalidation"),
        ("ACCUMULATION.TRANCHE_DUE", "accumulation-tranche-due"),
    ];
    for (market, prefix) in [(MarketId::Kr, "kr"), (MarketId::Us, "us")] {
        let mut want: Vec<(String, String)> = expected
            .iter()
            .map(|(capability, route)| ((*capability).to_owned(), format!("{prefix}-{route}")))
            .collect();
        let mut have = bound(market);
        want.sort();
        have.sort();
        assert_eq!(have, want, "{market} bindings");
    }
    let boot_json: Value = serde_json::from_slice(&boot_bytes).expect("json");
    assert!(
        boot_json["calendar"].get("us").is_none(),
        "US runs on the NYSE rule"
    );
    stock_stream::schedule::calendars_from_boot(&boot_bytes).expect("the collector's reader");
    assert!(
        generated
            .unbound
            .iter()
            .any(|line| line.contains("PROMOTION.SWING_TO_ACCUMULATE") && line.contains("required")),
        "ACC's unproduced inputs are reported, not bound: {:?}",
        generated.unbound
    );
    assert!(
        !generated.unbound.iter().any(|line| {
            [
                "HIDDEN_GEM.GRADE",
                "CALENDAR.TRADING_DAYS",
                "THESIS.INVALIDATION",
                "ACCUMULATION.TRANCHE_DUE",
            ]
            .iter()
            .any(|derived| line.contains(derived))
        }),
        "the grade, the thesis, the tranche schedule and the trading-day axis are derived: {:?}",
        generated.unbound
    );

    // The shadow config: raw lake ids, the US exchange from the universe
    // file, benchmarks as context only, both markets' tails, dailies and
    // backfills on the generation clock.
    let shadow_path = out.join(deploy::SHADOW_CONFIG_FILE);
    let shadow_bytes = std::fs::read(&shadow_path).expect("shadow_config.json");
    assert_eq!(digest(&shadow_bytes), generated.shadow_config_sha256);
    let config = ShadowConfig::load(&shadow_path, &generated.shadow_config_sha256)
        .expect("ShadowConfig::load");
    assert_eq!(config.markets(), [MarketId::Kr, MarketId::Us]);
    let shadow: Value = serde_json::from_slice(&shadow_bytes).expect("json");
    assert_eq!(shadow["boot"]["sha256"], json!(generated.boot_sha256));
    assert_eq!(shadow["quote_max_age_ns"], json!(30_000_000_000_i64));
    let instruments: Vec<(String, Value)> = shadow["instruments"]
        .as_array()
        .expect("instruments")
        .iter()
        .map(|i| {
            (
                i["instrument_id"].as_str().expect("id").to_owned(),
                i["exchange"].clone(),
            )
        })
        .collect();
    assert_eq!(
        instruments,
        [
            ("000660".to_owned(), Value::Null),
            ("005930".to_owned(), Value::Null),
            ("AAPL".to_owned(), json!("NASD")),
        ]
    );
    assert_eq!(
        shadow["runner"]["derivations"]["benchmarks"],
        json!([{"market": "KR", "instrument_id": "KOSPI"},
               {"market": "US", "instrument_id": "SPY"}])
    );
    assert_eq!(
        shadow["accounts"],
        json!([
            {"market": "KR", "account_id": "KR-SHADOW-1",
             "opening_cash": {"raw": 20_000_000, "scale": 0}, "fee_schedule": "KR-CASH-2026-01"},
            {"market": "US", "account_id": "US-SHADOW-1",
             "opening_cash": {"raw": 150_000_000, "scale": 4}, "fee_schedule": "US-CASH-2026-04"}
        ])
    );
    assert_eq!(
        shadow["runner"]["feeds"],
        json!([{"kind": "TAIL", "market": "KR", "route": "kr-s1", "provider": "KIS_WS"},
               {"kind": "TAIL", "market": "US", "route": "us-s1", "provider": "KIS_WS"}])
    );
    for history in shadow["runner"]["daily_history"]
        .as_array()
        .expect("history")
    {
        assert_eq!(history["ingest"], json!("GENERATION_COMMIT"));
        assert_eq!(history["from"], json!(world.from.to_string()));
    }
    assert_eq!(
        shadow["runner"]["bar_lanes"],
        json!({"timeframes": ["M15", "M30", "H1"], "session_policy": "REGULAR_ONLY"})
    );

    // The supervisor files: both services pinned to the file's own digest,
    // the collector on both markets over the boot calendar; the first boot
    // has neither.
    let stockctl = std::fs::read_to_string(out.join(deploy::STOCKCTL_FILE)).expect("toml");
    let config = Config::parse(&stockctl).expect("stockctl.toml");
    for list in [&config.runtime_args, &config.execd_args] {
        assert!(has(
            list,
            "--shadow-config",
            &shadow_path.display().to_string()
        ));
        assert!(has(list, "--shadow-config-sha256", &digest(&shadow_bytes)));
        assert!(has(
            list,
            "--deployment",
            &out.join(deploy::DEPLOYMENT_FILE).display().to_string()
        ));
    }
    // The human pipe serves every account the deployment opens, each market's
    // own, and no other name (the operator file declares none of its own).
    let served: Vec<&str> = config
        .runtime_args
        .windows(2)
        .filter(|pair| pair[0] == "--human-account")
        .map(|pair| pair[1].as_str())
        .collect();
    assert_eq!(served, ["KR-SHADOW-1", "US-SHADOW-1"]);
    assert!(!args(&config.execd_args).contains(&"--human-pipe"));
    // Item A: execd in its own state directory under the state directory, with
    // its own authority root there and the runtime's directory read only — in
    // both files; the runtime keeps the deployment's authority root.
    let state = world.root.0.join("state");
    let execd_state = state.join(deploy::PAPER_EXECD_STATE_DIR);
    for file in [deploy::STOCKCTL_FILE, deploy::FIRST_BOOT_FILE] {
        let parsed = Config::parse(&std::fs::read_to_string(out.join(file)).expect("toml"))
            .unwrap_or_else(|error| panic!("{file}: {error}"));
        assert_eq!(
            parsed.execd_state_dir.as_deref(),
            Some(execd_state.as_path()),
            "{file}"
        );
        assert!(
            has(
                &parsed.execd_args,
                "--authority-root",
                &execd_state.display().to_string()
            ),
            "{file}: {:?}",
            parsed.execd_args
        );
        assert!(
            has(
                &parsed.execd_args,
                "--shared-state",
                &state.display().to_string()
            ),
            "{file}: {:?}",
            parsed.execd_args
        );
        assert!(
            has(
                &parsed.runtime_args,
                "--authority-root",
                &world.root.0.join("authority").display().to_string()
            ),
            "{file}: {:?}",
            parsed.runtime_args
        );
        assert!(!args(&parsed.runtime_args).contains(&"--shared-state"));
    }
    // The platform STOP is recorded under a served account.
    assert!(
        generated
            .commands
            .iter()
            .any(|command| command.contains(" stop ") && command.contains("--account KR-SHADOW-1")),
        "{:?}",
        generated.commands
    );
    assert_eq!(config.restart_limit, 10);
    assert_eq!(config.restart_reset_after_ms, 600_000);
    let collector = config.collector.expect("the collector is supervised");
    assert!(has(&collector.args, "--market", "KR,US"));
    assert!(has(
        &collector.args,
        "--calendar",
        &out.join(deploy::BOOT_FILE).display().to_string()
    ));
    assert!(has(
        &collector.args,
        "--us-venues",
        &out.join(deploy::US_VENUES_FILE).display().to_string()
    ));
    assert!(args(&collector.args).contains(&"--quotes"));
    // The collector's lake gc reads trial pins from the runtime's own database.
    let runtime_db = world.root.0.join("state").join("runtime.sqlite");
    assert!(has(
        &collector.args,
        "--runtime-db",
        &runtime_db.display().to_string()
    ));
    // The Toss account reader: its store below the repository, its files passed through.
    let reader = config
        .broker_view
        .expect("the Toss account reader is supervised");
    assert!(
        reader
            .exe
            .as_ref()
            .is_some_and(|exe| exe.ends_with("stock-broker-view.exe"))
    );
    assert!(has(
        &reader.args,
        "--repo-root",
        &world.legacy.display().to_string()
    ));
    assert!(has(&reader.args, "--account-seq", "1"));
    assert!(args(&reader.args).contains(&"--env-file"));
    assert!(args(&reader.args).contains(&"--salt-file"));
    let first =
        Config::parse(&std::fs::read_to_string(out.join(deploy::FIRST_BOOT_FILE)).expect("toml"))
            .expect("stockctl.first-boot.toml");
    assert!(first.collector.is_none());
    assert!(first.broker_view.is_none(), "not a first-boot child");
    // `[supervisor] log_dir`: the Shadow file rotates the stack's stderr there; the first boot
    // keeps the launcher's stderr.
    let log = config.log.as_ref().expect("[log]");
    assert_eq!(log.dir, world.root.0.join("logs"));
    assert_eq!((log.stem.as_str(), log.keep), ("stack", 7));
    assert!(first.log.is_none());
    assert!(!args(&first.runtime_args).contains(&"--shadow-config"));
    assert!(has(&first.runtime_args, "--pipe", "stockbot-golden"));
    assert!(has(&first.runtime_args, "--human-account", "KR-SHADOW-1"));
    assert!(has(&first.runtime_args, "--human-account", "US-SHADOW-1"));
    assert_eq!(
        read_json(&out.join(deploy::US_VENUES_FILE)),
        json!({"AAPL": "NAS"})
    );

    // The deployment manifest names the bundle and the legacy tree.
    Deployment::load(
        &world.root.0.join("state"),
        &world.root.0.join("authority"),
        &out.join(deploy::DEPLOYMENT_FILE),
        ServiceKind::Runtime,
    )
    .unwrap_or_else(|error| panic!("Deployment::load: {error}"));

    // The runner booted on it with both packages active and the lake's
    // daily history in its store.
    assert_eq!(
        generated.rehearsal.activated,
        ["S04_SWING_BREAKOUT@1.0.0", "ACC_HIDDEN_GEM@1.0.0"]
    );
    for (market, universe, rectangle_warm, _) in &generated.rehearsal.daily {
        assert_eq!(*universe, if *market == MarketId::Kr { 2 } else { 1 });
        assert_eq!(
            rectangle_warm, universe,
            "{market}: the backfill filled the D1 lanes"
        );
    }
    for (market, _, held) in &generated.rehearsal.benchmarks {
        assert!(
            *held > 50,
            "{market} benchmark history reached the store: {held}"
        );
    }
    assert!(
        generated
            .rehearsal
            .regimes
            .iter()
            .all(|(_, reading)| reading.is_some_and(|r| r.realized_vol_annual_pct.is_some())),
        "{:?}",
        generated.rehearsal.regimes
    );
    assert!(generated.rehearsal.without_history.is_empty());
    assert!(
        !std::env::temp_dir()
            .join(format!(
                "stock-deploy-rehearsal-{}-{at}",
                std::process::id()
            ))
            .exists(),
        "the rehearsal's scratch directory is removed"
    );
}

/// The ACC retirement (deploy step o): a deployment of S04 alone derives no
/// `BENCHMARK.MA50_MA200`, and still holds each market's benchmark — KOSPI
/// and SPY — because the KR §5-3 `regime_mult` / `vol_mult`, the KR exit
/// regime and the S04 grade's residual momentum read it. The benchmark stays
/// context: KOSPI is not a member of the KR `LAKE_D1` universe though the lake
/// holds its rows, and the booted runner holds it as a benchmark. The KR
/// regime is read at the rehearsal instant (the fixture's ~100 sessions give
/// a realized volatility; the 264-bar trend label stays undecided). With ACC,
/// a market the benchmarks file names none for is still refused; without it,
/// warned.
#[test]
fn a_deployment_without_acc_still_holds_each_markets_benchmark() {
    let mut world = World::new();
    world.with_acc = false;
    world.regime_basis = Some(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../python/stockbot_io/universe/regime_basis.v1.json"),
    );
    let generated = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let shadow_path = world.out().join(deploy::SHADOW_CONFIG_FILE);
    let shadow = read_json(&shadow_path);
    ShadowConfig::load(&shadow_path, &generated.shadow_config_sha256).expect("the config loads");
    assert_eq!(
        shadow["runner"]["derivations"]["benchmarks"],
        json!([{"market": "KR", "instrument_id": "KOSPI"},
               {"market": "US", "instrument_id": "SPY"}])
    );
    let facts: Vec<&str> = shadow["runner"]["derivations"]["facts"]
        .as_array()
        .expect("facts")
        .iter()
        .map(|fact| fact.as_str().expect("id"))
        .collect();
    assert!(!facts.contains(&"BENCHMARK.MA50_MA200"), "{facts:?}");
    let instruments: Vec<&str> = shadow["instruments"]
        .as_array()
        .expect("instruments")
        .iter()
        .map(|i| i["instrument_id"].as_str().expect("id"))
        .collect();
    assert_eq!(
        instruments,
        ["000660", "005930", "AAPL"],
        "no benchmark trades"
    );
    assert_eq!(generated.rehearsal.activated, ["S04_SWING_BREAKOUT@1.0.0"]);
    let held: Vec<(MarketId, &str)> = generated
        .rehearsal
        .benchmarks
        .iter()
        .map(|(market, id, held)| {
            assert!(*held > 50, "{market} {id}: {held} D1 bars held");
            (*market, id.as_str())
        })
        .collect();
    assert_eq!(held, [(MarketId::Kr, "KOSPI"), (MarketId::Us, "SPY")]);
    let regimes: BTreeMap<&str, _> = generated
        .rehearsal
        .regimes
        .iter()
        .map(|(market, reading)| (market.code(), *reading))
        .collect();
    let kr = regimes["KR"].expect("the KR benchmark's regime is read");
    assert!(kr.realized_vol_annual_pct.is_some(), "{kr:?}");
    assert_eq!(kr.trend, None, "the fixture holds fewer than 264 sessions");
    assert!(regimes["US"].is_some());
    // The vol axis's basis as the runner states it: KR the benchmark at its
    // long-run median 14.0 (never the legacy 12); US SPY (no sector known here) at 12.4.
    let bases: BTreeMap<&str, _> = generated
        .rehearsal
        .bases
        .iter()
        .map(|(market, instrument, basis)| (market.code(), (instrument.as_str(), basis.clone())))
        .collect();
    let (instrument, kr_basis) = &bases["KR"];
    assert_eq!(*instrument, "000660");
    let kr_basis = kr_basis.as_ref().expect("the KR basis is stated");
    assert_eq!(kr_basis.basis, "KOSPI");
    assert_eq!(kr_basis.sector, BasisSector::Market);
    assert_eq!(
        kr_basis.vol_target_annual_pct.map(|target| target.0),
        Some(14.0)
    );
    assert!(
        kr_basis.bars > 50 && kr_basis.not_ready.is_none(),
        "{kr_basis:?}"
    );
    let us_basis = bases["US"].1.as_ref().expect("the US basis is stated");
    assert_eq!(
        (us_basis.basis.as_str(), us_basis.sector),
        ("SPY", BasisSector::Absent)
    );
    assert_eq!(
        us_basis.vol_target_annual_pct.map(|target| target.0),
        Some(12.4)
    );
    assert!(
        !generated
            .warnings
            .iter()
            .any(|w| w.contains("names no KR benchmark") || w.contains("names no US benchmark")),
        "{:?}",
        generated.warnings
    );

    // A benchmarks file naming no KR benchmark: warned without the gate…
    std::fs::write(
        &world.benchmarks,
        serde_json::to_vec(&json!({
            "schema": "stockbot_benchmarks.v1", "version": "1.0.0",
            "benchmarks": [{"market": "US", "instrument_id": "SPY"}]
        }))
        .expect("json"),
    )
    .expect("benchmarks written");
    let generated = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    assert!(
        generated
            .warnings
            .iter()
            .any(|w| w.contains("names no KR benchmark") && w.contains("regime_mult")),
        "{:?}",
        generated.warnings
    );
    // …and refused while ACC's gate is derived.
    world.with_acc = true;
    let error = world
        .init(&world.us_universe, world.start)
        .expect_err("the gate needs its benchmark");
    assert!(
        error.to_string().contains("names no KR benchmark"),
        "{error}"
    );
}

/// The Monday operator file the README points at states exactly the
/// capabilities the generator binds for S04 + ACC — no more, no fewer — so
/// copying it cannot fail on a missing or an extra `[capabilities]` entry.
#[test]
fn the_shipped_example_is_an_operator_file_for_what_s04_and_acc_bind() {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/operator.example.toml"),
    )
    .expect("the example");
    let operator = deploy::OperatorFile::parse(&text).expect("the example parses");
    let stated: BTreeSet<&str> = operator.capabilities.keys().map(String::as_str).collect();
    assert_eq!(
        stated,
        BTreeSet::from([
            "OHLCV.S1",
            "OHLCV.M15",
            "OHLCV.M30",
            "OHLCV.H1",
            "OHLCV.D1",
            "OHLCV.W1",
            "FEATURE.atr_14",
            "STRUCTURE.BREAKOUT",
            "STRUCTURE.ZONES",
            "SESSION.ACTIVITY",
            "BENCHMARK.MA50_MA200",
            "HIDDEN_GEM.GRADE",
            "CALENDAR.TRADING_DAYS",
            "THESIS.INVALIDATION",
            "ACCUMULATION.TRANCHE_DUE",
        ])
    );
    assert_eq!(
        operator
            .markets
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["KR", "US"]
    );
    assert!(
        operator.broker_view.is_some(),
        "the example supervises the Toss account reader"
    );
}

#[test]
fn an_instrument_id_the_lake_does_not_hold_refuses_before_anything_is_written() {
    let world = World::new();
    let prefixed = World::universe(&world.root.0, "prefixed.json", "NAS:AAPL");
    let error = world
        .init(&prefixed, world.start)
        .expect_err("a prefixed id is not a lake id");
    let message = error.to_string();
    assert!(
        message.contains("NAS:AAPL") && message.contains("no committed US D1 row"),
        "{message}"
    );
    assert!(!world.out().exists(), "nothing written");
}

#[test]
fn a_calendar_that_does_not_reach_the_backfills_first_day_refuses() {
    let world = World::new();
    // The export regenerated from a later first day than the backfill's.
    let start = world.from + Days::new(7);
    let mut calendar = read_json(&world.calendar);
    for key in ["kr", "us", "us_early_closes"] {
        let kept: Vec<Value> = calendar[key]
            .as_array()
            .expect("days")
            .iter()
            .filter(|day| day.as_str().expect("a date") >= start.to_string().as_str())
            .cloned()
            .collect();
        calendar[key] = Value::Array(kept);
    }
    std::fs::write(&world.calendar, calendar.to_string()).expect("calendar rewritten");
    let error = world
        .init(&world.us_universe, start)
        .expect_err("the KR table starts after the backfill");
    let message = error.to_string();
    assert!(
        message.contains("daily_history_from") && message.contains("KR calendar starts"),
        "{message}"
    );
    assert!(!world.out().exists(), "nothing written");
}

fn boot_json_of(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).expect("boot json")
}

#[test]
fn deploy_round_trips_dated_session_hours_into_host_and_collector_boot() {
    use stock_data::calendar::{LocalMinute, SessionHours};
    let world = World::new();
    let mut document = read_json(&world.calendar);
    let date = document["kr"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    // Future injected session: no historical lake row is relabelled by this fixture.
    // The table the export writes for a cited CSAT day
    // (python/stockbot_io/normalize/kr_special_sessions.v1.json).
    let minute = |h, m| LocalMinute::new(h, m).unwrap();
    let hours = SessionHours {
        pre_open: minute(9, 0),
        open_auction: minute(9, 50),
        regular_open: minute(10, 0),
        close_auction: minute(16, 20),
        after_hours: minute(16, 40),
        closed: minute(20, 0),
        session_complete: minute(16, 30),
    };
    document["kr_session_hours"] = json!({date.clone(): hours});
    std::fs::write(&world.calendar, serde_json::to_vec(&document).unwrap()).unwrap();
    let generated = world
        .init_at(&world.us_universe, world.start, wall_ns() + NS)
        .unwrap();
    let bytes = std::fs::read(world.out().join(deploy::BOOT_FILE)).unwrap();
    let boot = BootInputs::load(&bytes, &generated.boot_sha256).unwrap();
    let (kr, _) = stock_stream::schedule::calendars_from_boot(&bytes).unwrap();
    let parsed = NaiveDate::parse_from_str(&date, "%Y-%m-%d").unwrap();
    assert_eq!(kr.session_hours(parsed).unwrap(), hours);
    assert_eq!(
        boot.calendar_handle(MarketId::Kr)
            .session_hours(parsed)
            .unwrap(),
        hours
    );
}

/// A provisional special session (the export's `kr_provisional_days` — a
/// `[U]` row of `kr_special_sessions.v1.json`, the hours KRX has not
/// announced yet taken from the cited CSAT pattern): a provisional day with
/// no dated hours is refused; with them, the boot calendar runs the hours and
/// carries the marker (the collector reads the boot too), a coming one is
/// warned about, and the desk session chip shows the hours as provisional.
#[test]
fn a_provisional_special_session_is_carried_warned_and_shown_provisional() {
    use chrono::TimeZone;
    use stock_data::calendar::{LocalMinute, SessionHours};
    use stock_host::surface_http::market_session;
    use stock_host::surface_http::runtime::RuntimeConfig;
    let world = World::new();
    let mut document = read_json(&world.calendar);
    let day: NaiveDate = document["kr"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(day > local(MarketId::Kr, wall_ns()), "a coming day");
    let minute = |h, m| LocalMinute::new(h, m).unwrap();
    // The 2026-11-19 provisional table: regular 10:00-16:30 (pattern),
    // auctions 09:50/16:20 (derived), 08:00/16:30/20:00 placeholders.
    let hours = SessionHours {
        pre_open: minute(8, 0),
        open_auction: minute(9, 50),
        regular_open: minute(10, 0),
        close_auction: minute(16, 20),
        after_hours: minute(16, 30),
        closed: minute(20, 0),
        session_complete: minute(16, 30),
    };
    document["kr_provisional_days"] = json!([day]);
    std::fs::write(&world.calendar, serde_json::to_vec(&document).unwrap()).unwrap();
    let error = world
        .init_at(&world.us_universe, world.start, wall_ns() + NS)
        .expect_err("a provisional day without dated hours");
    assert!(error.to_string().contains("without dated hours"), "{error}");

    document["kr_session_hours"] = json!({day.to_string(): hours});
    std::fs::write(&world.calendar, serde_json::to_vec(&document).unwrap()).unwrap();
    let generated = world
        .init_at(&world.us_universe, world.start, wall_ns() + NS)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let warned: Vec<&String> = generated
        .warnings
        .iter()
        .filter(|w| w.starts_with("provisional special session (KRX not yet announced)"))
        .collect();
    assert_eq!(warned.len(), 1, "{:?}", generated.warnings);
    assert!(
        warned[0].contains(&format!("{day} 10:00-16:30")),
        "{}",
        warned[0]
    );
    // Not the pending warning: the day runs dated hours, not the standard ones.
    assert!(
        !generated
            .warnings
            .iter()
            .any(|w| w.contains("announced KR special session")),
        "{:?}",
        generated.warnings
    );

    let bytes = std::fs::read(world.out().join(deploy::BOOT_FILE)).unwrap();
    assert_eq!(
        boot_json_of(&bytes)["calendar"]["kr"]["provisional_days"],
        json!([day])
    );
    let boot = BootInputs::load(&bytes, &generated.boot_sha256).unwrap();
    assert_eq!(boot.kr_provisional_days(), &BTreeSet::from([day]));
    assert_eq!(
        boot.calendar_handle(MarketId::Kr)
            .session_hours(day)
            .unwrap(),
        hours
    );
    let (kr, _) = stock_stream::schedule::calendars_from_boot(&bytes).unwrap();
    assert_eq!(kr.session_hours(day).unwrap(), hours);

    // The desk session chip, read from the deployment at 10:30 KST that day.
    let config = RuntimeConfig {
        state_dirs: Vec::new(),
        shadow_configs: vec![world.out().join(deploy::SHADOW_CONFIG_FILE)],
    };
    let at = market_tz(MarketId::Kr)
        .from_local_datetime(&day.and_hms_opt(10, 30, 0).unwrap())
        .single()
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap();
    let (data, _) = market_session::read(&config, at);
    let row = data["markets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["market"] == "KR")
        .unwrap();
    assert_eq!(row["status"], "READY", "{row}");
    assert_eq!(row["state"], "REGULAR");
    assert_eq!(row["special"]["provisional"], true);
    assert_eq!(
        row["special"]["note"],
        "잠정 특별 장시간(KST · 거래소 미발표, 과거 공표 패턴 [U]) — 정규장 개장 10:00(평소 09:00) · \
         정규장 종료 16:30(평소 15:30)"
    );
    // The day before is a standard day: no special hours.
    let before = at - 24 * 3_600 * NS;
    let (data, _) = market_session::read(&config, before);
    let row = data["markets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["market"] == "KR")
        .unwrap();
    if row["day"] == "TRADING_DAY" {
        assert_eq!(row["special"], Value::Null, "{row}");
    }
}

/// The calendar horizon (audit 2026-10-04: the export ended 2026-12-31 and
/// sessions from 2027-01-04 would be `CALENDAR_UNKNOWN`): a calendar ending
/// within `CALENDAR_HORIZON_DAYS` of today is warned about with its end and
/// the days left; one reaching further is not.
#[test]
fn a_calendar_ending_within_the_horizon_is_warned_about() {
    let horizon = |generated: &Generated| -> Vec<String> {
        generated
            .warnings
            .iter()
            .filter(|w| w.starts_with("calendar ends "))
            .cloned()
            .collect()
    };
    let world = World::new();
    let far = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    assert!(horizon(&far).is_empty(), "{:?}", far.warnings);

    // The same deployment with the calendar cut to end inside the horizon.
    let mut world = world;
    let today = local(MarketId::Kr, wall_ns());
    let end = today + Days::new(deploy::CALENDAR_HORIZON_DAYS - 30);
    let mut document = read_json(&world.calendar);
    for key in ["kr", "us", "us_early_closes"] {
        let kept: Vec<Value> = document[key]
            .as_array()
            .expect("days")
            .iter()
            .filter(|d| {
                d.as_str()
                    .expect("date")
                    .parse::<NaiveDate>()
                    .expect("date")
                    <= end
            })
            .cloned()
            .collect();
        document[key] = Value::Array(kept);
    }
    std::fs::write(
        &world.calendar,
        serde_json::to_vec(&document).expect("json"),
    )
    .expect("calendar written");
    world.end = end;
    let near = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let warned = horizon(&near);
    assert_eq!(warned.len(), 1, "{:?}", near.warnings);
    assert!(
        warned[0].contains(&end.to_string())
            && warned[0].contains(&format!(
                "({} days ahead, under {})",
                deploy::CALENDAR_HORIZON_DAYS - 30,
                deploy::CALENDAR_HORIZON_DAYS
            )),
        "{}",
        warned[0]
    );
}

/// The tiered tape: an operator file that states `OHLCV.M1` on the REST
/// minute tape's provider — and the lanes and the session activity on it —
/// binds `OHLCV.M1` in every market, adds a minute tail next to the prints'
/// one in KR, takes KR's bar lanes from `M1`, runs the collector with
/// `--rest-tape` on the Python quote client's token cache, and the rehearsal
/// boots on it. US the same since lead 6e 2026-10-14 (decision 3): its lanes,
/// session activity and `M1` on the minute tape, a minute tail — no lane
/// rolled from the prints in either market.
#[test]
fn a_minute_tape_operator_file_binds_m1_tails_it_and_takes_the_lanes_from_it() {
    let world = World::new();
    let at = wall_ns() + NS;
    let path = world.operator(&world.us_universe, world.start);
    let mut text = std::fs::read_to_string(&path).expect("operator");
    // Two additions only: the minute tape's capability and its provider.
    text = text.replace(
        "[identities]",
        "[capabilities.\"OHLCV.M1\"]\nprovider = \"KIS_REST\"\nfreshness_ns = 180000000000\n\
         freshness_clock = \"EVENT\"\nclass = \"NEW_ENTRY\"\n\
         budget_priority = \"REQUIRED_LIVE_TRUTH\"\n\
         timestamp_semantics = \"exchange_event_time\"\nrevision_policy = \"append_revision\"\n\n\
         [providers.KIS_REST]\n\
         budget = { req_per_sec = 8, concurrent = 1, daily_quota = 1000000, monthly_quota = 30000000, \
         monthly_cost_cap = { raw = 0, scale = 0 }, cost_per_request = { raw = 0, scale = 0 } }\n\
         fault = { auth = \"KEYED\", hysteresis_n = 2, requires_resync = true }\n\n[identities]",
    );
    std::fs::write(&path, text).expect("operator rewritten");
    let generated = deploy::init(&path, at).unwrap_or_else(|error| panic!("deploy init: {error}"));
    let out = world.out();

    let boot_bytes = std::fs::read(out.join(deploy::BOOT_FILE)).expect("boot.json");
    let boot = BootInputs::load(&boot_bytes, &generated.boot_sha256).expect("BootInputs::load");
    // Both markets' lanes and session activity carry the minute tape's
    // provider; the prints stay KIS_WS.
    let registry = &boot_json_of(&boot_bytes)["provider_registry"]["route"];
    let primary = |route: &str| {
        registry
            .as_array()
            .expect("routes")
            .iter()
            .find(|entry| entry["capability"] == route)
            .map(|entry| entry["primary"].as_str().expect("primary").to_owned())
            .expect("route registered")
    };
    for (route, provider) in [
        ("kr-m15", "KIS_REST"),
        ("kr-h1", "KIS_REST"),
        ("kr-session-activity", "KIS_REST"),
        ("kr-m1", "KIS_REST"),
        ("kr-s1", "KIS_WS"),
        ("us-m15", "KIS_REST"),
        ("us-session-activity", "KIS_REST"),
        ("us-m1", "KIS_REST"),
        ("us-s1", "KIS_WS"),
    ] {
        assert_eq!(primary(route), provider, "{route}");
    }
    for market in [MarketId::Kr, MarketId::Us] {
        let route = format!("{}-m1", market.code().to_ascii_lowercase());
        assert!(
            boot.config()
                .bindings
                .iter()
                .any(|binding| binding.market == market
                    && binding.capability == "OHLCV.M1"
                    && binding.route == route),
            "{market} binds OHLCV.M1 on {route}"
        );
    }
    let shadow = read_json(&out.join(deploy::SHADOW_CONFIG_FILE));
    let feeds = shadow["runner"]["feeds"].as_array().expect("feeds");
    assert_eq!(
        feeds.len(),
        4,
        "a prints' tail and a minute tail per market"
    );
    for route in ["kr-m1", "us-m1"] {
        assert!(feeds.iter().any(|feed| feed["route"] == route
            && feed["timeframe"] == "M1"
            && feed["provider"] == "KIS_REST"));
    }
    assert!(
        feeds
            .iter()
            .any(|feed| feed["route"] == "kr-s1" && feed.get("timeframe").is_none())
    );
    // Both markets' lanes take the minute tape, so `M1` is no lane: it is
    // each market's tape itself.
    assert_eq!(
        shadow["runner"]["bar_lanes"]["source"],
        json!({"KR": "M1", "US": "M1"})
    );
    assert!(
        !shadow["runner"]["bar_lanes"]["timeframes"]
            .as_array()
            .expect("timeframes")
            .iter()
            .any(|tf| tf == "M1"),
        "no market rolls an M1 lane from the prints"
    );
    let config =
        Config::parse(&std::fs::read_to_string(out.join(deploy::STOCKCTL_FILE)).expect("toml"))
            .expect("stockctl.toml");
    let collector = config.collector.expect("the collector is supervised");
    assert!(args(&collector.args).contains(&"--rest-tape"));
    assert!(has(
        &collector.args,
        "--token-cache-dir",
        &world.root.0.join("authority").display().to_string()
    ));
    // A tape per quote key unless the operator keeps it on the first (decision e).
    assert!(has(&collector.args, "--tape-keys", "2"));
    // The rehearsal booted the runner on it.
    assert_eq!(
        generated.rehearsal.activated,
        ["S04_SWING_BREAKOUT@1.0.0", "ACC_HIDDEN_GEM@1.0.0"]
    );
}

/// The minute tape's capability and provider, as
/// `a_minute_tape_operator_file_binds_m1_tails_it_and_takes_the_lanes_from_it` adds them.
const MINUTE_TAPE: &str = "[capabilities.\"OHLCV.M1\"]\nprovider = \"KIS_REST\"\nfreshness_ns = 180000000000\n\
     freshness_clock = \"EVENT\"\nclass = \"NEW_ENTRY\"\n\
     budget_priority = \"REQUIRED_LIVE_TRUTH\"\n\
     timestamp_semantics = \"exchange_event_time\"\nrevision_policy = \"append_revision\"\n\n\
     [providers.KIS_REST]\n\
     budget = { req_per_sec = 8, concurrent = 1, daily_quota = 1000000, monthly_quota = 30000000, \
     monthly_cost_cap = { raw = 0, scale = 0 }, cost_per_request = { raw = 0, scale = 0 } }\n\
     fault = { auth = \"KEYED\", hysteresis_n = 2, requires_resync = true }\n\n[identities]";

/// The operator file of `world`, with the minute tape when `minutes`, the S11 package
/// beside the others when `s11`, and `[collector] ranks = <ranks>` when given.
fn ranks_operator(world: &World, minutes: bool, s11: bool, ranks: Option<&str>) -> PathBuf {
    let path = world.operator(&world.us_universe, world.start);
    let mut text = std::fs::read_to_string(&path).expect("operator");
    if minutes {
        text = text.replace("[identities]", MINUTE_TAPE);
    }
    if s11 {
        let s11 = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../strategies/packages/S11_INTRADAY_MOMENTUM/1.0.0/strategy.toml");
        text = text.replace(
            "packages = [",
            &format!("packages = ['{}', ", s11.display()),
        );
    }
    if let Some(ranks) = ranks {
        text.push_str(&format!("\n[collector]\nranks = {ranks}\n"));
    }
    std::fs::write(&path, text).expect("operator rewritten");
    path
}

/// `[collector] ranks` (lead 46 2026-10-13) reaches the collector as one `--ranks` beside the
/// REST tape.
#[test]
fn collector_ranks_ride_the_rest_tape_as_one_flag() {
    let world = World::new();
    let path = ranks_operator(
        &world,
        true,
        false,
        Some(r#"["VOLUME", "FLUCT", "US_UP", "US_AMOUNT"]"#),
    );
    deploy::init(&path, wall_ns() + NS).unwrap_or_else(|error| panic!("deploy init: {error}"));
    let config = Config::parse(
        &std::fs::read_to_string(world.out().join(deploy::STOCKCTL_FILE)).expect("toml"),
    )
    .expect("stockctl.toml");
    let collector = config.collector.expect("the collector is supervised");
    assert!(args(&collector.args).contains(&"--rest-tape"));
    assert!(has(
        &collector.args,
        "--ranks",
        "VOLUME,FLUCT,US_UP,US_AMOUNT"
    ));
}

/// The operator file of `world` with the minute tape when `minutes` and
/// `[collector] tape_keys = <keys>`.
fn tape_keys_operator(world: &World, minutes: bool, keys: u8) -> PathBuf {
    let path = ranks_operator(world, minutes, false, None);
    let mut text = std::fs::read_to_string(&path).expect("operator");
    text.push_str(&format!("\n[collector]\ntape_keys = {keys}\n"));
    std::fs::write(&path, text).expect("operator rewritten");
    path
}

/// `[collector] tape_keys = 1` keeps the REST tape on the first quote key: no `--tape-keys`.
#[test]
fn collector_tape_keys_one_keeps_the_tape_on_the_first_key() {
    let world = World::new();
    let path = tape_keys_operator(&world, true, 1);
    deploy::init(&path, wall_ns() + NS).unwrap_or_else(|error| panic!("deploy init: {error}"));
    let config = Config::parse(
        &std::fs::read_to_string(world.out().join(deploy::STOCKCTL_FILE)).expect("toml"),
    )
    .expect("stockctl.toml");
    let collector = config.collector.expect("the collector is supervised");
    assert!(args(&collector.args).contains(&"--rest-tape"));
    assert!(!args(&collector.args).contains(&"--tape-keys"));
}

/// `[collector] tape_keys` outside 1..=2, or without the REST tape it splits, is refused with its
/// code before anything is written.
#[test]
fn collector_tape_keys_out_of_range_or_without_the_rest_tape_are_refused() {
    for (minutes, keys, code) in [
        (true, 3, deploy::COLLECTOR_TAPE_KEYS_INVALID),
        (true, 0, deploy::COLLECTOR_TAPE_KEYS_INVALID),
        (false, 2, deploy::COLLECTOR_TAPE_KEYS_WITHOUT_REST_TAPE),
    ] {
        let world = World::new();
        let path = tape_keys_operator(&world, minutes, keys);
        let error = deploy::init(&path, wall_ns() + NS).expect_err("refused");
        let message = error.to_string();
        assert!(message.contains(code), "{keys}: {message}");
        assert!(!world.out().exists(), "nothing written");
    }
}

/// Ranking polls without the REST tape they run beside are refused before anything is written.
#[test]
fn collector_ranks_without_the_rest_tape_are_refused() {
    let world = World::new();
    let path = ranks_operator(&world, false, false, Some(r#"["VOLUME"]"#));
    let error = deploy::init(&path, wall_ns() + NS).expect_err("no REST tape");
    let message = error.to_string();
    assert!(
        message.contains(deploy::COLLECTOR_RANKS_WITHOUT_REST_TAPE),
        "{message}"
    );
    assert!(!world.out().exists(), "nothing written");
}

/// A deployed intraday momentum package (S11) with no ranking list stated is refused with its
/// code: it would read no ranking and starve without saying so.
#[test]
fn an_s11_deployment_without_ranks_is_refused() {
    let world = World::new();
    let path = ranks_operator(&world, true, true, None);
    let error = deploy::init(&path, wall_ns() + NS).expect_err("S11 without ranks");
    let message = error.to_string();
    assert!(
        message.contains(deploy::S11_RANKS_NOT_CONFIGURED)
            && message.contains("S11_INTRADAY_MOMENTUM@1.0.0"),
        "{message}"
    );
    assert!(!world.out().exists(), "nothing written");
}

/// Strategies the release set leaves out: ACC is retired by step o (`-Retire ACC_HIDDEN_GEM`,
/// release 2026-10-13); its grade is still derived when S04 declares it.
const RETIRED: [&str; 1] = ["ACC_HIDDEN_GEM"];

/// The capability tables the operator file states by hand (`C:\stock\etc\deploy.toml`,
/// 2026-10-12, and the intraday setups table the release's install adds, 02 B v1): step o
/// (`scripts/ops/deploy/package-set.ps1`) writes every other table the set binds from its
/// templates, and stops on one it has none for.
const HAND_STATED: [&str; 9] = [
    "OHLCV.S1",
    "OHLCV.M1",
    "OHLCV.M15",
    "OHLCV.D1",
    "OHLCV.W1",
    "SESSION.ACTIVITY",
    "STRUCTURE.ZONES",
    "FEATURE.atr_14",
    "STRUCTURE.SETUPS_M15",
];

/// The release's package set: each strategy of `strategies/packages` at its newest version, the
/// [`RETIRED`] ones left out, as `(strategy@version, strategy.toml)`.
fn release_set() -> Vec<(String, PathBuf)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../strategies/packages");
    let mut set = Vec::new();
    for entry in std::fs::read_dir(&root).expect("strategies/packages") {
        let entry = entry.expect("a package directory");
        let id = entry.file_name().to_string_lossy().into_owned();
        if RETIRED.contains(&id.as_str()) || !entry.path().is_dir() {
            continue;
        }
        let (_, version) = std::fs::read_dir(entry.path())
            .expect("its versions")
            .filter_map(|version| {
                let name = version.ok()?.file_name().to_string_lossy().into_owned();
                let parts: Vec<u64> = name
                    .split('.')
                    .map(|part| part.parse().ok())
                    .collect::<Option<_>>()?;
                (parts.len() == 3).then_some((parts, name))
            })
            .max()
            .unwrap_or_else(|| panic!("{id}: no version directory"));
        set.push((
            format!("{id}@{version}"),
            entry.path().join(&version).join("strategy.toml"),
        ));
    }
    set.sort();
    set
}

/// One capability table as the operator file states it: the intraday lanes and the session
/// activity on the socket's provider, the rest on the daily lake's (the live file's providers).
fn stated_table(id: &str) -> String {
    let (provider, freshness_ns) = match id {
        "OHLCV.S1" => ("KIS_WS", 300 * NS),
        "OHLCV.M5" => ("KIS_WS", 450 * NS),
        "OHLCV.M15" => ("KIS_WS", 1_350 * NS),
        "OHLCV.M30" => ("KIS_WS", 2_700 * NS),
        "OHLCV.H1" => ("KIS_WS", 5_400 * NS),
        "SESSION.ACTIVITY" | "STRUCTURE.SETUPS_M15" => ("KIS_WS", 3_600 * NS),
        "OHLCV.W1" => ("LAKE_D1", 175_500 * NS),
        _ => ("LAKE_D1", 35_100 * NS),
    };
    format!(
        "[capabilities.\"{id}\"]\nprovider = \"{provider}\"\nfreshness_ns = {freshness_ns}\n\
         freshness_clock = \"EVENT\"\nclass = \"NEW_ENTRY\"\n\
         budget_priority = \"REQUIRED_LIVE_TRUTH\"\n\
         timestamp_semantics = \"exchange_event_time\"\n\
         revision_policy = \"append_revision\"\n"
    )
}

/// `world`'s operator file with the release set as its packages, the minute tape, the ranking
/// list S11 needs, and the capability tables `stated` (`OHLCV.M1` is the tape's own) in place of
/// the fixture's.
fn release_operator(
    world: &World,
    set: &[(String, PathBuf)],
    stated: &BTreeSet<String>,
) -> PathBuf {
    let path = world.operator(&world.us_universe, world.start);
    let text = std::fs::read_to_string(&path).expect("operator");
    let first = text.find("[capabilities.").expect("the fixture's tables");
    let identities = text.find("[identities]").expect("[identities]");
    let tables: Vec<String> = stated.iter().map(|id| stated_table(id)).collect();
    let mut text = format!(
        "{}{}\n{}",
        &text[..first],
        tables.join("\n"),
        &text[identities..]
    );
    text = text.replace("[identities]", MINUTE_TAPE);
    let packages: Vec<String> = set
        .iter()
        .map(|(_, path)| format!("'{}'", path.display()))
        .collect();
    let line = text
        .lines()
        .find(|line| line.starts_with("packages = ["))
        .expect("the packages line")
        .to_owned();
    text = text.replace(&line, &format!("packages = [{}]", packages.join(", ")));
    text.push_str("\n[collector]\nranks = [\"VOLUME\", \"FLUCT\", \"US_UP\", \"US_AMOUNT\"]\n");
    std::fs::write(&path, text).expect("operator rewritten");
    path
}

/// SB-63 (lead 46 2026-10-13): the release's own package set deploys — the rehearsal's `OHLCV.M5`
/// was found only by the live run — and step o's model of the binding agrees with deploy init.
///
/// The set is every strategy at its newest version (ACC retired) with the minute tape and the
/// ranking list; deploy init's own refusal of the tables it does not bind narrows a superset (each
/// declared capability and the always-bound lanes) to exactly the bound ones, and init then passes,
/// rehearsal and all, with each package active. One bound table left out is refused by name.
/// `package-set.ps1` (Windows PowerShell 5.1, the deploy's shell), on the same packages and on
/// the derived vocabulary it reads from this source tree, computes the same bound list in the same
/// order, and has a template for each bound table the operator file does not state by hand
/// ([`HAND_STATED`]): step o can bring the live file to the set without a hand edit.
#[test]
fn the_release_package_set_deploys_and_step_o_binds_what_deploy_init_binds() {
    let mut world = World::new();
    world.with_acc = false;
    world.setup_priority = Some(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../strategies/capital/setup_priority.v1.json"),
    );
    world.regime_basis = Some(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../python/stockbot_io/universe/regime_basis.v1.json"),
    );
    let set = release_set();
    assert!(
        set.iter()
            .any(|(id, _)| id.starts_with("S11_INTRADAY_MOMENTUM@")),
        "{set:?}"
    );
    // §9-3 (lead 6e X4): the package of a person's lots is in every release set, ACTIVE.
    assert!(
        set.iter().any(|(id, _)| id == "HUMAN_MANUAL@1.0.0"),
        "{set:?}"
    );

    // Every capability a package declares, the lanes deploy init binds whatever they declare, and
    // the intraday setups table the operator states (bound only when stated, 02 B v1).
    let mut stated: BTreeSet<String> = [
        "OHLCV.S1",
        "OHLCV.D1",
        "OHLCV.W1",
        "FEATURE.atr_14",
        "STRUCTURE.SETUPS_M15",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let mut declared_lanes = BTreeSet::new();
    for (_, path) in &set {
        // `[[data_contract.required]]` / `[[data_contract.optional]]`, as package-set.ps1 reads them.
        let package: toml::Value =
            toml::from_str(&std::fs::read_to_string(path).expect("strategy.toml")).expect("toml");
        let contract = &package["data_contract"];
        for entry in ["required", "optional"]
            .into_iter()
            .filter_map(|kind| contract.get(kind).and_then(toml::Value::as_array))
            .flatten()
        {
            let id = entry["capability"]
                .as_str()
                .expect("a data_contract entry names its capability")
                .to_owned();
            if id.starts_with("OHLCV.")
                && !["OHLCV.S1", "OHLCV.D1", "OHLCV.W1"].contains(&id.as_str())
            {
                declared_lanes.insert(id.clone());
            }
            stated.insert(id);
        }
    }
    stated.remove("OHLCV.M1");

    let mut rounds = 0;
    let generated = loop {
        rounds += 1;
        assert!(rounds <= 6, "no convergence: {stated:?}");
        let path = release_operator(&world, &set, &stated);
        match deploy::init(&path, wall_ns() + NS) {
            Ok(generated) => break generated,
            Err(error) => {
                let message = error.to_string();
                let extra = message
                    .split("capabilities states what the deployment does not bind: ")
                    .nth(1)
                    .and_then(|rest| rest.split(" (bound: ").next())
                    .unwrap_or_else(|| panic!("deploy init: {message}"));
                let before = stated.len();
                for id in extra.split(", ") {
                    stated.remove(id);
                }
                assert!(stated.len() < before, "nothing to drop: {message}");
            }
        }
    };

    let mut tape = stated.clone();
    tape.insert("OHLCV.M1".to_owned());
    assert_eq!(
        generated.bound.iter().cloned().collect::<BTreeSet<_>>(),
        tape,
        "every table stated is bound"
    );
    for lane in &declared_lanes {
        assert!(
            generated.bound.contains(lane),
            "{lane} is declared and not bound: {:?}",
            generated.bound
        );
    }
    let mut activated = generated.rehearsal.activated.clone();
    activated.sort();
    assert_eq!(
        activated,
        set.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
        "the rehearsal activates every package of the set"
    );

    // One bound table left out: refused by name, nothing written.
    let dropped = generated
        .bound
        .iter()
        .rev()
        .find(|id| *id != "OHLCV.M1")
        .expect("a bound table")
        .clone();
    let mut short = stated.clone();
    short.remove(&dropped);
    let error = deploy::init(&release_operator(&world, &set, &short), wall_ns() + NS)
        .expect_err("a bound table left out");
    let message = error.to_string();
    assert!(
        message.contains(&format!(
            "capabilities.\"{dropped}\" is not stated; the deployment binds it"
        )),
        "{message}"
    );

    // Step o's model of the same binding.
    if !cfg!(windows) {
        eprintln!("package-set.ps1 is the Windows deploy's: its half is not run here");
        return;
    }
    let powershell =
        Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned()))
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    assert!(powershell.exists(), "{}", powershell.display());
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let quoted = |path: &Path| format!("'{}'", path.display().to_string().replace('\'', "''"));
    let script = format!(
        "$ErrorActionPreference = 'Stop'\n\
         function Fail([string]$Message) {{ throw $Message }}\n\
         . {ps1}\n\
         # the source tree's files in place of `git show <rev>:<file>`\n\
         function Invoke-PackageSetNative([string]$FilePath, [string[]]$ArgumentList) {{\n\
           $spec = $ArgumentList[-1]\n\
           $file = $spec.Substring($spec.IndexOf(':') + 1)\n\
           [pscustomobject]@{{ ExitCode = 0; Text = [IO.File]::ReadAllText((Join-Path {repo} $file)) }}\n\
         }}\n\
         $vocabulary = Get-DerivedVocabulary {repo} 'WORKTREE'\n\
         'VOCABULARY ' + (@($vocabulary) -join ' ')\n\
         $declared = @(foreach ($p in @({paths})) {{ Get-PackageDeclarations $p | ForEach-Object {{ $_.Capability }} }})\n\
         $bound = Get-BoundCapabilities $declared $vocabulary $true $true\n\
         'BOUND ' + (@($bound) -join ' ')\n\
         $templates = Get-CapabilityTemplates\n\
         foreach ($id in @($templates.Keys)) {{ 'TEMPLATE ' + $id + ' ' + @($templates[$id].Keys)[0] }}\n",
        ps1 = quoted(&repo.join("scripts/ops/deploy/package-set.ps1")),
        repo = quoted(&repo),
        paths = set
            .iter()
            .map(|(_, path)| quoted(path))
            .collect::<Vec<_>>()
            .join(", "),
    );
    let file = world.root.0.join("package-set-check.ps1");
    std::fs::write(&file, script).expect("script written");
    let done = std::process::Command::new(&powershell)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&file)
        .output()
        .expect("powershell runs");
    let stdout = String::from_utf8_lossy(&done.stdout);
    assert!(
        done.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let field = |tag: &str| -> Vec<String> {
        stdout
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{tag} ")))
            .unwrap_or_else(|| panic!("no {tag} line: {stdout}"))
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    };
    let vocabulary: Vec<&str> = stock_host::composition::derive::DERIVED_CAPABILITIES
        .into_iter()
        .chain(stock_host::composition::derive_acc::DERIVED_CAPABILITIES)
        .chain(stock_host::composition::derive_regime::DERIVED_CAPABILITIES)
        .collect();
    assert_eq!(
        field("VOCABULARY"),
        vocabulary,
        "the derived vocabulary step o reads"
    );
    assert_eq!(
        field("BOUND"),
        generated.bound,
        "step o's bound list, in deploy init's order"
    );
    let templates: BTreeMap<String, String> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("TEMPLATE "))
        .filter_map(|rest| {
            let (id, provider) = rest.split_once(' ')?;
            Some((id.to_owned(), provider.to_owned()))
        })
        .collect();
    for id in &generated.bound {
        if HAND_STATED.contains(&id.as_str()) {
            continue;
        }
        let provider = templates.get(id).unwrap_or_else(|| {
            panic!("{id} is bound and package-set.ps1 has no template for it: {templates:?}")
        });
        assert!(
            provider == "provider = \"LAKE_D1\"" || provider == "provider = \"KIS_WS\"",
            "{id}: {provider}"
        );
    }
}

/// `paths.analysis_lake` (the S04 grade's sector membership and market caps,
/// `composition/derive_reference.rs`) is passed through as
/// `runner.derivations.analysis_lake` only when named: without it the shadow
/// config carries no such key — the document an earlier build parses — and
/// the operator is told what the grade then lacks.
#[test]
fn the_analysis_lake_is_passed_through_only_when_named() {
    let mut world = World::new();
    let generated = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let shadow = read_json(&world.out().join(deploy::SHADOW_CONFIG_FILE));
    assert!(
        shadow["runner"]["derivations"]
            .get("analysis_lake")
            .is_none(),
        "{}",
        shadow["runner"]["derivations"]
    );
    assert!(
        generated
            .warnings
            .iter()
            .any(|w| w.contains("KR: paths.analysis_lake names no analysis lake")),
        "{:?}",
        generated.warnings
    );

    let lake = world.root.0.join("analysis");
    world.analysis_lake = Some(lake.clone());
    let generated = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let path = world.out().join(deploy::SHADOW_CONFIG_FILE);
    let shadow = read_json(&path);
    assert_eq!(
        shadow["runner"]["derivations"]["analysis_lake"],
        json!(lake),
        "{}",
        shadow["runner"]["derivations"]
    );
    ShadowConfig::load(&path, &generated.shadow_config_sha256).expect("the config loads");
    assert!(
        !generated
            .warnings
            .iter()
            .any(|w| w.contains("paths.analysis_lake")),
        "{:?}",
        generated.warnings
    );
}

/// 대표님 2026-10-06: the regime basis table (`composition/regime_basis.rs`)
/// is data the deployment pins. With no table named and none in the
/// repository the shadow config carries no key (every `vol_mult` and every US
/// `regime_mult` stays `NOT_READY`, said so); named, its content and sha256
/// are written into `runner.derivations.regime_basis`, the config loads and the
/// rehearsal boots on it, and the bases the lake holds too few rows of — or,
/// in a table of its own, whose target is not measured — are warned. A named
/// table that does not load refuses.
#[test]
fn the_regime_basis_table_is_pinned_into_the_shadow_config() {
    let mut world = World::new();
    let generated = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let shadow = read_json(&world.out().join(deploy::SHADOW_CONFIG_FILE));
    assert!(
        shadow["runner"]["derivations"]
            .get("regime_basis")
            .is_none(),
        "{}",
        shadow["runner"]["derivations"]
    );
    assert!(generated.regime_basis.is_none());
    assert!(
        generated
            .warnings
            .iter()
            .any(|w| w.contains("no regime basis table")),
        "{:?}",
        generated.warnings
    );

    let table = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../python/stockbot_io/universe/regime_basis.v1.json");
    let bytes = std::fs::read(&table).expect("the repository's table");
    world.regime_basis = Some(table.clone());
    let generated = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let path = world.out().join(deploy::SHADOW_CONFIG_FILE);
    let shadow = read_json(&path);
    let pinned = &shadow["runner"]["derivations"]["regime_basis"];
    assert_eq!(pinned["sha256"], json!(digest(&bytes)));
    assert_eq!(pinned["path"], json!(table));
    assert_eq!(
        pinned["table"],
        serde_json::from_slice::<Value>(&bytes).expect("json")
    );
    ShadowConfig::load(&path, &generated.shadow_config_sha256).expect("the config loads");
    assert_eq!(
        generated.regime_basis,
        Some((table.clone(), "1.5.0".to_owned(), digest(&bytes)))
    );
    for (basis, why) in [
        ("KR regime basis KOSPI", "D1 rows from"),
        ("US regime basis SPY", "D1 rows from"),
        ("US regime basis QQQ", "0 D1 rows from"),
    ] {
        assert!(
            generated
                .warnings
                .iter()
                .any(|w| w.contains(&format!("{basis}: ")) && w.contains(why)),
            "{basis} {why}: {:?}",
            generated.warnings
        );
    }
    assert!(
        !generated
            .warnings
            .iter()
            .any(|w| w.contains("US regime basis") && w.contains("vol target not measured")),
        "both US targets are measured: {:?}",
        generated.warnings
    );

    // A table of its own with QQQ's target not measured (`null`): warned.
    let mut unmeasured: Value = serde_json::from_slice(&bytes).expect("json");
    unmeasured["bases"]["QQQ"]["vol_target_annual_pct"] = Value::Null;
    let named = world.root.0.join("regime_basis.unmeasured.json");
    std::fs::write(&named, serde_json::to_vec(&unmeasured).expect("json")).expect("written");
    world.regime_basis = Some(named);
    let generated = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    assert!(
        generated
            .warnings
            .iter()
            .any(|w| w.contains("US regime basis QQQ: vol target not measured")),
        "{:?}",
        generated.warnings
    );

    // A KR basis that is not the KR benchmark: refused — its target would be
    // read against another series.
    let mut other: Value = serde_json::from_slice(&bytes).expect("json");
    other["markets"]["KR"]["basis"] = json!("SPY");
    let named = world.root.0.join("regime_basis.kr_mismatch.json");
    std::fs::write(&named, serde_json::to_vec(&other).expect("json")).expect("written");
    world.regime_basis = Some(named);
    let error = world
        .init(&world.us_universe, world.start)
        .expect_err("the KR basis is the KR benchmark");
    assert!(
        error.to_string().contains("is not the KR benchmark KOSPI"),
        "{error}"
    );

    // A target left out (not `null`) is no statement: refused.
    let mut broken: Value = serde_json::from_slice(&bytes).expect("json");
    broken["bases"]["QQQ"]
        .as_object_mut()
        .expect("object")
        .remove("vol_target_annual_pct");
    let named = world.root.0.join("regime_basis.broken.json");
    std::fs::write(&named, serde_json::to_vec(&broken).expect("json")).expect("written");
    world.regime_basis = Some(named);
    let error = world
        .init(&world.us_universe, world.start)
        .expect_err("a table that does not load refuses");
    assert!(
        error.to_string().contains("vol_target_annual_pct"),
        "{error}"
    );
}

/// The S04 history reaches back (2-F): the calendar export's metadata is
/// read, not refused, and a special KR session it kept on the standard grid
/// that is still to come is warned about (so is a coming announced special
/// session whose hours no source states yet); a past one's row labelled at the
/// exchange's 10:00 open is read by its session date and counted in a
/// warning, not refused (DAT-6); the KR `LAKE_D1` universe keeps its
/// own window (`universe.from`) while `daily_history_from` reaches further,
/// so a ticker that stopped trading before the window does not join it.
#[test]
fn the_calendar_export_metadata_and_the_kr_universe_window() {
    let world = World::new();
    let mut document = read_json(&world.calendar);
    let kr_days: Vec<NaiveDate> = document["kr"]
        .as_array()
        .expect("kr")
        .iter()
        .map(|d| d.as_str().expect("date").parse().expect("date"))
        .collect();
    let today = local(MarketId::Kr, wall_ns());
    let past = *kr_days.iter().find(|d| **d > world.from).expect("past");
    let coming = *kr_days.iter().find(|d| **d > today).expect("coming");
    document["source_revisions"] = json!({
        "exchange_calendars": "4.13.2",
        "kr_phases": null,
        "kr_standard_grid_through": coming,
        "kr_standard_grid_days": [past, coming],
        "kr_special_sessions": {"revision": "fixture", "days": [], "pending": [past, coming]},
    });
    std::fs::write(
        &world.calendar,
        serde_json::to_vec(&document).expect("json"),
    )
    .expect("calendar written");

    // A ticker that traded only in the history's first weeks.
    let kr = TradingDaySet::kr(
        kr_days.iter().copied().collect(),
        (world.start, world.end),
        KR_REVISION,
    )
    .expect("kr table");
    let stopped = world.from + Days::new(10);
    let mut writer = LakeWriter::new(world.lake.clone(), "deploy-golden-delisted");
    for (partition, rows) in daily_rows(&kr, &["999990"], world.from, stopped, 0) {
        writer
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .expect("committed");
    }
    // A ticker whose one row is the past grid day labelled at 10:00 — the
    // KRX board's label of a delayed-open session: read by its session date
    // (the rehearsal's runner boots on it), counted in a warning.
    for (partition, mut rows) in daily_rows(&kr, &["999991"], past, past, 0) {
        for row in &mut rows {
            row.ts_ns += 3_600 * NS;
        }
        writer
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .expect("committed");
    }
    let kr_instruments = |path: &Path| -> BTreeSet<String> {
        read_json(path)["instruments"]
            .as_array()
            .expect("instruments")
            .iter()
            .filter(|i| i["venue_symbol"]["market"] == "KR")
            .map(|i| i["instrument_id"].as_str().expect("id").to_owned())
            .collect()
    };

    let generated = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let grid: Vec<&String> = generated
        .warnings
        .iter()
        .filter(|w| w.contains("standard 09:00 grid"))
        .collect();
    assert_eq!(grid.len(), 1, "{:?}", generated.warnings);
    assert!(grid[0].contains(&coming.to_string()) && !grid[0].contains(&past.to_string()));
    let announced: Vec<&String> = generated
        .warnings
        .iter()
        .filter(|w| w.contains("announced KR special session"))
        .collect();
    assert_eq!(announced.len(), 1, "{:?}", generated.warnings);
    assert!(
        announced[0].contains(&coming.to_string()) && !announced[0].contains(&past.to_string())
    );
    let off_open: Vec<&String> = generated
        .warnings
        .iter()
        .filter(|w| w.contains("labelled off the calendar's regular open"))
        .collect();
    assert_eq!(off_open.len(), 1, "{:?}", generated.warnings);
    assert!(
        off_open[0].starts_with("KR lake")
            && off_open[0].contains("1 D1 row(s)")
            && off_open[0].contains(&format!("{past}=1")),
        "{}",
        off_open[0]
    );
    let shadow = world.out().join(deploy::SHADOW_CONFIG_FILE);
    assert!(kr_instruments(&shadow).contains("999990"));
    assert!(kr_instruments(&shadow).contains("999991"));

    // The window: the history still reaches back, the universe does not.
    let operator = world.operator(&world.us_universe, world.start);
    let text = std::fs::read_to_string(&operator).expect("operator");
    let window = stopped + Days::new(5);
    let windowed = text.replace(
        "universe = { source = \"LAKE_D1\" }",
        &format!("universe = {{ source = \"LAKE_D1\", from = \"{window}\" }}"),
    );
    assert_ne!(windowed, text);
    std::fs::write(&operator, &windowed).expect("operator written");
    let generated = deploy::init(&operator, wall_ns() + NS)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let kr = kr_instruments(&shadow);
    assert!(!kr.contains("999990"), "{kr:?}");
    assert_eq!(
        kr,
        ["000660", "005930"]
            .map(str::to_owned)
            .into_iter()
            .collect()
    );
    let (_, source, ..) = generated
        .universes
        .iter()
        .find(|(market, ..)| *market == MarketId::Kr)
        .expect("KR universe");
    assert!(
        source.starts_with(&format!("LAKE_D1 {window}..=")),
        "{source}"
    );
    let shadow_doc = read_json(&shadow);
    let kr_history = shadow_doc["runner"]["daily_history"]
        .as_array()
        .expect("daily_history")
        .iter()
        .find(|h| h["market"] == "KR")
        .expect("KR history")
        .clone();
    assert_eq!(kr_history["from"], json!(world.from));

    // A window before the history's first day reads nothing more: refused.
    let early = text.replace(
        "universe = { source = \"LAKE_D1\" }",
        &format!(
            "universe = {{ source = \"LAKE_D1\", from = \"{}\" }}",
            world.from - Days::new(1)
        ),
    );
    std::fs::write(&operator, early).expect("operator written");
    let error = deploy::init(&operator, wall_ns() + NS).expect_err("before the history");
    assert!(
        error.to_string().contains("is before daily_history_from"),
        "{error}"
    );
}

/// `[[paper]]` is optional: without it the shadow config has no `paper` key
/// (the Shadow deployment's files are unchanged); with it the shadow config
/// carries the table as its `paper` list, which loads — and a paper
/// deployment whose execd is not under its own service identity is refused
/// before anything is written.
#[test]
fn the_paper_tables_are_passed_through_only_when_declared() {
    let world = World::new();
    world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let shadow = read_json(&world.out().join(deploy::SHADOW_CONFIG_FILE));
    assert!(shadow.get("paper").is_none(), "Shadow only: no paper key");

    let operator = world.operator(&world.us_universe, world.start);
    let text = std::fs::read_to_string(&operator).expect("operator");
    let paper = format!(
        "\n[[paper]]\naccount_id = \"KR-PAPER-1\"\nvenue = \"KIS_PAPER\"\nmarket = \"KR\"\nmoney_scale = 0\n\
         env_file = '{env}'\ntoken_cache_dir = '{cache}'\napproved_by = \"owner\"\n\
         contest = \"hantoo_mtb_2026\"\ncontest_lake_root = '{lake}'\n\
         cost_schedule = \"KR-KIS-PAPER-CONTEST-2026\"\ncost_effective_from = \"2026-10-12\"\n\
         submit_wait_ms = 5_000\nrefresh_every_ms = 5_000\ncash_max_age_ms = 30_000\n\
         cash_validity_ms = 60_000\nunknown_escalate_after_ms = 600_000\n\
         notice_backoff_ms = 5_000\nbuying_power_probe = [\"005930\", 70_000]\n",
        env = world
            .root
            .0
            .join("paper-credentials")
            .join("paper.env")
            .display(),
        cache = world.root.0.join("paper-token").display(),
        lake = world.lake.display(),
    );
    assert!(text.contains("isolated_service_identity = true"));
    let at = wall_ns() + NS;

    let unisolated = world.root.0.join("operator-paper-unisolated.toml");
    std::fs::write(
        &unisolated,
        text.replace(
            "isolated_service_identity = true",
            "isolated_service_identity = false",
        ) + &paper,
    )
    .expect("operator written");
    let error = deploy::init(&unisolated, at).expect_err("paper without the isolated identity");
    assert!(
        error.to_string().contains("isolated_service_identity"),
        "{error}"
    );

    let isolated = world.root.0.join("operator-paper.toml");
    std::fs::write(&isolated, text + &paper).expect("operator written");
    let generated = deploy::init(&isolated, at).unwrap_or_else(|error| panic!("{error}"));
    assert!(
        generated
            .warnings
            .iter()
            .any(|warning| warning.contains(deploy::PAPER_EXECD_BUILD)),
        "the kis-paper-order execd build is named: {:?}",
        generated.warnings
    );
    let path = world.out().join(deploy::SHADOW_CONFIG_FILE);
    let shadow = read_json(&path);
    assert_eq!(shadow["paper"][0]["account_id"], "KR-PAPER-1", "{shadow}");
    assert_eq!(
        shadow["paper"][0]["buying_power_probe"],
        json!(["005930", 70_000])
    );
    let config =
        ShadowConfig::load(&path, &generated.shadow_config_sha256).expect("the config loads");
    assert_eq!(config.paper_venues().len(), 1);
    // The human pipe serves the paper account too, after the market accounts:
    // its kill, pause, release and resume are its own (`stockctl kill
    // --account KR-PAPER-1`) — without it no control row of the account could
    // be written. The platform STOP stays recorded under a market account.
    for file in [deploy::STOCKCTL_FILE, deploy::FIRST_BOOT_FILE] {
        let stockctl =
            Config::parse(&std::fs::read_to_string(world.out().join(file)).expect("stockctl toml"))
                .expect(file);
        let served: Vec<&str> = stockctl
            .runtime_args
            .windows(2)
            .filter(|pair| pair[0] == "--human-account")
            .map(|pair| pair[1].as_str())
            .collect();
        assert_eq!(
            served,
            ["KR-SHADOW-1", "US-SHADOW-1", "KR-PAPER-1"],
            "{file}"
        );
        assert!(
            !args(&stockctl.execd_args).contains(&"--human-account"),
            "{file}"
        );
    }
    assert!(
        generated
            .commands
            .iter()
            .any(|command| command.contains(" stop ") && command.contains("--account KR-SHADOW-1")),
        "{:?}",
        generated.commands
    );
}

/// 대표님's paper identity exemption (2026-10-05): `[[paper]]` without the
/// isolated identity, execd declared to hold no other broker credential —
/// accepted, warned, and carried into the manifest's credentials; without
/// `[[paper]]` it is recorded and exempts nothing. Beside the isolated
/// identity, with another credential declared, or without an approver and a
/// date, it is refused before anything is written.
#[test]
fn the_paper_identity_exemption_covers_paper_venues_alone() {
    let world = World::new();
    let operator = world.operator(&world.us_universe, world.start);
    let text = std::fs::read_to_string(&operator).expect("operator");
    assert!(text.contains("isolated_service_identity = true"));
    let paper = format!(
        "\n[[paper]]\naccount_id = \"KR-PAPER-1\"\nvenue = \"KIS_PAPER\"\nmarket = \"KR\"\nmoney_scale = 0\n\
         env_file = '{env}'\ntoken_cache_dir = '{cache}'\napproved_by = \"owner\"\n\
         contest = \"hantoo_mtb_2026\"\ncontest_lake_root = '{lake}'\n\
         cost_schedule = \"KR-KIS-PAPER-CONTEST-2026\"\ncost_effective_from = \"2026-10-12\"\n\
         submit_wait_ms = 5_000\nrefresh_every_ms = 5_000\ncash_max_age_ms = 30_000\n\
         cash_validity_ms = 60_000\nunknown_escalate_after_ms = 600_000\n\
         notice_backoff_ms = 5_000\nbuying_power_probe = [\"005930\", 70_000]\n",
        env = world
            .root
            .0
            .join("paper-credentials")
            .join("paper.env")
            .display(),
        cache = world.root.0.join("paper-token").display(),
        lake = world.lake.display(),
    );
    let deployment = |held: &str, isolated: &str, approved_by: &str, decided_on: &str| {
        text.replace(
            "isolated_service_identity = true",
            &format!(
                "execd_has_broker_credentials = {held}\nisolated_service_identity = {isolated}\n\
                 paper_identity_exemption = {{ approved_by = \"{approved_by}\", \
                 decided_on = \"{decided_on}\" }}"
            ),
        )
    };
    let at = wall_ns() + NS;
    let init = |name: &str, body: String| {
        let path = world.root.0.join(name);
        std::fs::write(&path, body).expect("operator written");
        deploy::init(&path, at)
    };

    let generated = init(
        "operator-paper-exempted.toml",
        deployment("false", "false", "대표님", "2026-10-05") + &paper,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    assert!(
        generated
            .warnings
            .iter()
            .any(|warning| warning.contains("paper identity exemption (대표님, 2026-10-05)")),
        "{:?}",
        generated.warnings
    );
    let manifest = read_json(&world.out().join(deploy::DEPLOYMENT_FILE));
    assert_eq!(
        manifest["credentials"]["paper_identity_exemption"],
        json!({"approved_by": "대표님", "decided_on": "2026-10-05"}),
        "{manifest}"
    );
    assert_eq!(
        manifest["credentials"]["execd_has_broker_credentials"],
        false
    );
    assert_eq!(manifest["credentials"]["isolated_service_identity"], false);

    let recorded = init(
        "operator-exemption-without-paper.toml",
        deployment("false", "false", "대표님", "2026-10-05"),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    assert!(
        recorded
            .warnings
            .iter()
            .any(|warning| warning.contains("exempts nothing until one is")),
        "{:?}",
        recorded.warnings
    );

    for (name, body, expected) in [
        (
            "operator-exemption-isolated.toml",
            deployment("false", "true", "대표님", "2026-10-05") + &paper,
            "beside isolated_service_identity = true",
        ),
        (
            "operator-exemption-other-credentials.toml",
            deployment("true", "false", "대표님", "2026-10-05") + &paper,
            "execd_has_broker_credentials states any other",
        ),
        (
            "operator-exemption-nameless.toml",
            deployment("false", "false", " ", "2026-10-05") + &paper,
            "non-blank approved_by",
        ),
        (
            "operator-exemption-undated.toml",
            deployment("false", "false", "대표님", "2026-10") + &paper,
            "decided_on date",
        ),
    ] {
        let error = init(name, body).expect_err(name);
        assert!(error.to_string().contains(expected), "{name}: {error}");
    }
}

/// `[[live]]` (STAGE-BOUNDARIES §9-1): absent, the shadow config has no `live`
/// key and the human pipe serves the market accounts alone; declared, it is
/// carried as the `live` list (which loads), the human pipe serves each live
/// account after the market ones, and the generation warns that nothing is on
/// and names the toss-live-order build. Without the isolated identity — or
/// under the paper identity exemption, which never covers live keys — it is
/// refused before anything is written.
#[test]
fn the_live_tables_need_the_isolated_identity_and_turn_nothing_on() {
    let world = World::new();
    world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let shadow = read_json(&world.out().join(deploy::SHADOW_CONFIG_FILE));
    assert!(shadow.get("live").is_none(), "no [[live]]: no live key");

    let operator = world.operator(&world.us_universe, world.start);
    let text = std::fs::read_to_string(&operator).expect("operator");
    assert!(text.contains("isolated_service_identity = true"));
    let live = format!(
        "\n[[live]]\naccount_id = \"KR-LIVE-1\"\nvenue = \"TOSS\"\nmarket = \"KR\"\n\
         currency = \"KRW\"\nenv_file = '{env}'\ntoken_cache_dir = '{cache}'\n\
         fee_schedule = \"KR-CASH-2026-01\"\n\
         opening_cash = {{ raw = 10_000_000, scale = 0 }}\n\
         order_notional_cap = {{ raw = 2_000_000, scale = 0 }}\n\
         daily_new_risk_cap = {{ raw = 6_000_000, scale = 0 }}\n\
         approved_by = \"owner\"\nsubmit_wait_ms = 5_000\ncash_max_age_ms = 30_000\n\
         cash_validity_ms = 60_000\nunknown_escalate_after_ms = 600_000\n\
         backup_stop_buffer_bp = 300\n",
        env = world
            .root
            .0
            .join("live-credentials")
            .join("toss.env")
            .display(),
        cache = world.root.0.join("toss-token").display(),
    );
    let at = wall_ns() + NS;
    let init = |name: &str, body: String| {
        let path = world.root.0.join(name);
        std::fs::write(&path, body).expect("operator written");
        deploy::init(&path, at)
    };
    // The live execd's own Windows principal.
    let sid = "S-1-5-80-11-22-33-44-55";
    assert!(text.contains("operator_sid = \"S-1-5-21-1-2-3-1001\""));
    let without_sid = text.clone();
    let text = text.replace(
        "operator_sid = \"S-1-5-21-1-2-3-1001\"",
        &format!("operator_sid = \"S-1-5-21-1-2-3-1001\"\nlive_execd_sid = \"{sid}\""),
    );
    let error = init("operator-live-no-sid.toml", without_sid + &live).expect_err("no live sid");
    assert!(
        error.to_string().contains("identities.live_execd_sid"),
        "{error}"
    );

    for (name, body) in [
        (
            "operator-live-unisolated.toml",
            text.replace(
                "isolated_service_identity = true",
                "isolated_service_identity = false",
            ) + &live,
        ),
        (
            "operator-live-exempted.toml",
            text.replace(
                "isolated_service_identity = true",
                "execd_has_broker_credentials = false\nisolated_service_identity = false\n\
                 paper_identity_exemption = { approved_by = \"owner\", decided_on = \"2026-10-14\" }",
            ) + &live,
        ),
    ] {
        let error = init(name, body).expect_err(name);
        assert!(
            error.to_string().contains("[[live]] needs"),
            "{name}: {error}"
        );
    }

    // Re-audit 3: whenever a broker view is declared, a live account names the
    // token cache directory the broker view is started with, whatever its env
    // file (a live env file is a private copy deploy never reads) — one client
    // id keeps one token, through one directory.
    let error = init("operator-live-own-cache.toml", text.clone() + &live)
        .expect_err("another token cache than the broker view's");
    assert!(error.to_string().contains("token_cache_dir"), "{error}");
    let broker_cache = world.legacy.join("data").join("state").join("toss_token");
    let live = live.replace(
        &format!(
            "token_cache_dir = '{}'",
            world.root.0.join("toss-token").display()
        ),
        &format!("token_cache_dir = '{}'", broker_cache.display()),
    );
    assert!(
        live.contains(&broker_cache.display().to_string()),
        "the live entry names the broker view's directory"
    );

    let generated =
        init("operator-live.toml", text + &live).unwrap_or_else(|error| panic!("{error}"));
    assert!(
        generated
            .warnings
            .iter()
            .any(|warning| warning.contains("KR-LIVE-1")
                && warning.contains("stays OFF")
                && warning.contains(deploy::LIVE_EXECD_BUILD)),
        "{:?}",
        generated.warnings
    );
    let build = deploy::LIVE_EXECD_BUILD;
    assert_eq!(build.matches("--bin ").count(), 1, "{build}");
    assert!(build.contains("--bin stock-execd"), "{build}");
    assert!(
        build.contains("toss-live-order") && build.contains("kis-paper-order"),
        "{build}"
    );
    let path = world.out().join(deploy::SHADOW_CONFIG_FILE);
    let shadow = read_json(&path);
    assert_eq!(shadow["live"][0]["account_id"], "KR-LIVE-1", "{shadow}");
    assert!(shadow.get("paper").is_none(), "{shadow}");
    let config =
        ShadowConfig::load(&path, &generated.shadow_config_sha256).expect("the config loads");
    assert_eq!(config.live_venues().len(), 1);
    for file in [deploy::STOCKCTL_FILE, deploy::FIRST_BOOT_FILE] {
        let stockctl =
            Config::parse(&std::fs::read_to_string(world.out().join(file)).expect("stockctl toml"))
                .expect(file);
        let served: Vec<&str> = stockctl
            .runtime_args
            .windows(2)
            .filter(|pair| pair[0] == "--human-account")
            .map(|pair| pair[1].as_str())
            .collect();
        assert_eq!(
            served,
            ["KR-SHADOW-1", "US-SHADOW-1", "KR-LIVE-1"],
            "{file}"
        );
    }
    // The Shadow file supervises the live execd and opens the runtime's live
    // link; the first boot's has neither.
    let shadow_ctl = Config::parse(
        &std::fs::read_to_string(world.out().join(deploy::STOCKCTL_FILE)).expect("stockctl toml"),
    )
    .expect("stockctl");
    // Re-audit 3: the broker view is started with the directory the live
    // accounts name, stated on its command line.
    let reader = shadow_ctl.broker_view.as_ref().expect("[broker_view]");
    let reader_args = args(&reader.args);
    let cache_arg = reader_args
        .windows(2)
        .find(|pair| pair[0] == "--token-cache-dir")
        .map(|pair| PathBuf::from(pair[1]));
    assert_eq!(
        cache_arg.as_deref(),
        Some(broker_cache.as_path()),
        "{reader_args:?}"
    );
    let live_execd = shadow_ctl.live_execd.as_ref().expect("[live_execd]");
    assert!(
        live_execd
            .exe
            .as_ref()
            .is_some_and(|exe| exe.ends_with("stock-execd-live.exe")),
        "{live_execd:?}"
    );
    assert!(live_execd.state_dir.ends_with(deploy::LIVE_EXECD_STATE_DIR));
    // Adopted, not spawned: its task, its control pipe's namespace and the
    // principal that must own it.
    assert_eq!(live_execd.task.as_deref(), Some(deploy::LIVE_EXECD_TASK));
    assert_eq!(live_execd.sid.as_deref(), Some(sid));
    // Its task definition: UTF-16 with its BOM, the live principal, the
    // runtime's principal read+execute only, one fixed action.
    let task = std::fs::read(world.out().join(deploy::LIVE_EXECD_TASK_FILE)).expect("task xml");
    assert_eq!(&task[..2], &[0xFF, 0xFE], "UTF-16 LE with its BOM");
    let units: Vec<u16> = task[2..]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let task = String::from_utf16(&units).expect("utf-16");
    assert!(task.contains(&format!("<UserId>{sid}</UserId>")), "{task}");
    assert!(task.contains("<LogonType>Password</LogonType>"), "{task}");
    assert!(task.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
    assert!(task.contains("(A;;FRFX;;;S-1-"), "{task}");
    assert!(
        task.contains("<SecurityDescriptor>O:BAD:"),
        "owned by Administrators (re-audit 1d): {task}"
    );
    assert!(
        !task.contains("FW"),
        "nobody but Administrators/SYSTEM may change it"
    );
    assert!(task.contains("stock-execd-live.exe</Command>"), "{task}");
    assert!(
        task.contains("<Arguments>--stockctl-config &quot;"),
        "the one fixed argument: {task}"
    );
    assert!(task.contains(deploy::STOCKCTL_FILE), "{task}");
    assert!(
        !task.contains("--shadow-config-sha256"),
        "nothing that moves with a release"
    );
    let live_args = args(&live_execd.args);
    let pair = |args: &[&str], flag: &str| {
        args.windows(2)
            .find(|pair| pair[0] == flag)
            .map(|pair| pair[1].to_owned())
    };
    assert_eq!(pair(&live_args, "--execd-role").as_deref(), Some("live"));
    assert_eq!(pair(&live_args, "--execd-sid").as_deref(), Some(sid));
    assert!(
        pair(&live_args, "--shared-state").is_some(),
        "{live_args:?}"
    );
    assert!(
        pair(&live_args, "--shadow-config").is_some(),
        "{live_args:?}"
    );
    assert!(
        pair(&live_args, "--session").is_some_and(|session| session.ends_with(".live")),
        "{live_args:?}"
    );
    let runtime_args = args(&shadow_ctl.runtime_args);
    assert_eq!(
        pair(&runtime_args, "--live-execd-sid").as_deref(),
        Some(sid)
    );
    assert_eq!(
        pair(&runtime_args, "--live-pipe"),
        pair(&live_args, "--pipe"),
        "the runtime opens the pipe the live execd serves"
    );
    assert_eq!(
        pair(&live_args, "--pipe").as_deref(),
        Some(live_execd.pipe_namespace.as_str()),
        "stockctl's control pipe is the live execd's own namespace"
    );
    let first = Config::parse(
        &std::fs::read_to_string(world.out().join(deploy::FIRST_BOOT_FILE)).expect("first boot"),
    )
    .expect("first boot");
    assert!(first.live_execd.is_none());
    assert!(!args(&first.runtime_args).contains(&"--live-pipe"));
    // Re-audit 1c: the manifest pins both principals beside the command line
    // that names them; the live execd holds its --execd-sid, its token and its
    // --runtime-sid to the pin.
    let manifest = read_json(&world.out().join(deploy::DEPLOYMENT_FILE));
    assert_eq!(
        manifest["live_identity"]["live_execd_sid"], sid,
        "{manifest}"
    );
    assert_eq!(
        manifest["live_identity"]["runtime_sid"], "S-1-5-21-1-2-3-1001",
        "{manifest}"
    );
    assert_eq!(
        pair(&live_args, "--runtime-sid").as_deref(),
        manifest["live_identity"]["runtime_sid"].as_str()
    );
}

/// 정민님's same-principal release (2026-10-25): `[deployment] live_same_principal`
/// with the paper exemption and no isolated identity, `identities.live_execd_sid` the
/// runtime's own SID. The generation runs the live execd as the runtime's user: the
/// release in `host_deployment.json` and stamped on every live declaration, the
/// manifest's pin one principal, the Shadow `stockctl.toml`'s `[live_execd]` in its
/// spawned form (no task, no principal), no task definition written; the caps may be a
/// share of the broker evaluation. Another live SID, the isolated identity beside it,
/// execd declared to hold other credentials, or a `[[live]]` stamping itself is refused.
#[test]
fn the_same_principal_release_runs_the_live_execd_as_the_runtimes_user() {
    let world = World::new();
    let operator = world.operator(&world.us_universe, world.start);
    let text = std::fs::read_to_string(&operator).expect("operator");
    let runtime_sid = "S-1-5-21-1-2-3-1001";
    let released = text
        .replace(
            "isolated_service_identity = true",
            "execd_has_broker_credentials = false\nisolated_service_identity = false\n\
             paper_identity_exemption = { approved_by = \"대표님\", decided_on = \"2026-10-05\" }\n\
             live_same_principal = { approved_by = \"정민\", decided_on = \"2026-10-25\" }",
        )
        .replace(
            &format!("operator_sid = \"{runtime_sid}\""),
            &format!("operator_sid = \"{runtime_sid}\"\nlive_execd_sid = \"{runtime_sid}\""),
        );
    let broker_cache = world.legacy.join("data").join("state").join("toss_token");
    let live = format!(
        "\n[[live]]\naccount_id = \"KR-LIVE-1\"\nvenue = \"TOSS\"\nmarket = \"KR\"\n\
         currency = \"KRW\"\nenv_file = '{env}'\ntoken_cache_dir = '{cache}'\n\
         fee_schedule = \"KR-CASH-2026-01\"\n\
         opening_cash = {{ raw = 0, scale = 0 }}\n\
         order_notional_cap_ppm = 300000\ndaily_new_risk_cap_ppm = 1000000\n\
         approved_by = \"정민\"\nsubmit_wait_ms = 5_000\ncash_max_age_ms = 30_000\n\
         cash_validity_ms = 60_000\nunknown_escalate_after_ms = 600_000\n\
         backup_stop_buffer_bp = 300\n",
        env = world
            .root
            .0
            .join("toss-credentials")
            .join("toss.env")
            .display(),
        cache = broker_cache.display(),
    );
    let at = wall_ns() + NS;
    let init = |name: &str, body: String| {
        let path = world.root.0.join(name);
        std::fs::write(&path, body).expect("operator written");
        deploy::init(&path, at)
    };
    for (name, body, expected) in [
        (
            "operator-release-other-sid.toml",
            released.replace(
                &format!("live_execd_sid = \"{runtime_sid}\""),
                "live_execd_sid = \"S-1-5-21-1-2-3-1003\"",
            ) + &live,
            "must be runtime_sid",
        ),
        (
            "operator-release-isolated.toml",
            released.replace(
                "isolated_service_identity = false",
                "isolated_service_identity = true",
            ) + &live,
            "isolated_service_identity",
        ),
        (
            "operator-release-held.toml",
            released.replace(
                "execd_has_broker_credentials = false",
                "execd_has_broker_credentials = true",
            ) + &live,
            "broker_credentials",
        ),
        (
            "operator-release-self-stamped.toml",
            released.clone()
                + &live.replace(
                    "approved_by = \"정민\"\n",
                    "approved_by = \"정민\"\n\
                     same_principal = { approved_by = \"정민\", decided_on = \"2026-10-25\" }\n",
                ),
            "states same_principal",
        ),
    ] {
        let error = init(name, body).expect_err(name);
        assert!(error.to_string().contains(expected), "{name}: {error}");
    }

    let generated =
        init("operator-release.toml", released + &live).unwrap_or_else(|error| panic!("{error}"));
    assert!(
        generated
            .warnings
            .iter()
            .any(|warning| warning.contains("KR-LIVE-1")
                && warning.contains("same-principal release")
                && warning.contains("stays OFF")),
        "{:?}",
        generated.warnings
    );
    let path = world.out().join(deploy::SHADOW_CONFIG_FILE);
    let shadow = read_json(&path);
    assert_eq!(
        shadow["live"][0]["same_principal"]["approved_by"], "정민",
        "{shadow}"
    );
    assert_eq!(shadow["live"][0]["order_notional_cap_ppm"], 300_000);
    let config =
        ShadowConfig::load(&path, &generated.shadow_config_sha256).expect("the config loads");
    assert!(config.live_venues()[0].same_principal.is_some());
    let manifest = read_json(&world.out().join(deploy::DEPLOYMENT_FILE));
    assert_eq!(
        manifest["credentials"]["live_same_principal"]["decided_on"], "2026-10-25",
        "{manifest}"
    );
    assert_eq!(manifest["credentials"]["isolated_service_identity"], false);
    assert_eq!(manifest["live_identity"]["live_execd_sid"], runtime_sid);
    assert_eq!(manifest["live_identity"]["runtime_sid"], runtime_sid);
    let shadow_ctl = Config::parse(
        &std::fs::read_to_string(world.out().join(deploy::STOCKCTL_FILE)).expect("stockctl toml"),
    )
    .expect("stockctl");
    let live_execd = shadow_ctl.live_execd.as_ref().expect("[live_execd]");
    assert!(live_execd.spawned(), "{live_execd:?}");
    assert!(live_execd.sid.is_none());
    assert!(
        shadow_ctl.execd_task.is_none(),
        "the paper execd is spawned too"
    );
    assert!(
        !world.out().join(deploy::LIVE_EXECD_TASK_FILE).exists(),
        "no task to register"
    );
    let live_args = args(&live_execd.args);
    let pair = |args: &[&str], flag: &str| {
        args.windows(2)
            .find(|pair| pair[0] == flag)
            .map(|pair| pair[1].to_owned())
    };
    assert_eq!(pair(&live_args, "--execd-role").as_deref(), Some("live"));
    assert_eq!(
        pair(&live_args, "--execd-sid").as_deref(),
        Some(runtime_sid)
    );
    assert_eq!(
        pair(&live_args, "--runtime-sid").as_deref(),
        Some(runtime_sid)
    );
    let runtime_args = args(&shadow_ctl.runtime_args);
    assert_eq!(
        pair(&runtime_args, "--live-execd-sid").as_deref(),
        Some(runtime_sid)
    );
    assert_eq!(
        pair(&runtime_args, "--live-pipe"),
        pair(&live_args, "--pipe")
    );
}

/// The UTF-16 (with its BOM) task definition `deploy init` wrote under `name`.
fn task_xml(world: &World, name: &str) -> String {
    let task = std::fs::read(world.out().join(name)).expect("task xml");
    assert_eq!(&task[..2], &[0xFF, 0xFE], "UTF-16 LE with its BOM");
    let units: Vec<u16> = task[2..]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16(&units).expect("utf-16")
}

/// Owner decision 7 (2026-10-15): with `isolated_service_identity = true` the
/// Shadow / paper execd runs as its own account. The Shadow `stockctl.toml`
/// adopts it through `[execd_task]` (its task, its pipe namespace, its
/// account), with the same `execd_args` and state directory a spawned execd
/// has; the first boot's file still spawns it; its task definition names the
/// account, password logon, least privilege, an Administrators-owned
/// descriptor the runtime may only read and run, and one fixed action; and
/// `host_deployment.json` pins its two principals. `identities.execd_sid`
/// must then be an account SID declared at install: the `NT SERVICE\W32Time`
/// placeholder, or the operator's own, is refused. Without the isolation none
/// of it is written and the placeholder is accepted, as today.
#[test]
fn an_isolated_execd_is_adopted_through_its_task_and_its_account_is_pinned() {
    let world = World::new();
    let operator = world.operator(&world.us_universe, world.start);
    let text = std::fs::read_to_string(&operator).expect("operator");
    assert!(text.contains("isolated_service_identity = true"));
    let paper_sid = "S-1-5-21-1-2-3-1002";
    let runtime_sid = "S-1-5-21-1-2-3-1001";
    assert!(text.contains(&format!("execd_sid = \"{paper_sid}\"")));
    let at = wall_ns() + NS;
    let init = |name: &str, body: String| {
        let path = world.root.0.join(name);
        std::fs::write(&path, body).expect("operator written");
        deploy::init(&path, at)
    };

    let generated = init("operator-isolated.toml", text.clone()).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        generated.warnings.iter().any(|warning| {
            warning.contains(deploy::PAPER_EXECD_TASK)
                && warning.contains("Log on as a batch job")
                && warning.contains("/RP *")
        }),
        "{:?}",
        generated.warnings
    );
    let task_path = world.out().join(deploy::PAPER_EXECD_TASK_FILE);
    assert!(
        generated.files.iter().any(|(path, _)| path == &task_path),
        "the task definition is a written file: {:?}",
        generated.files
    );
    let stockctl = Config::parse(
        &std::fs::read_to_string(world.out().join(deploy::STOCKCTL_FILE)).expect("stockctl"),
    )
    .expect("stockctl.toml");
    let task = stockctl.execd_task.as_ref().expect("[execd_task]");
    assert_eq!(task.task, deploy::PAPER_EXECD_TASK);
    assert_eq!(task.pipe_namespace, "stockbot-golden");
    assert_eq!(task.sid, paper_sid);
    // What the task's process reads: execd's own state directory and its
    // arguments, the ones a spawned execd has.
    use stock_host::supervisor::adopt::AdoptedRole;
    let adopted = stockctl.adopted(AdoptedRole::Primary).expect("adopted");
    let execd_state = world
        .root
        .0
        .join("state")
        .join(deploy::PAPER_EXECD_STATE_DIR);
    assert_eq!(adopted.state_dir, execd_state);
    assert_eq!(adopted.args, stockctl.execd_args);
    assert!(has(&stockctl.execd_args, "--execd-sid", paper_sid));
    assert!(has(&stockctl.execd_args, "--pipe", "stockbot-golden"));
    // The first boot spawns execd: no task, no shadow config, no venue.
    let first = Config::parse(
        &std::fs::read_to_string(world.out().join(deploy::FIRST_BOOT_FILE)).expect("first boot"),
    )
    .expect("first boot");
    assert!(first.execd_task.is_none());
    assert_eq!(
        first.execd_state_dir.as_deref(),
        Some(execd_state.as_path())
    );
    // Step o's decision (`deploy::adopts_execd`): under the isolation the
    // first boot still spawns execd - stockctl adopts nothing from this file,
    // so it hands down no inventory and the spawned execd takes its own - and
    // gives it no shadow config, so it opens no venue and reads no credential
    // as the deploy script's user. Its arguments are otherwise the Shadow
    // file's: the same principals on the same pipe, the same state directories.
    assert!(first.adopted(AdoptedRole::Primary).is_none());
    assert!(first.adopted(AdoptedRole::Live).is_none());
    assert!(
        !first
            .execd_args
            .iter()
            .any(|arg| arg.starts_with("--shadow-config")),
        "{:?}",
        first.execd_args
    );
    let without_shadow: Vec<&String> = {
        let mut kept = Vec::new();
        let mut args = stockctl.execd_args.iter();
        while let Some(flag) = args.next() {
            let value = args.next().expect("every flag has a value");
            if !flag.starts_with("--shadow-config") {
                kept.extend([flag, value]);
            }
        }
        kept
    };
    assert_eq!(
        first.execd_args.iter().collect::<Vec<_>>(),
        without_shadow,
        "the Shadow file's execd arguments without its shadow config"
    );

    // The task definition.
    let xml = task_xml(&world, deploy::PAPER_EXECD_TASK_FILE);
    assert!(
        xml.contains(&format!("<UserId>{paper_sid}</UserId>")),
        "{xml}"
    );
    assert!(xml.contains("<LogonType>Password</LogonType>"), "{xml}");
    assert!(xml.contains("<RunLevel>LeastPrivilege</RunLevel>"), "{xml}");
    assert!(
        xml.contains(&format!(
            "<SecurityDescriptor>O:BAD:(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;{runtime_sid})\
             </SecurityDescriptor>"
        )),
        "owned by Administrators, the runtime read+run only: {xml}"
    );
    assert!(
        !xml.contains("FW"),
        "nobody but Administrators/SYSTEM may change it"
    );
    assert!(
        xml.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"),
        "{xml}"
    );
    let exe = world.root.0.join("bin").join("stock-execd.exe");
    assert!(
        xml.contains(&format!("<Command>{}</Command>", exe.display())),
        "{xml}"
    );
    let config = world.out().join(deploy::STOCKCTL_FILE);
    assert!(
        xml.contains(&format!(
            "<Arguments>--stockctl-config &quot;{}&quot;</Arguments>",
            config.display()
        )),
        "the one fixed argument: {xml}"
    );
    assert!(
        xml.contains(&format!(
            "<WorkingDirectory>{}</WorkingDirectory>",
            execd_state.display()
        )),
        "{xml}"
    );
    assert!(
        !xml.contains("--shadow-config-sha256"),
        "nothing that moves with a release"
    );
    assert!(
        !xml.contains(&world.legacy.display().to_string()),
        "no legacy root in an autostart: {xml}"
    );
    // The pin, and the manifest loads with it.
    let manifest = read_json(&world.out().join(deploy::DEPLOYMENT_FILE));
    assert_eq!(
        manifest["paper_identity"],
        json!({"runtime_sid": runtime_sid, "execd_sid": paper_sid}),
        "{manifest}"
    );
    let loaded = Deployment::load(
        &world.root.0.join("state"),
        &world.root.0.join("authority"),
        &world.out().join(deploy::DEPLOYMENT_FILE),
        ServiceKind::Execd,
    )
    .unwrap_or_else(|error| panic!("Deployment::load: {error}"));
    let pin = loaded.paper_identity_pin().expect("pinned");
    assert_eq!(
        (pin.runtime_sid.as_str(), pin.execd_sid.as_str()),
        (runtime_sid, paper_sid)
    );
    assert!(loaded.paper_identity_required());

    // The placeholder W32Time SID, or the operator's own, is refused under the
    // isolation.
    let w32time = "S-1-5-80-4267341169-2882910712-659946508-2704364837-2204554466";
    let placeholder = text.replace(
        &format!("execd_sid = \"{paper_sid}\""),
        &format!("execd_sid = \"{w32time}\""),
    );
    let error = init("operator-isolated-placeholder.toml", placeholder.clone())
        .expect_err("a service SID under the isolation");
    assert!(
        error.to_string().contains("declare it at install"),
        "{error}"
    );
    let operator_sid = text
        .replace(
            &format!("execd_sid = \"{paper_sid}\""),
            "execd_sid = \"S-1-5-21-1-2-3-1003\"",
        )
        .replace(
            &format!("operator_sid = \"{runtime_sid}\""),
            "operator_sid = \"S-1-5-21-1-2-3-1003\"",
        );
    let error = init("operator-isolated-operator.toml", operator_sid)
        .expect_err("the operator's own account");
    assert!(error.to_string().contains("operator's"), "{error}");

    // Without the isolation: the placeholder is accepted, execd is spawned as
    // today - no [execd_task], no task definition written, no pin - with the
    // same arguments.
    let unisolated = placeholder.replace(
        "isolated_service_identity = true",
        "execd_has_broker_credentials = false\nisolated_service_identity = false",
    );
    let spawned = init("operator-unisolated.toml", unisolated).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        !spawned.files.iter().any(|(path, _)| path == &task_path),
        "{:?}",
        spawned.files
    );
    let plain = Config::parse(
        &std::fs::read_to_string(world.out().join(deploy::STOCKCTL_FILE)).expect("stockctl"),
    )
    .expect("stockctl.toml");
    assert!(plain.execd_task.is_none());
    assert!(plain.adopted(AdoptedRole::Primary).is_none());
    assert_eq!(
        plain.execd_state_dir.as_deref(),
        Some(execd_state.as_path())
    );
    let without_sid = |list: &[String]| -> Vec<String> {
        list.iter()
            .map(|arg| {
                if arg == w32time || arg == paper_sid {
                    "<execd_sid>".to_owned()
                } else {
                    arg.clone()
                }
            })
            .collect()
    };
    assert_eq!(
        without_sid(&plain.execd_args),
        without_sid(&stockctl.execd_args),
        "the spawned execd's arguments are the adopted one's, its SID aside"
    );
    let manifest = read_json(&world.out().join(deploy::DEPLOYMENT_FILE));
    assert!(manifest.get("paper_identity").is_none(), "{manifest}");
    assert!(
        !spawned
            .warnings
            .iter()
            .any(|warning| warning.contains(deploy::PAPER_EXECD_TASK)),
        "{:?}",
        spawned.warnings
    );
}

/// The US universe from a folder of versions (the §2 producer's,
/// `stock_host::us_universe`): the version valid on the session the
/// deployment trades next. An instrument the target holds an open lot of stays
/// in the universe whatever that version says — on the venue the running
/// deployment gives it — and is reported; a held lot no venue is known of
/// refuses rather than lose its exit.
#[test]
fn a_versions_folder_reads_the_version_valid_next_and_a_held_lot_stays() {
    let world = World::new();
    let today = local(MarketId::Us, wall_ns());
    let folder = world.root.0.join("us_universe");
    std::fs::create_dir(&folder).expect("folder");
    let version = |valid_from: NaiveDate, ids: &[&str]| {
        let members: Vec<Value> = ids
            .iter()
            .map(|id| {
                json!({"instrument_id": id, "symbol": id, "kis_excd": "NAS",
                       "listing_exchange": "NASDAQ", "name": id})
            })
            .collect();
        let path = folder.join(format!("US_LIQUIDITY_FLOOR@{valid_from}.json"));
        std::fs::write(
            &path,
            serde_json::to_vec(&json!({
                "schema": "stockbot_universe.v1", "universe_id": "US_LIQUIDITY_FLOOR",
                "version": valid_from.to_string(), "market": "US", "id_scheme": "raw",
                "valid_from": valid_from.to_string(), "members": members,
            }))
            .expect("json"),
        )
        .expect("version written");
        path
    };
    version(today - Days::new(60), &["AAPL", "MSFT"]);
    let current = version(today - Days::new(10), &["AAPL"]);
    // Not valid yet: not read.
    version(today + Days::new(300), &["MSFT"]);

    let generated = world
        .init(&folder, world.start)
        .unwrap_or_else(|error| panic!("{error}"));
    let (_, source, instruments, ..) = generated
        .universes
        .iter()
        .find(|(market, ..)| *market == MarketId::Us)
        .expect("US universe");
    assert!(
        source.starts_with(&current.display().to_string()) && source.contains("valid on"),
        "{source}"
    );
    assert_eq!(*instruments, 1);
    let venues = world.out().join(deploy::US_VENUES_FILE);
    assert_eq!(read_json(&venues), json!({"AAPL": "NAS"}));

    // MSFT is held: an open lot in the target's runtime database (AMZN's lot
    // is closed, the KR one's ticker is listed by the KR universe already).
    let state = world.root.0.join("state");
    std::fs::create_dir_all(&state).expect("state");
    let db = rusqlite::Connection::open(state.join("runtime.sqlite")).expect("database");
    db.execute_batch(
        "CREATE TABLE open_positions (position_id TEXT PRIMARY KEY, market TEXT NOT NULL, \
         instrument_id TEXT NOT NULL, qty_raw INTEGER NOT NULL);
         INSERT INTO open_positions VALUES ('p-msft', 'US', 'MSFT', 10), \
         ('p-amzn', 'US', 'AMZN', 0), ('p-kr', 'KR', '005930', 3);",
    )
    .expect("lots");
    drop(db);
    // The running deployment's venue map does not name it: refused, not
    // dropped.
    let error = world
        .init(&folder, world.start)
        .expect_err("a held lot without a venue");
    let message = error.to_string();
    assert!(
        message.contains("MSFT is held") && message.contains("names no venue"),
        "{message}"
    );
    // The deployment that held it ran MSFT on NAS.
    std::fs::write(
        &venues,
        serde_json::to_vec(&json!({"AAPL": "NAS", "MSFT": "NAS"})).expect("json"),
    )
    .expect("running venues");
    let generated = world
        .init(&folder, world.start)
        .unwrap_or_else(|error| panic!("{error}"));
    let shadow = read_json(&world.out().join(deploy::SHADOW_CONFIG_FILE));
    let us: Vec<(String, Value)> = shadow["instruments"]
        .as_array()
        .expect("instruments")
        .iter()
        .filter(|instrument| instrument["venue_symbol"]["market"] == "US")
        .map(|instrument| {
            (
                instrument["instrument_id"].as_str().expect("id").to_owned(),
                instrument["exchange"].clone(),
            )
        })
        .collect();
    assert_eq!(
        us,
        [
            ("AAPL".to_owned(), json!("NASD")),
            ("MSFT".to_owned(), json!("NASD"))
        ]
    );
    assert_eq!(read_json(&venues), json!({"AAPL": "NAS", "MSFT": "NAS"}));
    assert!(
        generated
            .warnings
            .iter()
            .any(|warning| warning.contains("MSFT is held") && warning.contains("kept for its lot")),
        "{:?}",
        generated.warnings
    );
    assert!(
        !generated
            .warnings
            .iter()
            .any(|warning| warning.contains("AMZN") || warning.contains("005930 is held")),
        "{:?}",
        generated.warnings
    );

    // A folder with no version valid yet is refused.
    let early = world.root.0.join("us_universe_early");
    std::fs::create_dir(&early).expect("folder");
    std::fs::copy(
        folder.join(format!(
            "US_LIQUIDITY_FLOOR@{}.json",
            today + Days::new(300)
        )),
        early.join(format!(
            "US_LIQUIDITY_FLOOR@{}.json",
            today + Days::new(300)
        )),
    )
    .expect("copied");
    let error = world.init(&early, world.start).expect_err("nothing valid");
    assert!(
        error.to_string().contains("no universe version is valid"),
        "{error}"
    );
}

/// The last session of `calendar` before today in its market.
fn last_session(calendar: &dyn MarketCalendar, market: MarketId) -> NaiveDate {
    let mut day = local(market, wall_ns());
    loop {
        day = day.pred_opt().expect("a day");
        if session_interval(Timeframe::D1, calendar, day)
            .expect("a verdict")
            .is_some()
        {
            return day;
        }
    }
}

/// The scale warning reads the prices as the runner does (2026-10-06: the KR
/// benchmark index at 2 and one US name at 2 warned on every init though no
/// tradable was off the account's scale). A US tradable written at cents is
/// raised to the US scale 4 by the runner's normalization — no warning; a KR
/// benchmark index at 2 is a context lane in points — named in the summary,
/// not warned; a KR tradable at 2 stays off the whole-won account and the
/// planner would refuse its scenarios — warned, by name.
#[test]
fn the_scale_warning_names_only_tradables_off_the_account_scale_as_read() {
    let world = World::new();
    let kr_days: BTreeSet<NaiveDate> = read_json(&world.calendar)["kr"]
        .as_array()
        .expect("kr")
        .iter()
        .map(|d| d.as_str().expect("date").parse().expect("date"))
        .collect();
    let kr = TradingDaySet::kr(kr_days, (world.start, world.end), KR_REVISION).expect("kr table");
    let rule = UsRuleCalendar::nyse(US_REVISION).expect("rule");
    let mut writer = LakeWriter::new(world.lake.clone(), "deploy-golden-scales");
    let mut write = |months: BTreeMap<String, Vec<BarRow>>| {
        for (partition, rows) in months {
            writer
                .commit(&CommitUnit {
                    partition,
                    rows,
                    source_revisions: Vec::new(),
                })
                .expect("committed");
        }
    };
    // KR: a benchmark index in points at 2; US: a universe name at cents.
    write(daily_rows(
        &kr,
        &["KOSPI2"],
        world.from,
        last_session(&kr, MarketId::Kr),
        2,
    ));
    write(daily_rows(
        &rule,
        &["BRKA"],
        world.from,
        last_session(&rule, MarketId::Us),
        2,
    ));
    std::fs::write(
        &world.benchmarks,
        serde_json::to_vec(&json!({
            "schema": "stockbot_benchmarks.v1", "version": "1.0.0",
            "benchmarks": [
                {"market": "KR", "instrument_id": "KOSPI2"},
                {"market": "US", "instrument_id": "SPY"}
            ]
        }))
        .expect("json"),
    )
    .expect("benchmarks written");
    let us_universe = world.root.0.join("us-universe-scales.json");
    std::fs::write(
        &us_universe,
        serde_json::to_vec(&json!({
            "schema": "stockbot_universe.v1", "universe_id": "GOLDEN", "version": "1.0.0",
            "market": "US", "id_scheme": "raw",
            "members": [
                {"instrument_id": "AAPL", "symbol": "AAPL", "kis_excd": "NAS",
                 "listing_exchange": "NASDAQ", "name": "Apple Inc."},
                {"instrument_id": "BRKA", "symbol": "BRKA", "kis_excd": "NYS",
                 "listing_exchange": "NYSE", "name": "Berkshire Hathaway A"}
            ]
        }))
        .expect("json"),
    )
    .expect("universe written");
    let scale_warnings = |generated: &Generated| -> Vec<String> {
        generated
            .warnings
            .iter()
            .filter(|w| w.contains("money scale"))
            .cloned()
            .collect()
    };
    let summary = |generated: &Generated, market: MarketId| {
        generated
            .universes
            .iter()
            .find(|(m, ..)| *m == market)
            .map(|(_, _, _, _, scales, account, lanes)| (scales.clone(), *account, lanes.clone()))
            .expect("the market's summary")
    };

    let generated = world
        .init(&us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    assert!(
        scale_warnings(&generated).is_empty(),
        "{:?}",
        generated.warnings
    );
    assert_eq!(
        summary(&generated, MarketId::Kr),
        (vec![0, 2], 0, vec!["KOSPI2 at scale 2".to_owned()])
    );
    assert_eq!(summary(&generated, MarketId::Us), (vec![4], 4, Vec::new()));
    assert!(
        generated
            .render()
            .contains("context lanes in points off it (they size nothing): KOSPI2 at scale 2"),
        "{}",
        generated.render()
    );

    // A KR tradable at 2: the KR LAKE_D1 universe lists it, and the runner
    // keeps it at 2 off the whole-won account.
    write(daily_rows(
        &kr,
        &["999992"],
        world.from,
        last_session(&kr, MarketId::Kr),
        2,
    ));
    let generated = world
        .init(&us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let warned = scale_warnings(&generated);
    assert_eq!(warned.len(), 1, "{:?}", generated.warnings);
    assert!(
        warned[0].starts_with("KR: 1 tradable instrument(s)")
            && warned[0].contains("SCALE_MISMATCH): 999992 at scale 2")
            && !warned[0].contains("KOSPI2"),
        "{}",
        warned[0]
    );
}

/// STR-31 §5 (WP-D, PM 97 2026-10-11): the setup packages' capital priority
/// table is data the deployment pins — only when a deployed package requires
/// `STRUCTURE.SETUPS`, and then required. Without a setup package the shadow
/// config carries no key; with S03S beside S04, the table `paths.setup_priority`
/// names is written into `runner.derivations.setup_priority` with its sha256
/// and the config loads it; a setup package with no table where the operator
/// points refuses, saying why.
#[test]
fn the_setup_priority_table_is_pinned_only_with_a_setup_package() {
    let mut world = World::new();
    let generated = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let shadow = read_json(&world.out().join(deploy::SHADOW_CONFIG_FILE));
    assert!(
        shadow["runner"]["derivations"]
            .get("setup_priority")
            .is_none(),
        "{}",
        shadow["runner"]["derivations"]
    );
    assert!(generated.setup_priority.is_none());

    // S03S deployed, the repository's table named: pinned.
    world.with_setups = true;
    let table = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../strategies/capital/setup_priority.v1.json");
    let bytes = std::fs::read(&table).expect("the repository's table");
    let document: Value = serde_json::from_slice(&bytes).expect("json");
    world.setup_priority = Some(table.clone());
    let generated = world
        .init(&world.us_universe, world.start)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let path = world.out().join(deploy::SHADOW_CONFIG_FILE);
    let shadow = read_json(&path);
    let pinned = &shadow["runner"]["derivations"]["setup_priority"];
    assert_eq!(pinned["sha256"], json!(digest(&bytes)));
    assert_eq!(pinned["path"], json!(table));
    assert_eq!(pinned["table"], document);
    let config =
        ShadowConfig::load(&path, &generated.shadow_config_sha256).expect("the config loads");
    assert_eq!(
        config.setup_priority().map(SetupPriorityTable::sha256),
        Some(digest(&bytes).as_str())
    );
    assert_eq!(
        generated.setup_priority,
        Some((
            table.clone(),
            document["as_of"].as_str().expect("as_of").to_owned(),
            digest(&bytes)
        ))
    );

    // S03S deployed, no table where the operator points: refused.
    world.setup_priority = Some(world.root.0.join("setup_priority.missing.json"));
    let error = world
        .init(&world.us_universe, world.start)
        .expect_err("a setup package needs its table");
    assert!(
        error
            .to_string()
            .contains("there is no capital priority table"),
        "{error}"
    );
}

/// The morning refresh (C1-4, lead 46 2026-10-13, option (B)): the same inputs render the same
/// pinned files — at another instant of the same day too — each market's session written as
/// `runner.universe_as_of`, and the diff against the shadow config in place is empty; a
/// universe file naming another member is `+MSFT −AAPL`, each with its cause, in the diff file
/// beside the documents stamped with the shadow config it describes.
#[test]
fn deploy_init_is_idempotent_and_diffs_the_universe_it_replaces() {
    use stock_host::deploy::UniverseChange;
    let world = World::new();
    let at = wall_ns() + NS;
    // One operator file for both runs: `World::operator` stamps `tape_from` from the wall clock.
    let operator = world.operator(&world.us_universe, world.start);
    let first = deploy::init(&operator, at).unwrap_or_else(|error| panic!("deploy init: {error}"));
    // Against an empty output directory: every member added, nothing removed.
    assert_eq!(first.universe_diff.previous_shadow_config_sha256, None);
    assert!(first.universe_diff.removed.is_empty());
    assert!(
        first
            .universe_diff
            .added
            .iter()
            .any(|change| change.instrument_id == "AAPL"
                && change.cause.starts_with("NEW_IN_SOURCE:")),
        "{:?}",
        first.universe_diff
    );
    // A second later: the same session (two minutes may cross a market's midnight, where the
    // session resolved — `runner.universe_as_of` — rightly moves).
    let again =
        deploy::init(&operator, at + NS).unwrap_or_else(|error| panic!("deploy init: {error}"));
    assert_eq!(again.boot_sha256, first.boot_sha256);
    assert_eq!(again.shadow_config_sha256, first.shadow_config_sha256);
    assert_eq!(again.files, first.files, "same inputs, same files");
    assert_eq!(
        again.universe_diff.previous_shadow_config_sha256.as_deref(),
        Some(first.shadow_config_sha256.as_str())
    );
    assert!(again.universe_diff.added.is_empty() && again.universe_diff.removed.is_empty());
    let shadow = read_json(&world.out().join(deploy::SHADOW_CONFIG_FILE));
    for market in ["KR", "US"] {
        assert!(
            shadow["runner"]["universe_as_of"][market].is_string(),
            "{market}: {}",
            shadow["runner"]
        );
    }
    let config = ShadowConfig::load(
        &world.out().join(deploy::SHADOW_CONFIG_FILE),
        &again.shadow_config_sha256,
    )
    .expect("the loader takes it");
    assert_eq!(config.universe_as_of().len(), 2);
    // Another member: MSFT in, AAPL out.
    let msft = world.root.0.join("us-universe-msft.json");
    std::fs::write(
        &msft,
        serde_json::to_vec(&json!({
            "schema": "stockbot_universe.v1", "universe_id": "GOLDEN", "version": "1.0.1",
            "market": "US", "id_scheme": "raw",
            "members": [{"instrument_id": "MSFT", "symbol": "MSFT", "kis_excd": "NAS",
                         "listing_exchange": "NASDAQ", "name": "Microsoft Corp."}]
        }))
        .expect("json"),
    )
    .expect("universe written");
    let next = world
        .init_at(&msft, world.start, at + 120 * NS)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let source = msft.display().to_string();
    assert_eq!(
        next.universe_diff.added,
        [UniverseChange {
            market: "US".to_owned(),
            instrument_id: "MSFT".to_owned(),
            cause: format!("NEW_IN_SOURCE:{source}"),
        }]
    );
    assert_eq!(
        next.universe_diff.removed,
        [UniverseChange {
            market: "US".to_owned(),
            instrument_id: "AAPL".to_owned(),
            cause: format!("NOT_IN_SOURCE:{source}"),
        }]
    );
    let diff = read_json(&world.out().join(deploy::UNIVERSE_DIFF_FILE));
    assert_eq!(diff["schema"], deploy::UNIVERSE_DIFF_SCHEMA);
    assert_eq!(diff["shadow_config_sha256"], next.shadow_config_sha256);
    assert_eq!(
        diff["previous_shadow_config_sha256"],
        first.shadow_config_sha256
    );
    assert_eq!(diff["added"][0]["instrument_id"], "MSFT");
    assert_eq!(diff["removed"][0]["instrument_id"], "AAPL");
}

/// `deploy init --stage` and `deploy promote` (lead 46 ↔ 33 2026-10-13, option (a)): a staged
/// set is the files `init` writes, byte for byte, in `<output_dir>/staged` — the same on a rerun
/// the same day — and changes nothing in place but the diff, which pins the staged shadow config;
/// a promotion stopped half way restores every file; a live file edited since staging refuses
/// the promotion; a good one swaps the set in and spends the stage.
#[test]
fn a_staged_deployment_is_promoted_whole_or_not_at_all() {
    let world = World::new();
    let at = wall_ns() + NS;
    let out = world.out();
    let live = world
        .init_at(&world.us_universe, world.start, at)
        .unwrap_or_else(|error| panic!("deploy init: {error}"));
    let shadow = out.join(deploy::SHADOW_CONFIG_FILE);
    let live_bytes = std::fs::read(&shadow).expect("the live shadow config");
    let msft = world.root.0.join("us-universe-msft.json");
    std::fs::write(
        &msft,
        serde_json::to_vec(&json!({
            "schema": "stockbot_universe.v1", "universe_id": "GOLDEN", "version": "1.0.1",
            "market": "US", "id_scheme": "raw",
            "members": [{"instrument_id": "MSFT", "symbol": "MSFT", "kis_excd": "NAS",
                         "listing_exchange": "NASDAQ", "name": "Microsoft Corp."}]
        }))
        .expect("json"),
    )
    .expect("universe written");
    let operator = world.operator(&msft, world.start);
    let staged = deploy::init_staged(&operator, at + 60 * NS, true)
        .unwrap_or_else(|error| panic!("deploy init --stage: {error}"));
    // A second later: the same session (see `deploy_init_is_idempotent_…`).
    let again = deploy::init_staged(&operator, at + 61 * NS, true)
        .unwrap_or_else(|error| panic!("deploy init --stage: {error}"));
    assert_eq!(again.shadow_config_sha256, staged.shadow_config_sha256);
    // The pinned files; the diff beside them (not pinned) states when it was deployed.
    let pinned = |generated: &deploy::Generated| {
        generated
            .files
            .iter()
            .filter(|(path, _)| !path.ends_with(deploy::UNIVERSE_DIFF_FILE))
            .map(|(_, sha)| sha.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        pinned(&again),
        pinned(&staged),
        "the same inputs stage the same files"
    );
    assert_eq!(
        pinned(&staged).len() + 1,
        staged.files.len(),
        "and the diff"
    );
    assert_ne!(staged.shadow_config_sha256, live.shadow_config_sha256);
    let stage = out.join(deploy::STAGE_DIR);
    assert!(!out.join(deploy::STAGE_TMP_DIR).exists());
    assert_eq!(
        std::fs::read(&shadow).expect("live"),
        live_bytes,
        "nothing in place moved"
    );
    let diff = read_json(&out.join(deploy::UNIVERSE_DIFF_FILE));
    assert_eq!(diff["shadow_config_sha256"], staged.shadow_config_sha256);
    let manifest = read_json(&stage.join(deploy::STAGE_MANIFEST_FILE));
    assert_eq!(manifest["schema"], deploy::STAGE_MANIFEST_SCHEMA);
    let base_shadow = manifest["base"]
        .as_array()
        .expect("base")
        .iter()
        .find(|file| file["name"] == deploy::SHADOW_CONFIG_FILE)
        .expect("the shadow config's base");
    assert_eq!(base_shadow["sha256"], live.shadow_config_sha256);
    // The staged shadow config names the boot document where it will run from.
    let staged_shadow = read_json(&stage.join(deploy::SHADOW_CONFIG_FILE));
    assert_eq!(
        staged_shadow["boot"]["path"],
        json!(out.join(deploy::BOOT_FILE))
    );

    // Stopped half way: every file as it was, the stage kept.
    let error = deploy::promote_failing_after(&out, "run-1", Some(2)).expect_err("stopped");
    assert!(error.to_string().contains("PROMOTE_FAILED"), "{error}");
    assert_eq!(std::fs::read(&shadow).expect("live"), live_bytes);
    assert_eq!(
        digest(&std::fs::read(out.join(deploy::BOOT_FILE)).expect("boot")),
        live.files
            .iter()
            .find(|(path, _)| path.ends_with(deploy::BOOT_FILE))
            .map(|(_, sha)| sha.clone())
            .expect("the live boot")
    );
    assert!(stage.join(deploy::STAGE_MANIFEST_FILE).exists());

    // A live file edited since: refused, nothing changed.
    let stockctl = out.join(deploy::STOCKCTL_FILE);
    let original = std::fs::read(&stockctl).expect("stockctl");
    std::fs::write(
        &stockctl,
        [
            original.as_slice(),
            b"
# hand edit
",
        ]
        .concat(),
    )
    .expect("edit");
    let error = deploy::promote(&out, "run-2").expect_err("a hand edit since");
    assert!(error.to_string().contains("BASE_MISMATCH"), "{error}");
    assert_eq!(std::fs::read(&shadow).expect("live"), live_bytes);
    std::fs::write(&stockctl, &original).expect("put back");

    // Promoted: the staged set in place, the stage spent.
    let promoted = deploy::promote(&out, "run-3").unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        digest(&std::fs::read(&shadow).expect("live")),
        staged.shadow_config_sha256
    );
    assert!(!stage.exists());
    assert!(promoted.promoted_stage.ends_with("promoted-run-3"));
    assert!(promoted.backup.join(deploy::SHADOW_CONFIG_FILE).exists());
    ShadowConfig::load(&shadow, &staged.shadow_config_sha256).expect("the promoted set loads");
    let error = deploy::promote(&out, "run-4").expect_err("spent");
    assert!(error.to_string().contains("NO_STAGE"), "{error}");
}
