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
use stock_data::calendar::UsRuleCalendar;
use stock_data::cost::{KrCostModel, UsCostModel};
use stock_data::screen::setups::Timing;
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
use stock_host::composition::{
    BootDocument, CalendarInput, KrCalendarInput, UsCalendarInput, session_revision,
};
use stock_host::execution::driver::{RECONCILE_INTERVAL_NS, RECONCILE_VALIDITY_NS};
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
        market: MarketId::Kr,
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

/// The US routes the two-market boot adds: the day's prints, the daily bars
/// and the session activity derived onto them.
const US_ROUTES: [(&str, &str, &str, i64, Freshness); 3] = [
    ("us-s1", "OHLCV.S1", "KIS_WS", 5 * MINUTE, Freshness::Event),
    ("us-d1", "OHLCV.D1", "KIS_WS", 5 * DAY, Freshness::Event),
    (
        "us-activity",
        SESSION_ACTIVITY,
        "KIS_WS",
        HOUR,
        Freshness::Event,
    ),
];

/// The US account of the two-market deployment, and its stated cash:
/// 15,000.00 USD, at cents.
const US_ACCOUNT: &str = "US-SHADOW-1";
const US_OPENING: i64 = 1_500_000;
const US_INSTRUMENT: &str = "US:AAPL";
/// A day the NYSE rule opens and the operator's US table states closed.
const US_CLOSED: &str = "2026-09-23";

/// The NYSE rule's open days of 2022–2026, but [`US_CLOSED`]: the US table an
/// operator states.
fn us_open_days() -> BTreeSet<NaiveDate> {
    let rule = UsRuleCalendar::nyse("nyse-shadow-config-v1").expect("NYSE rules");
    let mut open = BTreeSet::new();
    let mut cursor = date("2022-01-01");
    while cursor <= date("2026-12-31") {
        if rule.is_trading_day(cursor).expect("a verdict") && cursor != date(US_CLOSED) {
            open.insert(cursor);
        }
        cursor = cursor.succ_opt().expect("next day");
    }
    open
}

/// `date` at `h:m` EDT (UTC−4), ns.
fn edt(date: NaiveDate, h: u32, m: u32) -> i64 {
    FixedOffset::west_opt(4 * 3600)
        .expect("EDT")
        .with_ymd_and_hms(date.year(), date.month(), date.day(), h, m, 0)
        .single()
        .expect("an EDT instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

/// The venue session of a US trading day: its 16:00 EDT completion.
fn us_session(text: &str) -> VenueSession {
    VenueSession {
        market: MarketId::Us,
        date: date(text),
        end_ns: edt(date(text), 16, 0),
    }
}

/// The boot document, of `mode`.
fn boot_document(mode: ExecutionMode) -> BootDocument {
    boot_document_with(mode, None)
}

/// The boot document, of `mode`; with `us` open days, the two-market boot:
/// the US routes bound too, and the operator's US table.
fn boot_document_with(mode: ExecutionMode, us: Option<BTreeSet<NaiveDate>>) -> BootDocument {
    let route = |id: &str, primary: &str| {
        json!({
            "capability": id, "primary": primary, "fallback": [],
            "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
            "revision_policy": "append_revision",
            "unit": if id.starts_with("us-") { "USD" } else { "KRW" },
            "class": "NEW_ENTRY", "budget_priority": "REQUIRED_LIVE_TRUTH"
        })
    };
    let every: Vec<(&str, &str, &str, i64, Freshness)> = ROUTES
        .iter()
        .chain(if us.is_some() { &US_ROUTES[..] } else { &[] })
        .copied()
        .collect();
    let budget = json!({"req_per_sec": 100, "concurrent": 10, "daily_quota": 100000,
        "monthly_quota": 1000000, "monthly_cost_cap": {"raw": 0, "scale": 0},
        "cost_per_request": {"raw": 0, "scale": 0}});
    let row = json!({"auth": "KEYED", "hysteresis_n": 2, "requires_resync": true});
    let routes: Vec<Value> = every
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
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-shadow-config-v1".into(),
            start: date("2022-01-01"),
            end: date("2026-12-31"),
            open_days: open_days(),
        },
        us_revision: "nyse-shadow-config-v1".into(),
        us: us.map(|open_days| UsCalendarInput {
            revision: "nyse-shadow-config-v1".into(),
            start: date("2022-01-01"),
            end: date("2026-12-31"),
            open_days,
        }),
    };
    let bindings = every
        .iter()
        .map(
            |(route, capability, _, freshness_ns, freshness_clock)| CapabilityBinding {
                route: (*route).into(),
                capability: (*capability).into(),
                market: if route.starts_with("us-") {
                    MarketId::Us
                } else {
                    MarketId::Kr
                },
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
        bid_depth: None,
        ask_depth: None,
        ladder: None,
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

    /// Writes the two-market boot document over `us` open days; its path and
    /// digest.
    fn two_market_boot(&self, us: BTreeSet<NaiveDate>) -> (PathBuf, String) {
        let bytes = serde_json::to_vec(&boot_document_with(ExecutionMode::Shadow, Some(us)))
            .expect("boot bytes");
        let path = self
            .dir
            .0
            .join(format!("boot-two-{}.json", &digest(&bytes)[..12]));
        std::fs::write(&path, &bytes).expect("boot written");
        (path, digest(&bytes))
    }

    /// The complete document of one deployment trading KR and US: a KR and a
    /// US account, each with its own cash and schedule, a universe of both
    /// markets, a daily feed and history per market, one venue per market,
    /// over the two-market boot.
    fn two_markets(&self) -> Value {
        let (boot, sha256) = self.two_market_boot(us_open_days());
        let kr = self.document();
        let mut us_venue = kr["venue"].clone();
        us_venue["market"] = json!("US");
        let mut us_history = kr["runner"]["daily_history"].clone();
        us_history["market"] = json!("US");
        us_history["route"] = json!("us-d1");
        let mut document = with(
            &with(&kr, "/boot/path", json!(boot)),
            "/boot/sha256",
            json!(sha256),
        );
        document["accounts"]
            .as_array_mut()
            .expect("accounts")
            .push(json!({
                "market": "US", "account_id": US_ACCOUNT,
                "opening_cash": {"raw": US_OPENING, "scale": 2},
                "fee_schedule": "US-CASH-2026-04"
            }));
        document["instruments"]
            .as_array_mut()
            .expect("instruments")
            .push(json!({
                "instrument_id": US_INSTRUMENT,
                "venue_symbol": {"market": "US", "symbol": "AAPL",
                                 "valid_from_ns": 0, "valid_to_ns": null},
                "exchange": "NASD"
            }));
        document["runner"]["daily_feeds"]
            .as_array_mut()
            .expect("daily feeds")
            .push(json!({"market": "US", "route": "us-d1",
                         "provider": "KIS_WS", "ingest": "ROW"}));
        document["runner"]["daily_history"] =
            json!([kr["runner"]["daily_history"].clone(), us_history]);
        document["venue"] = json!([kr["venue"].clone(), us_venue]);
        document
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
            runner.trial.universe_snapshot.as_str(),
        ),
        (REALISTIC_FILL_RULE_ID, UNIVERSE),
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
    assert_eq!(venue.session(), [session("2026-09-22")]);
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
        (
            "/venue/market",
            json!("US"),
            "every account trades the market of a venue",
        ),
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
        ("/accounts/0/account_id", json!(" "), "account id is blank"),
        (
            "/accounts/0/market",
            json!("US"),
            "every account trades the market of a venue",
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
            "every venue symbol is of a venue's market",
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

/// A kill source that does not read (`RuntimeKillReader` on a locked or
/// missing runtime database).
struct Unreadable;

impl stock_host::execution::KillSource for Unreadable {
    fn kill(&self, _account_id: &str) -> stock_host::execution::KillRead {
        stock_host::execution::KillRead::Unreadable("golden lock".to_owned())
    }

    fn unreadable(&self) -> Option<String> {
        Some("golden lock".to_owned())
    }
}

// ── the gate preview's switch (lead 97 2026-10-11) ──────────────────────────

/// `runner.gate_preview_every_s` absent: the preview runs every 15 s, its own
/// reader of the book opened.
#[test]
fn the_gate_preview_runs_every_15_s_when_the_file_is_silent() {
    let deploy = Deploy::new();
    let config = deploy
        .load(&deploy.document())
        .expect("a complete config loads");
    assert_eq!(config.gate_preview_every_ns(), Some(15_000_000_000));
    let (every, _quotes) = config.gate_preview().expect("the book opens").expect("on");
    assert_eq!(every, 15_000_000_000);
    let sixty = deploy
        .load(&with(
            &deploy.document(),
            "/runner/gate_preview_every_s",
            json!(60),
        ))
        .expect("60 s loads");
    assert_eq!(sixty.gate_preview_every_ns(), Some(60_000_000_000));
}

/// `0` turns it off: no interval, no reader of the book opened.
#[test]
fn the_gate_preview_is_off_at_zero() {
    let deploy = Deploy::new();
    let config = deploy
        .load(&with(
            &deploy.document(),
            "/runner/gate_preview_every_s",
            json!(0),
        ))
        .expect("0 loads");
    assert_eq!(config.gate_preview_every_ns(), None);
    assert!(config.gate_preview().expect("nothing to open").is_none());
}

/// Outside `0..=3600` — a negative interval, over an hour, not an integer —
/// the file is refused.
#[test]
fn a_gate_preview_interval_out_of_range_is_refused() {
    let deploy = Deploy::new();
    for value in [json!(-1), json!(3_601), json!(1.5), json!("15")] {
        let shown = value.to_string();
        let refused = deploy
            .load(&with(
                &deploy.document(),
                "/runner/gate_preview_every_s",
                value,
            ))
            .expect_err(&shown);
        assert!(
            refused.to_string().contains("gate_preview_every_s")
                || refused.to_string().contains("invalid type"),
            "{shown}: {refused}"
        );
    }
}

/// safety-auditor 2026-10-11: the rollover's new venue reads the kill source
/// the one it replaces read — a source that does not read is said on the
/// first tick after the roll as on the tick before it.
#[test]
fn the_rollover_keeps_the_kill_source() {
    let deploy = Deploy::new();
    let config = deploy.load(&deploy.document()).expect("loads");
    let state = Temp::new();
    let opened = time(day(8, 0, 0));
    let mut execd = HostService::open(
        &state.0,
        ServiceKind::Execd,
        "shadow-config",
        opened,
        lease(),
        DAY,
    )
    .expect("execd opens");
    let mut venue = ShadowExecd::new(config, &execd, opened)
        .expect("the venue")
        .reading_kills(std::sync::Arc::new(Unreadable));
    let unread = |report: &stock_host::execution::driver::DriverReport| {
        report
            .faults
            .iter()
            .any(|fault| fault.starts_with("KILL_SOURCE_UNREADABLE"))
    };
    let report = venue.tick(&mut execd, opened).expect("a step");
    assert!(unread(&report), "{:?}", report.faults);
    let next = time(kst(date("2026-09-23"), 0, 0, 0));
    assert!(matches!(
        venue.roll(&execd, next).expect("roll"),
        Some(Rollover::Rolled { .. })
    ));
    let report = venue.tick(&mut execd, next).expect("a step after the roll");
    assert!(
        unread(&report),
        "the new venue reads the same source: {:?}",
        report.faults
    );
}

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
    assert_eq!(venue.session(), [session("2026-09-22")]);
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
    assert_eq!(venue.session(), [session("2026-09-23")]);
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
        [VenueSession {
            market: MarketId::Kr,
            date: own,
            end_ns: kst(own, 15, 30, 0),
        }],
        "a venue opens on the session of the oldest order still working"
    );
    assert_eq!(
        held.roll(world.execd(), at).expect("roll"),
        Some(Rollover::Held {
            session: held.session()[0],
            working_since_ns: submitted,
        })
    );
    assert_eq!(
        held.roll(world.execd(), retry).expect("roll"),
        None,
        "judged again only a reconcile interval later"
    );
}

/// Execd restates truth for what the runner says is near entry, held or
/// ordered — its HOT demand — and not for the whole universe: every
/// instrument is registered (fed, drivable) and none is in the reconcile
/// scope until the runner's `hot_demand.v1` names it. An instrument outside
/// the universe has no venue symbol and is left out. An unreadable document
/// is a fault the step reports while the last demand read is still followed,
/// and a document that names nothing empties the scope.
#[test]
fn execd_restates_truth_for_the_runners_hot_demand_only() {
    use stock_stream::hot_demand::{
        DemandReason, HotDemandDocument, HotDemandEntry, UnplacedDemand, hot_demand_path,
    };

    let deploy = Deploy::new();
    let config = deploy.load(&deploy.document()).expect("loads");
    let opened = day(9, 0, 5);
    let state = Temp::new();
    let mut runtime = HostService::open(
        &state.0,
        ServiceKind::Runtime,
        "shadow-config",
        time(opened),
        lease(),
        DAY,
    )
    .expect("the runtime opens");
    let mut execd = HostService::open(
        &state.0,
        ServiceKind::Execd,
        "shadow-config",
        time(opened),
        lease(),
        DAY,
    )
    .expect("execd opens");
    config
        .initialize_accounts(&mut runtime, time(opened))
        .expect("the account opens");
    let mut venue = ShadowExecd::new(config, &execd, time(opened))
        .expect("the venue")
        .following_demand(&state.0);
    let pair = (ACCOUNT.to_string(), INSTRUMENT.to_string());
    let truth = |at: i64| {
        Connection::open(state.0.join("execution.sqlite"))
            .expect("execution.sqlite")
            .query_row(
                "SELECT state='MATCHED' AND valid_until_ns >= ?3 FROM execution_truth \
                 WHERE account_id=?1 AND instrument_id=?2",
                rusqlite::params![ACCOUNT, INSTRUMENT, at],
                |r| r.get::<_, bool>(0),
            )
            .ok()
    };

    // Nothing stated yet: the universe is known, none of it in scope.
    let report = venue.tick(&mut execd, time(opened)).expect("a step");
    assert_eq!(venue.driver().watched().len(), 1, "registered");
    assert_eq!((report.reconcile_scope, report.reconciled.len()), (0, 0));
    assert_eq!(report.demand_fault, None, "no document is an empty demand");
    assert_eq!(truth(opened), None);

    // The runner names the instrument near entry, and one it cannot trade.
    let entry = |instrument: &str| HotDemandEntry {
        market: MarketId::Kr,
        instrument_id: instrument.to_string(),
        reason: DemandReason::EntryNearCandidate,
        strategy_id: Some(S04.to_string()),
        requested_at_ns: opened,
        priority: None,
        distance_bp: None,
        band: None,
        setup_rank: None,
        distance_atr_milli: None,
        proximity_cause: None,
        watch_source: None,
    };
    let at = opened + NS;
    HotDemandDocument::new(
        at,
        "stock-runtime:golden",
        vec![entry(INSTRUMENT), entry("KR:999999")],
        vec![UnplacedDemand {
            instrument_id: "KR:888888".to_string(),
            reason: DemandReason::EntryNearCandidate,
            why: "golden".to_string(),
        }],
    )
    .write(&state.0)
    .expect("the runner's document");
    let report = venue.tick(&mut execd, time(at)).expect("a step");
    assert_eq!(
        venue.driver().demand(),
        &BTreeSet::from([pair.clone()]),
        "the universe's instrument, on its market's account"
    );
    assert_eq!((report.reconcile_scope, report.reconciled.len()), (1, 1));
    assert_eq!(truth(at), Some(true));

    // Read at most once a second: a document within the second is not read.
    std::fs::write(hot_demand_path(&state.0), b"{ not a document").expect("corrupt");
    let report = venue.tick(&mut execd, time(at + NS / 2)).expect("a step");
    assert_eq!(report.demand_fault, None);
    // An unreadable one is a fault; the last demand is still followed.
    let later = at + 6 * NS;
    let report = venue.tick(&mut execd, time(later)).expect("a step");
    assert!(
        report
            .demand_fault
            .as_deref()
            .is_some_and(|fault| fault.starts_with("hot demand unreadable")),
        "{:?}",
        report.demand_fault
    );
    assert_eq!((report.reconcile_scope, report.reconciled.len()), (1, 1));

    // A document naming nothing: the pair leaves the scope, its truth lapses
    // at the end of its last answer's validity.
    let emptied = later + NS;
    HotDemandDocument::new(emptied, "stock-runtime:golden", Vec::new(), Vec::new())
        .write(&state.0)
        .expect("the runner's document");
    let report = venue.tick(&mut execd, time(emptied)).expect("a step");
    assert_eq!((report.reconcile_scope, report.demand_fault), (0, None));
    let lapsed = later + RECONCILE_VALIDITY_NS + 1;
    let report = venue.tick(&mut execd, time(lapsed)).expect("a step");
    assert_eq!((report.reconcile_scope, report.reconciled.len()), (0, 0));
    assert_eq!(truth(lapsed), Some(false), "no new risk on it");
    assert!(!execd.snapshot().fenced);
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

/// The runtime side exactly as `stock-runtime --shadow-config` builds it —
/// the config's accounts opened, `Runner::boot` over its `RunnerConfig` (the
/// lake feed, the daily feed, the lake daily backfill, the weekly roll-up and
/// the session activity, the discovery planner, the lake's book) — runs the
/// day: the daily bars, the prints, the session close and the tick after it, which
/// takes nothing. No run is sealed and no trial registered (runtime generation 29).
/// Everything asserted is left in `target/tmp/shadow_config/runtime_session.json`.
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
        ("after", day(15, 40, 0)),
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
            ("after", 0),
        ],
        "the month's daily bars, the prints as they became due, the session close"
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
/// five prints are read once each under `tail:KR`, each tick taking
/// the ones that became due.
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
    let mut tailed = 0;
    for (name, at) in [
        ("daily", day(9, 0, 1)),
        ("prints", day(9, 2, 0)),
        ("later-prints", day(9, 20, 3)),
        ("close", day(15, 30, 0)),
        ("after", day(15, 40, 0)),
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
        tailed += report
            .applied
            .iter()
            .filter(|(source, _, _)| source == "tail:KR")
            .count();
    }
    assert_eq!(
        inputs,
        [
            ("daily", september().len()),
            ("prints", 2),
            ("later-prints", 3),
            ("close", 1),
            ("after", 0),
        ],
        "the prints as they became due, as the replay of the partition gives them"
    );

    assert_eq!(tailed, 5, "the five prints, each once, under the tail");
}

// ── one deployment, two markets ─────────────────────────────────────────────

/// One config runs KR and US together, each market on its own account, cash,
/// fee schedule, calendar and venue (`STRATEGY.md` §1: the two accounts are
/// independent books): the runtime opens 20,000,000 KRW and 15,000.00 USD
/// apart, each venue books only its market's account, every account is
/// watched on its own market's instruments, and each venue answers for its
/// own market's session — KR in Seoul time, US in New York time on the
/// operator's table — rolling apart, one market per call.
#[test]
fn one_config_runs_kr_and_us_each_on_its_own_account_calendar_and_venue() {
    let deploy = Deploy::new();
    let config = deploy
        .load(&deploy.two_markets())
        .expect("KR and US load together");
    assert_eq!(config.markets(), [MarketId::Kr, MarketId::Us]);
    let now = time(day(8, 50, 0));
    let runner = config
        .runner_config(RELEASE, now)
        .expect("the runner's config");
    let kr = AccountKey::new(ACCOUNT, MarketId::Kr).expect("key");
    let us = AccountKey::new(US_ACCOUNT, MarketId::Us).expect("key");
    assert_eq!(
        runner
            .accounts
            .iter()
            .map(|account| (account.key.clone(), account.fees.clone()))
            .collect::<Vec<_>>(),
        [
            (
                kr.clone(),
                FeeSchedule::Kr(KrCostModel::default_2026().expect("KR fees"))
            ),
            (
                us.clone(),
                FeeSchedule::Us(UsCostModel::default_2026().expect("US fees"))
            ),
        ],
        "each account on its own market's schedule"
    );
    assert!(runner.daily.is_some(), "both markets' daily backfills");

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
        .expect("both accounts open");
    assert_eq!(
        runtime.capital_view(&kr, now).expect("KR").opening,
        money(OPENING)
    );
    assert_eq!(
        runtime.capital_view(&us, now).expect("US").opening,
        Money::new(US_OPENING, 2).expect("usd")
    );

    let mut venue = ShadowExecd::new(config.clone(), &execd, now).expect("execd's side");
    let books = |venue: &ShadowExecd| {
        let driver = venue.driver();
        let cash = |market, account: &str| {
            driver
                .venue_of(market)
                .expect("a venue per market")
                .account(account)
                .map(|book| book.snapshot().cash_available())
                .ok()
        };
        (
            cash(MarketId::Kr, ACCOUNT),
            cash(MarketId::Us, US_ACCOUNT),
            cash(MarketId::Kr, US_ACCOUNT),
            cash(MarketId::Us, ACCOUNT),
        )
    };
    let independent = (
        Some(money(OPENING)),
        Some(Money::new(US_OPENING, 2).expect("usd")),
        None,
        None,
    );
    assert_eq!(
        books(&venue),
        independent,
        "each venue books its own market's account and knows no other"
    );
    assert_eq!(venue.driver().markets(), [MarketId::Kr, MarketId::Us]);
    assert_eq!(
        venue
            .driver()
            .watched()
            .into_iter()
            .map(|(account, instrument)| (account, instrument.as_str().to_owned()))
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([
            (ACCOUNT.to_string(), INSTRUMENT.to_string()),
            (US_ACCOUNT.to_string(), US_INSTRUMENT.to_string()),
        ]),
        "every account on its own market's instruments only"
    );
    // 08:50 KST is 19:50 EDT the evening before: the US venue still answers
    // for Monday's session, over at 16:00 New York time.
    assert_eq!(
        venue.session(),
        [session("2026-09-22"), us_session("2026-09-21")]
    );

    // Seoul's midnight rolls KR; New York is still on Tuesday morning, a
    // later date than its venue's Monday — rolled at the next call.
    let seoul_midnight = time(kst(date("2026-09-23"), 0, 0, 0));
    assert_eq!(
        venue.roll(&execd, seoul_midnight).expect("roll"),
        Some(Rollover::Rolled {
            from: session("2026-09-22"),
            to: session("2026-09-23"),
        })
    );
    assert_eq!(
        venue.roll(&execd, seoul_midnight).expect("roll"),
        Some(Rollover::Rolled {
            from: us_session("2026-09-21"),
            to: us_session("2026-09-22"),
        })
    );
    assert_eq!(venue.roll(&execd, seoul_midnight).expect("roll"), None);
    // New York's midnight rolls US only — past Wednesday, which the
    // operator's US table closes, to Thursday. KR stays on its Wednesday.
    let new_york_midnight = time(edt(date("2026-09-23"), 0, 0));
    assert_eq!(
        venue.roll(&execd, new_york_midnight).expect("roll"),
        Some(Rollover::Rolled {
            from: us_session("2026-09-22"),
            to: us_session("2026-09-24"),
        })
    );
    assert_eq!(venue.roll(&execd, new_york_midnight).expect("roll"), None);
    assert_eq!(
        venue.session(),
        [session("2026-09-23"), us_session("2026-09-24")]
    );
    assert_eq!(
        books(&venue),
        independent,
        "a rollover keeps both books apart"
    );
}

/// The two-market document keeps every per-market rule: one venue, one
/// account, one daily history per market; every account's market has a venue
/// and every venue's market an account; a US instrument names its exchange,
/// a KR one none; a US venue's routing and a US account's schedule are
/// checked like KR's; and the operator's US table may close a day the NYSE
/// rule opens, never open one it closes.
#[test]
fn the_two_market_config_keeps_every_per_market_rule() {
    let deploy = Deploy::new();
    let complete = deploy.two_markets();
    deploy.load(&complete).expect("the complete document loads");
    let kr_account = complete["accounts"][0].clone();
    let kr_venue = complete["venue"][0].clone();
    let cases: Vec<(Value, &str)> = vec![
        (
            with(&complete, "/venue/1/market", json!("KR")),
            "one venue per market",
        ),
        (
            with(&complete, "/venue", json!([])),
            "venue must name at least one venue",
        ),
        (
            with(&complete, "/venue", json!([kr_venue])),
            "every account trades the market of a venue",
        ),
        (
            with(&complete, "/accounts", json!([kr_account])),
            "a venue whose market has no Shadow account names its fee_schedule",
        ),
        (
            with(&complete, "/accounts/1/market", json!("KR")),
            "one account per market",
        ),
        (
            with(&complete, "/accounts/1/account_id", json!(ACCOUNT)),
            "an account id is declared twice",
        ),
        (
            with(
                &complete,
                "/accounts/1/fee_schedule",
                json!("KR-CASH-2026-01"),
            ),
            "fee_schedule names no schedule",
        ),
        (
            without(&complete, "/instruments/1/exchange"),
            "a US instrument names the exchange its orders route to",
        ),
        (
            with(&complete, "/instruments/0/exchange", json!("NASD")),
            "only a US instrument names an exchange",
        ),
        (
            with(&complete, "/instruments/1/exchange", json!("LSE")),
            "unknown variant",
        ),
        (
            with(&complete, "/venue/1/routing/cano", json!(" ")),
            "venue.routing must name the shadow book",
        ),
        (
            with(&complete, "/venue/1/routing/extra", json!(1)),
            "unknown field `extra`",
        ),
        (
            without(&complete, "/venue/1/lot_size"),
            "missing field `lot_size`",
        ),
        (
            with(&complete, "/runner/daily_history/1/market", json!("KR")),
            "one daily_history per market",
        ),
        (
            with(&complete, "/runner/daily_history/1/route", json!("kr-d1")),
            "daily_history's route binds no OHLCV.D1 of its market",
        ),
    ];
    for (document, reason) in cases {
        match deploy.load(&document) {
            Err(error) => assert!(error.to_string().contains(reason), "{reason}: {error}"),
            Ok(_) => panic!("{reason}: accepted"),
        }
    }

    // The operator's US table: Thanksgiving is closed by the rule.
    let mut opened = us_open_days();
    opened.insert(date("2026-11-26"));
    let (boot, sha256) = deploy.two_market_boot(opened);
    let refused = deploy
        .load(&with(
            &with(&complete, "/boot/path", json!(boot)),
            "/boot/sha256",
            json!(sha256),
        ))
        .expect_err("a US table that opens a NYSE holiday is refused");
    assert!(
        refused.to_string().contains("the NYSE rule has no session"),
        "{refused}"
    );
}

/// September's NYSE sessions before 2026-09-22 of the US instrument, each
/// labelled at its 09:30 EDT open and received at 16:05 EDT, at cents.
fn us_september() -> Vec<BarRow> {
    us_open_days()
        .range(date("2026-09-01")..date("2026-09-22"))
        .map(|session| {
            let received = edt(*session, 16, 5);
            BarRow {
                instrument_id: US_INSTRUMENT.to_string(),
                market: "US".to_string(),
                ts_ns: edt(*session, 9, 30),
                open: 15_000,
                high: 15_050,
                low: 14_950,
                close: 15_000,
                price_scale: 2,
                volume: DAILY_VOLUME,
                turnover: None,
                pit_available_at_ns: received,
                quality: "HEALTHY".to_string(),
                source_id: "us_daily".to_string(),
                revision: 0,
                ingested_at_ns: Some(received + NS),
            }
        })
        .collect()
}

/// The runtime of the two-market config runs each market on its own session
/// clock: a first boot backfills each market's daily history through the
/// last session before its own market-local date, as knowable at the boot —
/// KR's Monday bar, received Monday 16:05 KST, is history the boot holds;
/// New York's date is still Monday, so its history ends Friday — and each
/// market's daily bars arrive through its own daily feed at the first tick,
/// under its own source (`daily:KR`, `daily:US`). No decision run is opened
/// (runtime generation 29).
#[test]
fn the_runtime_runs_kr_and_us_on_their_own_session_clocks() {
    let deploy = Deploy::new();
    LakeWriter::new(deploy.lake.0.clone(), "shadow-config-golden-us")
        .commit(&CommitUnit {
            partition: "market=US/tf=D1/period=2026-09".to_string(),
            rows: us_september(),
            source_revisions: Vec::new(),
        })
        .expect("the US month committed");
    let config = deploy
        .load(&deploy.two_markets())
        .expect("KR and US load together");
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
        .expect("both accounts open");
    let mut runner = Runner::boot(
        &mut runtime,
        config
            .runner_config(RELEASE, boot_at)
            .expect("the runner's config"),
        boot_at,
    )
    .expect("the runner boots on both markets");
    let latest = |runner: &Runner| {
        let day = |instrument: &str| {
            runner
                .bars()
                .latest_completed(instrument, Timeframe::D1)
                .map(|bar| bar.provenance.occurred_at_ns)
        };
        (day(INSTRUMENT), day(US_INSTRUMENT))
    };
    assert_eq!(
        latest(&runner),
        (
            Some(kst(date("2026-09-21"), 15, 30, 0)),
            Some(edt(date("2026-09-18"), 16, 0)),
        ),
        "each market's history ends at the last session before its own date, as \
         knowable at the first boot"
    );

    let mut clock = Script(boot_at);
    for (name, at) in [
        ("kr-open", day(9, 0, 1)),
        ("kr-close", day(15, 30, 0)),
        ("before-us-open", kst(date("2026-09-22"), 22, 29, 0)),
        ("us-open", kst(date("2026-09-22"), 22, 31, 0)),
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
        if name == "kr-open" {
            let sources: BTreeSet<&str> = report
                .applied
                .iter()
                .map(|(source, _, _)| source.as_str())
                .filter(|source| source.starts_with("daily:"))
                .collect();
            assert_eq!(
                sources,
                BTreeSet::from(["daily:KR", "daily:US"]),
                "each market's daily bars under its own source"
            );
            assert_eq!(
                latest(&runner),
                (
                    Some(kst(date("2026-09-21"), 15, 30, 0)),
                    Some(edt(date("2026-09-21"), 16, 0)),
                ),
                "each market's Monday bar, from its own daily feed"
            );
        }
    }
    assert!(!runtime.snapshot().fenced);
}

// ── paper venues ────────────────────────────────────────────────────────────

#[path = "support/paper.rs"]
mod paper;

use stock_host::shadow_config::{
    KisPaperOpener, PAPER_DUPLICATE_ACCOUNT, PAPER_ENV_FORBIDDEN_KEY, PAPER_ENV_INVALID,
    PAPER_ENV_MISSING, PAPER_ISOLATION_REQUIRED, PAPER_ORDER_FEATURE_ABSENT, PAPER_ORDER_LINKED,
    PAPER_STATUS_FILE, PAPER_STATUS_SCHEMA, PaperBrokerOpener, PaperIo, PaperOpenRefused,
    PaperStatusFile, PaperVenueDecl, PaperVenueLog, RefusingPaperOpener, paper_account_fingerprint,
};

const PAPER_ACCOUNT: &str = "KR-PAPER-1";

impl Deploy {
    /// One `paper` entry for `account`, its env file `env` below the
    /// deployment directory (never read: the goldens' opener is scripted).
    fn paper_entry(&self, account: &str, env: &str) -> Value {
        json!({
            "account_id": account, "venue": "KIS_PAPER", "market": "KR", "money_scale": 0,
            "env_file": self.dir.0.join(env), "token_cache_dir": null,
            "approved_by": "owner", "contest": "hantoo_mtb_2026",
            "contest_lake_root": self.lake.0,
            "cost_schedule": "KR-KIS-PAPER-CONTEST-2026",
            "cost_effective_from": "2026-10-12",
            "submit_wait_ms": 1_000, "refresh_every_ms": 5_000,
            "cash_max_age_ms": 30_000, "cash_validity_ms": 60_000,
            "unknown_escalate_after_ms": 600_000, "notice_backoff_ms": 5_000,
            "buying_power_probe": ["005930", 70_000]
        })
    }

    /// The complete document with one paper account.
    fn with_paper(&self) -> Value {
        with(
            &self.document(),
            "/paper",
            json!([self.paper_entry(PAPER_ACCOUNT, "paper-a.env")]),
        )
    }
}

/// A scripted opener: every account on the goldens' scripted broker, its
/// broker account the one `fingerprints` names (else its own), or the
/// refusal `refusals` names.
#[derive(Default)]
struct ScriptOpener {
    io: paper::FakeIo,
    fingerprints: BTreeMap<String, String>,
    refusals: BTreeMap<String, PaperOpenRefused>,
    /// Refusals of `open` itself (identified, then not opened).
    open_refusals: BTreeMap<String, PaperOpenRefused>,
    identified: Vec<String>,
    opened: Vec<String>,
    released: Vec<String>,
}

impl PaperBrokerOpener for ScriptOpener {
    fn identify(
        &mut self,
        declared: &PaperVenueDecl,
    ) -> std::result::Result<String, PaperOpenRefused> {
        self.identified.push(declared.account_id.clone());
        if let Some(refused) = self.refusals.get(&declared.account_id) {
            return Err(refused.clone());
        }
        Ok(self
            .fingerprints
            .get(&declared.account_id)
            .cloned()
            .unwrap_or_else(|| paper_account_fingerprint(&declared.account_id, "01")))
    }

    fn open(
        &mut self,
        declared: &PaperVenueDecl,
    ) -> std::result::Result<PaperIo, PaperOpenRefused> {
        self.opened.push(declared.account_id.clone());
        if let Some(refused) = self.open_refusals.get(&declared.account_id) {
            return Err(refused.clone());
        }
        Ok(PaperIo {
            io: Box::new(self.io.clone()),
            submit_enabled: false,
        })
    }

    fn release(&mut self, declared: &PaperVenueDecl) {
        self.released.push(declared.account_id.clone());
    }
}

/// The `paper` list is validated from the document alone, in any process
/// that loads it: absent is none (the Shadow deployment), every key of an
/// entry is required — the two optional values as an explicit `null` — and
/// every value out of contract is refused.
#[test]
fn a_paper_list_is_validated_from_the_document_alone() {
    let deploy = Deploy::new();
    let shadow = deploy.load(&deploy.document()).expect("Shadow only");
    assert!(shadow.paper_venues().is_empty());
    let document = deploy.with_paper();
    let config = deploy.load(&document).expect("a paper account loads");
    let [declared] = config.paper_venues() else {
        panic!("one paper account")
    };
    assert_eq!(declared.account_id, PAPER_ACCOUNT);
    assert_eq!(
        declared.buying_power_probe,
        Some(("005930".to_string(), 70_000))
    );
    for key in ["/paper/0/buying_power_probe", "/paper/0/token_cache_dir"] {
        assert!(
            deploy.load(&without(&document, key)).is_err(),
            "{key} omitted"
        );
        deploy
            .load(&with(&document, key, Value::Null))
            .unwrap_or_else(|error| panic!("{key} null: {error}"));
    }
    for key in [
        "/paper/0/contest_lake_root",
        "/paper/0/cost_schedule",
        "/paper/0/env_file",
    ] {
        assert!(deploy.load(&without(&document, key)).is_err(), "{key}");
    }
    let refused = [
        ("/paper/0/venue", json!("KIS_LIVE")),
        ("/paper/0/market", json!("US")),
        ("/paper/0/account_id", json!(ACCOUNT)),
        ("/paper/0/account_id", json!(" KR-PAPER-1")),
        ("/paper/0/approved_by", json!(" ")),
        ("/paper/0/contest", json!("another_contest")),
        ("/paper/0/cost_schedule", json!("KR-CASH-2026-01")),
        ("/paper/0/cost_effective_from", json!("2026/10/12")),
        ("/paper/0/env_file", json!("paper-a.env")),
        ("/paper/0/token_cache_dir", json!("relative/cache")),
        ("/paper/0/contest_lake_root", json!("lake")),
        ("/paper/0/submit_wait_ms", json!(0)),
        ("/paper/0/cash_validity_ms", json!(0)),
        ("/paper/0/buying_power_probe", json!(["5930", 70_000])),
        ("/paper/0/buying_power_probe", json!(["005930", 0])),
        ("/paper/0/surprise", json!(1)),
    ];
    for (key, value) in refused {
        assert!(
            deploy.load(&with(&document, key, value.clone())).is_err(),
            "{key} = {value}"
        );
    }
    // Two labels of one env file, and one label twice.
    let mut twice = document.clone();
    twice["paper"]
        .as_array_mut()
        .expect("paper")
        .push(deploy.paper_entry("KR-PAPER-2", "paper-a.env"));
    assert!(deploy.load(&twice).is_err(), "one env file, two accounts");
    let mut again = document.clone();
    again["paper"]
        .as_array_mut()
        .expect("paper")
        .push(deploy.paper_entry(PAPER_ACCOUNT, "paper-b.env"));
    assert!(deploy.load(&again).is_err(), "one label twice");
}

/// Execd opens every declared paper venue and hands it to the driver: the
/// paper account trades the market's instruments beside the Shadow account,
/// reports its own readiness (here: the contest list, absent from the lake,
/// holds its new risk `NOT_READY`), and a rollover hands the same venue —
/// never reopened — to the new session's driver. A config declaring paper is
/// refused by `ShadowExecd::new`, and a Shadow-only config never asks the
/// opener.
#[test]
fn execd_opens_the_declared_paper_venues_and_keeps_them_across_a_rollover() {
    let deploy = Deploy::new();
    let config = deploy.load(&deploy.with_paper()).expect("loads");
    let state = Temp::new();
    let opened = time(day(8, 0, 0));
    let mut execd = HostService::open(
        &state.0,
        ServiceKind::Execd,
        "shadow-config",
        opened,
        lease(),
        DAY,
    )
    .expect("execd opens");
    let refused = ShadowExecd::new(config.clone(), &execd, opened)
        .err()
        .expect("a declared paper venue is never left out");
    assert!(
        refused.to_string().contains("ShadowExecd::open"),
        "{refused}"
    );

    let mut opener = ScriptOpener::default();
    opener.io.healthy(opened.unix_ns, 50_000_000, 0);
    let mut venue =
        ShadowExecd::open(config, &execd, opened, &mut opener).expect("execd with paper");
    assert_eq!(opener.opened, [PAPER_ACCOUNT]);
    let instrument = InstrumentId::new(INSTRUMENT).expect("id");
    assert_eq!(
        venue.driver().watched(),
        [
            (ACCOUNT.to_string(), instrument.clone()),
            (PAPER_ACCOUNT.to_string(), instrument.clone()),
        ],
        "the paper account trades its market's universe beside the Shadow account"
    );
    let status = venue.paper_status(opened);
    let [paper] = status.as_slice() else {
        panic!("one paper venue: {status:?}")
    };
    assert_eq!(
        (paper.account_id.as_str(), paper.venue),
        (PAPER_ACCOUNT, "KIS_PAPER")
    );
    assert!(!paper.new_risk_ready);
    assert!(
        paper
            .degraded
            .iter()
            .any(|reason| reason.contains("contest list NOT_READY")),
        "{paper:?}"
    );
    let mut log = PaperVenueLog::new();
    let lines = log.step(&status, opened).expect("lines");
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].contains("\"event\":\"PAPER_VENUE_STATUS\""),
        "{}",
        lines[0]
    );
    assert!(lines[0].contains(PAPER_ACCOUNT));
    assert!(
        log.step(&status, opened).expect("lines").is_empty(),
        "on change only"
    );

    // A step with the paper venue in place.
    venue
        .tick(&mut execd, time(day(8, 0, 1)))
        .expect("a step with the paper venue");

    let next = time(kst(date("2026-09-23"), 0, 0, 0));
    assert_eq!(
        venue.roll(&execd, next).expect("roll"),
        Some(Rollover::Rolled {
            from: session("2026-09-22"),
            to: session("2026-09-23"),
        })
    );
    assert_eq!(
        opener.opened,
        [PAPER_ACCOUNT],
        "the venue moves, never reopened"
    );
    assert_eq!(venue.paper_status(next).len(), 1);
    assert!(
        venue
            .driver()
            .watched()
            .contains(&(PAPER_ACCOUNT.to_string(), instrument)),
        "the paper pairs move with it"
    );

    // Shadow only: the opener is never asked.
    let mut unused = ScriptOpener::default();
    let shadow = ShadowExecd::open(
        deploy.load(&deploy.document()).expect("loads"),
        &execd,
        next,
        &mut unused,
    )
    .expect("Shadow only");
    assert!(unused.identified.is_empty() && unused.opened.is_empty());
    assert!(shadow.paper_status(next).is_empty());
}

/// One broker account declared under two labels disables both before any
/// broker service starts — each label's receipts would be the other's
/// candidates when an ambiguous send is matched — and Shadow opens: the
/// refusal names the labels, never the account number, and what was read to
/// identify them is released.
#[test]
fn one_broker_account_under_two_labels_disables_both_and_shadow_opens() {
    let deploy = Deploy::new();
    let mut document = deploy.with_paper();
    document["paper"]
        .as_array_mut()
        .expect("paper")
        .push(deploy.paper_entry("KR-PAPER-2", "paper-b.env"));
    let config = deploy.load(&document).expect("two labels, two env files");
    let state = Temp::new();
    let now = time(day(8, 0, 0));
    let execd = HostService::open(
        &state.0,
        ServiceKind::Execd,
        "shadow-config",
        now,
        lease(),
        DAY,
    )
    .expect("execd opens");
    let same = paper_account_fingerprint(paper::PAPER_CANO, "01");
    let mut opener = ScriptOpener {
        fingerprints: BTreeMap::from([
            (PAPER_ACCOUNT.to_string(), same.clone()),
            ("KR-PAPER-2".to_string(), same),
        ]),
        ..ScriptOpener::default()
    };
    let venue = ShadowExecd::open(config, &execd, now, &mut opener).expect("Shadow opens");
    assert!(opener.opened.is_empty(), "no broker service started");
    assert_eq!(opener.released, [PAPER_ACCOUNT, "KR-PAPER-2"]);
    assert!(!venue.paper_opened());
    let instrument = InstrumentId::new(INSTRUMENT).expect("id");
    assert_eq!(
        venue.driver().watched(),
        [(ACCOUNT.to_string(), instrument)],
        "the Shadow account alone"
    );
    let status = venue.paper_status(now);
    assert_eq!(status.len(), 2, "{status:?}");
    for paper in &status {
        assert_eq!(
            (paper.state, paper.reason_code),
            ("DISABLED", Some(PAPER_DUPLICATE_ACCOUNT)),
            "{paper:?}"
        );
        let text = paper.degraded.join(" ");
        assert!(
            text.contains(PAPER_ACCOUNT) && text.contains("KR-PAPER-2"),
            "{text}"
        );
        assert!(!text.contains(paper::PAPER_CANO), "{text}");
        assert!(!paper.order_capability && !paper.new_risk_ready);
    }
    assert_ne!(
        paper_account_fingerprint(paper::PAPER_CANO, "01"),
        paper_account_fingerprint(paper::PAPER_CANO, "02"),
        "the product code is part of the account"
    );
}

/// A declared paper venue execd cannot open — its env file missing, holding
/// a forbidden key, malformed; the deployment without the isolated service
/// identity; a build without the order sender — is `DISABLED` with its code,
/// and only it: Shadow opens and steps, another declared venue opens, the
/// `PAPER_VENUE_STATUS` line and the status file say so.
#[test]
fn a_paper_venue_that_cannot_open_is_disabled_and_shadow_opens() {
    let deploy = Deploy::new();
    let mut document = deploy.with_paper();
    document["paper"]
        .as_array_mut()
        .expect("paper")
        .push(deploy.paper_entry("KR-PAPER-2", "paper-b.env"));
    let config = deploy.load(&document).expect("two paper accounts");
    let state = Temp::new();
    let now = time(day(8, 0, 0));
    let mut execd = HostService::open(
        &state.0,
        ServiceKind::Execd,
        "shadow-config",
        now,
        lease(),
        DAY,
    )
    .expect("execd opens");
    let instrument = InstrumentId::new(INSTRUMENT).expect("id");

    for code in [
        PAPER_ENV_MISSING,
        PAPER_ENV_FORBIDDEN_KEY,
        PAPER_ENV_INVALID,
        PAPER_ISOLATION_REQUIRED,
        PAPER_ORDER_FEATURE_ABSENT,
    ] {
        let mut opener = ScriptOpener {
            refusals: BTreeMap::from([(
                PAPER_ACCOUNT.to_string(),
                PaperOpenRefused::new(code, "paper-a.env"),
            )]),
            ..ScriptOpener::default()
        };
        opener.io.healthy(now.unix_ns, 50_000_000, 0);
        let mut venue = ShadowExecd::open(config.clone(), &execd, now, &mut opener)
            .unwrap_or_else(|error| panic!("{code}: Shadow opens: {error}"));
        assert_eq!(opener.opened, ["KR-PAPER-2"], "{code}: the other one opens");
        assert!(venue.paper_opened());
        assert!(
            venue
                .driver()
                .watched()
                .contains(&(ACCOUNT.to_string(), instrument.clone())),
            "{code}"
        );
        assert!(
            !venue
                .driver()
                .watched()
                .contains(&(PAPER_ACCOUNT.to_string(), instrument.clone())),
            "{code}: a disabled account is never registered"
        );
        let status = venue.paper_status(now);
        let ids: Vec<&str> = status.iter().map(|s| s.account_id.as_str()).collect();
        assert_eq!(ids, [PAPER_ACCOUNT, "KR-PAPER-2"], "account order");
        assert_eq!(
            (status[0].state, status[0].reason_code),
            ("DISABLED", Some(code))
        );
        assert_eq!((status[1].state, status[1].reason_code), ("ENABLED", None));
        venue
            .tick(&mut execd, time(day(8, 0, 1)))
            .unwrap_or_else(|error| panic!("{code}: a step: {error}"));

        let lines = PaperVenueLog::new().step(&status, now).expect("lines");
        assert!(
            lines[0].contains("\"state\":\"DISABLED\"")
                && lines[0].contains(&format!("\"reason_code\":\"{code}\"")),
            "{}",
            lines[0]
        );
        let dir = Temp::new();
        let mut file = PaperStatusFile::new(&dir.0, true);
        assert_eq!(file.step(&status, now), None, "due at boot, written");
        let written: Value =
            serde_json::from_slice(&std::fs::read(dir.0.join(PAPER_STATUS_FILE)).expect("file"))
                .expect("json");
        assert_eq!(written["schema"], PAPER_STATUS_SCHEMA);
        assert_eq!(written["venues"][0]["reason_code"], code);
        assert_eq!(written["venues"][1]["state"], "ENABLED");
    }

    // The process's own refusals read nothing.
    for code in [PAPER_ISOLATION_REQUIRED, PAPER_ORDER_FEATURE_ABSENT] {
        let mut refusing = RefusingPaperOpener(PaperOpenRefused::new(code, "by the process"));
        let venue =
            ShadowExecd::open(config.clone(), &execd, now, &mut refusing).expect("Shadow opens");
        assert!(!venue.paper_opened());
        assert!(
            venue
                .paper_status(now)
                .iter()
                .all(|status| status.reason_code == Some(code))
        );
    }
}

/// FIX-1025 B1(a): a broker read that restates the same account — new instants
/// (the cash's, the balance's, the two reads' and the orders read's —
/// DESK-1101 P3-5), holdings priced anew — rewrites the status file and writes
/// no `PAPER_VENUE_STATUS` line; a change of what the status says (readiness, a
/// reason, the cash, the shares held, a read that did not answer) writes one.
#[test]
fn a_paper_status_line_is_written_on_a_change_and_the_file_at_every_read() {
    let cash = |at: i64, orderable: i64, price: &str, qty: u64| {
        let mut observation = stock_host::execution::BrokerCashObservation {
            account_id: PAPER_ACCOUNT.to_string(),
            market: MarketId::Kr,
            venue: "KIS_PAPER".to_string(),
            orderable_cash: Some(money(orderable)),
            deposit: Some(money(orderable)),
            as_of_ns: Some(at),
            observed_at_ns: at,
            valid_until_ns: at + 60_000_000_000,
            source_tr: "VTTC8908R".to_string(),
            quality: stock_domain::quality::Quality::Healthy,
            daily_new_risk_sent: None,
            reason: None,
            balance: None,
            reads: Some(stock_host::execution::BrokerReadStatus {
                balance_at_ns: Some(at),
                orders_at_ns: Some(at - 3_000_000_000),
                ok: true,
                fresh_until_ns: Some(at + 27_000_000_000),
            }),
        };
        observation.balance = Some(
            serde_json::from_value(json!({
                "source_tr": "VTTC8434R", "as_of_ns": at, "held_instruments": 1,
                "holdings": [{"symbol": "005930", "qty": qty, "avg_price": "70000",
                              "price": price, "eval_amount": price, "pnl": price}],
                "orders_read": {"as_of_ns": at - 3_000_000_000, "filled": []},
            }))
            .expect("balance facts"),
        );
        observation
    };
    let status = |at: i64, ready: bool, orderable: i64, price: &str, qty: u64| {
        let mut status = stock_host::execution::kis_venue::PaperVenueStatus::disabled(
            PAPER_ACCOUNT,
            PAPER_ENV_MISSING,
            "env",
        );
        status.new_risk_ready = ready;
        status.broker_cash = Some(cash(at, orderable, price, qty));
        vec![status]
    };
    let (t0, t1, t2) = (day(9, 0, 0), day(9, 0, 5), day(9, 0, 10));
    let dir = Temp::new();
    let path = dir.0.join(PAPER_STATUS_FILE);
    let mut log = PaperVenueLog::new();
    let mut file = PaperStatusFile::new(&dir.0, true);
    let produced = |path: &Path| -> i64 {
        let written: Value =
            serde_json::from_slice(&std::fs::read(path).expect("file")).expect("json");
        written["produced_at_ns"].as_i64().expect("produced_at_ns")
    };

    let first = status(t0, true, 1_000_000, "71000", 10);
    assert_eq!(
        log.step(&first, time(t0)).expect("lines").len(),
        1,
        "first status: a line"
    );
    assert_eq!(file.step(&first, time(t0)), None);
    assert_eq!(produced(&path), t0);
    assert_eq!(file.step(&first, time(t0 + 50_000_000)), None);
    assert_eq!(produced(&path), t0, "the same status: not written again");

    // The next read: new instants, the holding priced anew.
    let read = status(t1, true, 1_000_000, "71500", 10);
    assert!(
        log.step(&read, time(t1)).expect("lines").is_empty(),
        "no line for a read"
    );
    assert_eq!(file.step(&read, time(t1)), None);
    assert_eq!(produced(&path), t1, "the file is rewritten at every read");

    // What the status says changes: each is a line.
    let mut unanswered = status(t2, true, 900_000, "71500", 11);
    if let Some(reads) = unanswered[0]
        .broker_cash
        .as_mut()
        .and_then(|cash| cash.reads.as_mut())
    {
        reads.ok = false;
    }
    let mut unread = unanswered.clone();
    if let Some(reads) = unread[0]
        .broker_cash
        .as_mut()
        .and_then(|cash| cash.reads.as_mut())
    {
        reads.orders_at_ns = None;
        reads.fresh_until_ns = None;
    }
    for changed in [
        status(t2, false, 1_000_000, "71500", 10),
        status(t2, true, 900_000, "71500", 10),
        status(t2, true, 900_000, "71500", 11),
        unanswered,
        unread,
    ] {
        assert_eq!(
            log.step(&changed, time(t2)).expect("lines").len(),
            1,
            "{changed:?}"
        );
    }
}

/// OVERHAUL-1103 item 5 (P3-5, 11-03 `stack.log` 22 MB/h): a reason's age in milliseconds is
/// no change of what the status says — the STALE reads' sentence moved at every step — and a
/// line whose holdings (shares, average) are the account's last line's leaves them out and says
/// how many (`holdings_as_before`); a readiness that flips writes its line, a holding that moves
/// is stated whole.
#[test]
fn a_paper_status_line_reads_no_age_and_restates_no_unchanged_holding() {
    let status = |ready: bool, ages: (i64, i64), qty: u64, price: &str| {
        let mut status = stock_host::execution::kis_venue::PaperVenueStatus::disabled(
            PAPER_ACCOUNT,
            PAPER_ENV_MISSING,
            "env",
        );
        status.new_risk_ready = ready;
        status.degraded = if ready {
            Vec::new()
        } else {
            vec![format!(
                "BROKER_READ_STALE: balance read {} ms ago, open orders read {} ms ago",
                ages.0, ages.1
            )]
        };
        let at = day(9, 0, 0);
        let mut cash = stock_host::execution::BrokerCashObservation {
            account_id: PAPER_ACCOUNT.to_string(),
            market: MarketId::Kr,
            venue: "KIS_PAPER".to_string(),
            orderable_cash: Some(money(1_000_000)),
            deposit: Some(money(1_000_000)),
            as_of_ns: Some(at),
            observed_at_ns: at,
            valid_until_ns: at + 60_000_000_000,
            source_tr: "VTTC8908R".to_string(),
            quality: stock_domain::quality::Quality::Healthy,
            daily_new_risk_sent: None,
            reason: None,
            balance: None,
            reads: None,
        };
        cash.balance = Some(
            serde_json::from_value(json!({
                "source_tr": "VTTC8434R", "as_of_ns": at, "held_instruments": 1,
                "holdings": [{"symbol": "005930", "qty": qty, "avg_price": "70000",
                              "price": price, "eval_amount": price, "pnl": price}],
            }))
            .expect("balance facts"),
        );
        status.broker_cash = Some(cash);
        vec![status]
    };
    let mut log = PaperVenueLog::new();
    let at = time(day(9, 0, 0));
    let first = log
        .step(&status(true, (0, 0), 10, "71000"), at)
        .expect("lines");
    assert_eq!(first.len(), 1);
    assert!(first[0].contains("\"symbol\":\"005930\""), "{}", first[0]);
    assert!(!first[0].contains("holdings_as_before"), "{}", first[0]);

    let stale = log
        .step(&status(false, (25_010, 15_034), 10, "71500"), at)
        .expect("lines");
    assert_eq!(stale.len(), 1, "readiness flipped: a line");
    assert!(
        stale[0].contains("\"holdings_as_before\":1") && !stale[0].contains("005930"),
        "{}",
        stale[0]
    );
    for ages in [(25_190, 15_215), (28_133, 19), (-12, 10_596)] {
        assert!(
            log.step(&status(false, ages, 10, "71600"), at)
                .expect("lines")
                .is_empty(),
            "only the ages moved: {ages:?}"
        );
    }
    assert_eq!(
        log.step(&status(true, (0, 0), 10, "71600"), at)
            .expect("lines")
            .len(),
        1,
        "ready again: a line"
    );
    let moved = log
        .step(&status(true, (0, 0), 11, "71600"), at)
        .expect("lines");
    assert_eq!(moved.len(), 1);
    assert!(
        moved[0].contains("\"qty\":11") && !moved[0].contains("holdings_as_before"),
        "{}",
        moved[0]
    );
}

/// T2.3: a disabled paper venue whose account the runtime still holds a lot
/// of states it unprotected — one `PAPER_HOLDINGS_UNPROTECTED` entry of
/// `manual_intervention` per lot, with the disabled code (what the paper
/// alarm and first-hour row 4 read) — and the driver refuses the account's
/// new orders by that code; none held, the list is empty again.
#[test]
fn a_disabled_paper_venue_states_the_runtimes_open_lots_unprotected() {
    use stock_host::execution::kis_venue::PAPER_HOLDINGS_UNPROTECTED;
    let deploy = Deploy::new();
    let config = deploy.load(&deploy.with_paper()).expect("loads");
    let state = Temp::new();
    let now = time(day(8, 0, 0));
    let execd = HostService::open(
        &state.0,
        ServiceKind::Execd,
        "shadow-config",
        now,
        lease(),
        DAY,
    )
    .expect("execd opens");
    let mut refusing = RefusingPaperOpener(PaperOpenRefused::new(PAPER_ENV_MISSING, "paper-a.env"));
    let mut venue = ShadowExecd::open(config, &execd, now, &mut refusing).expect("Shadow opens");
    assert_eq!(venue.disabled_paper_accounts(), [PAPER_ACCOUNT]);
    assert!(
        venue
            .driver()
            .disabled_papers()
            .get(PAPER_ACCOUNT)
            .is_some_and(|(code, _)| *code == PAPER_ENV_MISSING),
        "its orders are refused by the disabled code"
    );
    let status = venue.paper_status(now);
    assert!(
        status[0].manual_intervention.is_empty(),
        "nothing held: {status:?}"
    );
    // An `ACCUMULATE` lot holds shares without a stop: it counts as any lot.
    let lot = stock_host::execution::toss_venue::HeldLot {
        lot_key: "pos-p1".to_string(),
        instrument: InstrumentId::new(INSTRUMENT).expect("id"),
        qty: stock_domain::numeric::Qty::new(10, 0).expect("qty"),
        stop: None,
    };
    venue.note_disabled_paper_lots(PAPER_ACCOUNT, std::slice::from_ref(&lot));
    let status = venue.paper_status(now);
    let [entry] = status[0].manual_intervention.as_slice() else {
        panic!("one lot, one entry: {status:?}")
    };
    assert!(
        entry.starts_with(PAPER_HOLDINGS_UNPROTECTED)
            && entry.contains("pos-p1")
            && entry.contains(PAPER_ENV_MISSING)
            && !entry.contains(',')
            && !entry.contains(';'),
        "{entry}"
    );
    assert_eq!(status[0].state, "DISABLED");
    let lines = PaperVenueLog::new().step(&status, now).expect("lines");
    assert!(
        lines[0].contains(PAPER_HOLDINGS_UNPROTECTED),
        "{}",
        lines[0]
    );
    venue.note_disabled_paper_lots(PAPER_ACCOUNT, &[]);
    assert!(
        venue.paper_status(now)[0].manual_intervention.is_empty(),
        "none held, the list is empty again"
    );
}

/// Execd's opener reads the env file the config names — and nothing at all
/// in a build without the order sender. Each refusal of the file has its
/// code, by the loader's error, never by its text; nothing names a value.
#[test]
fn the_kis_opener_codes_each_env_refusal() {
    let deploy = Deploy::new();
    let config = deploy.load(&deploy.with_paper()).expect("loads");
    let declared = config.paper_venues()[0].clone();
    let refused = |declared: &PaperVenueDecl| {
        KisPaperOpener::new()
            .identify(declared)
            .expect_err("refused")
    };
    if !PAPER_ORDER_LINKED {
        // The named file does not exist: a refusal for it would be ENV_MISSING.
        assert!(!declared.env_file.exists());
        assert_eq!(refused(&declared).code, PAPER_ORDER_FEATURE_ABSENT);
        return;
    }
    assert_eq!(refused(&declared).code, PAPER_ENV_MISSING);
    let cases = [
        (
            "KIS_PAPER_ENV=paper\nKIS_APP_KEY=not-a-key\n",
            PAPER_ENV_FORBIDDEN_KEY,
        ),
        ("KIS_PAPER_ENV=paper\n", PAPER_ENV_INVALID),
        ("not a line\n", PAPER_ENV_INVALID),
    ];
    for (index, (text, code)) in cases.into_iter().enumerate() {
        let mut declared = declared.clone();
        declared.env_file = deploy.dir.0.join(format!("paper-{index}.env"));
        std::fs::write(&declared.env_file, text).expect("env file written");
        let refusal = refused(&declared);
        assert_eq!(refusal.code, code, "{text:?}: {refusal}");
        assert!(!refusal.detail.contains("not-a-key"), "{refusal}");
    }
}

/// Safety audit 4 LOW-3: the isolated paper execd's opener reads an env file
/// only when it is private to that execd's principal, `SYSTEM` and
/// `Administrators` — the live execd's rule (`live_config::env_file_private`),
/// at every open and not only at the install's step p. A file only this
/// process's principal may read is read (its content then judged as ever); one
/// Everyone may read is refused `PAPER_ENV_EXPOSED` naming the principal, by
/// `identify` and `open` alike; an opener held to another principal refuses it
/// too; a missing file stays `PAPER_ENV_MISSING`; and the opener of a
/// deployment without the isolation judges no ACL. A build without the order
/// sender reads nothing, its security included.
#[cfg(windows)]
#[test]
fn the_isolated_kis_opener_reads_only_an_env_file_private_to_its_principal() {
    use stock_host::shadow_config::PAPER_ENV_EXPOSED;
    assert_eq!(PAPER_ENV_EXPOSED, "PAPER_ENV_EXPOSED");
    let deploy = Deploy::new();
    let config = deploy.load(&deploy.with_paper()).expect("loads");
    let own = stock_ipc::windows::process_user_sid(None).expect("this process's principal");
    let mut declared = config.paper_venues()[0].clone();
    declared.env_file = deploy.dir.0.join("paper-private.env");
    // Malformed on purpose: past the ACL the loader refuses it
    // (PAPER_ENV_INVALID), and no key is ever in the file.
    std::fs::write(&declared.env_file, "KIS_PAPER_ENV=paper\n").expect("env file written");
    let icacls = |args: &[&str]| {
        let status = std::process::Command::new("icacls")
            .arg(&declared.env_file)
            .args(args)
            .stdout(std::process::Stdio::null())
            .status()
            .expect("icacls runs");
        assert!(status.success(), "icacls {args:?}");
    };
    // Private: inheritance off, this principal alone, and its owner.
    icacls(&["/inheritance:r"]);
    icacls(&["/grant:r", &format!("*{own}:F")]);
    icacls(&["/setowner", &format!("*{own}")]);
    let refused = |mut opener: KisPaperOpener| opener.identify(&declared).expect_err("refused");
    if !PAPER_ORDER_LINKED {
        icacls(&["/grant", "*S-1-1-0:R"]);
        assert_eq!(
            refused(KisPaperOpener::private_to(own.clone())).code,
            PAPER_ORDER_FEATURE_ABSENT
        );
        return;
    }
    assert_eq!(
        refused(KisPaperOpener::private_to(own.clone())).code,
        PAPER_ENV_INVALID,
        "private: read, its content judged as ever"
    );
    let apart = refused(KisPaperOpener::private_to(
        "S-1-5-21-1-2-3-999999".to_owned(),
    ));
    assert_eq!(apart.code, PAPER_ENV_EXPOSED, "{apart}");
    // Everyone may read it: refused, naming the principal and no value.
    icacls(&["/grant", "*S-1-1-0:R"]);
    let exposed = refused(KisPaperOpener::private_to(own.clone()));
    assert_eq!(exposed.code, PAPER_ENV_EXPOSED, "{exposed}");
    assert!(exposed.detail.contains("S-1-1-0"), "{exposed}");
    assert!(!exposed.detail.contains("KIS_PAPER_ENV"), "{exposed}");
    let opened = KisPaperOpener::private_to(own.clone())
        .open(&declared)
        .err()
        .expect("refused at open too");
    assert_eq!(opened.code, PAPER_ENV_EXPOSED, "{opened}");
    // Without the isolation (the paper identity exemption) no ACL is judged.
    assert_eq!(refused(KisPaperOpener::new()).code, PAPER_ENV_INVALID);
    // A missing file is the loader's to name.
    let mut missing = declared.clone();
    missing.env_file = deploy.dir.0.join("paper-absent.env");
    let absent = KisPaperOpener::private_to(own)
        .identify(&missing)
        .expect_err("absent");
    assert_eq!(absent.code, PAPER_ENV_MISSING, "{absent}");
}

// ── the runner's paper accounts (`plan/LIVE.md` LIVE-13 U5c) ────────────────

use stock_host::shadow_config::{
    PAPER_ACCOUNT_EXCLUDED, PAPER_ACCOUNT_NOT_OPENED, PAPER_ACCOUNT_STATUS_FILE,
    PAPER_ACCOUNT_STATUS_SCHEMA,
};

/// The runtime as the service opens it for `config`, its accounts opened.
fn runtime_of(config: &ShadowConfig, state: &Path, at: Time) -> HostService {
    deploy_s04(state);
    let mut runtime = HostService::open(
        state,
        ServiceKind::Runtime,
        "shadow-config",
        at,
        lease(),
        DAY,
    )
    .expect("the runtime opens");
    runtime.note_clock_sync(Ok(synchronized(at)), &clock_policy(), at);
    config
        .initialize_accounts(&mut runtime, at)
        .expect("the Shadow account opens");
    runtime
}

/// U5c: a declared paper account whose ledger the runtime never opened never
/// holds the Shadow boot. The runner boots planning the Shadow account only,
/// the paper account is left out `PAPER_ACCOUNT_NOT_OPENED` — on the status
/// file, in `PAPER` mode, with its contest list's state — and no ledger is
/// opened for it by the boot. A Shadow-only config declares nothing: no file,
/// nothing to step.
#[test]
fn a_declared_paper_account_without_a_ledger_leaves_the_shadow_boot_alone() {
    let deploy = Deploy::new();
    let at = time(day(8, 55, 0));

    // Shadow only: nothing declared, nothing written.
    let shadow = deploy.load(&deploy.document()).expect("loads");
    let state = Temp::new();
    let runtime = runtime_of(&shadow, &state.0, at);
    let none = shadow
        .runner_paper(&runtime, &state.0, at)
        .expect("no paper account");
    assert!(!none.declared() && !none.active());
    assert!(none.boot_accounts().is_empty());
    assert!(!state.0.join(PAPER_ACCOUNT_STATUS_FILE).exists());
    drop(runtime);

    // Declared, never opened.
    let config = deploy.load(&deploy.with_paper()).expect("loads");
    let state = Temp::new();
    let mut runtime = runtime_of(&config, &state.0, at);
    let mut paper = config
        .runner_paper(&runtime, &state.0, at)
        .expect("the paper account is read");
    assert!(paper.declared());
    assert!(
        paper.boot_accounts().is_empty(),
        "an account without a ledger is not booted"
    );
    let mut runner = Runner::boot_with_paper(
        &mut runtime,
        config
            .runner_config(RELEASE, at)
            .expect("the runner's config"),
        paper.boot_accounts(),
        at,
        &mut |_| {},
    )
    .expect("Shadow boots beside a paper account it cannot plan yet");
    assert_eq!(
        runner
            .accounts()
            .iter()
            .map(|(key, mode)| (key.account_id().to_owned(), *mode))
            .collect::<Vec<_>>(),
        [(ACCOUNT.to_owned(), ExecutionMode::Shadow)]
    );

    // No broker cash has arrived: still out, and no ledger is opened.
    let step_at = time(day(8, 55, 1));
    let lines = paper
        .step(&mut runtime, &mut runner, step_at)
        .expect("a step");
    let [line] = lines.as_slice() else {
        panic!("one status line: {lines:?}")
    };
    let line: Value = serde_json::from_str(line).expect("a JSON line");
    assert_eq!(line["event"], "PAPER_ACCOUNT_STATUS");
    assert_eq!(line["account_id"], PAPER_ACCOUNT);
    assert_eq!(line["state"], PAPER_ACCOUNT_EXCLUDED);
    assert_eq!(line["reason_code"], PAPER_ACCOUNT_NOT_OPENED);
    assert_eq!(line["execution_mode"], "PAPER");
    assert!(
        line["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("no broker cash")),
        "{line}"
    );
    // The fixture lake holds no contest list: the account's new risk would
    // be NOT_READY on it, never an empty list.
    assert!(line["tradable_instruments"].is_null(), "{line}");
    assert!(line["tradable_not_ready"].is_string(), "{line}");
    assert!(
        runtime
            .capital_view(
                &AccountKey::new(PAPER_ACCOUNT, MarketId::Kr).unwrap(),
                step_at
            )
            .is_err(),
        "no ledger is opened without the broker's cash"
    );
    let file: Value = serde_json::from_slice(
        &std::fs::read(state.0.join(PAPER_ACCOUNT_STATUS_FILE)).expect("the status file"),
    )
    .expect("JSON");
    assert_eq!(file["schema"], PAPER_ACCOUNT_STATUS_SCHEMA);
    assert_eq!(file["accounts"][0]["reason_code"], PAPER_ACCOUNT_NOT_OPENED);
    // Nothing changed: no line.
    assert!(
        paper
            .step(&mut runtime, &mut runner, time(day(8, 55, 2)))
            .expect("a step")
            .is_empty()
    );
}

/// `KIS_PAPER_SUBMIT=0` is the first boot's alone (lead decision 2026-10-11,
/// LIVE-13): sends off stop protective exits too, so a paper account whose
/// order execd's own book holds is not opened with them off — `DISABLED`
/// `PAPER_SUBMIT_OFF_WITH_HOLDINGS`, the broker I/O opened and dropped, and
/// Shadow opens. A holding account stops by its kill.
#[test]
fn a_paper_account_execd_holds_is_not_opened_with_its_sends_off() {
    use stock_host::shadow_config::PAPER_SUBMIT_OFF_WITH_HOLDINGS;

    let deploy = Deploy::new();
    let config = deploy.load(&deploy.with_paper()).expect("loads");
    let mut world = world::World::with_lease(lease());
    let paper = AccountKey::new(PAPER_ACCOUNT, MarketId::Kr).expect("key");
    world.initialize(&paper);
    world.reconcile(PAPER_ACCOUNT, 0, Vec::new());
    let revision = world.account_revision(PAPER_ACCOUNT);
    world
        .submit_as(
            world::plan(
                S04,
                "paper-held-open",
                "lot-paper-held-open",
                &paper,
                stock_position::Side::Buy,
                10,
                stock_position::Purpose::Add,
                revision,
                0,
                1,
            ),
            ExecutionMode::Paper,
        )
        .expect("the runtime admits the paper entry");
    world.pump();
    assert!(
        world
            .execd()
            .execution_book()
            .expect("book")
            .iter()
            .any(|order| order.handoff.order.account_id() == PAPER_ACCOUNT),
        "execd holds the paper order"
    );

    let at = world.now();
    let mut opener = ScriptOpener::default();
    opener.io.healthy(at.unix_ns, 50_000_000, 0);
    let venue = ShadowExecd::open(config, world.execd(), at, &mut opener).expect("Shadow opens");
    assert_eq!(opener.opened, [PAPER_ACCOUNT], "opened, then refused");
    assert!(!venue.paper_opened(), "no paper venue holds credentials");
    let status = venue.paper_status(at);
    let [refused] = status.as_slice() else {
        panic!("one paper venue: {status:?}")
    };
    assert_eq!(refused.state, "DISABLED", "{refused:?}");
    assert_eq!(
        refused.reason_code,
        Some(PAPER_SUBMIT_OFF_WITH_HOLDINGS),
        "{refused:?}"
    );
}

/// LIVE-5 row 15 (audit 2026-10-11): a paper venue whose broker service does
/// not start is `DISABLED` with `PAPER_SERVICE_START_FAILED`, holds no
/// credential, and Shadow opens and steps.
#[test]
fn a_paper_service_that_does_not_start_is_disabled_and_shadow_steps() {
    use stock_host::shadow_config::PAPER_SERVICE_START_FAILED;

    let deploy = Deploy::new();
    let config = deploy.load(&deploy.with_paper()).expect("loads");
    let state = Temp::new();
    let opened = time(day(8, 0, 0));
    let mut execd = HostService::open(
        &state.0,
        ServiceKind::Execd,
        "shadow-config",
        opened,
        lease(),
        DAY,
    )
    .expect("execd opens");
    let mut opener = ScriptOpener::default();
    opener.open_refusals.insert(
        PAPER_ACCOUNT.to_string(),
        PaperOpenRefused::new(
            PAPER_SERVICE_START_FAILED,
            "the access token was not issued",
        ),
    );
    let mut venue = ShadowExecd::open(config, &execd, opened, &mut opener).expect("Shadow opens");
    assert!(!venue.paper_opened(), "no credential held");
    let status = venue.paper_status(opened);
    let [paper] = status.as_slice() else {
        panic!("one paper venue: {status:?}")
    };
    assert_eq!(
        (paper.state, paper.reason_code),
        ("DISABLED", Some(PAPER_SERVICE_START_FAILED)),
        "{paper:?}"
    );
    venue
        .tick(&mut execd, time(day(8, 0, 1)))
        .expect("Shadow steps");
}

/// A paper venue opened with its sends off (`KIS_PAPER_SUBMIT=0`, nothing in
/// execd's book) whose broker balance holds anything says so among its
/// degraded reasons, for an operator — `PAPER_SUBMIT_OFF_WITH_HOLDINGS`; the
/// same venue over a balance holding nothing (the first boot) does not.
#[test]
fn a_paper_venue_with_its_sends_off_says_when_the_broker_holds_anything() {
    use stock_host::shadow_config::PAPER_SUBMIT_OFF_WITH_HOLDINGS;

    let deploy = Deploy::new();
    let config = deploy.load(&deploy.with_paper()).expect("loads");
    for (held, said) in [(10_u64, true), (0, false)] {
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
        let mut opener = ScriptOpener::default();
        opener.io.healthy(opened.unix_ns, 50_000_000, held);
        let venue = ShadowExecd::open(config.clone(), &execd, opened, &mut opener).expect("opens");
        let status = venue.paper_status(opened);
        let [paper] = status.as_slice() else {
            panic!("one paper venue: {status:?}")
        };
        assert_eq!(paper.state, "ENABLED", "{paper:?}");
        assert_eq!(
            paper
                .degraded
                .iter()
                .any(|reason| reason.starts_with(PAPER_SUBMIT_OFF_WITH_HOLDINGS)),
            said,
            "held {held}: {paper:?}"
        );
    }
}

/// LIVE-13 "declared, off until the key": the operator file carries the paper
/// account and no env file exists yet. Execd's own opener (no scripted one)
/// leaves the venue `DISABLED` with the code that says why — the env file
/// missing, or the build without the order sender — holds no credential, and
/// the Shadow venue's readiness statements are all met. The runtime boots
/// the Shadow account alone, states the paper account `EXCLUDED` with its
/// code, and its readiness is the Shadow-only deployment's, statement for
/// statement.
#[test]
fn a_paper_account_declared_before_its_key_is_off_and_shadow_is_ready() {
    use stock_host::service::ReadinessSource;
    use stock_host::shadow_config::VenueReadiness;
    use stock_runtime::lifecycle::ConditionStatus;

    let deploy = Deploy::new();
    let config = deploy.load(&deploy.with_paper()).expect("loads");
    let declared = config.paper_venues()[0].clone();
    assert!(!declared.env_file.exists(), "no key yet: no env file");
    let at = time(day(8, 55, 0));

    // execd
    let state = Temp::new();
    let mut execd = HostService::open(
        &state.0,
        ServiceKind::Execd,
        "shadow-config",
        at,
        lease(),
        DAY,
    )
    .expect("execd opens");
    let mut venue = ShadowExecd::open(config.clone(), &execd, at, &mut KisPaperOpener::new())
        .expect("Shadow opens");
    assert!(!venue.paper_opened(), "no paper credential is held");
    let expected = if PAPER_ORDER_LINKED {
        PAPER_ENV_MISSING
    } else {
        PAPER_ORDER_FEATURE_ABSENT
    };
    let status = venue.paper_status(at);
    let [status] = status.as_slice() else {
        panic!("one declared venue: {status:?}")
    };
    assert_eq!(status.account_id, PAPER_ACCOUNT);
    assert_eq!(
        (status.state, status.reason_code),
        ("DISABLED", Some(expected))
    );
    assert!(!status.order_capability && !status.new_risk_ready);
    assert!(
        status.broker_cash.is_none(),
        "a disabled venue publishes no cash"
    );
    let step = time(day(8, 55, 1));
    venue.tick(&mut execd, step).expect("a Shadow step");
    let mut readiness = VenueReadiness::new();
    // SB-48 D-6: the venue opened with its execution modes (`local.rs`).
    readiness.mode_loaded("SHADOW_VENUE_OPENED test");
    readiness
        .note(step, venue.reconcile_book(&execd))
        .expect("noted");
    let statements = readiness.statements(step).expect("statements");
    assert!(!statements.is_empty());
    for statement in &statements {
        assert_eq!(
            statement.status(),
            ConditionStatus::Met,
            "{:?}",
            statement.condition()
        );
    }
    drop(venue);
    drop(execd);

    // runtime: the same readiness as the Shadow-only deployment's.
    let readiness_of = |config: &ShadowConfig| {
        let state = Temp::new();
        let mut runtime = runtime_of(config, &state.0, at);
        let mut paper = config
            .runner_paper(&runtime, &state.0, at)
            .expect("the paper accounts are read");
        let mut runner = Runner::boot_with_paper(
            &mut runtime,
            config
                .runner_config(RELEASE, at)
                .expect("the runner's config"),
            paper.boot_accounts(),
            at,
            &mut |_| {},
        )
        .expect("the runner boots");
        let lines = paper
            .step(&mut runtime, &mut runner, time(day(8, 55, 1)))
            .expect("a paper step");
        let accounts: Vec<String> = runner
            .accounts()
            .iter()
            .map(|(key, _)| key.account_id().to_owned())
            .collect();
        let observed: Vec<_> = runner
            .observe(ServiceKind::Runtime, time(day(8, 55, 1)))
            .expect("observed")
            .iter()
            .map(|statement| (statement.condition(), statement.status()))
            .collect();
        (accounts, lines, observed)
    };
    let (accounts, lines, observed) = readiness_of(&config);
    let shadow = deploy.load(&deploy.document()).expect("Shadow only");
    let (shadow_accounts, shadow_lines, shadow_observed) = readiness_of(&shadow);
    assert_eq!(accounts, [ACCOUNT.to_owned()]);
    assert_eq!(accounts, shadow_accounts);
    assert_eq!(
        observed, shadow_observed,
        "the paper declaration changes no readiness"
    );
    assert!(shadow_lines.is_empty());
    let [line] = lines.as_slice() else {
        panic!("one status line: {lines:?}")
    };
    let line: Value = serde_json::from_str(line).expect("a JSON line");
    assert_eq!(line["state"], PAPER_ACCOUNT_EXCLUDED);
    assert_eq!(line["reason_code"], PAPER_ACCOUNT_NOT_OPENED);
}

// ── the setup packages' capital priority ───────────────────────────────────

/// The repository's capital priority table (WP-F, `plan/impl/STR-31-setups.md`
/// §5).
fn priority_table_file() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../strategies/capital/setup_priority.v1.json")
}

/// STR-31 §5: the capital priority table `deploy init` pins
/// (`runner.derivations.setup_priority`) is checked at load as the file is
/// and handed to the runner whole — the runner never reads the file. A
/// document without it loads with none; a table the checker refuses refuses
/// the config.
#[test]
fn the_setup_priority_table_is_read_from_the_config_never_the_file() {
    let deploy = Deploy::new();
    let now = time(day(8, 50, 0));
    let none = deploy
        .load(&deploy.document())
        .expect("a config without the table loads")
        .runner_config(RELEASE, now)
        .expect("the runner's config");
    assert!(none.derivations.setup_priority.is_none());

    let file = priority_table_file();
    let bytes = std::fs::read(&file).expect("the repository's table");
    let table: Value = serde_json::from_slice(&bytes).expect("a JSON table");
    let pinned = with(
        &deploy.document(),
        "/runner/derivations/setup_priority",
        json!({"path": file, "sha256": digest(&bytes), "table": table}),
    );
    let runner = deploy
        .load(&pinned)
        .expect("a pinned table loads")
        .runner_config(RELEASE, now)
        .expect("the runner's config");
    let read = runner
        .derivations
        .setup_priority
        .as_ref()
        .expect("the pinned table");
    assert_eq!(read.sha256(), digest(&bytes), "the file's identity");
    // A surface reads the same table (the setup screen's rank, 5a).
    let loaded = deploy.load(&pinned).expect("a pinned table loads");
    assert_eq!(loaded.setup_priority(), Some(read));
    let unpinned = deploy.load(&deploy.document()).expect("no table");
    assert!(unpinned.setup_priority().is_none());
    assert_eq!(
        read.rows().len(),
        31 + 28 + 3 + 12 + 6 + 25 + 31 + 5 + 31 + 36 + 33 + 33 + 3 + 13 + 36 + 33 + 4 + 16,
        "the 31 runner pairs (decision c: A4 and E2 out), their 28 rows carried into the STR-32 \
         playbook versions (PREREGISTERED), and the 3 PB-EVT rows of S07 / S08 1.1.0 under the \
         playbook PM (lead 46 C3 review 3, e5337c5d8), and S04 1.6.0's 12 rows carried into 1.6.1 \
         (STRUCTURE.ZONES optional, lead 46), and S06 / S09 1.1.0's 6 rows carried into 1.2.0 (the \
         T4 entry hold read, re-audit 2026-10-14), and the 25 rows of S04 1.6.1, S04R 1.1.0, S03S \
         1.2.0, S07 / S08 / S10 1.1.0 carried into their warmup-60 versions (lead 6e 2026-10-14), \
         and the V6 package round's 31 rows carried (FLOW-1018 §1-9, T1.9: S03S / S06 / S09 \
         1.3.0 on SWING_PM_V6, S04R / S08 1.2.0 with the T4 entry hold, S04 1.7.0 and S07 / S10 \
         1.2.0 on the setup type table) and its 5 new-pair rows (S12 C7 / C8 / D4, S13 E5, S14 F4 \
         1.0.0, ranked 32-36), and the FIX-1021 round's 31 rows carried (resting limits at E, no setup hold: S04 1.8.0, S04R 1.3.0, S03S / S06 / S09 1.4.0, S10 1.3.0, S12 1.1.0), and FIX-1025 C6(d)'s V2-pin round's 36 rows carried (S03S / S06 / S09 1.5.0, S04 1.9.0, S04R / S10 1.4.0, S07 / S08 1.3.0, S12 1.2.0, S13 / S14 1.1.0), and the V3-pin round's 33 rows carried (S03S / S06 / S09 1.6.0, S04 1.10.0, S04R / S10 1.5.0, S12 1.3.0, S13 / S14 1.2.0 - only the score pin moves), and the 10-28 round's 33 rows carried (S03S / S06 / S09 1.7.0, S04 1.11.0, S04R / S10 1.6.0, S12 1.4.0, S13 / S14 1.3.0 - the stock grade gate declared), and the follow-up round's 3 rows carried (S07 / S08 1.4.0 - the gate read without a card), and the pre-breakout round's 13 rows carried (S04 1.12.0, S13 1.4.0 - the version only), and the 10-29 cushion round's 36 rows carried (S03S / S06 / S09 1.8.0, S04 1.13.0, S04R / S10 1.7.0, S07 / S08 / S12 / S13 1.5.0, S14 1.4.0 - hard_stop_cushion_atr 1.0, a new pm axis), and the 10-29 V4-pin round's 33 rows carried (S03S / S06 / S09 1.9.0, S04 1.14.0, S04R / S10 1.8.0, S12 / S13 1.6.0, S14 1.5.0 - only the score pin moves), and the O-18 round's 4 rows carried (S09 1.10.0 - the D3 filter declared), and the O-27 round's 16 rows carried (S03S 1.10.0 7, S09 1.11.0 4, S12 1.7.0 3, S04R 1.9.0 2 - the X close break judged in KR only)"
    );
    let a2 = read
        .row(
            "S04_SWING_BREAKOUT@1.5.1",
            "A2_BOX_BREAKOUT",
            Timing::LineCross,
        )
        .expect("A2 on T2");
    let rows = table["rows"].as_array().expect("rows");
    let file_a2 = rows
        .iter()
        .find(|row| {
            row["package"] == "S04_SWING_BREAKOUT@1.5.1"
                && row["setup"] == "A2_BOX_BREAKOUT"
                && row["timing"] == "T2_LINE_CROSS"
        })
        .expect("A2 on T2 in the file");
    let file_number = |key: &str| file_a2[key].as_i64().expect("a number");
    assert_eq!(
        (
            i64::from(a2.rank),
            i64::from(a2.max_concurrent),
            a2.cap_ppm,
            a2.value_ppm
        ),
        (
            file_number("rank"),
            file_number("max_concurrent"),
            80_000,
            file_number("value_ppm")
        ),
        "the file's row, C8 = 8 %"
    );
    assert!(
        read.row(
            "S04_SWING_BREAKOUT@1.4.0",
            "A2_BOX_BREAKOUT",
            Timing::LineCross
        )
        .is_none(),
        "a row ranks its pair in its own package only"
    );

    // The duplicate cases edit the later of two rows of one package on one
    // timing — found by key, the file being in rank order.
    let (first, second) = (0..rows.len())
        .flat_map(|j| (0..j).map(move |i| (i, j)))
        .find(|&(i, j)| {
            rows[i]["package"] == rows[j]["package"] && rows[i]["timing"] == rows[j]["timing"]
        })
        .expect("two rows of one package on one timing");
    let rank_pointer = format!("/runner/derivations/setup_priority/table/rows/{second}/rank");
    let setup_pointer = format!("/runner/derivations/setup_priority/table/rows/{second}/setup");
    let rank_twice = format!("rank {} is taken twice", rows[first]["rank"]);
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "/runner/derivations/setup_priority/table/schema",
            json!("stockbot_setup_priority.v0"),
            "is not stockbot_setup_priority.v1",
        ),
        (
            "/runner/derivations/setup_priority/sha256",
            json!("ABC"),
            "is not 64 lowercase hex digits",
        ),
        (
            "/runner/derivations/setup_priority/table/rows/0/timing",
            json!("T2"),
            "is not a Timing code",
        ),
        (
            rank_pointer.as_str(),
            rows[first]["rank"].clone(),
            rank_twice.as_str(),
        ),
        (
            setup_pointer.as_str(),
            rows[first]["setup"].clone(),
            "is ranked twice",
        ),
        (
            "/runner/derivations/setup_priority/table/rows/0/cap_variant",
            json!("8%"),
            "is not C<whole percent",
        ),
        (
            "/runner/derivations/setup_priority/table/rows/0/package",
            json!("S04_SWING_BREAKOUT"),
            "is not ID@VERSION",
        ),
        (
            "/runner/derivations/setup_priority/table/rows/0/max_concurrent",
            json!(0),
            "max_concurrent below 1",
        ),
        (
            "/runner/derivations/setup_priority/table/rows/0/source",
            json!("GUESS"),
            "is not a priority source",
        ),
        (
            "/runner/derivations/setup_priority/table/rows/0/extra",
            json!(1),
            "unknown field `extra`",
        ),
        (
            "/runner/derivations/setup_priority/extra",
            json!(1),
            "unknown field `extra`",
        ),
    ];
    for (pointer, value, reason) in cases {
        let shown = value.to_string();
        match deploy.load(&with(&pinned, pointer, value)) {
            Err(error) => assert!(
                error.to_string().contains(reason),
                "{pointer} = {shown}: {error}"
            ),
            Ok(_) => panic!("{pointer} = {shown} was accepted"),
        }
    }
    // A PREREGISTERED row that states a measurement: rows[0] made
    // PREREGISTERED, whatever the table measured there.
    let preregistered = with(
        &pinned,
        "/runner/derivations/setup_priority/table/rows/0/source",
        json!("PREREGISTERED"),
    );
    match deploy.load(&with(
        &preregistered,
        "/runner/derivations/setup_priority/table/rows/0/measurement",
        json!({"dev": {"n_trades": 0}}),
    )) {
        Err(error) => assert!(
            error
                .to_string()
                .contains("PREREGISTERED row states a measurement"),
            "{error}"
        ),
        Ok(_) => panic!("a PREREGISTERED row with a measurement was accepted"),
    }
    let unstated = without(
        &pinned,
        "/runner/derivations/setup_priority/table/rows/0/measurement",
    );
    let refused = deploy
        .load(&unstated)
        .expect_err("an omitted measurement is not a statement");
    assert!(refused.to_string().contains("measurement"), "{refused}");
}

/// SB-38 (owner decision 2026-10-13): `[[paper]] submit` decides whether the
/// account's orders may leave execd — absent or `false`, no order capability;
/// `true`, capability — whatever the env file still says.
#[test]
fn the_paper_declaration_not_the_env_file_switches_order_submission() {
    use stock_broker_kis::config::{PaperCredentials, SubmitMode};
    use stock_broker_kis::net::KisPaperClient;
    use stock_host::shadow_config::deployment_credentials;

    let env = "KIS_PAPER_APP_KEY=k\nKIS_PAPER_APP_SECRET=s\nKIS_PAPER_ACCOUNT_NO=50123456\n\
               KIS_PAPER_ACCOUNT_PRODUCT_CODE=01\nKIS_PAPER_ENV=paper\nKIS_PAPER_SUBMIT=1\n";
    let deploy = Deploy::new();
    for (submit, expected) in [
        (None, SubmitMode::WouldSubmitOnly),
        (Some(false), SubmitMode::WouldSubmitOnly),
        (Some(true), SubmitMode::Submit),
    ] {
        let document = match submit {
            None => deploy.with_paper(),
            Some(value) => with(&deploy.with_paper(), "/paper/0/submit", json!(value)),
        };
        let config = deploy.load(&document).expect("loads");
        let declared = config.paper_venues()[0].clone();
        let credentials = PaperCredentials::from_env_text("paper.env", env).expect("credentials");
        let client = KisPaperClient::new(&deployment_credentials(credentials, &declared), None)
            .expect("client");
        assert_eq!(
            client.submit_mode(),
            expected,
            "[[paper]] submit = {submit:?}"
        );
    }
}

// ── live accounts (STAGE-BOUNDARIES §9-1, §9-5) ─────────────────────────────

use stock_host::execution::live_approval::{LiveApprovalSource, NoLiveApproval};
use stock_host::live_config::{ExecdRole, LIVE_CLIENT_ABSENT, LiveOpenRefused, RefusingLiveOpener};

const LIVE_ACCOUNT: &str = "KR-LIVE-1";

impl Deploy {
    /// One `live` entry for `account` (its env file never read: the goldens'
    /// opener refuses or is never asked).
    fn live_entry(&self, account: &str) -> Value {
        json!({
            "account_id": account, "venue": "TOSS", "market": "KR", "currency": "KRW",
            "env_file": self.dir.0.join("toss-live.env"), "token_cache_dir": null,
            "fee_schedule": "KR-CASH-2026-01",
            "opening_cash": {"raw": 10_000_000, "scale": 0},
            "order_notional_cap": {"raw": 2_000_000, "scale": 0},
            "daily_new_risk_cap": {"raw": 6_000_000, "scale": 0},
            "approved_by": "owner",
            "submit_wait_ms": 5_000, "cash_max_age_ms": 30_000,
            "cash_validity_ms": 60_000, "unknown_escalate_after_ms": 600_000,
            "backup_stop_buffer_bp": 300
        })
    }

    /// The complete document with one live account.
    fn with_live(&self) -> Value {
        with(
            &self.document(),
            "/live",
            json!([self.live_entry(LIVE_ACCOUNT)]),
        )
    }
}

/// The `live` list is validated from the document alone: absent is none,
/// every key required (`token_cache_dir` as an explicit `null`), every value
/// out of contract refused, a label no other account's.
#[test]
fn a_live_list_is_validated_from_the_document_alone() {
    let deploy = Deploy::new();
    let shadow = deploy.load(&deploy.document()).expect("Shadow only");
    assert!(shadow.live_venues().is_empty());
    let document = deploy.with_live();
    let config = deploy.load(&document).expect("a live account loads");
    let [declared] = config.live_venues() else {
        panic!("one live account")
    };
    assert_eq!(declared.account_id, LIVE_ACCOUNT);
    assert_eq!(declared.market, MarketId::Kr);
    let inputs = config.live_inputs(declared).expect("inputs");
    assert_eq!(inputs.lot_size, 1);
    assert_eq!(inputs.symbols.len(), 1, "the market's universe");
    assert!(
        deploy
            .load(&without(&document, "/live/0/token_cache_dir"))
            .is_err(),
        "token_cache_dir omitted"
    );
    deploy
        .load(&with(&document, "/live/0/token_cache_dir", Value::Null))
        .expect("token_cache_dir null");
    for key in [
        "/live/0/env_file",
        "/live/0/fee_schedule",
        "/live/0/approved_by",
    ] {
        assert!(deploy.load(&without(&document, key)).is_err(), "{key}");
    }
    let refused = [
        ("/live/0/venue", json!("KIS_PAPER")),
        ("/live/0/market", json!("US")),
        ("/live/0/currency", json!("USD")),
        ("/live/0/account_id", json!(ACCOUNT)),
        ("/live/0/account_id", json!(" KR-LIVE-1")),
        ("/live/0/approved_by", json!(" ")),
        ("/live/0/fee_schedule", json!("US-CASH-2026-04")),
        ("/live/0/env_file", json!("toss-live.env")),
        ("/live/0/token_cache_dir", json!("relative/cache")),
        (
            "/live/0/opening_cash",
            json!({"raw": 10_000_000, "scale": 2}),
        ),
        ("/live/0/order_notional_cap", json!({"raw": 0, "scale": 0})),
        (
            "/live/0/order_notional_cap",
            json!({"raw": 7_000_000, "scale": 0}),
        ),
        ("/live/0/submit_wait_ms", json!(0)),
        ("/live/0/backup_stop_buffer_bp", json!(0)),
        ("/live/0/backup_stop_buffer_bp", json!(10_000)),
        ("/live/0/surprise", json!(1)),
    ];
    for (key, value) in refused {
        assert!(
            deploy.load(&with(&document, key, value.clone())).is_err(),
            "{key} = {value}"
        );
    }
    let mut again = document.clone();
    again["live"]
        .as_array_mut()
        .expect("live")
        .push(deploy.live_entry(LIVE_ACCOUNT));
    assert!(deploy.load(&again).is_err(), "one label twice");
    let mut paper_label = deploy.with_paper();
    paper_label["live"] = json!([deploy.live_entry(PAPER_ACCOUNT)]);
    assert!(
        deploy.load(&paper_label).is_err(),
        "a paper account's label"
    );
}

/// The Shadow role ignores the `live` list (no live env file read, no live
/// pair); the live role books no Shadow account and opens no paper venue, and
/// a live venue its opener refuses is left out `DISABLED` with the code — the
/// composition opens either way and keeps its role across a rollover.
#[test]
fn the_live_list_is_the_live_roles_alone() {
    let deploy = Deploy::new();
    let config = deploy.load(&deploy.with_live()).expect("loads");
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
    let instrument = InstrumentId::new(INSTRUMENT).expect("id");

    let shadow = ShadowExecd::new(config.clone(), &execd, opened).expect("Shadow role");
    assert_eq!(shadow.role(), ExecdRole::Shadow);
    assert_eq!(
        shadow.driver().watched(),
        [(ACCOUNT.to_string(), instrument.clone())],
        "no live pair in the Shadow role"
    );
    assert!(shadow.live_status(opened).is_empty());
    assert!(!shadow.live_opened());

    let mut opener = RefusingLiveOpener(LiveOpenRefused::new(
        LIVE_CLIENT_ABSENT,
        "built without toss-live",
    ));
    let approval: std::sync::Arc<dyn LiveApprovalSource> = std::sync::Arc::new(NoLiveApproval);
    let mut live = ShadowExecd::open_live(config, &execd, opened, &mut opener, &approval, true)
        .expect("the live role opens with its venue refused");
    assert_eq!(live.role(), ExecdRole::Live);
    assert!(!live.live_opened());
    assert!(
        live.driver().watched().is_empty(),
        "no Shadow account booked, the refused live venue not routed"
    );
    assert!(live.paper_status(opened).is_empty());
    let status = live.live_status(opened);
    let [refused] = status.as_slice() else {
        panic!("one live venue: {status:?}")
    };
    assert_eq!(
        (
            refused.account_id.as_str(),
            refused.venue,
            refused.reason_code
        ),
        (LIVE_ACCOUNT, "TOSS", Some(LIVE_CLIENT_ABSENT))
    );
    assert!(!refused.new_risk_ready && !refused.order_capability);

    let next = time(kst(date("2026-09-23"), 0, 0, 0));
    assert_eq!(
        live.roll(&execd, next).expect("roll"),
        Some(Rollover::Rolled {
            from: session("2026-09-22"),
            to: session("2026-09-23"),
        })
    );
    assert_eq!(live.role(), ExecdRole::Live);
    assert!(
        live.driver().watched().is_empty(),
        "the rollover keeps the live role's tape-only venues"
    );
    assert_eq!(live.live_status(next).len(), 1);
}

/// Item A: the paper execd's isolated identity is held, not only declared - the
/// process token is its declared principal and not the runtime's; a declaration
/// missing, naming the runtime, or naming another principal is refused (its
/// paper venues then `DISABLED`, `PAPER_IDENTITY_MISMATCH`). Owner decision 7
/// (2026-10-15): the command line is held to the principals
/// `host_deployment.json` pins (`paper_identity`) as the live execd's is - no
/// pin, an `--execd-sid` or a `--runtime-sid` apart from it, is refused before
/// the token is read.
#[test]
fn the_paper_execds_isolated_identity_is_the_process_token_never_the_declaration() {
    use stock_host::cutover::PaperIdentityPin;
    use stock_host::shadow_config::{
        PAPER_IDENTITY_MISMATCH, PAPER_INPUT_WRITABLE, paper_identity,
    };
    assert_eq!(PAPER_IDENTITY_MISMATCH, "PAPER_IDENTITY_MISMATCH");
    assert_eq!(PAPER_INPUT_WRITABLE, "PAPER_INPUT_WRITABLE");
    let pin = |execd_sid: &str, runtime_sid: &str| PaperIdentityPin {
        runtime_sid: runtime_sid.to_owned(),
        execd_sid: execd_sid.to_owned(),
    };
    let runtime = "S-1-5-21-1-2-3-1001";
    let paper = "S-1-5-21-1-2-3-1002";
    let pinned = pin(paper, runtime);
    assert!(paper_identity(None, Some("S-1-5-18"), Some(&pinned)).is_err());
    assert!(paper_identity(Some(runtime), None, Some(&pinned)).is_err());
    let same = paper_identity(Some(runtime), Some(runtime), Some(&pinned))
        .expect_err("the runtime's own principal isolates nothing");
    assert!(same.contains("nothing is isolated"), "{same}");
    // The pin: absent, or apart from the command line on either principal.
    let unpinned = paper_identity(Some(paper), Some(runtime), None).expect_err("no pin");
    assert!(unpinned.contains("pins no paper_identity"), "{unpinned}");
    let execd_apart = paper_identity(Some("S-1-5-21-1-2-3-4242"), Some(runtime), Some(&pinned))
        .expect_err("--execd-sid apart from the pin");
    assert!(
        execd_apart.contains("is not the execd_sid host_deployment.json pins"),
        "{execd_apart}"
    );
    let runtime_apart = paper_identity(Some(paper), Some("S-1-5-21-1-2-3-4343"), Some(&pinned))
        .expect_err("--runtime-sid apart from the pin");
    assert!(
        runtime_apart.contains("is not the runtime_sid host_deployment.json pins"),
        "{runtime_apart}"
    );
    #[cfg(windows)]
    {
        let me = stock_ipc::windows::process_user_sid(None).expect("this process's principal");
        assert_eq!(
            paper_identity(Some(&me), Some("S-1-5-18"), Some(&pin(&me, "S-1-5-18"))).as_deref(),
            Ok(me.as_str()),
            "run as the declared and pinned principal: held"
        );
        let other = paper_identity(
            Some("S-1-5-21-1-2-3-4242"),
            Some(&me),
            Some(&pin("S-1-5-21-1-2-3-4242", &me)),
        )
        .expect_err("run as another principal than the declared and pinned one");
        assert!(other.contains("declared, not held"), "{other}");
    }
}

/// OVERHAUL-1103 R3 safety audit: `ShadowExecd::roll` replaces the rolled market's venue alone.
/// A KR+US execd steps once in the KR session (its KR tape: the day's prints); the US date rolls
/// at New York's midnight (13:00 KST, the KR session going on): the KR venue's account book, its
/// tape (last point, digest) and the generations it read are what they were, and the next step
/// seats nothing again and releases none of the KR prints again — a whole-driver rebuild (the
/// roll before 11-03) would release them all.
#[test]
fn rolling_one_market_leaves_the_other_markets_venue_as_it_was() {
    let deploy = Deploy::new();
    // The day's prints where the venue's tape reads them: the instrument's S1 bucket of 16.
    let bucketed = stock_lake::layout::from_domain_partition(
        "bars",
        &stock_domain::lake::bars_partition_bucketed(
            MarketId::Kr,
            Timeframe::S1,
            "2026-09-22",
            INSTRUMENT,
            16,
        )
        .expect("the bucketed partition"),
    )
    .expect("its layout");
    LakeWriter::new(deploy.lake.0.clone(), "shadow-config-golden")
        .commit(&CommitUnit {
            partition: bucketed,
            rows: today(),
            source_revisions: Vec::new(),
        })
        .expect("the day's prints committed");
    let config = deploy
        .load(&deploy.two_markets())
        .expect("KR and US load together");
    let state = Temp::new();
    let now = time(day(10, 0, 0));
    let mut execd = HostService::open(
        &state.0,
        ServiceKind::Execd,
        "shadow-config",
        now,
        lease(),
        DAY,
    )
    .expect("execd opens");
    let mut venue = ShadowExecd::new(config, &execd, now).expect("execd's side");
    let first = venue.tick(&mut execd, now).expect("a step");
    assert!(
        first.feed.bars_released > 0,
        "the KR day's prints: {:?}",
        first.feed
    );
    let kr = |venue: &ShadowExecd| {
        let driver = venue.driver();
        let instrument = InstrumentId::new(INSTRUMENT).expect("id");
        let feed = driver.feed_of(MarketId::Kr).expect("the KR feed");
        (
            driver
                .venue_of(MarketId::Kr)
                .expect("the KR venue")
                .account(ACCOUNT)
                .ok(),
            feed.last_point_ns(&instrument),
            feed.tape_digest(&instrument),
            feed.provenance(),
        )
    };
    let before = kr(&venue);
    assert!(before.1.is_some(), "the KR tape holds the prints");

    let new_york_midnight = time(edt(date("2026-09-22"), 0, 0));
    assert!(matches!(
        venue.roll(&execd, new_york_midnight).expect("roll"),
        Some(Rollover::Rolled { from, .. }) if from.market == MarketId::Us
    ));
    assert_eq!(kr(&venue), before, "the KR venue as it was");
    let next = venue
        .tick(&mut execd, new_york_midnight)
        .expect("a step after the roll");
    assert_eq!(next.restored_orders, 0, "nothing seated again");
    assert_eq!(
        next.feed.bars_released, 0,
        "none of the KR prints released again: {:?}",
        next.feed
    );
    assert_eq!(kr(&venue).1, before.1);
}
