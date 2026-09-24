//! The Shadow deployment config (`stock_host::shadow_config`,
//! `shadow_config.v1`): a complete file loads; every required key is refused
//! when it is missing and every value out of contract when it is stated; the
//! numbers the runtime and execd share come out identical on both sides and
//! the runtime keeps the opening it made; execd's venue answers one trading
//! session at a time — and the runtime side built from a config over a
//! temporary lake runs one session through `Runner`, leaving its receipts in
//! `target/tmp/shadow_config/runtime_session.json`.
//!
//! The market is the runner goldens' Tuesday 2026-09-22 (KST): five prints of
//! the day in one `S1` partition, the month's daily bars and one book of the
//! `quotes` dataset, written by the collector's own lake writers. The account
//! and instrument are
//! `support/world.rs`'s, so an order its two-process world leaves working at
//! execd is one this config's venue books.

#[path = "support/world.rs"]
mod world;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone, Weekday};
use rusqlite::Connection;
use serde_json::{Value, json};
use stock_data::cost::KrCostModel;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::InstrumentId;
use stock_domain::lake::INTRADAY_DEFAULT_BUCKETS;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money};
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterId};
use stock_domain::time::Clock as Freshness;
use stock_execution::{
    AccountKey, ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS, FeeSchedule, OrderEvent,
    REALISTIC_FILL_RULE_ID, WARN_TIER_NS,
};
use stock_host::composition::derive::SESSION_ACTIVITY;
use stock_host::composition::runner::{QuoteSource, Runner, TickBudget, TickReport};
use stock_host::composition::{BootDocument, CalendarInput, KrCalendarInput, session_revision};
use stock_host::execution::driver::RECONCILE_INTERVAL_NS;
use stock_host::packages::{self, Member};
use stock_host::service::{Clock, HostError, HostService, Result as HostResult, Time};
use stock_host::shadow_config::{Rollover, ShadowConfig, ShadowExecd, VenueSession, runner_log};
use stock_provider::orchestrator::registry::ProviderRegistry;
use stock_provider::quote::QuoteQualityKind;
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_runtime::lifecycle::ServiceKind;
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter, SOURCE_ID};
use stock_stream::quotes::{QuoteCommitUnit, QuoteRow, QuoteWriter, quotes_partition};
use world::{ScriptAdapter, Temp, clock_policy, synchronized};

// ── the fixture ─────────────────────────────────────────────────────────────

const NS: i64 = 1_000_000_000;
const MS: i64 = 1_000_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

const ACCOUNT: &str = world::ACCOUNT_KR;
const INSTRUMENT: &str = "KR:005930";
const S04: &str = "S04_SWING_BREAKOUT";
/// The legacy Python Shadow's capital, as a KR deployment states it.
const OPENING: i64 = 20_000_000;
/// The stated prior: six of the collector's 5 s commit intervals.
const QUOTE_MAX_AGE: i64 = 30 * NS;
/// The boot's queue capacity: one runner tick's input bound.
const BUDGET: usize = 512;
const RELEASE: &str = "release-shadow-config";
const UNIVERSE: &str = "universe-shadow-config";
const PARTITION: &str = "market=KR/tf=S1/date=2026-09-22/bucket=00";
const DAILY: &str = "market=KR/tf=D1/period=2026-09";
const PRINT_VOLUME: i64 = 100;
const DAILY_VOLUME: i64 = 1_000_000;

/// Route, capability, provider, freshness and freshness clock of every
/// binding — the runner goldens' boot.
const ROUTES: [(&str, &str, &str, i64, Freshness); 8] = [
    ("kr-s1", "OHLCV.S1", "KIS_WS", 5 * MINUTE, Freshness::Event),
    (
        "kr-m15",
        "OHLCV.M15",
        "KIS_WS",
        30 * MINUTE,
        Freshness::Engine,
    ),
    ("kr-m30", "OHLCV.M30", "KIS_WS", HOUR, Freshness::Event),
    ("kr-h1", "OHLCV.H1", "KIS_WS", 2 * HOUR, Freshness::Event),
    ("kr-d1", "OHLCV.D1", "KIS_WS", 5 * DAY, Freshness::Event),
    ("kr-w1", "OHLCV.W1", "KIS_WS", 21 * DAY, Freshness::Event),
    (
        "kr-zones",
        "STRUCTURE.ZONES",
        "LEVEL_MAP",
        3 * HOUR,
        Freshness::Event,
    ),
    (
        "kr-activity",
        SESSION_ACTIVITY,
        "KIS_WS",
        HOUR,
        Freshness::Event,
    ),
];

/// `date` at `h:m:s` KST, ns.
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

/// 2026-09-22 (a Tuesday) at `h:m:s` KST.
fn day(h: u32, m: u32, s: u32) -> i64 {
    kst(date("2026-09-22"), h, m, s)
}

/// Unix ns, and a monotonic clock that started on 2026-09-20.
fn time(unix_ns: i64) -> Time {
    Time {
        unix_ns,
        monotonic_ns: unix_ns - kst(date("2026-09-20"), 0, 0, 0),
    }
}

fn money(raw: i64) -> Money {
    Money::new(raw, 0).expect("money")
}

/// The venue session of a KR trading day: its 15:30 completion.
fn session(text: &str) -> VenueSession {
    VenueSession {
        date: date(text),
        end_ns: kst(date(text), 15, 30, 0),
    }
}

/// A lease no jump of this file outlives.
fn lease() -> LeasePolicy {
    LeasePolicy::new(30 * DAY, 12 * HOUR, 5_000).expect("lease")
}

/// Every weekday of 2022–2026.
fn open_days() -> BTreeSet<NaiveDate> {
    let mut open = BTreeSet::new();
    let mut cursor = date("2022-01-01");
    while cursor <= date("2026-12-31") {
        if !matches!(cursor.weekday(), Weekday::Sat | Weekday::Sun) {
            open.insert(cursor);
        }
        cursor = cursor.succ_opt().expect("next day");
    }
    open
}

/// The boot document, of `mode`.
fn boot_document(mode: ExecutionMode) -> BootDocument {
    let route = |id: &str, primary: &str| {
        json!({
            "capability": id, "primary": primary, "fallback": [],
            "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
            "revision_policy": "append_revision", "unit": "KRW",
            "class": "NEW_ENTRY", "budget_priority": "REQUIRED_LIVE_TRUTH"
        })
    };
    let budget = json!({"req_per_sec": 100, "concurrent": 10, "daily_quota": 100000,
        "monthly_quota": 1000000, "monthly_cost_cap": {"raw": 0, "scale": 0},
        "cost_per_request": {"raw": 0, "scale": 0}});
    let row = json!({"auth": "KEYED", "hysteresis_n": 2, "requires_resync": true});
    let routes: Vec<Value> = ROUTES
        .iter()
        .map(|(id, _, primary, _, _)| route(id, primary))
        .collect();
    let mut budgets = serde_json::Map::new();
    let mut rows = serde_json::Map::new();
    for provider in ["KIS_WS", "LEVEL_MAP"] {
        budgets.insert(provider.to_string(), budget.clone());
        rows.insert(provider.to_string(), row.clone());
    }
    let registry = json!({"route": routes, "budget": budgets});
    let profile = json!({"provider": rows});
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            revision: "kr-shadow-config-v1".into(),
            start: date("2022-01-01"),
            end: date("2026-12-31"),
            open_days: open_days(),
        },
        us_revision: "nyse-shadow-config-v1".into(),
    };
    let bindings = ROUTES
        .iter()
        .map(
            |(route, capability, _, freshness_ns, freshness_clock)| CapabilityBinding {
                route: (*route).into(),
                capability: (*capability).into(),
                market: MarketId::Kr,
                freshness_ns: *freshness_ns,
                freshness_clock: *freshness_clock,
                conflict_tolerance: Fixed::new(0, 0).expect("fixed"),
            },
        )
        .collect();
    BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode,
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

// ── the lake ────────────────────────────────────────────────────────────────

/// One `S1` print at `ts`, knowable and received a second later.
fn print(ts: i64, close: i64) -> BarRow {
    BarRow {
        instrument_id: INSTRUMENT.to_string(),
        market: "KR".to_string(),
        ts_ns: ts,
        open: close,
        high: close,
        low: close,
        close,
        price_scale: 0,
        volume: PRINT_VOLUME,
        turnover: None,
        pit_available_at_ns: ts + NS,
        quality: "HEALTHY".to_string(),
        source_id: SOURCE_ID.to_string(),
        revision: 0,
        ingested_at_ns: Some(ts + NS),
    }
}

/// The day's prints: two before 09:02 and three around 09:20.
fn today() -> Vec<BarRow> {
    vec![
        print(day(9, 0, 59), 10_000),
        print(day(9, 1, 59), 10_000),
        print(day(9, 15, 0), 10_560),
        print(day(9, 20, 0), 9_850),
        print(day(9, 20, 2), 9_840),
    ]
}

/// September's sessions before the day, each labelled at its regular open and
/// received at 16:05.
fn september() -> Vec<BarRow> {
    open_days()
        .range(date("2026-09-01")..date("2026-09-22"))
        .map(|session| {
            let received = kst(*session, 16, 5, 0);
            BarRow {
                instrument_id: INSTRUMENT.to_string(),
                market: "KR".to_string(),
                ts_ns: kst(*session, 9, 0, 0),
                open: 10_000,
                high: 10_050,
                low: 9_950,
                close: 10_000,
                price_scale: 0,
                volume: DAILY_VOLUME,
                turnover: None,
                pit_available_at_ns: received,
                quality: "HEALTHY".to_string(),
                source_id: "krx_openapi".to_string(),
                revision: 0,
                ingested_at_ns: Some(received + NS),
            }
        })
        .collect()
}

/// The collector's book of 09:00:00, received 50 ms into its second.
fn book() -> QuoteRow {
    QuoteRow {
        instrument_id: INSTRUMENT.to_string(),
        market: "KR".to_string(),
        venue: "KRX".to_string(),
        ts_ns: day(9, 0, 0),
        occurred_at_ns: day(9, 0, 0),
        bid_price: Some(9_990),
        bid_size: Some(800),
        ask_price: Some(10_000),
        ask_size: Some(900),
        price_scale: Some(0),
        quality: QuoteQualityKind::Normal,
        pit_available_at_ns: day(9, 0, 0) + 50 * MS,
        ingested_at_ns: day(9, 0, 0) + 50 * MS,
        source_id: "kis-ws".to_string(),
        revision: 0,
    }
}

/// `(bid, ask, as-of)` of the book `quotes` holds for the instrument at
/// 09:00:01.
fn book_at(quotes: &mut (impl QuoteSource + ?Sized)) -> Option<(i64, i64, i64)> {
    quotes
        .quote(MarketId::Kr, INSTRUMENT, day(9, 0, 1))
        .expect("the book answers")
        .map(|quote| (quote.bid().raw(), quote.ask().raw(), quote.as_of_ns()))
}

/// A lake holding the day's prints, the month's daily bars and one book.
fn lake() -> Temp {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "shadow-config-golden");
    for (partition, rows) in [(PARTITION, today()), (DAILY, september())] {
        writer
            .commit(&CommitUnit {
                partition: partition.to_string(),
                rows,
                source_revisions: Vec::new(),
            })
            .expect("committed generation");
    }
    QuoteWriter::new(lake.0.clone(), "shadow-config-golden")
        .commit(&QuoteCommitUnit {
            partition: quotes_partition(
                MarketId::Kr,
                "2026-09-22",
                INSTRUMENT,
                INTRADAY_DEFAULT_BUCKETS,
            )
            .expect("quotes partition"),
            rows: vec![book()],
            source_revisions: vec!["kis-ws:H0STASP0:2026-09-22".to_string()],
        })
        .expect("committed book");
    lake
}

// ── the config ──────────────────────────────────────────────────────────────

/// A lake — also the book's root — and a deployment directory holding the
/// boot documents and the config files a test writes.
struct Deploy {
    lake: Temp,
    dir: Temp,
}

impl Deploy {
    fn new() -> Deploy {
        Deploy {
            lake: lake(),
            dir: Temp::new(),
        }
    }

    /// Writes the boot document of `mode`; its path and digest.
    fn boot(&self, mode: ExecutionMode) -> (PathBuf, String) {
        let bytes = serde_json::to_vec(&boot_document(mode)).expect("boot bytes");
        let path = self.dir.0.join(format!("boot-{}.json", mode.code()));
        std::fs::write(&path, &bytes).expect("boot written");
        (path, digest(&bytes))
    }

    /// A complete `shadow_config.v1` over the lake, pinning the Shadow boot.
    fn document(&self) -> Value {
        let (boot, sha256) = self.boot(ExecutionMode::Shadow);
        json!({
            "schema": "shadow_config.v1",
            "boot": {"path": boot, "sha256": sha256},
            "lake_root": self.lake.0,
            "quote_max_age_ns": QUOTE_MAX_AGE,
            "accounts": [{
                "market": "KR", "account_id": ACCOUNT,
                "opening_cash": {"raw": OPENING, "scale": 0},
                "fee_schedule": "KR-CASH-2026-01"
            }],
            "instruments": [{
                "instrument_id": INSTRUMENT,
                "venue_symbol": {"market": "KR", "symbol": "005930",
                                 "valid_from_ns": 0, "valid_to_ns": null}
            }],
            "runner": {
                "feeds": [{"kind": "REPLAY", "partition": PARTITION, "route": "kr-s1",
                           "provider": "KIS_WS", "ingest": "ROW"}],
                "daily_feeds": [{"market": "KR", "route": "kr-d1",
                                 "provider": "KIS_WS", "ingest": "ROW"}],
                "history": [],
                "daily_history": {"market": "KR", "route": "kr-d1", "provider": "KIS_WS",
                                  "ingest": "ROW", "from": "2026-09-01"},
                "bar_lanes": null,
                "derivations": {"weekly_from_daily": true, "facts": [SESSION_ACTIVITY],
                                "tape_from_ns": day(9, 0, 0)},
                "trial": {"universe_snapshot": UNIVERSE,
                          "corporate_action_revision": "ca-shadow-config",
                          "preregistered_change_axis": "NONE"},
                "quotes": {"source": "LAKE", "lake_root": self.lake.0,
                           "buckets": INTRADAY_DEFAULT_BUCKETS}
            },
            "venue": {
                "market": "KR", "lot_size": 1,
                "decision_latency_ns": 0, "submit_latency_ns": 0,
                "stress": {"spread_mult_ppm": 2_000_000, "liquidity_div_ppm": 2_000_000,
                           "latency_mult_ppm": 2_000_000, "adverse_move_ppm": 1_000},
                "routing": {"cano": "SHADOW-BOOK", "account_product_code": "01"},
                "s1_buckets": 16
            }
        })
    }

    /// Writes `document` and loads it under its own digest.
    fn load(&self, document: &Value) -> HostResult<ShadowConfig> {
        let bytes = serde_json::to_vec_pretty(document).expect("config bytes");
        let path = self.dir.0.join("shadow_config.json");
        std::fs::write(&path, &bytes).expect("config written");
        ShadowConfig::load(&path, &digest(&bytes))
    }
}

/// The runner's `S1` feed as a tail of the day's KR partitions.
fn tail_feed() -> Value {
    json!({"kind": "TAIL", "market": "KR", "route": "kr-s1", "provider": "KIS_WS"})
}

/// `document` without the key `pointer` names.
fn without(document: &Value, pointer: &str) -> Value {
    let (parent, key) = pointer.rsplit_once('/').expect("a key pointer");
    let mut document = document.clone();
    document
        .pointer_mut(parent)
        .and_then(Value::as_object_mut)
        .and_then(|object| object.remove(key))
        .unwrap_or_else(|| panic!("{pointer} is in the document"));
    document
}

/// `document` with `value` at `pointer`: a new key of an object, or an
/// existing value replaced.
fn with(document: &Value, pointer: &str, value: Value) -> Value {
    let (parent, key) = pointer.rsplit_once('/').expect("a key pointer");
    let mut document = document.clone();
    match document.pointer_mut(parent).expect("the parent exists") {
        Value::Object(object) => {
            object.insert(key.to_string(), value);
        }
        Value::Array(items) => {
            items[key.parse::<usize>().expect("an index")] = value;
        }
        other => panic!("{pointer}: {other} holds no key"),
    }
    document
}

// ── contract ────────────────────────────────────────────────────────────────

/// What the two processes share comes out of one file as one value each: the
/// quote tolerance the planner sizes on is the one the venue's preflight
/// holds a quote to, the cash the runtime's capital account opens with is the
/// cash the venue books, and the venue's session is cut on the boot calendar.
/// What is not in the file is handed in or derived — the deployment's
/// release, the venue's fill and cost models, §17's tiers — never defaulted;
/// the book is the one the file names.
#[test]
fn a_complete_config_gives_both_processes_the_same_numbers() {
    let deploy = Deploy::new();
    let config = deploy
        .load(&deploy.document())
        .expect("a complete config loads");
    let now = time(day(8, 50, 0));
    let mut runner = config
        .runner_config(RELEASE, now)
        .expect("the runner's config");

    assert_eq!(runner.quote_max_age_ns, QUOTE_MAX_AGE);
    let stale = config.stale_thresholds();
    assert_eq!(stale.quote_ns(), runner.quote_max_age_ns, "one tolerance");
    assert_eq!(
        (stale.warn_ns(), stale.entry_block_ns(), stale.escalate_ns()),
        (WARN_TIER_NS, ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS),
        "§17's tiers"
    );
    assert_eq!(runner.release_identity, RELEASE, "the deployment's release");
    assert_eq!(runner.mode, ExecutionMode::Shadow);
    assert_eq!(
        (
            runner.trial.execution_model_version.as_str(),
            runner.trial.cost_model_version.as_str(),
            runner.trial.universe_snapshot.as_str(),
        ),
        (REALISTIC_FILL_RULE_ID, "KR-CASH-2026-01", UNIVERSE),
        "the venue's models, and the stated axes"
    );
    assert_eq!(
        config.budget(),
        TickBudget { inputs: BUDGET },
        "the boot's queue capacity"
    );
    let [account] = runner.accounts.as_slice() else {
        panic!("one account")
    };
    let key = AccountKey::new(ACCOUNT, MarketId::Kr).expect("key");
    assert_eq!(account.key, key);
    assert_eq!(
        account.fees,
        FeeSchedule::Kr(KrCostModel::default_2026().expect("KR fees")),
        "the schedule the file names by its version"
    );
    assert!(runner.daily.is_some(), "the daily backfill");
    // The book is the collector's, read from the stated root: `NONE` states
    // that there is none.
    assert_eq!(
        book_at(runner.quotes.as_mut()),
        Some((9_990, 10_000, day(9, 0, 0)))
    );
    let mut none = deploy
        .load(&with(
            &deploy.document(),
            "/runner/quotes",
            json!({"source": "NONE"}),
        ))
        .expect("a config without a book loads")
        .runner_config(RELEASE, now)
        .expect("the runner's config");
    assert_eq!(book_at(none.quotes.as_mut()), None);

    let state = Temp::new();
    let mut runtime = HostService::open(
        &state.0,
        ServiceKind::Runtime,
        "shadow-config",
        now,
        lease(),
        DAY,
    )
    .expect("the runtime opens");
    let execd = HostService::open(
        &state.0,
        ServiceKind::Execd,
        "shadow-config",
        now,
        lease(),
        DAY,
    )
    .expect("execd opens");
    config
        .initialize_accounts(&mut runtime, now)
        .expect("the account opens");
    let venue = ShadowExecd::new(config.clone(), &execd, now).expect("execd's side");
    assert_eq!(
        runtime.capital_view(&key, now).expect("a view").opening,
        money(OPENING)
    );
    assert_eq!(
        venue
            .driver()
            .venue()
            .account(ACCOUNT)
            .expect("the venue books the account")
            .snapshot()
            .cash_available(),
        money(OPENING),
        "both books open with the same cash"
    );
    assert_eq!(
        venue.driver().watched(),
        [(
            ACCOUNT.to_string(),
            InstrumentId::new(INSTRUMENT).expect("id")
        )],
        "every account of the venue's market, every instrument of the universe"
    );
    assert_eq!(venue.session(), session("2026-09-22"));
}

/// The runtime's opening is immutable: the same config again changes nothing,
/// and a config of other cash is refused — nothing written, nothing fenced —
/// instead of booting a venue that disagrees with the runtime forever.
#[test]
fn the_runtime_keeps_the_opening_it_made_and_refuses_another() {
    let deploy = Deploy::new();
    let config = deploy.load(&deploy.document()).expect("loads");
    let state = Temp::new();
    let mut runtime = HostService::open(
        &state.0,
        ServiceKind::Runtime,
        "shadow-config",
        time(day(8, 50, 0)),
        lease(),
        DAY,
    )
    .expect("the runtime opens");
    let key = AccountKey::new(ACCOUNT, MarketId::Kr).expect("key");
    config
        .initialize_accounts(&mut runtime, time(day(8, 50, 0)))
        .expect("opened");
    config
        .initialize_accounts(&mut runtime, time(day(8, 51, 0)))
        .expect("the same opening again changes nothing");

    let other = deploy
        .load(&with(
            &deploy.document(),
            "/accounts/0/opening_cash",
            json!({"raw": OPENING + 1, "scale": 0}),
        ))
        .expect("a config of other cash loads");
    let refused = other
        .initialize_accounts(&mut runtime, time(day(8, 52, 0)))
        .expect_err("another opening is refused");
    assert!(
        matches!(refused, HostError::Contract(reason) if reason.contains("opening cash")),
        "{refused:?}"
    );
    assert!(!runtime.snapshot().fenced, "the refusal fences nothing");
    assert_eq!(
        runtime
            .capital_view(&key, time(day(8, 53, 0)))
            .expect("a view")
            .opening,
        money(OPENING),
        "and writes nothing"
    );
}

/// Every key of the document is required — `daily_history` and `bar_lanes`
/// too, whose absence would otherwise read as a stated `null` — and each
/// missing one is refused by name.
#[test]
fn every_required_key_is_refused_when_missing() {
    let deploy = Deploy::new();
    let complete = deploy.document();
    let with_lanes = with(
        &complete,
        "/runner/bar_lanes",
        json!({"timeframes": ["M15"], "session_policy": "REGULAR_ONLY"}),
    );
    let mut keys: Vec<(&Value, &str)> = [
        "/schema",
        "/boot",
        "/boot/path",
        "/boot/sha256",
        "/lake_root",
        "/quote_max_age_ns",
        "/accounts",
        "/accounts/0/market",
        "/accounts/0/account_id",
        "/accounts/0/opening_cash",
        "/accounts/0/fee_schedule",
        "/instruments",
        "/instruments/0/instrument_id",
        "/instruments/0/venue_symbol",
        "/runner",
        "/runner/feeds",
        "/runner/feeds/0/kind",
        "/runner/feeds/0/partition",
        "/runner/feeds/0/route",
        "/runner/feeds/0/provider",
        "/runner/feeds/0/ingest",
        "/runner/daily_feeds",
        "/runner/daily_feeds/0/market",
        "/runner/daily_feeds/0/route",
        "/runner/daily_feeds/0/provider",
        "/runner/daily_feeds/0/ingest",
        "/runner/history",
        "/runner/daily_history",
        "/runner/daily_history/market",
        "/runner/daily_history/route",
        "/runner/daily_history/provider",
        "/runner/daily_history/ingest",
        "/runner/daily_history/from",
        "/runner/bar_lanes",
        "/runner/derivations",
        "/runner/derivations/weekly_from_daily",
        "/runner/derivations/facts",
        "/runner/derivations/tape_from_ns",
        "/runner/trial",
        "/runner/trial/universe_snapshot",
        "/runner/trial/corporate_action_revision",
        "/runner/trial/preregistered_change_axis",
        "/runner/quotes",
        "/runner/quotes/source",
        "/runner/quotes/lake_root",
        "/runner/quotes/buckets",
        "/venue",
        "/venue/market",
        "/venue/lot_size",
        "/venue/decision_latency_ns",
        "/venue/submit_latency_ns",
        "/venue/stress",
        "/venue/stress/spread_mult_ppm",
        "/venue/stress/liquidity_div_ppm",
        "/venue/stress/latency_mult_ppm",
        "/venue/stress/adverse_move_ppm",
        "/venue/routing",
        "/venue/routing/cano",
        "/venue/routing/account_product_code",
        "/venue/s1_buckets",
    ]
    .into_iter()
    .map(|pointer| (&complete, pointer))
    .collect();
    keys.push((&with_lanes, "/runner/bar_lanes/timeframes"));
    keys.push((&with_lanes, "/runner/bar_lanes/session_policy"));
    let with_tail = with(&complete, "/runner/feeds/0", tail_feed());
    for pointer in [
        "/runner/feeds/0/market",
        "/runner/feeds/0/route",
        "/runner/feeds/0/provider",
    ] {
        keys.push((&with_tail, pointer));
    }
    deploy
        .load(&with_tail)
        .expect("the document with a tail loads");
    deploy
        .load(&with_lanes)
        .expect("the document with bar lanes loads");

    for (document, pointer) in keys {
        let key = pointer.rsplit('/').next().expect("a key");
        match deploy.load(&without(document, pointer)) {
            Err(HostError::Json(error)) => assert!(
                error
                    .to_string()
                    .contains(&format!("missing field `{key}`")),
                "{pointer}: {error}"
            ),
            other => panic!("{pointer} missing was not refused by name: {other:?}"),
        }
    }
}

/// Every value out of contract is refused at load, before any database opens,
/// each with its own reason.
#[test]
fn every_value_out_of_contract_is_refused() {
    let deploy = Deploy::new();
    let complete = deploy.document();
    let account = complete["accounts"][0].clone();
    let instrument = complete["instruments"][0].clone();
    let daily_feed = complete["runner"]["daily_feeds"][0].clone();
    let replay_feed = complete["runner"]["feeds"][0].clone();
    let (replay_boot, replay_sha) = deploy.boot(ExecutionMode::Replay);
    let replay = with(
        &with(&complete, "/boot/path", json!(replay_boot)),
        "/boot/sha256",
        json!(replay_sha),
    );
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "/schema",
            json!("shadow_config.v2"),
            "schema is not shadow_config.v1",
        ),
        (
            "/boot/sha256",
            json!("0".repeat(64)),
            "boot digest mismatch",
        ),
        (
            "/boot/path",
            json!("boot.json"),
            "boot.path must be absolute",
        ),
        (
            "/lake_root",
            json!(deploy.dir.0.join("no-such-lake")),
            "lake_root must be an absolute path to a directory",
        ),
        (
            "/quote_max_age_ns",
            json!(0),
            "quote_max_age_ns must be positive",
        ),
        ("/venue/market", json!("US"), "KR order-cash payload only"),
        (
            "/venue/lot_size",
            json!(0),
            "lot_size must be at least one share",
        ),
        (
            "/venue/decision_latency_ns",
            json!(-1),
            "latencies must not be negative",
        ),
        (
            "/venue/submit_latency_ns",
            json!(-1),
            "latencies must not be negative",
        ),
        (
            "/venue/stress/spread_mult_ppm",
            json!(999_999),
            "venue.stress is not a stress profile",
        ),
        (
            "/venue/stress/adverse_move_ppm",
            json!(-1),
            "venue.stress is not a stress profile",
        ),
        ("/venue/routing/cano", json!(" "), "venue.routing"),
        ("/venue/s1_buckets", json!(0), "venue.s1_buckets"),
        ("/venue/s1_buckets", json!(257), "venue.s1_buckets"),
        (
            "/accounts",
            json!([]),
            "accounts must name at least one account",
        ),
        ("/accounts/0/account_id", json!(" "), "account id is blank"),
        (
            "/accounts/0/market",
            json!("US"),
            "every account trades the venue's market",
        ),
        (
            "/accounts/0/opening_cash",
            json!({"raw": -1, "scale": 0}),
            "opens with negative cash",
        ),
        (
            "/accounts/0/fee_schedule",
            json!("KR-CASH-1999-01"),
            "fee_schedule names no schedule",
        ),
        (
            "/accounts/0/fee_schedule",
            json!("US-CASH-2026-04"),
            "fee_schedule names no schedule",
        ),
        (
            "/accounts",
            json!([account.clone(), account]),
            "one account per market",
        ),
        (
            "/instruments",
            json!([]),
            "instruments must name the universe",
        ),
        (
            "/instruments/0/instrument_id",
            json!(" "),
            "instrument id is blank",
        ),
        (
            "/instruments",
            json!([instrument.clone(), instrument]),
            "declared twice",
        ),
        (
            "/instruments/0/venue_symbol/market",
            json!("US"),
            "every venue symbol is of the venue's market",
        ),
        (
            "/runner/feeds/0/partition",
            json!(" "),
            "names no partition",
        ),
        ("/runner/feeds/0/route", json!("kr-d1"), "binds no OHLCV.S1"),
        (
            "/runner/feeds/0/provider",
            json!(" "),
            "provider id is blank",
        ),
        ("/runner/feeds/0/ingest", json!("WALL"), "unknown variant"),
        ("/runner/feeds/0/kind", json!("STREAM"), "unknown variant"),
        (
            "/runner/feeds/0",
            json!({"kind": "TAIL", "market": "KR", "route": "kr-s1", "provider": "KIS_WS",
                   "ingest": "ROW"}),
            "unknown field `ingest`",
        ),
        (
            "/runner/feeds/0",
            json!({"kind": "TAIL", "market": "US", "route": "kr-s1", "provider": "KIS_WS"}),
            "a tail's market has no account",
        ),
        (
            "/runner/feeds/0",
            json!({"kind": "TAIL", "market": "KR", "route": "kr-d1", "provider": "KIS_WS"}),
            "a tail's route binds no OHLCV.S1 of its market",
        ),
        (
            "/runner/feeds/0",
            json!({"kind": "TAIL", "market": "KR", "route": "kr-s1", "provider": " "}),
            "provider id is blank",
        ),
        (
            "/runner/feeds",
            json!([tail_feed(), tail_feed()]),
            "one tail per market",
        ),
        (
            "/runner/feeds",
            json!([tail_feed(), replay_feed]),
            "a REPLAY feed replays the route a TAIL follows",
        ),
        (
            "/runner/daily_feeds/0/market",
            json!("US"),
            "a daily feed's market has no account",
        ),
        (
            "/runner/daily_feeds",
            json!([daily_feed.clone(), daily_feed]),
            "one daily feed per market",
        ),
        (
            "/runner/daily_feeds/0/route",
            json!("kr-s1"),
            "a daily feed's route binds no OHLCV.D1",
        ),
        (
            "/runner/daily_history/market",
            json!("US"),
            "daily_history's market has no account",
        ),
        (
            "/runner/daily_history/route",
            json!("kr-w1"),
            "daily_history's route binds no OHLCV.D1",
        ),
        (
            "/runner/bar_lanes",
            json!({"timeframes": ["H4"], "session_policy": "REGULAR_ONLY"}),
            "unknown variant",
        ),
        (
            "/runner/derivations/facts",
            json!(["FEATURE.unknown"]),
            "does not derive",
        ),
        (
            "/runner/derivations/facts",
            json!([SESSION_ACTIVITY, SESSION_ACTIVITY]),
            "names a capability twice",
        ),
        (
            "/runner/derivations/tape_from_ns",
            json!(-1),
            "tape_from_ns is not an instant",
        ),
        (
            "/runner/trial/universe_snapshot",
            json!(" "),
            "every runner.trial axis is stated",
        ),
        ("/runner/quotes/source", json!("BOOK"), "unknown variant"),
        (
            "/runner/quotes/lake_root",
            json!(deploy.dir.0.join("no-such-lake")),
            "runner.quotes.lake_root must be an absolute path to a directory",
        ),
        ("/runner/quotes/buckets", json!(0), "runner.quotes.buckets"),
        (
            "/runner/quotes/buckets",
            json!(257),
            "runner.quotes.buckets",
        ),
        ("/runner/quotes/extra", json!(1), "unknown field `extra`"),
        (
            "/runner/quotes",
            json!({"source": "NONE", "lake_root": deploy.lake.0}),
            "unknown field `lake_root`",
        ),
        ("/extra", json!(1), "unknown field `extra`"),
        ("/venue/routing/extra", json!(1), "unknown field `extra`"),
    ];
    for (pointer, value, reason) in cases {
        let shown = value.to_string();
        match deploy.load(&with(&complete, pointer, value)) {
            Err(error) => assert!(
                error.to_string().contains(reason),
                "{pointer} = {shown}: {error}"
            ),
            Ok(_) => panic!("{pointer} = {shown} was accepted"),
        }
    }

    let refused = deploy
        .load(&replay)
        .expect_err("a boot document of another mode is refused");
    assert!(
        refused
            .to_string()
            .contains("the boot document is not a SHADOW composition"),
        "{refused}"
    );
    // The file's own pin: bytes that are not the stated digest.
    let path = deploy.dir.0.join("pinned.json");
    std::fs::write(&path, serde_json::to_vec(&complete).expect("bytes")).expect("written");
    let refused = ShadowConfig::load(&path, &"0".repeat(64)).expect_err("another digest");
    assert!(
        refused
            .to_string()
            .contains("shadow config digest mismatch"),
        "{refused}"
    );
}

// ── one venue per session ───────────────────────────────────────────────────

/// execd's venue answers one trading session: through the last instant of its
/// date nothing changes, at the first instant of the next date the next
/// session's venue takes over with the same book and watched pairs, and a
/// Saturday hands Friday's venue to Monday's. An order still working at the
/// venue holds it instead — and a venue started a day later opens on that
/// order's session, so the order expires on its own deadline.
#[test]
fn execd_answers_one_session_at_a_time() {
    let deploy = Deploy::new();
    let config = deploy.load(&deploy.document()).expect("loads");
    let state = Temp::new();
    let opened = time(day(8, 0, 0));
    let execd = HostService::open(
        &state.0,
        ServiceKind::Execd,
        "shadow-config",
        opened,
        lease(),
        DAY,
    )
    .expect("execd opens");
    let mut venue = ShadowExecd::new(config.clone(), &execd, opened).expect("the venue");
    assert_eq!(venue.session(), session("2026-09-22"));
    let last = kst(date("2026-09-22"), 23, 59, 59) + NS - 1;
    assert_eq!(venue.roll(&execd, time(last)).expect("roll"), None);
    assert_eq!(
        venue
            .roll(&execd, time(kst(date("2026-09-23"), 0, 0, 0)))
            .expect("roll"),
        Some(Rollover::Rolled {
            from: session("2026-09-22"),
            to: session("2026-09-23"),
        })
    );
    assert_eq!(venue.session(), session("2026-09-23"));
    assert_eq!(
        venue.driver().watched(),
        [(
            ACCOUNT.to_string(),
            InstrumentId::new(INSTRUMENT).expect("id")
        )]
    );
    assert_eq!(
        venue
            .driver()
            .venue()
            .account(ACCOUNT)
            .expect("booked")
            .snapshot()
            .cash_available(),
        money(OPENING)
    );
    assert_eq!(
        venue
            .roll(&execd, time(kst(date("2026-09-25"), 0, 0, 0)))
            .expect("roll"),
        Some(Rollover::Rolled {
            from: session("2026-09-23"),
            to: session("2026-09-25"),
        })
    );
    assert_eq!(
        venue
            .roll(&execd, time(kst(date("2026-09-26"), 0, 0, 0)))
            .expect("roll"),
        Some(Rollover::Rolled {
            from: session("2026-09-25"),
            to: session("2026-09-28"),
        }),
        "Saturday: Monday's session"
    );
    assert_eq!(
        venue
            .roll(&execd, time(kst(date("2026-09-27"), 12, 0, 0)))
            .expect("roll"),
        None,
        "Sunday is before Monday"
    );

    // An order working at execd: one BUY the venue acknowledged and left
    // resting.
    let mut world = world::World::with_lease(lease());
    world.initialize(&world::kr());
    let intent = world.buy(
        S04,
        "buy-held",
        "lot-held",
        10,
        &mut ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]),
        1,
    );
    let submitted = world
        .execd()
        .execution_book()
        .expect("book")
        .into_iter()
        .find(|order| order.record.intent().intent_id() == intent)
        .and_then(|order| order.submitted_at_ns)
        .expect("the order was submitted");
    let own = FixedOffset::east_opt(9 * 3600)
        .expect("KST")
        .timestamp_nanos(submitted)
        .date_naive();
    let later = |ns: i64| Time {
        monotonic_ns: world.now().monotonic_ns + ns,
        unix_ns: world.now().unix_ns + ns,
    };
    let (at, retry) = (later(DAY), later(DAY + RECONCILE_INTERVAL_NS - 1));
    let mut held = ShadowExecd::new(config, world.execd(), at).expect("the venue");
    assert_eq!(
        held.session(),
        VenueSession {
            date: own,
            end_ns: kst(own, 15, 30, 0),
        },
        "a venue opens on the session of the oldest order still working"
    );
    assert_eq!(
        held.roll(world.execd(), at).expect("roll"),
        Some(Rollover::Held {
            session: held.session(),
            working_since_ns: submitted,
        })
    );
    assert_eq!(
        held.roll(world.execd(), retry).expect("roll"),
        None,
        "judged again only a reconcile interval later"
    );
}

// ── the runtime side, one session ───────────────────────────────────────────

/// A clock that reads one scripted instant.
struct Script(Time);

impl Clock for Script {
    fn sample(&mut self) -> HostResult<Time> {
        Ok(self.0)
    }
}

/// A clock that always reads one instant, for the registry commands.
struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> Result<i64, DomainError> {
        Ok(self.0)
    }
}

/// `runtime.sqlite` as a clean stop leaves it, with the declared-only S04
/// registered and activated under the production context.
fn deploy_s04(state: &Path) {
    sqlite::open_with_wal_at(
        &state.join(packages::RUNTIME_DATABASE),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockRuntime),
        day(8, 30, 0),
        LeasePolicy::DEFAULT,
    )
    .expect("runtime.sqlite")
    .release_lease()
    .expect("a clean stop releases");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml");
    packages::register(state, &[source], &At(day(8, 40, 0)), "shadow-config")
        .expect("S04 registers");
    packages::activate(
        state,
        &[Member::parse(&format!("{S04}@1.0.0")).expect("member")],
        0,
        &At(day(8, 41, 0)),
        "shadow-config",
    )
    .expect("S04 activates");
}

/// The inputs journaled from each source, by source name.
fn journaled(state: &Path) -> BTreeMap<String, i64> {
    let db = Connection::open(state.join("runtime.sqlite")).expect("runtime.sqlite");
    let mut stmt = db
        .prepare(
            "SELECT json_extract(input.value, '$.source'), count(*) \
             FROM runner_journal, json_each(runner_journal.recorded_json, '$.inputs') AS input \
             GROUP BY 1",
        )
        .expect("query");
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("journal")
}

/// The runtime side exactly as `stock-runtime --shadow-config` builds it —
/// the config's accounts opened, `Runner::boot` over its `RunnerConfig` (the
/// lake feed, the daily feed, the lake daily backfill, the weekly roll-up and
/// the session activity, the discovery planner, the lake's book) — runs the
/// day: the
/// daily bars, the prints, the session close and the seal, with the Shadow
/// trial registered under the models and axes the config states. Everything
/// asserted is left in `target/tmp/shadow_config/runtime_session.json`.
#[test]
fn the_runtime_built_from_the_config_runs_a_session() {
    let deploy = Deploy::new();
    let config = deploy.load(&deploy.document()).expect("loads");
    let state = Temp::new();
    deploy_s04(&state.0);
    let boot_at = time(day(8, 55, 0));
    let mut runtime = HostService::open(
        &state.0,
        ServiceKind::Runtime,
        "shadow-config",
        boot_at,
        lease(),
        DAY,
    )
    .expect("the runtime opens");
    runtime.note_clock_sync(Ok(synchronized(boot_at)), &clock_policy(), boot_at);
    config
        .initialize_accounts(&mut runtime, boot_at)
        .expect("the account opens");
    let mut runner = Runner::boot(
        &mut runtime,
        config
            .runner_config(RELEASE, boot_at)
            .expect("the runner's config"),
        boot_at,
    )
    .expect("the runner boots from the config");
    let backfilled = runner
        .bars()
        .latest_completed(INSTRUMENT, Timeframe::D1)
        .expect("the backfilled daily bars")
        .provenance
        .occurred_at_ns;
    assert_eq!(
        backfilled,
        kst(date("2026-09-21"), 15, 30, 0),
        "the backfill reaches the last session before the boot's date"
    );

    let mut clock = Script(boot_at);
    let mut ticks: Vec<(&str, TickReport)> = Vec::new();
    for (name, at) in [
        ("daily", day(9, 0, 1)),
        ("prints", day(9, 2, 0)),
        ("later-prints", day(9, 20, 3)),
        ("close", day(15, 30, 0)),
        ("seal", day(15, 40, 0)),
    ] {
        clock.0 = time(at);
        let report = runner
            .tick(&mut runtime, &mut clock, config.budget())
            .unwrap_or_else(|error| panic!("the {name} tick failed: {error:?}"));
        assert!(
            report.refused.is_none() && report.refusals.is_empty(),
            "{name}: {:?} {:?}",
            report.refused,
            report.refusals
        );
        ticks.push((name, report));
    }
    let inputs: Vec<(&str, usize)> = ticks
        .iter()
        .map(|(name, report)| (*name, report.inputs))
        .collect();
    assert_eq!(
        inputs,
        [
            ("daily", september().len()),
            ("prints", 2),
            ("later-prints", 3),
            ("close", 1),
            ("seal", 0),
        ],
        "the month's daily bars, the prints as they became due, the session close"
    );
    let journal = journaled(&state.0);
    assert_eq!(
        journal.get("daily:KR").copied(),
        Some(i64::try_from(september().len()).expect("count"))
    );
    assert_eq!(journal.get(&format!("lake:{PARTITION}")).copied(), Some(5));
    assert_eq!(
        journal.get("calendar").copied(),
        Some(1),
        "one session close"
    );

    let (_, seal) = ticks.last().expect("the seal tick");
    let [sealed] = seal.sealed.as_slice() else {
        panic!("one sealed run: {:?}", seal.sealed)
    };
    assert_eq!(sealed.run_id, format!("run:{ACCOUNT}:2026-09-22"));
    let [trial] = seal.trials.as_slice() else {
        panic!("one trial: {:?}", seal.trials)
    };
    assert_eq!(trial.strategy_id, S04);
    let spec: Value = {
        let db = Connection::open(state.0.join("runtime.sqlite")).expect("runtime.sqlite");
        let text: String = db
            .query_row("SELECT spec_json FROM trial_registry", [], |row| row.get(0))
            .expect("the trial row");
        serde_json::from_str(&text).expect("a spec")
    };
    assert_eq!(
        (
            &spec["execution_model_version"],
            &spec["cost_model_version"],
            &spec["universe_snapshot"],
        ),
        (
            &json!(REALISTIC_FILL_RULE_ID),
            &json!("KR-CASH-2026-01"),
            &json!(UNIVERSE),
        ),
        "the trial states the venue's models and the config's axes"
    );
    let generations: Vec<&str> = spec["data_generations"]
        .as_array()
        .expect("generations")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        generations.iter().any(|g| g.contains("date=2026-09-22"))
            && generations.iter().any(|g| g.contains("period=2026-09")),
        "the prints and the daily bars the run read: {generations:?}"
    );
    let key = AccountKey::new(ACCOUNT, MarketId::Kr).expect("key");
    let opening = runtime
        .capital_view(&key, time(day(15, 41, 0)))
        .expect("a view")
        .opening;
    assert_eq!(opening, money(OPENING));
    assert!(!runtime.snapshot().fenced);

    let artifact = json!({
        "config_sha256": config.sha256(),
        "release_identity": RELEASE,
        "account": {"account_id": ACCOUNT, "opening_raw": opening.raw(),
                    "opening_scale": opening.scale()},
        "backfilled_d1_occurred_at_ns": backfilled,
        "ticks": ticks.iter().map(|(name, report)| json!({
            "name": name,
            "at_ns": report.now.unix_ns,
            "tick_seq": report.tick_seq,
            "inputs": report.inputs,
            "views": report.views,
            "derived": report.derived,
            "no_trades": report.no_trades,
            "commit_digest": report.commit_digest,
            "receipt": report.receipt,
            "log_line": runner_log(report).expect("a log line").map(|line| {
                serde_json::from_str::<Value>(&line).expect("a JSON line")
            }),
        })).collect::<Vec<_>>(),
        "journaled_inputs": journal,
        "trial_spec": spec,
    });
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("shadow_config");
    std::fs::create_dir_all(&dir).expect("artifact directory");
    std::fs::write(
        dir.join("runtime_session.json"),
        serde_json::to_vec_pretty(&artifact).expect("artifact bytes"),
    )
    .expect("artifact written");
}

/// The same day built from a config whose runner follows the day on a tail
/// (`{"kind": "TAIL", …}`) rather than replaying the dated partition: the
/// runtime reads the day's bucket partitions as the collector left them, its
/// five prints reach the journal once each under `tail:KR`, each tick taking
/// the ones that became due, and the run's trial pins the partition read.
#[test]
fn a_tail_config_follows_the_day_the_collector_committed() {
    let deploy = Deploy::new();
    let config = deploy
        .load(&with(&deploy.document(), "/runner/feeds/0", tail_feed()))
        .expect("a tail config loads");
    let state = Temp::new();
    deploy_s04(&state.0);
    let boot_at = time(day(8, 55, 0));
    let mut runtime = HostService::open(
        &state.0,
        ServiceKind::Runtime,
        "shadow-config",
        boot_at,
        lease(),
        DAY,
    )
    .expect("the runtime opens");
    runtime.note_clock_sync(Ok(synchronized(boot_at)), &clock_policy(), boot_at);
    config
        .initialize_accounts(&mut runtime, boot_at)
        .expect("the account opens");
    let runner_config = config
        .runner_config(RELEASE, boot_at)
        .expect("the runner's config");
    assert!(runner_config.feeds.is_empty(), "no dated partition");
    let [tail] = runner_config.tails.as_slice() else {
        panic!("one tail")
    };
    assert_eq!(
        (tail.market, tail.route.as_str(), tail.provider.as_str()),
        (MarketId::Kr, "kr-s1", "KIS_WS")
    );
    let mut runner =
        Runner::boot(&mut runtime, runner_config, boot_at).expect("the runner boots on a tail");

    let mut clock = Script(boot_at);
    let mut inputs = Vec::new();
    let mut seal = None;
    for (name, at) in [
        ("daily", day(9, 0, 1)),
        ("prints", day(9, 2, 0)),
        ("later-prints", day(9, 20, 3)),
        ("close", day(15, 30, 0)),
        ("seal", day(15, 40, 0)),
    ] {
        clock.0 = time(at);
        let report = runner
            .tick(&mut runtime, &mut clock, config.budget())
            .unwrap_or_else(|error| panic!("the {name} tick failed: {error:?}"));
        assert!(
            report.refused.is_none() && report.refusals.is_empty(),
            "{name}: {:?} {:?}",
            report.refused,
            report.refusals
        );
        inputs.push((name, report.inputs));
        seal = Some(report);
    }
    assert_eq!(
        inputs,
        [
            ("daily", september().len()),
            ("prints", 2),
            ("later-prints", 3),
            ("close", 1),
            ("seal", 0),
        ],
        "the prints as they became due, as the replay of the partition gives them"
    );
    let journal = journaled(&state.0);
    assert_eq!(journal.get("tail:KR").copied(), Some(5));
    assert_eq!(journal.get(&format!("lake:{PARTITION}")), None);

    let seal = seal.expect("the seal tick");
    assert_eq!(seal.trials.len(), 1);
    let db = Connection::open(state.0.join("runtime.sqlite")).expect("runtime.sqlite");
    let text: String = db
        .query_row("SELECT spec_json FROM trial_registry", [], |row| row.get(0))
        .expect("the trial row");
    let spec: Value = serde_json::from_str(&text).expect("a spec");
    let generations: Vec<&str> = spec["data_generations"]
        .as_array()
        .expect("generations")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        generations
            .iter()
            .any(|g| g.contains(PARTITION) && g.contains("\"generation\":1")),
        "the partition the tail read: {generations:?}"
    );
}
