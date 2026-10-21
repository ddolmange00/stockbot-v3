//! Integration: the Shadow runner (`composition::runner`) over the production
//! path — lake partitions replayed as the market, the provider's daily bars
//! fed from the lake and rolled up into weeks by common truth, the session
//! activity derived from the prints, the declared-only S04 package registered
//! and activated through `stock_host::packages` under the production context,
//! the two in-process services of the durable seam (`commit_tick`, the outbox,
//! execd's intake), and a scripted venue for the broker's answers.
//!
//! One session of Tuesday 2026-09-22 (KST) is the fixture:
//!
//! | instant | what happens |
//! |---|---|
//! | boot 08:55 | 200 `D1` and 200 `W1` bars of history (the daily backfill, up to the first boot's instant) |
//! | 09:00:01–02 | the daily feed's September bars (weeks rolled up from them), bursts of 201 `H1` and `M30` bars, the zones and 201 `M15` history bars |
//! | 09:01:00 | a print; the injected discovery signal and Family: the candidate is `DISCOVERED`, then `OBSERVING` |
//! | 09:02:00 | a print; the injected scenario: `SCENARIO_READY`, the entry waits |
//! | 09:15:01 | the `M15` breakout bar and a print: arm, trigger, plan, lot opened — one commit |
//! | 09:15:02 | the entry's fill: `ACTIVE`, the lot holds 61 |
//! | 09:20:01 | a print below the stop: a protective exit |
//! | 09:20:02 | the exit's fill: the lot closes |
//! | 15:30:00 | the calendar's session close |
//! | 15:40:00 | the run is sealed and its Shadow trial registered |
//!
//! Every test leaves what it checked in the two state files — the tick
//! receipts, the journal, the admitted intents and their fills, the position
//! rows, the tape links, the seal and the trial row — and asserts on those,
//! not on the runner's internals.

#[path = "support/world.rs"]
mod world;

#[path = "support/kr_status.rs"]
mod kr_status;
#[path = "support/regular_history.rs"]
mod regular_history;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use chrono::{Datelike, Days, FixedOffset, NaiveDate, TimeZone, Weekday};
use rusqlite::Connection;
use serde_json::{Value, json};
use stock_data::calendar::MarketCalendar;
use stock_data::cost::KrCostModel;
use stock_data::resample::{SessionPolicy, session_interval};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::CandidateId;
use stock_domain::entry::EntryState;
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty};
use stock_domain::quality::Quality;
use stock_domain::scenario::Horizon;
use stock_domain::sqlite::research::Recorded;
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterId};
use stock_domain::time::Clock as Freshness;
use stock_execution::{AccountKey, FeeSchedule, OrderRecord, PreflightQuote};
use stock_host::composition::derive::SESSION_ACTIVITY;
use stock_host::composition::manage::HoldReason;
use stock_host::composition::runner::{
    DailyBackfill, DailyFeed, Derivations, JsonlDecisionInputs, LakeFeed, LaneDeclaration,
    NamedSource, NoDecisionInputs, NoQuotes, PinnedBoot, QuoteSource, Runner, RunnerAccount,
    RunnerConfig, RunnerLiveAccount, RunnerPaperAccount, TRUTH_HOLD_NS, TailFeed, TickBudget,
    TickReport, TrialProvenance,
};
use stock_host::composition::valuation::DisplayPublisher;
use stock_host::composition::vi::{LakeVi, ViState};
use stock_host::composition::{
    Admitted, BarStore, BootDocument, CalendarInput, IngestClock, KrCalendarInput, MarketSource,
    RuntimeInput, SourceError, SourceProvenance, session_revision,
};
use stock_host::execution::driver::RECONCILE_VALIDITY_NS;
use stock_host::execution::{
    CrashPoint, ObservationScope, ObservedFill, ObservedOrder, ReconcileObservation,
};
use stock_host::packages::{self, Member};
use stock_host::service::{
    Clock, HostError, HostService, ReadinessSource, Request, Result as HostResult, Time,
};
use stock_position::FillId;
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_runtime::lake_pins::LakeGenerationRef;
use stock_runtime::lifecycle::{ReadyCondition, ServiceKind};
use stock_runtime::{TrialSpec, TrialSpecHash};
use stock_strategy::registry::capability::CapabilityId;
use stock_stream::config::SessionSpec;
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter, SOURCE_ID};
use stock_stream::vi::{ViWriter, parse_kr_vi, vi_commit_units};
use world::{ScriptAdapter, Temp, clock_policy, synchronized};

// ── the fixture ─────────────────────────────────────────────────────────────

const NS: i64 = 1_000_000_000;
const MS: i64 = 1_000_000;
const MICRO: i64 = 1_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

const S04: &str = "S04_SWING_BREAKOUT";
const INSTRUMENT: &str = "KRX:005930";
const OTHER: &str = "KRX:000660";
const SCOPE: &str = "BREAKOUT_BASE";
const ACCOUNT: &str = "KR-RUNNER-1";
const OPENING: i64 = 10_000_000;
const RELEASE: &str = "release-runner-golden";
/// Today's and yesterday's print partitions, and this month's daily bars.
const PARTITION: &str = "market=KR/tf=S1/date=2026-09-22/bucket=00";
const HISTORY: &str = "market=KR/tf=S1/date=2026-09-21/bucket=00";
const DAILY: &str = "market=KR/tf=D1/period=2026-09";

const ZONE_HI: i64 = 10_500;
const ZONE_LO: i64 = 9_500;
const ENTRY: i64 = 10_550;
/// 810 below the limit: inside the 8 % stop width of 10 860.
const STOP: i64 = 10_050;
const TARGET: i64 = 13_000;
/// `floor(10 000 000 × 50 bp / (10 000 × (10 860 − 10 050)))`: the limit is
/// 10 550 × 1.03 floored to the 10-won tick; reward/risk 2 140 / 810 records a
/// ×0.5 (`final_mult`) that is never applied (decision h, 정민님 2026-10-13
/// 03:0x — quantity = the risk budget only).
const SHARES: i64 = 61;
/// Every tick applies at most this many inputs — the boot's queue capacity.
const BUDGET: usize = 512;
/// S04's `warmup_bars` for every bar lane it requires.
const WARMUP: usize = 200;
/// The volume of every daily bar: the session activity's baseline.
const DAILY_VOLUME: i64 = 1_000_000;
/// The volume of every print.
const PRINT_VOLUME: i64 = 100;

/// Route, capability, provider, freshness and freshness clock of every
/// binding. The daily and weekly routes take closes days old as fresh;
/// `M15` is aged on the engine clock so the history the tape delivers at the
/// open counts as observed then, as a warm-start service would deliver it.
/// `kr-activity` takes the session activity the host derives from the prints.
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

/// Every instant of this file shares one frame: unix ns, and a monotonic
/// clock that started on 2026-09-20.
fn time(unix_ns: i64) -> Time {
    Time {
        unix_ns,
        monotonic_ns: unix_ns - kst(date("2026-09-20"), 0, 0, 0),
    }
}

fn provider(id: &str) -> ProviderId {
    ProviderId::new(id).expect("provider id")
}

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn qty(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn fixed(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("fixed")
}

fn account() -> AccountKey {
    AccountKey::new(ACCOUNT, MarketId::Kr).expect("account")
}

fn candidate() -> CandidateId {
    CandidateId::new(INSTRUMENT, S04, "1.0.0", SCOPE, Horizon::Days, 1).expect("candidate id")
}

/// Every weekday of 2022–2026: deep enough for 200 weeks of history.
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

fn document() -> BootDocument {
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
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-runner-fixture-v2".into(),
            start: date("2022-01-01"),
            end: date("2026-12-31"),
            open_days: open_days(),
        },
        us_revision: "nyse-runner-fixture-v1".into(),
        us: None,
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
                conflict_tolerance: fixed(0),
            },
        )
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

// ── the lake ────────────────────────────────────────────────────────────────

/// One `S1` print of `INSTRUMENT` at `ts`: knowable, and received, a second
/// later — as the streaming process records a bar it aggregated itself.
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

/// Today's prints: one before each decision of the day, the breach and one
/// after it.
fn today() -> Vec<BarRow> {
    vec![
        print(day(9, 0, 59), 10_000),
        print(day(9, 1, 59), 10_000),
        print(day(9, 15, 0), 10_560),
        print(day(9, 20, 0), 9_850),
        print(day(9, 20, 2), 9_840),
    ]
}

/// Yesterday 09:00–10:00, one print a minute.
fn yesterday() -> Vec<BarRow> {
    (0..=60)
        .map(|minute| {
            print(
                kst(date("2026-09-21"), 9, 0, 0) + minute * MINUTE,
                10_000 + minute,
            )
        })
        .collect()
}

/// The exchange's daily bar of `session`, as the provider files it: labelled
/// at the regular open, received at `received`.
fn daily_row(session: NaiveDate, close: i64, revision: u32, received: i64) -> BarRow {
    BarRow {
        instrument_id: INSTRUMENT.to_string(),
        market: "KR".to_string(),
        ts_ns: kst(session, 9, 0, 0),
        open: 10_000,
        high: 10_050,
        low: 9_950,
        close,
        price_scale: 0,
        volume: DAILY_VOLUME,
        turnover: Some(close * DAILY_VOLUME),
        pit_available_at_ns: received,
        quality: "HEALTHY".to_string(),
        source_id: "krx_openapi".to_string(),
        revision,
        ingested_at_ns: Some(received + NS),
    }
}

/// September's sessions before the fixture day, each received at 16:05: the
/// daily feed's month.
fn september() -> Vec<BarRow> {
    open_days()
        .range(date("2026-09-01")..date("2026-09-22"))
        .map(|session| daily_row(*session, 10_000, 0, kst(*session, 16, 5, 0)))
        .collect()
}

/// A lake holding today's prints (with `extra`), yesterday's and September's
/// daily bars — written once, read by every runner of a test.
fn lake_with(extra: &[BarRow]) -> Temp {
    let mut prints = today();
    prints.extend_from_slice(extra);
    lake_of(prints)
}

/// A lake holding `prints` as today's, yesterday's prints and September's
/// daily bars.
fn lake_of(mut prints: Vec<BarRow>) -> Temp {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "runner-golden");
    prints.sort_by_key(|row| row.ts_ns);
    for (partition, rows) in [
        (PARTITION, prints),
        (HISTORY, yesterday()),
        (DAILY, september()),
    ] {
        writer
            .commit(&CommitUnit {
                partition: partition.to_string(),
                rows,
                source_revisions: Vec::new(),
            })
            .expect("committed generation");
    }
    lake
}

fn lake() -> Temp {
    lake_with(&[])
}

/// An instrument of the market the deployment's universe does not name —
/// another job's backfill of the month, a new listing.
const OUTSIDE: &str = "KRX:999990";

/// The daily feed's universe: the fixture's instruments.
fn universe() -> BTreeSet<String> {
    [INSTRUMENT, OTHER]
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// The statements the mixed generation makes about [`OUTSIDE`]: every
/// statement a universe instrument could have, none about the universe.
const OUTSIDE_STATEMENTS: [&str; 2] = [
    "bar-status:D1:2026-09-21:NO_TRADE:KRX:999990",
    "bar-status:D1:2026-09-18:MISSING:KRX:999990",
];

/// [`lake`], whose daily generation also holds [`OUTSIDE`]'s bar of every
/// September session (received with the universe's, at other prices) and
/// [`OUTSIDE_STATEMENTS`] — the same number of commits, so the same
/// generations.
fn lake_mixed() -> Temp {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "runner-golden");
    let mut daily = september();
    daily.extend(september().into_iter().map(|mut row| {
        row.instrument_id = OUTSIDE.to_string();
        row.close = 20_000;
        row.high = 20_050;
        row
    }));
    let mut prints = today();
    prints.sort_by_key(|row| row.ts_ns);
    for (partition, rows, lineage) in [
        (PARTITION, prints, Vec::new()),
        (HISTORY, yesterday(), Vec::new()),
        (
            DAILY,
            daily,
            OUTSIDE_STATEMENTS.map(str::to_string).to_vec(),
        ),
    ] {
        writer
            .commit(&CommitUnit {
                partition: partition.to_string(),
                rows,
                source_revisions: lineage,
            })
            .expect("committed generation");
    }
    lake
}

// ── the history a boot backfills ────────────────────────────────────────────

/// The ends of the `count` `timeframe` bars before the one holding `before`,
/// oldest first.
fn history_ends(
    calendar: &dyn MarketCalendar,
    timeframe: Timeframe,
    before: &str,
    count: usize,
) -> Vec<i64> {
    let step = match timeframe {
        Timeframe::W1 => 7,
        _ => 1,
    };
    let mut cursor = date(before);
    let mut ends = Vec::with_capacity(count);
    while ends.len() < count {
        cursor = cursor.checked_sub_days(Days::new(step)).expect("date");
        if let Some(interval) = session_interval(timeframe, calendar, cursor).expect("known") {
            ends.push(interval.end_ns);
        }
    }
    ends.reverse();
    ends
}

/// A calendar-bounded bar on `route` ending at the session close `end`.
fn closed_bar(route: &str, end: i64) -> NormalizedFact {
    NormalizedFact {
        provider: provider("KIS_WS"),
        route: route.into(),
        instrument: INSTRUMENT.into(),
        market: MarketId::Kr,
        occurred_at_ns: end,
        available_at_ns: end,
        ingested_at_ns: end,
        revision: 0,
        quality: Quality::Healthy,
        values: bar(10_000, 10_050, 9_950, 10_000, DAILY_VOLUME),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// The daily history a boot warms the store with: 200 `D1` bars before
/// September and 200 `W1` bars before its first week. Records every instant
/// it is asked to backfill up to.
struct History {
    until: Rc<RefCell<Vec<i64>>>,
}

impl DailyBackfill for History {
    fn backfill(&mut self, bars: &mut BarStore, until_ns: i64) -> HostResult<usize> {
        self.until.borrow_mut().push(until_ns);
        let calendar = bars.calendar(MarketId::Kr).expect("the KR calendar");
        let mut lanes = Vec::new();
        for (timeframe, capability, before) in [
            (Timeframe::D1, "OHLCV.D1", "2026-09-01"),
            (Timeframe::W1, "OHLCV.W1", "2026-08-31"),
        ] {
            for end in history_ends(calendar, timeframe, before, WARMUP) {
                lanes.push((CapabilityId(capability.into()), closed_bar(capability, end)));
            }
        }
        let admitted = lanes.len();
        for (capability, fact) in lanes {
            assert!(fact.occurred_at_ns < until_ns, "history only");
            assert_eq!(
                bars.admit(&capability, &fact, until_ns),
                Ok(Admitted::Appended)
            );
        }
        Ok(admitted)
    }
}

// ── the market ──────────────────────────────────────────────────────────────

fn values(pairs: &[(&str, i64)]) -> BTreeMap<String, Fixed> {
    pairs
        .iter()
        .map(|(name, raw)| ((*name).to_string(), fixed(*raw)))
        .collect()
}

fn fact(
    route: &str,
    provider_id: &str,
    clocks: (i64, i64, i64),
    values: BTreeMap<String, Fixed>,
) -> NormalizedFact {
    NormalizedFact {
        provider: provider(provider_id),
        route: route.into(),
        instrument: INSTRUMENT.into(),
        market: MarketId::Kr,
        occurred_at_ns: clocks.0,
        available_at_ns: clocks.1,
        ingested_at_ns: clocks.2,
        revision: 0,
        quality: Quality::Healthy,
        values,
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

fn bar(open: i64, high: i64, low: i64, close: i64, volume: i64) -> BTreeMap<String, Fixed> {
    values(&[
        ("open", open),
        ("high", high),
        ("low", low),
        ("close", close),
        ("volume", volume),
    ])
}

/// What no lake partition carries here, from the open: bursts of 201 `H1`
/// and `M30` bars a microsecond apart (the store keeps 200: the first of a
/// route is not served, the fault profile wants two clean facts), the zones
/// and 201 `M15` history bars ending 15 minutes apart up to 08:45 — then the
/// `M15` breakout bar of 09:00–09:15.
fn tape_facts() -> Vec<NormalizedFact> {
    let mut facts = Vec::new();
    let mut at = day(9, 0, 0);
    for _ in 0..=WARMUP {
        for route in ["kr-h1", "kr-m30"] {
            at += MICRO;
            facts.push(fact(
                route,
                "KIS_WS",
                (at, at, at),
                bar(10_000, 10_050, 9_950, 10_000, 1_000),
            ));
        }
    }
    for _ in 0..2 {
        at += MICRO;
        facts.push(fact(
            "kr-zones",
            "LEVEL_MAP",
            (at, at, at),
            values(&[("zone_hi", ZONE_HI), ("zone_lo", ZONE_LO)]),
        ));
    }
    for index in 0..=WARMUP as i64 {
        at += MICRO;
        let end = day(8, 45, 0) - (WARMUP as i64 - index) * 15 * MINUTE;
        facts.push(fact(
            "kr-m15",
            "KIS_WS",
            (end, end, at),
            bar(10_000, 10_050, 9_950, 10_000, 1_000),
        ));
    }
    let end = day(9, 15, 0);
    facts.push(fact(
        "kr-m15",
        "KIS_WS",
        (end, end, end + NS),
        bar(10_500, 10_600, 10_480, 10_560, 5_000),
    ));
    facts
}

/// Inputs the warm-up delivers: the tape's but the breakout bar, and the
/// daily feed's September bars.
fn warmup_inputs() -> usize {
    tape_facts().len() - 1 + september().len()
}

/// The tape as a market source: each fact due at its ingest instant.
struct Tape {
    facts: VecDeque<NormalizedFact>,
    rows: usize,
}

impl Tape {
    fn new() -> Tape {
        Tape::with(Vec::new())
    }

    /// The tape and `extra` after it.
    fn with(extra: Vec<NormalizedFact>) -> Tape {
        let mut facts = tape_facts();
        facts.extend(extra);
        let facts: VecDeque<NormalizedFact> = facts.into();
        Tape {
            rows: facts.len(),
            facts,
        }
    }
}

impl MarketSource for Tape {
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
            kind: "TEST_TAPE",
            dataset: "tape".into(),
            partition: "runner-golden".into(),
            generation: 1,
            schema_version: "tape.v1".into(),
            committed_at_ns: 0,
            ingest_clock: IngestClock::Row,
            route: "kr-m15".into(),
            provider: provider("KIS_WS"),
            rows: self.rows,
            quarantined: Vec::new(),
            universe: None,
        }
    }
}

/// A 10-won book around the entry, as of every instant asked.
struct Book;

impl QuoteSource for Book {
    /// A feed whose VI poll answers `N`: no VI seen, ever.
    fn vi(&mut self, _market: MarketId, _instrument: &str, _at_ns: i64) -> ViState {
        ViState::Clear {
            last_active_ns: None,
        }
    }

    /// The same poll as the feature layer reads it (`vi_source`): an `N` answer every 20 s
    /// from 80 s before the instant asked — no VI in force, none ended within the resume
    /// window.
    fn vi_source(
        &mut self,
        _market: MarketId,
        _instrument: &str,
        at_ns: i64,
    ) -> stock_features::ViSource {
        stock_features::ViSource::Rows(
            (0..=4_i64)
                .map(|step| {
                    let ts_ns = at_ns - 80_000_000_000 + step * 20_000_000_000;
                    stock_features::ViObservation {
                        ts_ns,
                        available_ns: ts_ns,
                        revision: 0,
                        observed: stock_features::ViObserved::Clear,
                    }
                })
                .collect(),
        )
    }

    fn quote(
        &mut self,
        _market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> HostResult<Option<PreflightQuote>> {
        if instrument != INSTRUMENT {
            return Ok(None);
        }
        PreflightQuote::new(
            price(10_550),
            price(10_560),
            qty(1_000),
            qty(1_000),
            at_ns,
            Quality::Healthy,
        )
        .map(Some)
        .map_err(|deny| HostError::Composition(deny.to_string()))
    }
}

fn pit(at: i64) -> Value {
    json!({"occurred_at_ns": at, "available_at_ns": at, "ingested_at_ns": at,
        "decision_at_ns": at})
}

/// The S-4b producers' part, as injected lines: the discovery hit and the
/// Family at 09:01, the scenario at 09:02, and another instrument's Family at
/// 09:20:03 (what an exits-first tick must not take).
fn decisions() -> String {
    decisions_with(None)
}

/// [`decisions`], the scenario stating `structure_floor` when given.
fn decisions_with(structure_floor: Option<i64>) -> String {
    let mut scenario = json!({
        "candidate_id": candidate().as_str(), "scenario_id": "scn-005930-1",
        "entry_price": {"raw": ENTRY, "scale": 0},
        "stop_price": {"raw": STOP, "scale": 0},
        "target_price": {"raw": TARGET, "scale": 0},
        "expiry_at_ns": kst(date("2026-09-29"), 15, 30, 0),
        "at": pit(day(9, 2, 0))});
    if let Some(floor) = structure_floor {
        scenario["structure_floor"] = json!({"raw": floor, "scale": 0});
    }
    let lines = [
        json!({"due_ns": day(9, 1, 0), "signal": {
            "strategy_id": S04, "instrument_id": INSTRUMENT, "structural_scope": SCOPE,
            "horizon": "DAYS", "at": pit(day(9, 1, 0))}}),
        json!({"due_ns": day(9, 1, 0), "family": {
            "instrument": INSTRUMENT, "family": "F02_BREAKOUT_CONTINUATION",
            "at": pit(day(9, 1, 0))}}),
        json!({"due_ns": day(9, 2, 0), "scenario": scenario}),
        json!({"due_ns": day(9, 20, 3), "family": {
            "instrument": OTHER, "family": "F02_BREAKOUT_CONTINUATION",
            "at": pit(day(9, 20, 3))}}),
    ];
    lines
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

fn fees() -> FeeSchedule {
    FeeSchedule::Kr(KrCostModel::default_2026().expect("KR fees"))
}

/// The venue's quote tolerance — execd's preflight takes the same number.
const QUOTE_MAX_AGE: i64 = 5 * NS;

fn trial() -> TrialProvenance {
    TrialProvenance {
        universe_snapshot: "universe-runner-golden".into(),
        corporate_action_revision: "ca-runner-golden".into(),
        execution_model_version: "realistic_fill.v3".into(),
        preregistered_change_axis: "NONE".into(),
    }
}

/// The day's configuration: today's prints, the daily feed and the tape as
/// the market, the weeks rolled up from the daily bars, the session activity
/// derived from the prints, the history backfill, the injected lines, the
/// book.
fn config(lake: &Path, until: &Rc<RefCell<Vec<i64>>>) -> RunnerConfig {
    // What the §2 universe gate and the A16 gate read for both instruments
    // (`tests/support/kr_status.rs`): the board caps, the symbol master and a
    // clear designation observed the morning of the day and of the day before.
    let (analysis, features) = kr_status::kr_universe(
        lake,
        &[INSTRUMENT, OTHER],
        date("2026-09-01"),
        &[date("2026-09-21"), date("2026-09-22")],
    );
    RunnerConfig {
        boot: pinned_boot(),
        accounts: vec![RunnerAccount {
            key: account(),
            fees: fees(),
        }],
        quote_max_age_ns: QUOTE_MAX_AGE,
        lake_root: Some(lake.to_path_buf()),
        feeds: vec![LakeFeed {
            partition: PARTITION.into(),
            route: "kr-s1".into(),
            provider: provider("KIS_WS"),
            ingest: IngestClock::Row,
        }],
        tails: Vec::new(),
        daily_feeds: vec![DailyFeed {
            market: MarketId::Kr,
            route: "kr-d1".into(),
            provider: provider("KIS_WS"),
            ingest: IngestClock::Row,
            instruments: universe(),
        }],
        history: Vec::new(),
        sources: vec![NamedSource {
            name: "tape".into(),
            source: Box::new(Tape::new()),
        }],
        bar_lanes: None,
        derivations: Derivations {
            weekly_from_daily: true,
            facts: vec![SESSION_ACTIVITY],
            tape_from_ns: day(9, 0, 0),
            benchmarks: Vec::new(),
            board_benchmarks: Vec::new(),
            acc_inputs: Some(acc_inputs(&lake.join("acc_inputs"), &[])),
            analysis_lake: Some(analysis),
            features_lake: Some(features),
            regime_basis: None,
            setup_priority: None,
            regular_cache: None,
        },
        release_identity: RELEASE.into(),
        mode: ExecutionMode::Shadow,
        trial: trial(),
        inputs: Box::new(JsonlDecisionInputs::parse(&decisions()).expect("decision lines")),
        quotes: Box::new(Book),
        daily: Some(Box::new(History {
            until: Rc::clone(until),
        })),
    }
}

/// The `acc_inputs.v1` KR snapshot of 2026-09-21, produced that evening at
/// 19:40 KST, under `dir`: the DART list (the A11 gate's and the §7-1 ⑤
/// exit's input, `composition/disclosure.rs`) of `INSTRUMENT` and `OTHER`,
/// every filing from 2026-06-01 through the 21st — `records`
/// (`(date, title, filing)`) and nothing else.
fn acc_inputs(dir: &Path, records: &[(&str, &str, &str)]) -> PathBuf {
    let produced = kst(date("2026-09-21"), 19, 40, 0);
    let feed = json!({
        "status": "PRESENT", "quality": "HEALTHY",
        "complete_from": "2026-06-01", "complete_through": "2026-09-21",
        "records": records
            .iter()
            .map(|(date, title, filing)| json!({"date": date, "title": title, "filing": filing}))
            .collect::<Vec<_>>(),
    });
    let mut instruments = serde_json::Map::new();
    for instrument in [INSTRUMENT, OTHER] {
        instruments.insert(
            instrument.to_owned(),
            json!({ "disclosures": feed.clone() }),
        );
    }
    let snapshot = json!({
        "schema": "acc_inputs.v1", "market": "KR", "as_of_date": "2026-09-21",
        "as_of_ns": kst(date("2026-09-21"), 15, 30, 0), "produced_at_ns": produced,
        "producer": {"job": "runner-golden", "version": "1"}, "sources": [],
        "instruments": instruments,
    });
    let folder = dir.join("KR");
    std::fs::create_dir_all(&folder).expect("acc_inputs folder");
    std::fs::write(
        folder.join(format!("2026-09-21.{produced}.acc_inputs.v1.json")),
        serde_json::to_vec(&snapshot).expect("snapshot bytes"),
    )
    .expect("the snapshot is written");
    dir.to_path_buf()
}

// ── the two services ────────────────────────────────────────────────────────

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

/// A lease no scripted jump of this file outlives: the longest, from one
/// morning to the next, misses one twelve-hour heartbeat, below the three
/// that self-fence.
fn lease() -> LeasePolicy {
    LeasePolicy::new(30 * DAY, 12 * HOUR, 5_000).expect("lease")
}

fn s04_source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml")
}

/// A state directory whose runtime has S04 deployed, both services open and
/// connected, the account opened with 10 000 000 won. Field order is drop
/// order: the runner and the services go before the directory.
struct Rig {
    runner: Option<Runner>,
    runtime: Option<HostService>,
    execd: Option<HostService>,
    clock: Script,
    lake: PathBuf,
    /// Every instant a boot's daily backfill was asked to reach.
    backfilled: Rc<RefCell<Vec<i64>>>,
    /// The display publisher stepped after every tick that ran, as the
    /// service loop steps it — `None` steps nothing.
    display: Option<DisplayPublisher>,
    /// The configuration every boot of this rig takes ([`config`] unless a
    /// test names another).
    make: fn(&Path, &Rc<RefCell<Vec<i64>>>) -> RunnerConfig,
    /// The paper accounts every boot plans beside the Shadow account
    /// ([`Runner::boot_with_paper`]); none unless a test opens one.
    paper: Vec<RunnerPaperAccount>,
    dir: Temp,
}

impl Rig {
    fn new(lake: &Path) -> Rig {
        Rig::deploying(lake, &[s04_source()], &[format!("{S04}@1.0.0")])
    }

    /// A rig whose registry has `sources` registered and `members`
    /// (`<strategy_id>@<version>`) active — [`Rig::new`]'s S04 alone unless a
    /// test deploys more.
    fn deploying(lake: &Path, sources: &[PathBuf], members: &[String]) -> Rig {
        let dir = Temp::new();
        // What the runtime's first boot and a clean stop leave behind.
        sqlite::open_with_wal_at(
            &dir.0.join(packages::RUNTIME_DATABASE),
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
        packages::register(&dir.0, sources, &At(day(8, 40, 0)), "runner-golden")
            .expect("the packages register");
        let members: Vec<Member> = members
            .iter()
            .map(|member| Member::parse(member).expect("member"))
            .collect();
        packages::activate(&dir.0, &members, 0, &At(day(8, 41, 0)), "runner-golden")
            .expect("the packages activate");
        let now = time(day(8, 50, 0));
        let execd = HostService::open(&dir.0, ServiceKind::Execd, "runner", now, lease(), DAY)
            .expect("execd opens");
        let mut rig = Rig {
            runner: None,
            runtime: None,
            execd: Some(execd),
            clock: Script(now),
            lake: lake.to_path_buf(),
            backfilled: Rc::new(RefCell::new(Vec::new())),
            display: None,
            make: config,
            paper: Vec::new(),
            dir,
        };
        rig.open_runtime(now);
        rig.runtime()
            .initialize_execution_account(&account(), Money::new(OPENING, 0).unwrap(), now)
            .expect("the account opens");
        rig
    }

    fn open_runtime(&mut self, now: Time) {
        let mut runtime = HostService::open(
            &self.dir.0,
            ServiceKind::Runtime,
            "runner",
            now,
            lease(),
            DAY,
        )
        .expect("the runtime opens");
        runtime.note_clock_sync(Ok(synchronized(now)), &clock_policy(), now);
        self.runtime = Some(runtime);
        let hello_runtime = self.runtime().begin_connection(now).unwrap();
        let hello_execd = self.execd().begin_connection(now).unwrap();
        self.runtime().receive_frame(hello_execd, now).unwrap();
        self.execd().receive_frame(hello_runtime, now).unwrap();
    }

    fn runtime(&mut self) -> &mut HostService {
        self.runtime.as_mut().expect("runtime")
    }

    fn execd(&mut self) -> &mut HostService {
        self.execd.as_mut().expect("execd")
    }

    fn runner(&mut self) -> &mut Runner {
        self.runner.as_mut().expect("runner")
    }

    fn config(&self) -> RunnerConfig {
        (self.make)(&self.lake, &self.backfilled)
    }

    fn boot_with(&mut self, config: RunnerConfig, at: i64) -> HostResult<()> {
        let runtime = self.runtime.as_mut().expect("runtime");
        self.runner = Some(if self.paper.is_empty() {
            Runner::boot(runtime, config, time(at))?
        } else {
            Runner::boot_with_paper(runtime, config, self.paper.clone(), time(at), &mut |_| {})?
        });
        Ok(())
    }

    fn boot(&mut self, at: i64) {
        let config = self.config();
        self.boot_with(config, at).expect("the runner boots");
    }

    fn tick_with(&mut self, at: i64, inputs: usize) -> HostResult<TickReport> {
        self.clock.0 = time(at);
        let runtime = self.runtime.as_mut().expect("runtime");
        let runner = self.runner.as_mut().expect("runner");
        let report = runner.tick(runtime, &mut self.clock, TickBudget { inputs });
        if let (Ok(_), Some(display)) = (&report, self.display.as_mut()) {
            for line in display.step(runner, runtime, time(at)) {
                assert!(
                    !line.contains("not written"),
                    "a display write failed at {at}: {line}"
                );
            }
        }
        report
    }

    /// [`Runner::preregister`] of the Shadow account at `at`.
    fn preregister(
        &mut self,
        specs: Vec<TrialSpec>,
        at: i64,
    ) -> HostResult<Vec<(TrialSpecHash, Recorded)>> {
        let runtime = self.runtime.as_mut().expect("runtime");
        let runner = self.runner.as_mut().expect("runner");
        runner.preregister(runtime, ACCOUNT, specs, time(at))
    }

    /// One tick of the full budget; every refusal of a producer fails the
    /// test.
    fn tick(&mut self, at: i64) -> TickReport {
        let report = self
            .tick_with(at, BUDGET)
            .unwrap_or_else(|error| panic!("the tick at {at} failed: {error:?}"));
        assert!(report.refusals.is_empty(), "{:?}", report.refusals);
        report
    }

    /// Moves every committed frame both ways until both outboxes are empty.
    fn pump(&mut self, at: i64) {
        let now = time(at);
        for _ in 0..64 {
            let mut moved = false;
            for frame in self.runtime().replay(now).unwrap() {
                moved = true;
                if let Some(ack) = self.execd().receive_frame(frame, now).unwrap() {
                    self.runtime().receive_frame(ack, now).unwrap();
                }
            }
            for frame in self.execd().replay(now).unwrap() {
                moved = true;
                if let Some(ack) = self.runtime().receive_frame(frame, now).unwrap() {
                    self.execd().receive_frame(ack, now).unwrap();
                }
            }
            if !moved {
                return;
            }
        }
        panic!("execution frames never settled");
    }

    /// The broker's position and orders, handed to the runtime — what execd's
    /// preflight classifies ownership from.
    fn reconcile(&mut self, held: i64, orders: Vec<ObservedOrder>, at: i64) {
        self.reconcile_account(ACCOUNT, held, orders, at);
    }

    /// [`Rig::reconcile`] of `account`.
    fn reconcile_account(&mut self, account: &str, held: i64, orders: Vec<ObservedOrder>, at: i64) {
        let observation = ReconcileObservation {
            observation_id: if account == ACCOUNT {
                format!("obs-{at}")
            } else {
                format!("obs-{account}-{at}")
            },
            account_id: account.to_string(),
            instrument_id: InstrumentId::new(INSTRUMENT).unwrap(),
            observed_at_ns: at,
            valid_until_ns: at + 10 * MINUTE,
            position_qty: Some(qty(held)),
            orders,
            scope: ObservationScope::AllOrders,
        };
        self.execd()
            .reconcile_execution(observation, time(at))
            .expect("reconciled");
        self.pump(at);
    }

    fn drive(&mut self, intent: &str, adapter: &mut ScriptAdapter, at: i64) {
        self.execd()
            .drive_execution(intent, adapter, time(at), CrashPoint::None)
            .expect("driven");
        self.pump(at);
    }

    fn db(&self, name: &str) -> Connection {
        Connection::open(self.dir.0.join(name)).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.db("runtime.sqlite")
            .query_row(sql, [], |row| row.get(0))
            .unwrap()
    }

    fn strings(&self, sql: &str) -> Vec<String> {
        let db = self.db("runtime.sqlite");
        let mut stmt = db.prepare(sql).unwrap();
        stmt.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// The open lot's `open_positions.state_revision`: what a sell of it is
    /// planned against, and what the venue's snapshot must state.
    fn lot_revision(&self) -> u64 {
        u64::try_from(self.count("SELECT state_revision FROM open_positions WHERE qty_raw > 0"))
            .expect("a revision")
    }

    /// execd's orders as the broker would state them: those a venue took.
    fn mirror(&self) -> Vec<ObservedOrder> {
        let db = self.db("execution.sqlite");
        let mut stmt = db
            .prepare("SELECT intent_id,record_json FROM execution_intents ORDER BY intent_id")
            .unwrap();
        let records: Vec<(String, OrderRecord)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    serde_json::from_str(&r.get::<_, String>(1)?).unwrap(),
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        records
            .into_iter()
            .filter(|(_, record)| {
                !matches!(record.state(), OrderState::Intent | OrderState::Preflight)
                    && record.order_id().is_some()
            })
            .map(|(intent, record)| {
                let mut fills = db
                    .prepare(
                        "SELECT broker_fill_id,qty_raw,price_raw,fee_raw FROM fills \
                         WHERE order_id=?1 ORDER BY broker_fill_id",
                    )
                    .unwrap();
                let fills = fills
                    .query_map([&intent], |r| {
                        Ok(ObservedFill {
                            fill_id: FillId::new(r.get::<_, String>(0)?).unwrap(),
                            qty: qty(r.get(1)?),
                            price: price(r.get(2)?),
                            fee: Money::new(r.get(3)?, 0).unwrap(),
                        })
                    })
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap();
                ObservedOrder {
                    intent_id: intent.clone(),
                    broker_order_id: record.order_id().cloned().unwrap(),
                    state: record.state(),
                    cumulative_filled: record.cumulative_filled(),
                    cancelled: record.cancelled(),
                    avg_fill_price: record.avg_fill_price(),
                    fills,
                }
            })
            .collect()
    }

    /// A new runtime process on the same directories: the runner and the
    /// runtime service dropped, the service opened and connected again, a new
    /// runner booted.
    fn restart(&mut self, at: i64) {
        let config = self.config();
        self.restart_with(at, config);
    }

    /// A whole stack started again after a stop longer than this file's
    /// lease survives (three missed twelve-hour heartbeats self-fence): execd
    /// opened again at `at`, then [`Rig::restart_with`].
    fn restart_stack_with(&mut self, at: i64, config: RunnerConfig) {
        drop(self.runner.take());
        drop(self.runtime.take());
        drop(self.execd.take());
        self.execd = Some(
            HostService::open(
                &self.dir.0,
                ServiceKind::Execd,
                "runner",
                time(at),
                lease(),
                DAY,
            )
            .expect("execd opens again"),
        );
        self.restart_with(at, config);
    }

    /// [`Rig::restart`], the new runner booted from `config`.
    fn restart_with(&mut self, at: i64, config: RunnerConfig) {
        drop(self.runner.take());
        drop(self.runtime.take());
        self.open_runtime(time(at));
        self.boot_with(config, at + MS)
            .expect("the runner boots again");
    }

    fn entry(&mut self) -> Option<EntryState> {
        self.runner()
            .scan()
            .candidates()
            .get(&candidate())
            .and_then(|record| record.entry())
    }

    /// The instrument's session activity as common truth holds it at `at`.
    fn activity(&mut self, at: i64) -> NormalizedFact {
        let view = self
            .runner()
            .truth()
            .view(MarketId::Kr, INSTRUMENT, 0, at)
            .expect("a view");
        view.facts
            .get(&CapabilityId(SESSION_ACTIVITY.into()))
            .map(|fact| (**fact).clone())
            .expect("the session activity is derived")
    }
}

// ── the day ─────────────────────────────────────────────────────────────────

/// Where a run of the day drops its runtime process and boots a new one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Restarts {
    None,
    /// Before the trigger and after the entry's fill.
    Twice,
}

/// The ticks up to the entry's fill, by name, in order.
fn morning(rig: &mut Rig, restarts: Restarts) -> Vec<(&'static str, TickReport)> {
    let mut reports = Vec::new();
    rig.boot(day(8, 55, 0));
    for (name, at) in [
        ("warm-1", day(9, 0, 1)),
        ("warm-2", day(9, 0, 2)),
        ("discover", day(9, 1, 0)),
        ("scenario", day(9, 2, 0)),
    ] {
        reports.push((name, rig.tick(at)));
    }
    if restarts == Restarts::Twice {
        rig.restart(day(9, 3, 0));
    }
    rig.reconcile(0, Vec::new(), day(9, 15, 0) + NS / 2);
    reports.push(("trigger", rig.tick(day(9, 15, 1))));
    let entry = admitted(&reports).unwrap_or_else(|| {
        panic!(
            "the entry was not admitted: {:?}\n{}",
            reports.last(),
            explain(rig)
        )
    });
    rig.pump(day(9, 15, 1) + 100 * MS);
    rig.drive(
        &entry,
        &mut ScriptAdapter::filling_at("F-IN", 10_560, 10),
        day(9, 15, 1) + 200 * MS,
    );
    reports.push(("filled", rig.tick(day(9, 15, 2))));
    if restarts == Restarts::Twice {
        rig.restart(day(9, 16, 0));
    }
    reports
}

/// Every tick of the day.
fn session(rig: &mut Rig, restarts: Restarts) -> Vec<(&'static str, TickReport)> {
    let mut reports = morning(rig, restarts);
    reports.push(("breach", rig.tick(day(9, 20, 1))));
    let exit = admitted(&reports).expect("the exit was admitted");
    rig.pump(day(9, 20, 1) + 100 * MS);
    let orders = rig.mirror();
    rig.reconcile(SHARES, orders, day(9, 20, 1) + 200 * MS);
    let mut venue = ScriptAdapter::filling_at("F-OUT", 9_850, 10);
    venue.position_revision = rig.lot_revision();
    rig.drive(&exit, &mut venue, day(9, 20, 1) + 300 * MS);
    reports.push(("exited", rig.tick(day(9, 20, 2))));
    reports.push(("close", rig.tick(day(15, 30, 0))));
    reports.push(("seal", rig.tick(day(15, 40, 0))));
    reports
}

/// The intent the last tick's commit admitted.
fn admitted(reports: &[(&str, TickReport)]) -> Option<String> {
    let (_, report) = reports.last()?;
    let receipt = report.receipt.as_ref()?;
    match receipt.admitted.as_slice() {
        [intent] => Some(intent.clone()),
        _ => None,
    }
}

/// What the file says about the candidate, for a failure message: its record
/// and every no-trade row with its reasons and condition.
fn explain(rig: &Rig) -> String {
    let records = rig.strings("SELECT record_json FROM candidate_record");
    let rows = rig.strings("SELECT record_json FROM no_trade_record ORDER BY decided_at_ns");
    format!("candidates: {records:#?}\nno-trade rows: {rows:#?}")
}

fn report<'a>(reports: &'a [(&str, TickReport)], name: &str) -> &'a TickReport {
    &reports
        .iter()
        .find(|(held, _)| *held == name)
        .unwrap_or_else(|| panic!("no tick {name}"))
        .1
}

fn link_kinds(rig: &Rig) -> BTreeMap<String, i64> {
    let db = rig.db("runtime.sqlite");
    let mut stmt = db
        .prepare("SELECT kind, count(*) FROM decision_tape_link GROUP BY kind")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// The facts journaled from `source`, in journal order: `(occurred instant,
/// revision)` of each.
fn journaled_from(rig: &Rig, source: &str) -> Vec<(i64, i64)> {
    let db = rig.db("runtime.sqlite");
    let mut stmt = db
        .prepare(
            "SELECT json_extract(input.value, '$.input.fact.occurred_at_ns'), \
                    json_extract(input.value, '$.input.fact.revision') \
             FROM runner_journal, json_each(runner_journal.recorded_json, '$.inputs') AS input \
             WHERE json_extract(input.value, '$.source') = ?1 \
             ORDER BY runner_journal.journal_seq, input.key",
        )
        .unwrap();
    stmt.query_map([source], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

// ── one session ─────────────────────────────────────────────────────────────

/// The day end to end: every tick that changed something commits, and the
/// commits carry discovery, the scenario, the trigger, the entry and its lot,
/// the fill, the protective exit and its fill, the close and the seal — with
/// the trial registered against the lake generations the run read. The daily
/// history reached only the replay's start, common truth rolled the daily
/// feed up into weeks the scan decided on, and derived the session activity
/// from the prints.
#[test]
fn one_session_runs_from_discovery_to_the_sealed_run() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    let reports = session(&mut rig, Restarts::None);

    for (name, report) in &reports {
        assert!(report.refused.is_none(), "{name} was refused");
        assert!(
            report.escalations.is_empty(),
            "{name}: {:?}",
            report.escalations
        );
        if *name != "seal" {
            assert!(report.receipt.is_some(), "{name} committed nothing");
        }
    }
    assert_eq!(
        *rig.backfilled.borrow(),
        [day(8, 55, 0)],
        "a first boot replays nothing: the daily history reaches its own instant — a \
         generation committed since midnight is history it holds — and no later"
    );
    let warm = report(&reports, "warm-1");
    assert_eq!(warm.inputs, BUDGET, "the first warm-up tick is the budget");
    let rest = report(&reports, "warm-2");
    assert_eq!(warm.inputs + rest.inputs, warmup_inputs());

    // The runtime's readiness: the runner answers for common truth.
    let statements = rig
        .runner()
        .observe(ServiceKind::Runtime, time(day(9, 0, 3)))
        .expect("observed");
    let conditions: BTreeSet<ReadyCondition> = statements
        .iter()
        .map(|statement| statement.condition())
        .collect();
    assert_eq!(
        conditions,
        BTreeSet::from([
            ReadyCondition::CalendarLoaded,
            ReadyCondition::CommonTruthHealth
        ])
    );

    // Discovery and the scenario wait for the breakout.
    let scenario = report(&reports, "scenario");
    assert!(scenario.no_trades >= 1, "the waiting entry is recorded");
    assert_eq!(
        scenario.reaction_ns.len(),
        1,
        "one REACTION sample per tick whose views reached the scan"
    );

    // The trigger commits its plan and the lot in one tick.
    let trigger = report(&reports, "trigger");
    assert_eq!(trigger.entries, 1);
    assert_eq!(trigger.exits, 0);
    let entry = &trigger.receipt.as_ref().unwrap().admitted[0];
    assert_eq!(entry, &format!("buy:{}@{}", candidate(), day(9, 15, 1)));
    assert_eq!(
        trigger.receipt.as_ref().unwrap().position_versions.len(),
        1,
        "the entry's lot is opened in the entry's commit"
    );
    // The decisions read the weeks common truth rolled up from the daily feed.
    let weekly = rig
        .strings("SELECT record_json FROM no_trade_record WHERE record_json LIKE '%fact:kr-w1:%'");
    assert!(!weekly.is_empty(), "no decision read a rolled-up week");

    let filled = report(&reports, "filled");
    assert_eq!((filled.entries, filled.exits), (0, 0));

    let breach = report(&reports, "breach");
    assert_eq!(breach.exits, 1, "the print below the stop exits");
    assert_eq!(breach.entries, 0);
    let exited = report(&reports, "exited");
    assert_eq!(exited.closed.len(), 1, "the exit's fill closes the lot");
    let shares: i64 = rig
        .db("execution.sqlite")
        .query_row("SELECT sum(qty_raw) FROM fills", [], |r| r.get(0))
        .unwrap();
    assert_eq!(shares, 2 * SHARES, "the entry and the exit filled whole");

    let seal = report(&reports, "seal");
    assert_eq!(seal.sealed.len(), 1);
    assert_eq!(seal.sealed[0].account_id, ACCOUNT);
    assert_eq!(seal.sealed[0].run_id, "run:KR-RUNNER-1:2026-09-22");
    assert_eq!(seal.trials.len(), 1);
    assert_eq!(seal.trials[0].recorded, Recorded::Inserted);
    assert_eq!(rig.runner().run_of(ACCOUNT), None, "the run is sealed");
    assert_eq!(rig.count("SELECT count(*) FROM decision_tape_seal"), 1);
    let specs = rig.strings("SELECT spec_json FROM trial_registry");
    let [spec] = specs.as_slice() else {
        panic!("one trial: {specs:?}")
    };
    let spec: Value = serde_json::from_str(spec).expect("a spec");
    let generations: Vec<&str> = spec["data_generations"]
        .as_array()
        .expect("generations")
        .iter()
        .map(|generation| generation.as_str().expect("a generation"))
        .collect();
    assert!(
        generations.iter().any(|g| g.contains("date=2026-09-22"))
            && generations.iter().any(|g| g.contains("period=2026-09")),
        "the trial names the prints and the daily bars the run read: {generations:?}"
    );
    assert!(
        !generations.iter().any(|g| g.contains("date=2026-09-21")),
        "and nothing it did not read"
    );
    assert_eq!(
        spec["data_window"]["start_ns"],
        json!(day(9, 0, 1)),
        "declared when the run opened"
    );
    assert_eq!(spec["data_window"]["end_ns"], json!(day(15, 40, 0)));
    assert_eq!(spec["strategy_package"]["strategy_package_id"], json!(S04));

    let kinds = link_kinds(&rig);
    for kind in [
        "CANDIDATE_TRANSITION",
        "SCENARIO_REVISION",
        "ENTRY_PM_INTENT",
        "CAPITAL_DECISION",
        "ORDER_INTENT",
        "FILL",
        "POSITION_MUTATION",
        "OUTCOME",
    ] {
        assert!(kinds.contains_key(kind), "no {kind} link: {kinds:?}");
    }
    assert_eq!(kinds["ORDER_INTENT"], 2, "the entry and the exit");
    assert_eq!(kinds["FILL"], 2, "the entry's fill and the exit's");
    assert_eq!(rig.entry(), Some(EntryState::Active));

    // The session activity the host derived from the served prints (the
    // first print proves the route and is not served).
    let activity = rig.activity(day(15, 40, 0));
    assert_eq!(
        activity.values.get("session_volume"),
        Some(&fixed(4 * PRINT_VOLUME))
    );
    assert_eq!(
        activity.values.get("session_start_ns"),
        Some(&fixed(day(9, 0, 0)))
    );
    assert!(!rig.runtime().snapshot().fenced);
}

// ── the counterfactual arms change no decision ──────────────────────────────

/// Every row of every table of `file` but the display facts (`runtime_mark`,
/// `runtime_valuation`, `runtime_heartbeat`, `no_trade_outcome`,
/// `counterfactual_arm`) and the writer lease, as sorted text: the decision
/// side's whole durable state.
fn decision_state(rig: &Rig, file: &str) -> Vec<String> {
    const DISPLAY: [&str; 12] = [
        "runtime_mark",
        "runtime_valuation",
        "runtime_heartbeat",
        "no_trade_outcome",
        "counterfactual_arm",
        "candidate_tag",
        "runner_sector_rs",
        "runner_sector_member",
        "runner_structure_zone",
        "runner_session_floor",
        "runner_candidate_lists",
        "runner_candidate_list_events",
    ];
    let db = rig.db(file);
    let tables: Vec<String> = {
        let mut stmt = db
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap();
        stmt.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let mut rows = Vec::new();
    for table in tables {
        if DISPLAY.contains(&table.as_str())
            || table.contains("lease")
            || table.starts_with("sqlite_")
        {
            continue;
        }
        let mut stmt = db.prepare(&format!("SELECT * FROM [{table}]")).unwrap();
        let columns = stmt.column_count();
        let mut out = stmt
            .query_map([], |r| {
                (0..columns)
                    .map(|i| {
                        r.get::<_, rusqlite::types::Value>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap()
            .map(|row| format!("{table}: {}", row.unwrap().join(" | ")))
            .collect::<Vec<_>>();
        rows.append(&mut out);
    }
    rows.sort();
    rows
}

/// The fixture lake with the daily bars of 09-22 (the fixture day), 09-23 and
/// 09-24 added to the daily feed's month, each received at 16:05 its day:
/// 09-22 and 09-24 trade below the lot's stop 10 050, 09-23 opens at 10 100.
fn lake_with_later_sessions() -> Temp {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "runner-golden");
    let later = |session: &str, open: i64, high: i64, low: i64, close: i64| {
        let session = date(session);
        BarRow {
            open,
            high,
            low,
            ..daily_row(session, close, 0, kst(session, 16, 5, 0))
        }
    };
    let mut daily = september();
    daily.push(later("2026-09-22", 10_000, 10_600, 9_840, 9_900));
    daily.push(later("2026-09-23", 10_100, 10_200, 10_000, 10_100));
    daily.push(later("2026-09-24", 10_000, 10_050, 9_500, 9_600));
    for (partition, rows) in [(PARTITION, today()), (HISTORY, yesterday()), (DAILY, daily)] {
        writer
            .commit(&CommitUnit {
                partition: partition.to_string(),
                rows,
                source_revisions: Vec::new(),
            })
            .expect("committed generation");
    }
    lake
}

/// `STRATEGY.md` §5-1 X-1 and the RVOL pace on the accumulation's own basis
/// (`regular_sessions.rs`, 2026-10-05): the first print after a KR session's
/// open sets what the instrument's session is measured against — as knowable
/// at the open, once — and the tick reports it with what it read
/// (`TickReport::session_inputs`, `TickReport::x1_floors`). With thirty past
/// sessions of minutes in the lake — the instruments' at the daily volume, so
/// the baseline is the daily bars' 1,000,000 shares, beside a 500-wide
/// cap-eligible cohort whose regular-session turnover puts the recalibrated
/// floor under the clamp — the session is paced against 1,000,000 and floored
/// at 10억 (`regular_quantile_clamped_low`). Without them both are not ready,
/// said so, and absent from the activity.
#[test]
fn the_first_print_of_a_session_measures_it_against_its_regular_inputs() {
    use stock_host::composition::regular_sessions::RvolBaseline;
    use stock_strategy::x1_floor::{X1Basis, X1Floor};

    let instrument_inputs = |reports: &[(&str, TickReport)]| {
        reports
            .iter()
            .flat_map(|(_, report)| report.session_inputs.iter())
            .filter(|record| record.instrument == INSTRUMENT)
            .cloned()
            .collect::<Vec<_>>()
    };
    let x1_floors = |reports: &[(&str, TickReport)]| {
        reports
            .iter()
            .flat_map(|(_, report)| report.x1_floors.iter())
            .cloned()
            .collect::<Vec<_>>()
    };

    // No minutes in the lake.
    let bare = lake();
    let mut rig = Rig::new(&bare.0);
    let reports = morning(&mut rig, Restarts::None);
    let inputs = instrument_inputs(&reports);
    assert_eq!(
        inputs.len(),
        1,
        "once per instrument and session: {inputs:?}"
    );
    assert_eq!(inputs[0].session, date("2026-09-22"));
    assert_eq!(inputs[0].cutoff_ns, day(9, 0, 0));
    assert!(
        matches!(
            inputs[0].baseline,
            RvolBaseline::NotReady { sessions: 0, .. }
        ),
        "{inputs:?}"
    );
    let x1 = x1_floors(&reports);
    assert_eq!(x1.len(), 1, "one reading for the session: {x1:?}");
    assert!(matches!(x1[0].floor, X1Floor::NotReady(_)), "{x1:?}");
    let activity = rig.activity(day(9, 15, 2));
    for basis in ["rvol_baseline_basis", "turnover_floor_basis"] {
        assert_eq!(activity.codes[basis], "regular_basis_not_ready", "{basis}");
    }
    assert!(!activity.values.contains_key("tick_rvol"));
    assert!(!activity.values.contains_key("turnover_floor"));

    // Thirty sessions of minutes before the session.
    let minutes = lake();
    let sessions: Vec<NaiveDate> = open_days()
        .range(..date("2026-09-22"))
        .rev()
        .take(30)
        .copied()
        .collect();
    let cohort = regular_history::kr_cohort(500, 10);
    let days: Vec<(NaiveDate, Vec<regular_history::Day>)> = sessions
        .iter()
        .map(|session| {
            let mut rows = cohort.clone();
            rows.push((INSTRUMENT.to_owned(), 10_000, DAILY_VOLUME));
            rows.push((OTHER.to_owned(), 10_000, DAILY_VOLUME));
            (*session, rows)
        })
        .collect();
    regular_history::commit_sessions(&minutes.0, MarketId::Kr, &days);
    let analysis = minutes.0.join("analysis");
    std::fs::create_dir_all(&analysis).expect("analysis lake");
    let ids: Vec<&str> = cohort.iter().map(|(id, _, _)| id.as_str()).collect();
    kr_status::board_caps(
        &analysis,
        &ids,
        date("2026-08-01"),
        2e11,
        kst(date("2026-08-01"), 18, 0, 0),
    );
    let mut rig = Rig::new(&minutes.0);
    let reports = morning(&mut rig, Restarts::None);
    let inputs = instrument_inputs(&reports);
    assert_eq!(inputs.len(), 1, "{inputs:?}");
    match &inputs[0].baseline {
        RvolBaseline::Ready {
            mean_volume,
            sessions,
            first,
            last,
            skipped,
        } => {
            assert_eq!(*mean_volume, 1_000_000.0);
            assert_eq!((*sessions, *skipped), (20, 0));
            assert_eq!((*first, *last), (date("2026-08-25"), date("2026-09-21")));
        }
        other => panic!("{other:?}"),
    }
    let x1 = x1_floors(&reports);
    let [reading] = x1.as_slice() else {
        panic!("one reading: {x1:?}");
    };
    assert_eq!(reading.latest, date("2026-09-21"));
    assert_eq!(reading.anchor, Some(date("2026-09-01")));
    assert_eq!(reading.cutoff_ns, day(9, 0, 0));
    let X1Floor::Ready(floor) = &reading.floor else {
        panic!("not ready: {reading:?}");
    };
    assert_eq!(floor.basis, X1Basis::RegularQuantileClampedLow);
    assert_eq!(floor.value, 1_000_000_000.0);
    let activity = rig.activity(day(9, 15, 2));
    assert_eq!(activity.codes["rvol_baseline_basis"], "regular_session");
    assert_eq!(
        activity.codes["turnover_floor_basis"],
        "regular_quantile_clamped_low"
    );
    assert_eq!(
        activity.values["turnover_floor"],
        Fixed::new(1_000_000_000, 0).expect("won")
    );
    assert!(activity.values.contains_key("tick_rvol"));
}

/// G2 strategy audit M4 (lead 10-18: the key namespace pinned end to end): the time-of-day
/// profiles a held lot's strong-band confirmation reads are the ones the derivation set with its
/// instrument's session inputs (`ensure_session_inputs`, keyed by the views' instrument id) — the
/// lot's instrument id is the same id, so the held lot reads them (thirty sessions of minutes
/// before the session: twenty profiles on the session's share count), never
/// `TOD_PROFILES_NOT_SET`; the session and its regular open come with them.
#[test]
fn a_held_lot_reads_the_time_of_day_profiles_its_views_set() {
    let minutes = lake();
    let sessions: Vec<NaiveDate> = open_days()
        .range(..date("2026-09-22"))
        .rev()
        .take(30)
        .copied()
        .collect();
    // The lake of `the_first_print_of_a_session_measures_it_against_its_regular_inputs`.
    let cohort = regular_history::kr_cohort(500, 10);
    let days: Vec<(NaiveDate, Vec<regular_history::Day>)> = sessions
        .iter()
        .map(|session| {
            let mut rows = cohort.clone();
            rows.push((INSTRUMENT.to_owned(), 10_000, DAILY_VOLUME));
            rows.push((OTHER.to_owned(), 10_000, DAILY_VOLUME));
            (*session, rows)
        })
        .collect();
    regular_history::commit_sessions(&minutes.0, MarketId::Kr, &days);
    let analysis = minutes.0.join("analysis");
    std::fs::create_dir_all(&analysis).expect("analysis lake");
    let ids: Vec<&str> = cohort.iter().map(|(id, _, _)| id.as_str()).collect();
    kr_status::board_caps(
        &analysis,
        &ids,
        date("2026-08-01"),
        2e11,
        kst(date("2026-08-01"), 18, 0, 0),
    );
    let mut rig = Rig::new(&minutes.0);
    morning(&mut rig, Restarts::None);
    let runner = rig.runner();
    let held: Vec<String> = runner
        .manage()
        .lots()
        .map(|lot| lot.instrument().to_owned())
        .collect();
    assert_eq!(held, [INSTRUMENT], "the entry's lot is held");
    let tod = runner
        .held_tod_profiles(MarketId::Kr, &held[0], day(9, 15, 2))
        .expect("a session day");
    assert_eq!(
        (tod.session, tod.open_ns),
        (date("2026-09-22"), day(9, 0, 0))
    );
    match &tod.profiles {
        Ok(profiles) => assert_eq!(profiles.len(), 20, "the baseline's sessions"),
        Err(why) => panic!("the held lot's id finds no profiles the views set: {why}"),
    }
}

/// Restart = continuous across a re-collect (`regular_sessions.rs`, "As of
/// the open"): a past day re-committed after the session opened — a
/// `--revise` backfill of 2026-09-21 at 09:02:30 — is not the session's. The
/// run measured the session at its first print, before the re-collect; a
/// restart at 09:03 replays the journal against the book it reads then, as of
/// the open, and measures the session the same: one baseline, one pace. The
/// instrument's k-th newest session traded `1,000,000 + 1,000 k`, so the
/// baseline — `1,000,000 + 1,000 × (0 + … + 19) / 20` = 1,009,500 — would move
/// had the restart walked past the re-collected day.
#[test]
fn a_restart_after_an_after_open_recollect_measures_the_session_as_the_run_did() {
    use stock_host::composition::regular_sessions::RvolBaseline;

    let run = |restart: bool| {
        let minutes = lake();
        let sessions: Vec<NaiveDate> = open_days()
            .range(..date("2026-09-22"))
            .rev()
            .take(30)
            .copied()
            .collect();
        let days: Vec<(NaiveDate, Vec<regular_history::Day>)> = sessions
            .iter()
            .enumerate()
            .map(|(k, session)| {
                let k = i64::try_from(k).expect("index");
                (
                    *session,
                    vec![
                        (INSTRUMENT.to_owned(), 10_000, DAILY_VOLUME + 1_000 * k),
                        (OTHER.to_owned(), 10_000, DAILY_VOLUME),
                    ],
                )
            })
            .collect();
        regular_history::commit_sessions(&minutes.0, MarketId::Kr, &days);
        let mut rig = Rig::new(&minutes.0);
        rig.boot(day(8, 55, 0));
        let mut reports = Vec::new();
        for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
            reports.push(rig.tick(at));
        }
        regular_history::commit_session_at(
            &minutes.0,
            MarketId::Kr,
            date("2026-09-21"),
            &[(INSTRUMENT.to_owned(), 10_000, 5 * DAILY_VOLUME)],
            1,
            day(9, 2, 30),
        );
        if restart {
            rig.restart(day(9, 3, 0));
        }
        reports.push(rig.tick(day(9, 4, 0)));
        let baselines: Vec<RvolBaseline> = reports
            .iter()
            .flat_map(|report| report.session_inputs.iter())
            .filter(|record| record.instrument == INSTRUMENT)
            .map(|record| record.baseline.clone())
            .collect();
        let activity = rig.activity(day(9, 4, 0));
        (baselines, activity)
    };
    let (continuous, measured) = run(false);
    let [baseline] = continuous.as_slice() else {
        panic!("one baseline for the session: {continuous:?}");
    };
    assert!(
        matches!(baseline, RvolBaseline::Ready { mean_volume, .. } if *mean_volume == 1_009_500.0),
        "{baseline:?}"
    );
    let (restarted, remeasured) = run(true);
    assert!(
        !restarted.is_empty() && restarted.iter().all(|again| again == baseline),
        "{restarted:?}"
    );
    assert_eq!(remeasured.values["tick_rvol"], measured.values["tick_rvol"]);
    assert_eq!(remeasured.codes, measured.codes);
}

#[test]
fn the_counterfactual_arms_change_no_decision() {
    let lake = lake_with_later_sessions();
    let run = |arms: bool| {
        let mut rig = Rig::new(&lake.0);
        rig.display = Some(DisplayPublisher::new(4_242).with_counterfactual_arms(arms));
        let mut reports = session(&mut rig, Restarts::None);
        let later = |rig: &mut Rig, at: i64| {
            rig.tick_with(at, BUDGET)
                .unwrap_or_else(|error| panic!("the tick at {at} failed: {error:?}"))
        };
        reports.push((
            "next-day",
            later(&mut rig, kst(date("2026-09-23"), 16, 10, 0)),
        ));
        reports.push((
            "day-after",
            later(&mut rig, kst(date("2026-09-24"), 16, 10, 0)),
        ));
        for (name, report) in &reports {
            assert!(report.refused.is_none(), "{name} was refused");
        }
        let arms_rows = rig.count("SELECT count(*) FROM counterfactual_arm");
        let state = (
            decision_state(&rig, "runtime.sqlite"),
            decision_state(&rig, "execution.sqlite"),
        );
        let pass = {
            let runtime = rig.runtime.as_ref().expect("runtime");
            let runner = rig.runner.as_ref().expect("runner");
            runner
                .counterfactual_arms(runtime, kst(date("2026-09-24"), 16, 11, 0))
                .expect("the arms pass reads")
        };
        (state, arms_rows, pass)
    };
    let (with_arms, written_on, after_on) = run(true);
    let (without_arms, written_off, after_off) = run(false);
    assert_eq!(written_off, 0, "off writes no arm");
    assert_eq!(
        written_on, 3,
        "on, the candidate's three arms are written: {after_off:?}"
    );
    assert!(
        after_on.rows.is_empty() && after_on.candidates == 0,
        "a written arm is not labelled again: {after_on:?}"
    );
    assert_eq!(
        after_off.rows.len(),
        3,
        "off, the same pass would label the same three arms"
    );
    assert!(
        with_arms
            .0
            .iter()
            .any(|row| row.starts_with("candidate_record:")),
        "the dump holds the decision tables"
    );
    assert_eq!(
        with_arms.0.len(),
        without_arms.0.len(),
        "runtime.sqlite rows ({written_on} arm rows written with the arms on)"
    );
    for (on, off) in with_arms.0.iter().zip(&without_arms.0) {
        assert_eq!(on, off, "runtime.sqlite differs");
    }
    assert_eq!(with_arms.1, without_arms.1, "execution.sqlite differs");
}

/// The §19 scan setup facts of `instrument` judged on 2026-09-21 (the
/// screen's as-of session of the fixture day), published that evening: one
/// candidate-shaped `A1_52W_HIGH` T2 — and beside them its §3-2a
/// selection-quality run of the same session: rule ⓐ 1, rule ⓑ `MISSING`.
fn scan_setup_facts(lake: &Path, instrument: &str) {
    use stock_analysis::feature_commit::{OwnedFeature, commit_features, month_of};
    let ids = kr_status::list_tickers(
        lake,
        &[INSTRUMENT, OTHER],
        kst(date("2026-09-01"), 0, 0, 0) - 400 * DAY,
    );
    let id = ids[instrument].as_str();
    let at = kst(date("2026-09-21"), 21, 30, 0);
    let qty = |feature: &str, value: i64| {
        OwnedFeature::qty(
            id,
            at,
            format!("scan_setup__{feature}"),
            value,
            at,
            "HEALTHY",
        )
    };
    let rows = vec![
        qty("as_of", 20_260_921),
        qty("scanned", 1),
        qty("a1_52w_high_t2__bucket", 1),
        qty("a1_52w_high_t2__proximity_ok", 1),
        qty("a1_52w_high_t2__observe_only", 0),
    ];
    let features = lake.join("features");
    std::fs::create_dir_all(&features).expect("features lake");
    commit_features(
        &features,
        rows,
        |row| {
            Ok(stock_domain::lake::instrument_features_segment(
                MarketId::Kr,
                "scan_setup",
                &month_of(row.ts_ns)?,
            ))
        },
        "fixture",
        &["fixture".to_string()],
        false,
    )
    .expect("scan_setup rows");
    let select = vec![
        OwnedFeature::qty(
            id,
            at,
            "scrin_select__session".into(),
            20_260_921,
            at,
            "HEALTHY",
        ),
        OwnedFeature::qty(
            id,
            at,
            "scrin_select__rule_a_trend_cash".into(),
            1,
            at,
            "HEALTHY",
        ),
        OwnedFeature::missing(id, at, "scrin_select__rule_b_high_value".into(), "QTY", at),
    ];
    commit_features(
        &features,
        select,
        |row| {
            Ok(stock_domain::lake::instrument_features_segment(
                MarketId::Kr,
                "scrin_select",
                &month_of(row.ts_ns)?,
            ))
        },
        "fixture",
        &["fixture".to_string()],
        false,
    )
    .expect("scrin_select rows");
}

/// The candidate tag pass (`composition/candidate_tags.rs`, generation 15) is
/// observation only: the same session with the pass on and off leaves the
/// decision tables of both state files identical, while on, the discovered
/// candidate gets its one row — tagged on the session it was discovered on,
/// screened at or after its discovery — and a later pass writes nothing more.
/// The §19 scan setup facts (weight 0) reach that row and nothing else: the
/// same session with a candidate-shaped setup published for the instrument
/// leaves the decision tables identical too, and only its tag row differs.
#[test]
fn the_candidate_tags_change_no_decision() {
    // One lake for every run (its path is in the sources' provenance): the
    // setup facts are published into it before the last.
    let lake = lake_with_later_sessions();
    let run = |lake: &Temp, tags: bool| {
        let mut rig = Rig::new(&lake.0);
        rig.display = Some(DisplayPublisher::new(4_242).with_candidate_tags(tags));
        let reports = session(&mut rig, Restarts::None);
        for (name, report) in &reports {
            assert!(report.refused.is_none(), "{name} was refused");
        }
        let rows = rig.strings("SELECT tags_json FROM candidate_tag ORDER BY candidate_id");
        let candidates = rig.count("SELECT count(*) FROM candidate_record");
        let state = (
            decision_state(&rig, "runtime.sqlite"),
            decision_state(&rig, "execution.sqlite"),
        );
        let again = {
            let runtime = rig.runtime.as_ref().expect("runtime");
            let runner = rig.runner.as_mut().expect("runner");
            runner
                .candidate_tags(runtime, day(15, 41, 0))
                .expect("the tag pass reads")
        };
        (state, rows, candidates, again)
    };
    let (with_tags, rows_on, candidates, again_on) = run(&lake, true);
    let (without_tags, rows_off, _, again_off) = run(&lake, false);
    scan_setup_facts(&lake.0, INSTRUMENT);
    let (with_facts, rows_facts, candidates_facts, _) = run(&lake, true);
    assert!(rows_off.is_empty(), "off writes no tag row");
    assert_eq!(
        rows_on.len() as i64,
        candidates,
        "on, every discovered candidate gets one row"
    );
    assert!(
        again_on.rows.is_empty(),
        "a recorded candidate is not recorded again: {again_on:?}"
    );
    assert_eq!(
        again_off.rows.len() as i64,
        candidates,
        "off, the same pass would record the same candidates"
    );
    for text in &rows_on {
        let doc: stock_strategy::candidate_tags::CandidateTagsDoc =
            serde_json::from_str(text).expect("a candidate_tags.v1 document");
        assert_eq!(doc.schema, "candidate_tags.v1");
        assert!(doc.screened_at_ns >= doc.decided_at_ns, "{doc:?}");
        assert_eq!(
            doc.status,
            stock_strategy::candidate_tags::TagStatus::Tagged,
            "discovered and screened on one session: {doc:?}"
        );
        assert!(doc.as_of_bar_ns.is_some());
        assert!(
            doc.tags.iter().all(|t| t.family != "unregistered"),
            "only producer tags: {doc:?}"
        );
        assert!(
            doc.tags.iter().chain(&doc.undecided).count() > 0,
            "the screen decided or left undecided something: {doc:?}"
        );
    }
    assert_eq!(with_tags.0, without_tags.0, "runtime.sqlite differs");
    assert_eq!(with_tags.1, without_tags.1, "execution.sqlite differs");

    // The setup facts: the same decisions, the same candidates; the row of
    // the instrument with facts records them, a row without facts leaves every
    // setup tag undecided.
    assert_eq!(
        with_facts.0, without_tags.0,
        "runtime.sqlite differs (setups)"
    );
    assert_eq!(
        with_facts.1, without_tags.1,
        "execution.sqlite differs (setups)"
    );
    assert_eq!(candidates_facts, candidates);
    let docs = |rows: &[String]| -> Vec<stock_strategy::candidate_tags::CandidateTagsDoc> {
        rows.iter()
            .map(|text| serde_json::from_str(text).expect("a candidate_tags.v1 document"))
            .collect()
    };
    let has = |doc: &stock_strategy::candidate_tags::CandidateTagsDoc, tag: &str, present: bool| {
        let list = if present { &doc.tags } else { &doc.undecided };
        list.iter().any(|t| t.tag == tag)
    };
    let mut recorded = 0;
    for doc in docs(&rows_facts) {
        assert_eq!(doc.rule, "candidate-tags.2026-10-18.1");
        if doc.instrument_id == INSTRUMENT {
            assert!(has(&doc, "SCAN_SETUP_SCANNED", true), "{doc:?}");
            assert!(has(&doc, "SETUP_A1_52W_HIGH_T2", true), "{doc:?}");
            assert!(has(&doc, "SETUP_A1_52W_HIGH_T2_SHAPED", true), "{doc:?}");
            assert!(
                doc.undecided
                    .iter()
                    .all(|t| !t.family.starts_with("scan_setup")),
                "{doc:?}"
            );
            // §3-2a: judged, rule ⓐ present, rule ⓑ MISSING = undecided (not absent),
            // all in their own family.
            assert!(has(&doc, "SELECT_QUALITY_JUDGED", true), "{doc:?}");
            assert!(has(&doc, "SELECT_QUALITY_TREND_CASH", true), "{doc:?}");
            assert!(has(&doc, "SELECT_QUALITY_HIGH_VALUE", false), "{doc:?}");
            assert!(!has(&doc, "SELECT_QUALITY_HIGH_VALUE", true), "{doc:?}");
            assert!(
                doc.tags
                    .iter()
                    .chain(&doc.undecided)
                    .filter(|t| t.tag.starts_with("SELECT_QUALITY_"))
                    .all(|t| t.family == "select_quality"),
                "{doc:?}"
            );
            // SB-16: the fixture's selection run predates the D3 filter fields — the family is
            // undecided (never clear), in its own family.
            assert!(has(&doc, "D3_FILTER_JUDGED", false), "{doc:?}");
            assert!(has(&doc, "D3_FILTER_HIT", false), "{doc:?}");
            assert!(!has(&doc, "D3_FILTER_HIT", true), "{doc:?}");
            recorded += 1;
        } else {
            assert!(has(&doc, "SCAN_SETUP_SCANNED", false), "{doc:?}");
            assert!(has(&doc, "SELECT_QUALITY_JUDGED", false), "{doc:?}");
            assert!(has(&doc, "SELECT_QUALITY_TREND_CASH", false), "{doc:?}");
        }
    }
    assert!(recorded > 0, "a candidate of {INSTRUMENT} was tagged");
    for doc in docs(&rows_on) {
        assert!(has(&doc, "SCAN_SETUP_SCANNED", false), "{doc:?}");
        assert!(has(&doc, "SETUP_A1_52W_HIGH_T2_SHAPED", false), "{doc:?}");
        // No selection run: every selection tag undecided, none present.
        assert!(has(&doc, "SELECT_QUALITY_JUDGED", false), "{doc:?}");
        assert!(has(&doc, "SELECT_QUALITY_TREND_CASH", false), "{doc:?}");
        assert!(!has(&doc, "SELECT_QUALITY_TREND_CASH", true), "{doc:?}");
    }
    // Apart from the setup and selection tags, the rows are the same.
    let strip = |mut doc: stock_strategy::candidate_tags::CandidateTagsDoc| {
        let observed = |family: &str| {
            family.starts_with("scan_setup") || family == "select_quality" || family == "d3_filter"
        };
        doc.tags.retain(|t| !observed(&t.family));
        doc.undecided.retain(|t| !observed(&t.family));
        doc
    };
    assert_eq!(
        docs(&rows_facts).into_iter().map(strip).collect::<Vec<_>>(),
        docs(&rows_on).into_iter().map(strip).collect::<Vec<_>>()
    );
}

/// The runner's display facts (`composition/runner_facts.rs`, generation 17)
/// are observation only: the same session with the pass on and off leaves the
/// decision tables of both state files identical, while on, the market's
/// sector cross-section, the instruments' zones and the session's X-1 floor
/// are published — each document as its owner validates it — and off nothing
/// is. So are the watch and candidate lists (FLOW-1018 §1-3, generation 28):
/// at the session's end every ready candidate whose lot is not open is on one
/// — a `WATCH` entry on the watch list, a triggered one on the candidate list —
/// and each published row validates, scored `PREVIEW` and `UNJUDGED` with the
/// reasons, where its latest move put it and since that move.
#[test]
fn the_runner_facts_change_no_decision() {
    let lake = lake_with_later_sessions();
    let run = |facts: bool| {
        let mut rig = Rig::new(&lake.0);
        rig.display = Some(DisplayPublisher::new(4_242).with_runner_facts(facts));
        let reports = session(&mut rig, Restarts::None);
        for (name, report) in &reports {
            assert!(report.refused.is_none(), "{name} was refused");
        }
        let sections = rig.strings("SELECT map_json FROM runner_sector_rs ORDER BY market");
        let members = rig.count("SELECT count(*) FROM runner_sector_member");
        let zones =
            rig.strings("SELECT zone_json FROM runner_structure_zone ORDER BY instrument_id");
        let floors = rig.strings(
            "SELECT floor_json FROM runner_session_floor ORDER BY market, session, instrument_id",
        );
        let lists = (
            rig.strings("SELECT list_json FROM runner_candidate_lists ORDER BY candidate_id"),
            rig.strings(
                "SELECT event_json FROM runner_candidate_list_events \
                 ORDER BY at_ns, candidate_id, kind",
            ),
            rig.count(
                "SELECT count(*) FROM candidate_record WHERE state = 'SCENARIO_READY' \
                 AND entry_state IN ('WATCH', 'ARMED', 'TRIGGERED', 'ORDER_PENDING')",
            ),
            rig.runner
                .as_mut()
                .expect("runner")
                .candidate_lists(day(15, 41, 0)),
            rig.runtime
                .as_mut()
                .expect("runtime")
                .published_candidate_lists()
                .expect("the published rows read back"),
        );
        let state = (
            decision_state(&rig, "runtime.sqlite"),
            decision_state(&rig, "execution.sqlite"),
        );
        (state, sections, members, zones, floors, lists)
    };
    let (with_facts, sections, members, zones, floors, lists) = run(true);
    let (without_facts, sections_off, members_off, zones_off, floors_off, lists_off) = run(false);
    assert!(
        sections_off.is_empty()
            && members_off == 0
            && zones_off.is_empty()
            && floors_off.is_empty()
            && lists_off.0.is_empty()
            && lists_off.1.is_empty(),
        "off writes nothing"
    );
    {
        use stock_host::composition::candidate_lists::List;
        use stock_strategy::runner_facts::{RunnerCandidateListDoc, RunnerCandidateListEventDoc};
        let (rows, moves, ready, pass, read_back) = &lists;
        assert_eq!(
            pass.members.len() as i64,
            *ready,
            "every ready candidate whose lot is not open is listed: {pass:?}"
        );
        for member in &pass.members {
            match member.entry_state {
                "WATCH" => assert_eq!(member.list, List::Watch, "{member:?}"),
                "TRIGGERED" | "ORDER_PENDING" => {
                    assert_eq!(member.list, List::Candidate, "{member:?}");
                }
                "ARMED" => {}
                other => panic!("an entry {other} is listed: {member:?}"),
            }
        }
        let moves: Vec<RunnerCandidateListEventDoc> = moves
            .iter()
            .map(|text| serde_json::from_str(text).expect("a runner_candidate_list_event.v1"))
            .collect();
        for event in &moves {
            event.validate().expect("the move validates");
        }
        let docs: Vec<RunnerCandidateListDoc> = rows
            .iter()
            .map(|text| serde_json::from_str(text).expect("a runner_candidate_lists.v1 document"))
            .collect();
        assert_eq!(
            read_back, &docs,
            "a restarted display pass reads the rows back"
        );
        for doc in docs {
            doc.validate().expect("the row validates");
            assert_eq!(
                (doc.score_basis.as_str(), doc.first_filter.as_str()),
                ("PREVIEW", "UNJUDGED"),
                "{doc:?}"
            );
            // No junk run in the rig: the first filter is not judged, and says why (T1.1).
            assert_eq!(
                doc.first_filter_reason.as_deref(),
                Some("LISTS_FIRST_FILTER_UNJUDGED{why=JUNK_RUN_NOT_READ}")
            );
            assert_eq!(
                doc.arm_distance_atr_blank_reason.as_deref(),
                Some("LISTS_ARM_DISTANCE_NOT_STATED")
            );
            let last = moves
                .iter()
                .rev()
                .find(|event| event.candidate_id == doc.candidate_id)
                .expect("a listed row was put there by a move");
            assert_eq!(
                (last.to_list.as_str(), last.at_ns),
                (doc.list.as_str(), doc.since_ns),
                "{doc:?}"
            );
        }
    }
    // The session's KR floor, as its inputs were set: this world's lake holds
    // no cohort to place it, so the runner says why.
    assert!(!floors.is_empty(), "on, the session floor is published");
    for text in &floors {
        let doc: stock_strategy::runner_facts::RunnerSessionFloorDoc =
            serde_json::from_str(text).expect("a runner_session_floor.v1 document");
        doc.validate().expect("the floor validates");
        assert_eq!(
            (doc.market.as_str(), doc.instrument_id.as_deref()),
            ("KR", None)
        );
        assert_eq!(
            doc.status,
            stock_strategy::runner_facts::FloorStatus::NotReady,
            "{doc:?}"
        );
        assert!(doc.why.is_some(), "{doc:?}");
        assert!(doc.as_of_ns <= doc.computed_at_ns, "{doc:?}");
        assert!(doc.computed_at_ns <= doc.published_at_ns, "{doc:?}");
    }
    assert!(
        !sections.is_empty(),
        "on, the market's section is published"
    );
    let mut built_members = 0_i64;
    for text in &sections {
        let doc: stock_strategy::runner_facts::RunnerSectorRsDoc =
            serde_json::from_str(text).expect("a runner_sector_rs.v1 document");
        doc.validate().expect("the section validates");
        assert!(doc.computed_at_ns <= doc.published_at_ns, "{doc:?}");
        match doc.status {
            stock_strategy::runner_facts::SectionStatus::NoMap => {
                assert!(doc.why.is_some(), "a NO_MAP section says why: {doc:?}");
            }
            stock_strategy::runner_facts::SectionStatus::Built => {
                built_members += i64::try_from(doc.members + doc.left_out).expect("small");
            }
        }
    }
    assert_eq!(
        members, built_members,
        "member rows are the BUILT sections' members and left out"
    );
    // This world's zones come in on a provider-fed route with the band alone
    // (`tape_facts`): published as they are, no anchor or role invented.
    assert!(!zones.is_empty(), "on, the zones are published");
    for text in &zones {
        let doc: stock_strategy::runner_facts::RunnerZoneDoc =
            serde_json::from_str(text).expect("a runner_structure_zone.v1 document");
        doc.validate().expect("the zone validates");
        assert_eq!(doc.capability, "STRUCTURE.ZONES");
        let band = doc.zone.as_ref().expect("the band");
        assert_eq!(
            (band.lo, band.hi),
            (
                Fixed::new(ZONE_LO, 0).expect("price"),
                Fixed::new(ZONE_HI, 0).expect("price")
            )
        );
        assert!(doc.anchor.is_none() && band.role.is_none(), "{doc:?}");
    }
    assert_eq!(with_facts.0, without_facts.0, "runtime.sqlite differs");
    assert_eq!(with_facts.1, without_facts.1, "execution.sqlite differs");
}

/// The display pass's copy of the session floors (`runner_facts.rs`
/// `hold_floor`, `floor_docs`): the first setting of a session is the one it
/// measures against, a market keeps only its newest session — the other
/// market's stand — and each held floor is published as the very floor the
/// inputs carry, stamped with the publication; one that would not validate is
/// a refusal, not a row.
#[test]
fn the_session_floors_held_are_each_markets_newest_as_first_set() {
    use stock_host::composition::runner_facts::{
        FloorIdentity, HeldFloor, HeldFloors, floor_docs, floor_identity, hold_floor,
    };
    use stock_strategy::runner_facts::FloorStatus;
    use stock_strategy::x1_floor::{X1Basis, X1Floor, X1FloorReading, X1NotReady};

    let day = |text: &str| -> NaiveDate { text.parse().expect("date") };
    let set = |share: f64| {
        X1Floor::Ready(X1FloorReading {
            value: 10_000_000.0 * share,
            basis: X1Basis::RegularVolumeShareOfThreshold,
            raw_quantile: None,
            regular_share: Some(share),
            sample_sessions: 20,
            sample_first: Some(day("2026-09-04")),
            sample_last: Some(day("2026-10-01")),
            skipped_sessions: 0,
        })
    };
    let unset = X1Floor::NotReady(X1NotReady {
        reason: "4 usable regular-session cross-sections, fewer than 10 (0 skipped)".to_owned(),
        sample_sessions: 4,
        skipped_sessions: 0,
    });
    let held_at = |market, floor, as_of_ns, computed_at_ns| HeldFloor {
        market,
        floor,
        anchor: None,
        as_of_ns,
        computed_at_ns,
    };
    let mut held = HeldFloors::new();
    let kr_open = 1_000;
    hold_floor(
        &mut held,
        day("2026-10-02"),
        None,
        held_at(MarketId::Kr, unset.clone(), kr_open, kr_open + 5),
    );
    let us_open = 9_000;
    hold_floor(
        &mut held,
        day("2026-10-01"),
        Some("US:NVDA"),
        held_at(MarketId::Us, set(0.43), us_open, us_open + 1),
    );
    hold_floor(
        &mut held,
        day("2026-10-01"),
        Some("US:AAPL"),
        held_at(MarketId::Us, set(0.38), us_open, us_open + 2),
    );
    // Set again later in the session (a second view): the first stands.
    hold_floor(
        &mut held,
        day("2026-10-01"),
        Some("US:NVDA"),
        held_at(MarketId::Us, set(0.99), us_open, us_open + 50),
    );
    assert_eq!(held.len(), 3);
    // The next US session: the last one's floors give way, KR's stand.
    let next_open = 99_000;
    hold_floor(
        &mut held,
        day("2026-10-02"),
        Some("US:NVDA"),
        held_at(MarketId::Us, set(0.44), next_open, next_open + 1),
    );
    let keys: Vec<(&str, NaiveDate, Option<&str>)> = held
        .keys()
        .map(|(market, session, id)| (*market, *session, id.as_deref()))
        .collect();
    assert_eq!(
        keys,
        [
            ("KR", day("2026-10-02"), None),
            ("US", day("2026-10-02"), Some("US:NVDA"))
        ]
    );

    let published_at = 120_000;
    let mut refusals = Vec::new();
    let docs = floor_docs(&held, published_at, &mut refusals);
    assert!(refusals.is_empty(), "{refusals:?}");
    assert_eq!(docs.len(), 2);
    let kr = &docs[0];
    assert_eq!(
        (kr.status, kr.why.as_deref(), kr.instrument_id.as_deref()),
        (
            FloorStatus::NotReady,
            Some("4 usable regular-session cross-sections, fewer than 10 (0 skipped)"),
            None
        )
    );
    let us = &docs[1];
    assert_eq!(us.status, FloorStatus::Ready);
    assert_eq!(
        (us.value, us.regular_share),
        (Some(4_400_000.0), Some(0.44))
    );
    assert_eq!(
        (us.as_of_ns, us.computed_at_ns, us.published_at_ns),
        (next_open, next_open + 1, published_at)
    );
    let ids: Vec<FloorIdentity> = docs.iter().map(floor_identity).collect();
    assert_eq!(
        ids[1],
        (
            "US".to_owned(),
            day("2026-10-02"),
            Some("US:NVDA".to_owned()),
            next_open + 1
        )
    );

    // Published before it was set: not a row, a refusal naming it.
    let docs = floor_docs(&held, next_open, &mut refusals);
    assert_eq!(docs.len(), 1, "KR's still validates");
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert!(
        refusals[0].contains("US 2026-10-02 US:NVDA"),
        "{refusals:?}"
    );
}

// ── A11 공시 하드블록 ─────────────────────────────────────────────────────────

/// The morning up to the trigger, booted on `acc_inputs`: the tick's report
/// and every no-trade row naming `code`.
fn trigger_under(acc_inputs: Option<PathBuf>, code: &str) -> (TickReport, Vec<String>) {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    let mut config = rig.config();
    config.derivations.acc_inputs = acc_inputs;
    rig.boot_with(config, day(8, 55, 0))
        .expect("the runner boots");
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    rig.reconcile(0, Vec::new(), day(9, 15, 0) + NS / 2);
    let trigger = rig.tick(day(9, 15, 1));
    let rows = rig.strings(&format!(
        "SELECT record_json FROM no_trade_record WHERE record_json LIKE '%{code}%'"
    ));
    (trigger, rows)
}

/// `STRATEGY.md` §5-1 A11 through the runner: a block-grade filing of the 90
/// days before the decision date (2026-09-18 횡령·배임) refuses the trigger
/// `SAFETY_DENY` — no entry, the row names the filing; with no disclosure list
/// named, KR new risk is refused `DATA_NOT_READY` (never read as clear). A
/// warn-grade filing (유상증자) does not block: the normal morning enters.
#[test]
fn an_adverse_filing_or_no_disclosure_list_refuses_the_entry() {
    let blocked_dir = Temp::new();
    let blocked = acc_inputs(
        &blocked_dir.0,
        &[(
            "2026-09-18",
            "주요사항보고서(횡령ㆍ배임 혐의발생)",
            "20260918000321",
        )],
    );
    let (trigger, rows) = trigger_under(Some(blocked), "DISCLOSURE_BLOCK");
    assert_eq!(trigger.entries, 0, "the block filing refuses the entry");
    assert!(
        rows.iter()
            .any(|row| row.contains("SAFETY_DENY") && row.contains("20260918000321")),
        "{rows:#?}"
    );

    let (trigger, rows) = trigger_under(None, "DISCLOSURE_UNKNOWN");
    assert_eq!(trigger.entries, 0, "no list: not clear");
    assert!(
        rows.iter().any(|row| row.contains("DATA_NOT_READY")),
        "{rows:#?}"
    );

    let warn_dir = Temp::new();
    let warn = acc_inputs(
        &warn_dir.0,
        &[(
            "2026-09-21",
            "주요사항보고서(유상증자결정)",
            "20260921000654",
        )],
    );
    let (trigger, _) = trigger_under(Some(warn), "DISCLOSURE_");
    assert_eq!(trigger.entries, 1, "a warn-grade filing does not block");
}

// ── broker truth at the decision ────────────────────────────────────────────

/// The broker's one answer for the instrument, observed at `observed` and
/// valid for `validity`, handed to the runtime — a second on when it only
/// repeats the answer execd holds (`repeats_matched_truth`): a renewal waits
/// for execd's flush.
fn answer_truth(rig: &mut Rig, observed: i64, validity: i64) {
    let observation = ReconcileObservation {
        observation_id: format!("obs-{observed}"),
        account_id: ACCOUNT.to_string(),
        instrument_id: InstrumentId::new(INSTRUMENT).unwrap(),
        observed_at_ns: observed,
        valid_until_ns: observed + validity,
        position_qty: Some(qty(0)),
        orders: Vec::new(),
        scope: ObservationScope::AllOrders,
    };
    rig.execd()
        .reconcile_execution(observation, time(observed))
        .expect("reconciled");
    rig.pump(observed);
    rig.execd()
        .flush_truth_renewals(time(observed + NS))
        .expect("renewals flushed");
    rig.pump(observed + NS);
}

/// The morning up to the trigger with the broker's one answer for the
/// instrument — observed at `.0`, valid for `.1` — or none: the lake and the
/// rig (to go on), the trigger tick's report and every no-trade row naming
/// `code`.
fn trigger_on_truth(
    answer: Option<(i64, i64)>,
    code: &str,
) -> (Temp, Rig, TickReport, Vec<String>) {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    rig.boot(day(8, 55, 0));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    if let Some((observed, validity)) = answer {
        answer_truth(&mut rig, observed, validity);
    }
    let trigger = rig
        .tick_with(day(9, 15, 1), BUDGET)
        .expect("the trigger tick");
    let rows = no_trade_rows(&rig, code);
    (lake, rig, trigger, rows)
}

fn no_trade_rows(rig: &Rig, code: &str) -> Vec<String> {
    rig.strings(&format!(
        "SELECT record_json FROM no_trade_record WHERE record_json LIKE '%{code}%'"
    ))
}

/// RUNNER-LOOP-1020 A2: the execution transport pumped inside a tick. Execd answers the
/// instrument's truth while the trigger tick runs, observed after the tick's decision instant:
/// the pump applies and acknowledges it, the tick's later host calls run at the pump's instant
/// (no `MONOTONIC_REGRESSION` fence) and commit, the decision does not read truth from after its
/// instant (the trigger waits, held) — and the next tick, past that instant, enters on it.
#[test]
fn truth_pumped_inside_a_tick_commits_unfenced_and_serves_the_next_tick() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    rig.boot(day(8, 55, 0));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    let trigger = day(9, 15, 1);
    let observed = trigger + NS / 2;
    let pumped_at = observed + NS;
    rig.runner()
        .set_mid_tick_pump_every(std::time::Duration::ZERO);
    rig.clock.0 = time(trigger);
    let mut pumps = 0;
    let report = {
        let runtime = rig.runtime.as_mut().expect("runtime");
        let execd = rig.execd.as_mut().expect("execd");
        let runner = rig.runner.as_mut().expect("runner");
        runner
            .tick_with_pump(
                runtime,
                &mut rig.clock,
                TickBudget { inputs: BUDGET },
                &mut |host: &mut HostService, _clock: &mut dyn Clock| {
                    pumps += 1;
                    if pumps == 1 {
                        let observation = ReconcileObservation {
                            observation_id: format!("obs-{observed}"),
                            account_id: ACCOUNT.to_string(),
                            instrument_id: InstrumentId::new(INSTRUMENT).unwrap(),
                            observed_at_ns: observed,
                            valid_until_ns: observed + RECONCILE_VALIDITY_NS,
                            position_qty: Some(qty(0)),
                            orders: Vec::new(),
                            scope: ObservationScope::AllOrders,
                        };
                        execd.reconcile_execution(observation, time(observed))?;
                        execd.flush_truth_renewals(time(pumped_at))?;
                    }
                    let now = time(pumped_at);
                    for frame in execd.replay(now)? {
                        if let Some(ack) = host.receive_frame(frame, now)? {
                            execd.receive_frame(ack, now)?;
                        }
                    }
                    Ok(Some(now))
                },
            )
            .expect("the trigger tick commits after its pumps")
    };
    assert!(pumps > 0, "the tick never pumped");
    assert!(
        !rig.runtime().snapshot().fenced,
        "a pump's later instant fenced the host"
    );
    // FIX-1021 A1: an answer stamped up to a minute after the decision instant admits, so the
    // trigger enters on the tick that first reads the pumped truth - this one or the next -
    // exactly once.
    let next = rig
        .tick_with(pumped_at + NS, BUDGET)
        .expect("the next tick");
    assert_eq!(
        report.entries + next.entries,
        1,
        "one entry on the pumped truth: {report:#?} {next:#?}"
    );
}

/// The boundary a slow tick reaches: execd restates a quiet pair every
/// `RECONCILE_INTERVAL_NS` (5 s) and the answer counts for
/// `RECONCILE_VALIDITY_NS` (15 s), so a decision that reads it a slow tick
/// late (Shadow's `runner_tick` measured at p95 4 s, max 10.2 s) can read one
/// that lapsed. Such a trigger is held `TRIGGERED` and judged again each tick
/// (lead 46 2026-10-13, `TRUTH_HOLD_NS`) — no row while it waits; when no
/// fresh answer comes within the hold it is refused `SAFETY_DENY` as
/// `TRUTH_LAPSED`, the row stating the answer's own `observed_at` and
/// `valid_until` and the decision's `now` as stamped; with no answer on
/// record it is `TRUTH_MISSING`; an answer valid at the decision enters.
#[test]
fn lapsed_or_missing_broker_truth_holds_the_trigger_then_refuses_it_and_says_which() {
    // Older than `TRUTH_MAX_AGE_NS` (five minutes) at the trigger: the reconcile loop went quiet.
    let observed = day(9, 9, 0);
    let (_lake, mut rig, trigger, rows) =
        trigger_on_truth(Some((observed, RECONCILE_VALIDITY_NS)), "TRUTH_LAPSED");
    assert_eq!(trigger.entries, 0, "a lapsed answer admits no new risk");
    assert_eq!(trigger.truth_holds, 1, "held for fresh truth");
    assert!(rows.is_empty(), "no row while it waits: {rows:#?}");
    let late = day(9, 15, 1) + TRUTH_HOLD_NS;
    let last = rig.tick_with(late, BUDGET).expect("the hold's last tick");
    assert_eq!((last.entries, last.truth_holds), (0, 0), "{last:#?}");
    let rows = no_trade_rows(&rig, "TRUTH_LAPSED");
    assert!(
        !rows.is_empty(),
        "no TRUTH_LAPSED row at the hold's end: {last:#?}"
    );
    assert!(
        rows.iter().any(|row| {
            row.contains("SAFETY_DENY")
                && row.contains("state=MATCHED")
                && row.contains(&format!("observed_at={observed}"))
                && row.contains(&format!("valid_until={}", observed + RECONCILE_VALIDITY_NS))
                && row.contains(&format!("now={late}"))
        }),
        "{rows:#?}"
    );

    let (_lake, mut rig, trigger, rows) = trigger_on_truth(None, "TRUTH_MISSING");
    assert_eq!(trigger.entries, 0, "no answer admits no new risk");
    assert!(rows.is_empty(), "{rows:#?}");
    rig.tick_with(day(9, 15, 1) + TRUTH_HOLD_NS, BUDGET)
        .expect("the hold's last tick");
    let rows = no_trade_rows(&rig, "TRUTH_MISSING");
    assert!(
        rows.iter().any(|row| row.contains("SAFETY_DENY")),
        "{rows:#?}"
    );

    let (_lake, _rig, trigger, _) =
        trigger_on_truth(Some((day(9, 15, 0), RECONCILE_VALIDITY_NS)), "TRUTH_");
    assert_eq!(trigger.entries, 1, "an answer valid at the decision enters");
    assert_eq!(trigger.truth_holds, 0);
}

/// Lead 46 2026-10-13: a trigger refused for lapsed truth does not wait for
/// its next trigger — the same trigger is judged again the tick after a fresh
/// answer arrives and enters, and no refusal row is left behind.
#[test]
fn a_trigger_held_for_truth_enters_once_a_fresh_answer_arrives() {
    let (_lake, mut rig, trigger, _) = trigger_on_truth(
        Some((day(9, 9, 0), RECONCILE_VALIDITY_NS)),
        "TRUTH_LAPSED",
    );
    assert_eq!((trigger.entries, trigger.truth_holds), (0, 1));
    answer_truth(&mut rig, day(9, 15, 2), RECONCILE_VALIDITY_NS);
    let next = rig
        .tick_with(day(9, 15, 3), BUDGET)
        .expect("the tick after the answer");
    assert_eq!(next.entries, 1, "the held trigger entered: {next:#?}");
    assert_eq!(next.truth_holds, 0);
    assert!(
        no_trade_rows(&rig, "TRUTH_").is_empty(),
        "no refusal row for a trigger that entered"
    );
}

// ── X-3 VI 보류 ──────────────────────────────────────────────────────────────

/// The test book's quotes, and the VI state the collector's poll committed
/// to a lake: the collector's writer, the runner's reader (`LakeVi`).
struct PolledBook {
    vi: LakeVi,
}

impl QuoteSource for PolledBook {
    fn quote(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> HostResult<Option<PreflightQuote>> {
        Book.quote(market, instrument, at_ns)
    }

    fn vi(&mut self, market: MarketId, instrument: &str, at_ns: i64) -> ViState {
        self.vi.vi(market, instrument, at_ns)
    }

    fn vi_source(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> stock_features::ViSource {
        self.vi.vi_source(market, instrument, at_ns)
    }
}

/// The morning up to the 09:15 trigger, with the VI poll's answers for the
/// instrument — `(h, m, s, vi_cls_code)` — committed as the collector does:
/// the trigger tick's report and every no-trade row naming a VI hold.
fn trigger_with_vi(answers: &[(u32, u32, u32, &str)]) -> (TickReport, Vec<String>) {
    let lake = lake();
    let polled = Temp::new();
    let rows = answers
        .iter()
        .map(|(h, m, s, code)| {
            let body =
                json!({"rt_cd": "0", "output": {"vi_cls_code": code, "ovtm_vi_cls_code": "N"}});
            parse_kr_vi(&body, INSTRUMENT, day(*h, *m, *s)).expect("an answer")
        })
        .collect();
    let session = SessionSpec::resolve(MarketId::Kr, "2026-09-22", true, false).expect("session");
    let mut writer = ViWriter::new(&polled.0, "vi-golden");
    for unit in vi_commit_units(rows, &session, 16).expect("units") {
        writer.commit(&unit).expect("committed");
    }
    let mut rig = Rig::new(&lake.0);
    let mut config = rig.config();
    config.quotes = Box::new(PolledBook {
        vi: LakeVi::new(&polled.0),
    });
    rig.boot_with(config, day(8, 55, 0))
        .expect("the runner boots");
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    rig.reconcile(0, Vec::new(), day(9, 15, 0) + NS / 2);
    let trigger = rig.tick(day(9, 15, 1));
    let rows = rig
        .strings("SELECT record_json FROM no_trade_record")
        .into_iter()
        .filter(|row| {
            ["VI_ACTIVE", "VI_RESUME_HOLD", "VI_UNKNOWN"]
                .iter()
                .any(|hold| row.contains(hold))
        })
        .collect();
    (trigger, rows)
}

/// `STRATEGY.md` §5-1 X-3 end to end — the collector's VI rows, the runner's
/// reader, the planner: the 09:15:01 trigger in a VI (answers `1` up to
/// 09:15:00) is refused `SAFETY_DENY` `VI_ACTIVE`; 31 s after the VI's last
/// answer (clear from 09:14:30) it is refused `VI_RESUME_HOLD`; 71 s after
/// (clear from 09:13:50) it enters as the normal morning does. A poll that
/// went silent (the last answer at 09:14:20, 41 s before) and no answer at all
/// are `DATA_NOT_READY` `VI_UNKNOWN`: never read as clear.
#[test]
fn the_polled_vi_holds_the_entry_until_sixty_seconds_after_it_ends() {
    let clear_from = |h: u32, m: u32, s: u32| -> Vec<(u32, u32, u32, &'static str)> {
        let mut answers = Vec::new();
        let (mut m, mut s) = (m, s);
        while (h, m, s) <= (9, 15, 0) {
            answers.push((h, m, s, "N"));
            s += 10;
            if s >= 60 {
                s -= 60;
                m += 1;
            }
        }
        answers
    };

    let in_vi: Vec<_> = [(9, 14, 30), (9, 14, 40), (9, 14, 50), (9, 15, 0)]
        .into_iter()
        .map(|(h, m, s)| (h, m, s, "1"))
        .collect();
    let (trigger, rows) = trigger_with_vi(&in_vi);
    assert_eq!(trigger.entries, 0, "a VI in force holds the entry");
    assert!(
        rows.iter()
            .any(|row| row.contains("SAFETY_DENY") && row.contains("VI_ACTIVE")),
        "{rows:#?}"
    );

    let mut resuming = vec![(9, 14, 0, "1"), (9, 14, 20, "1")];
    resuming.extend(clear_from(9, 14, 30));
    let (trigger, rows) = trigger_with_vi(&resuming);
    assert_eq!(trigger.entries, 0, "31 s after the VI: still held");
    assert!(
        rows.iter().any(|row| row.contains("VI_RESUME_HOLD")),
        "{rows:#?}"
    );

    let mut resumed = vec![(9, 13, 30, "1"), (9, 13, 40, "1")];
    resumed.extend(clear_from(9, 13, 50));
    let (trigger, rows) = trigger_with_vi(&resumed);
    assert_eq!(trigger.entries, 1, "71 s after the VI: the entry goes");
    assert!(rows.is_empty(), "{rows:#?}");

    let silent: Vec<_> = clear_from(9, 13, 0)
        .into_iter()
        .filter(|(_, m, s, _)| (*m, *s) <= (14, 20))
        .collect();
    let (trigger, rows) = trigger_with_vi(&silent);
    assert_eq!(trigger.entries, 0, "a silent poll is not clear");
    assert!(
        rows.iter()
            .any(|row| row.contains("DATA_NOT_READY") && row.contains("VI_UNKNOWN: VI_STALE")),
        "{rows:#?}"
    );

    let (trigger, rows) = trigger_with_vi(&[]);
    assert_eq!(trigger.entries, 0, "no answer is not clear");
    assert!(
        rows.iter()
            .any(|row| row.contains("VI_UNKNOWN: NO_VI_OBSERVATION")),
        "{rows:#?}"
    );
}

// ── the display valuation (runtime.sqlite generation 10) ────────────────────

/// After the entry fills (61 shares at 10 560, fee 10), the runner's display
/// valuation over its own book and state: the mark is the book's mid, the
/// mean of 10 550 and 10 560 = 10 555 — fresh, since the book is as of the
/// instant asked;
/// the lot is worth 643 855, −305 gross, and −1 700 after its 10 entry fee and
/// the 1 385 the KR schedule would charge to close it (0.015% + 0.20% of
/// 643 855 = 1 384.28825, rounded up); the account's NAV is its cash
/// (10 000 000 − 644 160 − 10) + 643 855 = 9 999 685; the scenario's entry
/// 10 550 is −5 below the mark, −5 bp. The refusal the scenario tick recorded
/// has no session after it yet: pending, never labelled from today's bars.
/// The host publishes it all and nothing on the decision side reads it.
#[test]
fn the_runner_values_its_own_book_at_the_mark_and_publishes_it() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    morning(&mut rig, Restarts::None);
    let at = time(day(9, 15, 3));
    let runtime = rig.runtime.as_ref().expect("runtime");
    let runner = rig.runner.as_mut().expect("runner");
    let snapshot = runner.valuation(runtime, at).expect("valued");
    assert!(snapshot.refusals.is_empty(), "{:?}", snapshot.refusals);
    let mark = snapshot
        .marks
        .iter()
        .find(|mark| mark.instrument_id == INSTRUMENT)
        .expect("the instrument is marked");
    assert_eq!(mark.source.code(), "BOOK_MID");
    assert_eq!(mark.price, "10555");
    assert!(!mark.stale);
    let row = |scope: &str, subject: &str| {
        snapshot
            .rows
            .iter()
            .find(|row| row.scope == scope && row.subject_id == subject)
            .unwrap_or_else(|| panic!("no {scope} row for {subject}"))
            .doc
            .clone()
    };
    let lot = snapshot
        .rows
        .iter()
        .find(|row| row.scope == "LOT")
        .expect("the open lot is valued")
        .doc
        .clone();
    assert_eq!(lot["market_value"], "643855");
    assert_eq!(lot["unrealized_gross"], "-305");
    assert_eq!(lot["close_fee"], "1385");
    assert_eq!(lot["unrealized_net"], "-1700");
    assert!(
        lot["r_multiple_bp"].as_i64().is_some_and(|r| r < 0),
        "{lot}"
    );
    let account = row("ACCOUNT", ACCOUNT);
    assert_eq!(account["nav_mark"], "9999685");
    assert_eq!(account["missing"], Value::Null);
    let scenario = row("SCENARIO", candidate().as_str());
    assert_eq!(scenario["entry"]["distance"], "-5");
    assert_eq!(scenario["entry"]["distance_bp"], -5);
    // The S04 candidate's §3-3 grade (`derive_grade.rs`), restated: 215 daily
    // bars — the boot's 200 of history and the lake's 15 September sessions
    // before today — are short of the template's and the RS score's 252 and of
    // the engine layer's 253, and one instrument is no cross-section — said
    // so, the open axes undecided, never a fabricated A.
    let grade = &scenario["candidate_grade"];
    assert_eq!(grade["rule"], "s04_candidate_grade.v4", "{scenario}");
    assert_eq!(grade["screen"]["trend_template"], Value::Null);
    // Its blank says why, in the registry's words (the desk writes no sentence of its own).
    assert_eq!(
        grade["screen"]["trend_template_blank_reason"],
        "SCAN_SCREEN_HISTORY_SHORT{have=215,need=252}",
        "{grade}"
    );
    assert_eq!(grade["screen"]["rs"]["state"], "NO_MAP");
    assert_eq!(grade["screen"]["engines"], Value::Null);
    assert!(
        grade["axes_missing"]
            .as_array()
            .is_some_and(|axes| axes.iter().any(|a| a["outcome"] == "UNDECIDED")),
        "{grade}"
    );
    assert_ne!(grade["grade"], "A");
    assert_eq!(grade["starter_grade"], Value::Null);
    assert_eq!(grade["source_eligible"], Value::Null);
    let instrument = row("INSTRUMENT", INSTRUMENT);
    assert_eq!(instrument["week52"]["basis"], "COMPLETED_D1");

    let pass = runner
        .forward_labels(runtime, at.unix_ns)
        .expect("the refusals are read");
    assert!(pass.labels.is_empty(), "no session after today exists yet");
    assert!(pass.pending >= 1, "{pass:?}");

    rig.runtime()
        .publish_valuation(&snapshot)
        .expect("published");
    assert_eq!(
        rig.count("SELECT count(*) FROM runtime_mark"),
        i64::try_from(snapshot.marks.len()).unwrap()
    );
    assert_eq!(
        rig.count("SELECT count(*) FROM runtime_valuation"),
        i64::try_from(snapshot.rows.len()).unwrap()
    );
    // The next tick decides as it would have: nothing reads the display rows.
    let next = rig.tick(day(9, 15, 4));
    assert!(next.refused.is_none());
    assert!(!rig.runtime().snapshot().fenced);
}

// ── the HOT demand the collector follows ─────────────────────────────────────

/// `composition::hot_set` over the same day: the candidate is demanded as
/// `ENTRY_NEAR_CANDIDATE` while it waits, its lot as `PENDING_ORDER` while the
/// entry works and as `OPEN_POSITION` once it fills — one claim per
/// instrument, the lot's — and nothing once the lot is closed. The publisher
/// writes the same demand where the collector reads it.
#[test]
fn the_hot_demand_follows_the_candidate_and_then_its_lot() {
    use stock_host::composition::hot_set::{HotSetPublisher, demand};
    use stock_stream::hot_demand::{DemandReason, HotDemandDocument, HotDemandEntry};

    fn demanded(
        rig: &mut Rig,
        at: i64,
        seen: &mut BTreeMap<(String, &'static str), i64>,
    ) -> Vec<HotDemandEntry> {
        let runner: &Runner = rig.runner();
        let (entries, unplaced) = demand(
            runner.scan(),
            runner.manage(),
            &|instrument| runner.instrument_market(instrument),
            at,
            seen,
        );
        assert!(unplaced.is_empty(), "{unplaced:?}");
        entries
    }
    let reasons = |entries: &[HotDemandEntry]| -> Vec<(String, MarketId, DemandReason)> {
        entries
            .iter()
            .map(|entry| (entry.instrument_id.clone(), entry.market, entry.reason))
            .collect()
    };

    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    let mut seen = BTreeMap::new();
    let mut reports = Vec::new();
    rig.boot(day(8, 55, 0));
    assert!(demanded(&mut rig, day(8, 55, 0), &mut seen).is_empty());
    for (name, at) in [
        ("warm-1", day(9, 0, 1)),
        ("warm-2", day(9, 0, 2)),
        ("discover", day(9, 1, 0)),
        ("scenario", day(9, 2, 0)),
    ] {
        reports.push((name, rig.tick(at)));
    }
    let waiting = demanded(&mut rig, day(9, 2, 0), &mut seen);
    assert_eq!(
        reasons(&waiting),
        [(
            INSTRUMENT.to_string(),
            MarketId::Kr,
            DemandReason::EntryNearCandidate
        )]
    );
    assert_eq!(waiting[0].strategy_id.as_deref(), Some(S04));
    assert!(
        waiting[0].requested_at_ns <= day(9, 2, 0),
        "raised when it began waiting, not now"
    );

    let dir = Temp::new();
    let mut publisher = HotSetPublisher::new(&dir.0, "runner-golden");
    assert_eq!(publisher.publish(rig.runner(), day(9, 2, 0)), None);
    let written = HotDemandDocument::read(&dir.0)
        .expect("readable")
        .expect("written");
    // The publisher also states the candidate's trigger distance, its band
    // and its capital rank where the runner knows them (`hot_set::demand_with`,
    // "Band and capital order"); the rest of the claim is the demand's.
    let undistanced = |entries: &[HotDemandEntry]| -> Vec<HotDemandEntry> {
        entries
            .iter()
            .map(|entry| HotDemandEntry {
                distance_bp: None,
                band: None,
                setup_rank: None,
                distance_atr_milli: None,
                proximity_cause: None,
                watch_source: None,
                ..entry.clone()
            })
            .collect()
    };
    assert_eq!(undistanced(&written.entries), undistanced(&waiting));
    assert_eq!(
        waiting[0].priority,
        Some(stock_stream::hot_demand::PRIORITY_SCENARIO_READY),
        "a ready scenario states its tier"
    );
    assert_eq!(written.produced_at_ns, day(9, 2, 0));

    rig.reconcile(0, Vec::new(), day(9, 15, 0) + NS / 2);
    reports.push(("trigger", rig.tick(day(9, 15, 1))));
    let entry = admitted(&reports).expect("the entry was admitted");
    assert_eq!(
        reasons(&demanded(&mut rig, day(9, 15, 1), &mut seen)),
        [(
            INSTRUMENT.to_string(),
            MarketId::Kr,
            DemandReason::PendingOrder
        )],
        "the working entry is the lot's claim, once"
    );

    rig.pump(day(9, 15, 1) + 100 * MS);
    rig.drive(
        &entry,
        &mut ScriptAdapter::filling_at("F-IN", 10_560, 10),
        day(9, 15, 1) + 200 * MS,
    );
    reports.push(("filled", rig.tick(day(9, 15, 2))));
    assert_eq!(
        reasons(&demanded(&mut rig, day(9, 15, 2), &mut seen)),
        [(
            INSTRUMENT.to_string(),
            MarketId::Kr,
            DemandReason::OpenPosition
        )]
    );

    reports.push(("breach", rig.tick(day(9, 20, 1))));
    let exit = admitted(&reports).expect("the exit was admitted");
    rig.pump(day(9, 20, 1) + 100 * MS);
    let orders = rig.mirror();
    rig.reconcile(SHARES, orders, day(9, 20, 1) + 200 * MS);
    let mut venue = ScriptAdapter::filling_at("F-OUT", 9_850, 10);
    venue.position_revision = rig.lot_revision();
    rig.drive(&exit, &mut venue, day(9, 20, 1) + 300 * MS);
    reports.push(("exited", rig.tick(day(9, 20, 2))));
    assert!(
        demanded(&mut rig, day(9, 20, 2), &mut seen).is_empty(),
        "a closed lot claims nothing"
    );
}

/// `hot_set` `STARTER_ENTRY` (SB-47, lead 46 2026-10-13): a ready candidate
/// whose package takes a starter is published `STARTER_ENTRY` — after a pending
/// entry, before a near candidate —, keeping its tier and the instant it began
/// waiting. The runner states it in KR and US alike (decision h, lead 46
/// 2026-10-13) for a package that plans a starter on the pair: the rig's S04
/// plans none (`SWING_3_TRANCHE_V1`), so its KR candidate stays
/// `ENTRY_NEAR_CANDIDATE` on the runner's own hints — the package, not the
/// market, decides. Lead 6e D9: only while its freshest close is in the
/// starter's band (300 bp below `E` here) — 1 % under `E` takes the slot; 10 %
/// under it, a close over `E`, or no close leaves it a near candidate.
#[test]
fn a_ready_starter_candidate_is_demanded_as_a_starter_entry() {
    use stock_host::composition::hot_set::{CandidateHints, PendingMemory, demand_with};
    use stock_stream::hot_demand::{DemandReason, HotDemandEntry, PRIORITY_SCENARIO_READY};

    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    rig.boot(day(8, 55, 0));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    let runner: &Runner = rig.runner();
    let entry = runner
        .scan()
        .candidates()
        .iter()
        .find_map(|record| {
            record
                .scenario()
                .map(|scenario| scenario.coordinates().entry())
        })
        .expect("the ready candidate's E");
    let at = |percent: i64| {
        Some(Price::new(entry.raw() * (100 + percent) / 100, entry.scale()).expect("price"))
    };
    let build = |starter: Option<Option<u32>>, close: Option<Price>| -> Vec<HotDemandEntry> {
        let hints = |record: &stock_strategy::lifecycle::CandidateRecord| {
            let own = runner.demand_hints(record);
            CandidateHints {
                starter: starter.unwrap_or(own.starter),
                ..own
            }
        };
        let (entries, unplaced) = demand_with(
            runner.scan(),
            runner.manage(),
            &|instrument| runner.instrument_market(instrument),
            &|_, _| close,
            &hints,
            day(9, 2, 0),
            &mut BTreeMap::new(),
            &mut PendingMemory::default(),
            &[],
        );
        assert!(unplaced.is_empty(), "{unplaced:?}");
        entries
    };

    let own = build(None, at(-1));
    assert_eq!(own.len(), 1, "{own:?}");
    assert_eq!(
        (own[0].market, own[0].reason),
        (MarketId::Kr, DemandReason::EntryNearCandidate),
        "a package planning no starter takes no starter entry"
    );
    let starter = build(Some(Some(300)), at(-1));
    assert_eq!(starter.len(), 1, "{starter:?}");
    assert_eq!(starter[0].reason, DemandReason::StarterEntry);
    for (close, why) in [
        (at(-10), "out of its band"),
        (at(1), "over E: crossed"),
        (None, "no close"),
    ] {
        let near = build(Some(Some(300)), close);
        assert_eq!(near[0].reason, DemandReason::EntryNearCandidate, "{why}");
    }
    assert_eq!(starter[0].priority, Some(PRIORITY_SCENARIO_READY));
    assert_eq!(
        starter[0].requested_at_ns, own[0].requested_at_ns,
        "raised when it began waiting, whatever its rank"
    );
    assert!(DemandReason::PendingEntry.rank() < DemandReason::StarterEntry.rank());
    assert!(DemandReason::StarterEntry.rank() < DemandReason::EntryNearCandidate.rank());
}

/// The test book a minute old at every instant asked: the planner's quote
/// tolerance (30 s) refuses it `STALE`.
struct StaleBook;

impl QuoteSource for StaleBook {
    fn vi(&mut self, market: MarketId, instrument: &str, at_ns: i64) -> ViState {
        Book.vi(market, instrument, at_ns)
    }

    fn vi_source(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> stock_features::ViSource {
        Book.vi_source(market, instrument, at_ns)
    }

    fn quote(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> HostResult<Option<PreflightQuote>> {
        Book.quote(market, instrument, at_ns - MINUTE)
    }
}

/// `hot_set` "Pending entries", end to end over the runner: the waiting
/// candidate is published `ENTRY_NEAR_CANDIDATE`; its 09:15:01 trigger meets a
/// stale book and is held `TRIGGERED` for a fresh one (CODEMAP A8, as for stale
/// truth: no row while it waits) — the publisher states it `PENDING_ENTRY`, the
/// entry the runner is deciding, with its readiness tier; the book still stale
/// when the hold ends ([`TRUTH_HOLD_NS`]), it is refused `DATA_NOT_READY`
/// (`QUOTE_STALE`) and released to `WATCH`, stays `PENDING_ENTRY` for one width
/// of the trigger timeframe (M15) after that move and then drops back to
/// `ENTRY_NEAR_CANDIDATE`. The decision that admits it (the normal morning,
/// above) moves it to `PENDING_ORDER`.
#[test]
fn a_refused_trigger_is_published_as_a_pending_entry_for_one_trigger_bar() {
    use stock_host::composition::hot_set::HotSetPublisher;
    use stock_stream::hot_demand::{DemandReason, HotDemandDocument, PRIORITY_SCENARIO_READY};

    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    let mut config = rig.config();
    config.quotes = Box::new(StaleBook);
    rig.boot_with(config, day(8, 55, 0))
        .expect("the runner boots");
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    let dir = Temp::new();
    let mut publisher = HotSetPublisher::new(&dir.0, "runner-golden");
    let mut published = |rig: &mut Rig, at: i64| -> (DemandReason, Option<u8>) {
        assert_eq!(publisher.publish(rig.runner(), at), None);
        let document = HotDemandDocument::read(&dir.0)
            .expect("readable")
            .expect("written");
        assert_eq!(document.entries.len(), 1, "{document:?}");
        (document.entries[0].reason, document.entries[0].priority)
    };
    assert_eq!(
        published(&mut rig, day(9, 2, 0)).0,
        DemandReason::EntryNearCandidate
    );

    rig.reconcile(0, Vec::new(), day(9, 15, 0) + NS / 2);
    let quote_rows = |rig: &Rig| {
        rig.strings("SELECT record_json FROM no_trade_record")
            .into_iter()
            .filter(|row| row.contains("DATA_NOT_READY") && row.contains("QUOTE_STALE"))
            .count()
    };
    let trigger = rig.tick(day(9, 15, 1));
    assert_eq!(trigger.entries, 0, "a stale book admits no entry");
    assert_eq!(trigger.truth_holds, 1, "held for a fresh book");
    assert_eq!(quote_rows(&rig), 0, "no row while it waits");
    assert_eq!(
        published(&mut rig, day(9, 15, 2)),
        (DemandReason::PendingEntry, Some(PRIORITY_SCENARIO_READY)),
        "held TRIGGERED: the entry is being decided"
    );
    let end = day(9, 15, 1) + TRUTH_HOLD_NS;
    let last = rig.tick(end);
    assert_eq!((last.entries, last.truth_holds), (0, 0), "{last:#?}");
    assert!(
        quote_rows(&rig) > 0,
        "the refusal names the quote at the hold's end"
    );
    assert_eq!(
        published(&mut rig, end + NS).0,
        DemandReason::PendingEntry,
        "released to WATCH after a trigger: the entry is being decided"
    );
    assert_eq!(
        published(&mut rig, day(9, 29, 0)).0,
        DemandReason::PendingEntry,
        "held for one M15 width after the move"
    );
    assert_eq!(
        published(&mut rig, end + 15 * MINUTE + NS).0,
        DemandReason::EntryNearCandidate,
        "no move for a whole trigger bar: near again"
    );
}

// ── drain (SB-48 D2) ────────────────────────────────────────────────────────

/// SB-48 D2 (lead 46 2026-10-13): a draining host's tick withdraws the
/// account's resting entry and takes no new risk. The runtime admits only
/// protective plans while it drains, so a tick that carried a buy beside the
/// cancel would be refused whole and the cancel never asked.
#[test]
fn a_draining_tick_with_an_entry_candidate_commits_only_the_cancels() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    let reports = morning_to_trigger(&mut rig);
    let entry = admitted(&reports).expect("the entry is admitted");
    rig.pump(day(9, 15, 1) + 100 * MS);
    rig.drive(
        &entry,
        &mut ScriptAdapter::new(vec![Ok(vec![stock_execution::OrderEvent::Ack])]),
        day(9, 15, 1) + 150 * MS,
    );

    // The runtime begins to drain: the resting entry holds it there.
    rig.runtime()
        .tick(time(day(9, 15, 1) + 200 * MS), Vec::new(), true)
        .expect("the drain begins");

    let drained = rig.tick(day(9, 15, 2));
    assert!(drained.refused.is_none(), "{:?}", drained.refused);
    let receipt = drained.receipt.expect("the cancel is committed");
    assert!(
        receipt.admitted.is_empty(),
        "no new risk: {:?}",
        receipt.admitted
    );
    assert_eq!(receipt.cancels, vec![entry]);
}

/// [`morning`] to the trigger's tick: the entry admitted, not yet filled.
fn morning_to_trigger(rig: &mut Rig) -> Vec<(&'static str, TickReport)> {
    let mut reports = Vec::new();
    rig.boot(day(8, 55, 0));
    for (name, at) in [
        ("warm-1", day(9, 0, 1)),
        ("warm-2", day(9, 0, 2)),
        ("discover", day(9, 1, 0)),
        ("scenario", day(9, 2, 0)),
    ] {
        reports.push((name, rig.tick(at)));
    }
    rig.reconcile(0, Vec::new(), day(9, 15, 0) + NS / 2);
    reports.push(("trigger", rig.tick(day(9, 15, 1))));
    reports
}

// ── refusal ─────────────────────────────────────────────────────────────────

/// The host refuses a whole tick when the outbox cannot take its frames: the
/// protective exit's tick writes nothing and fences nothing, the runner
/// restores its state from the file, and the next tick runs exits first — the
/// exit commits, carrying the refused tick's inputs, and no decision input is
/// taken until the tick after.
#[test]
fn a_refused_tick_restores_and_the_next_one_exits_first() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    morning(&mut rig, Restarts::None);

    // 64 reconcile requests nobody acknowledges fill the outbox.
    let full = time(day(9, 20, 0));
    for index in 0..64 {
        rig.runtime()
            .request(
                Request::Reconcile {
                    request_id: format!("hold-{index}"),
                },
                full,
            )
            .expect("queued");
    }
    let rows = |rig: &Rig| {
        [
            "SELECT count(*) FROM runner_journal",
            "SELECT count(*) FROM decision_tape_link",
            "SELECT sum(row_version) FROM position_state",
            "SELECT count(*) FROM execution_intents",
        ]
        .map(|sql| rig.count(sql))
    };
    let before = rows(&rig);
    let refused = rig.tick(day(9, 20, 1));
    assert_eq!(refused.refused, Some("execution outbox backpressure"));
    assert_eq!(refused.tick_seq, None);
    assert_eq!(rows(&rig), before, "a refused tick writes nothing");
    assert!(!rig.runtime().snapshot().fenced);
    assert!(rig.runner().exits_first());

    rig.pump(day(9, 20, 2));
    let exits = rig.tick(day(9, 20, 3));
    assert!(exits.exits_first);
    assert_eq!(
        exits.exits, 1,
        "the exit goes as soon as the outbox takes it"
    );
    assert_eq!(exits.entries, 0);
    assert!(!rig.runner().exits_first());
    let journal = rig.strings(
        "SELECT json_extract(recorded_json,'$.record') FROM runner_journal \
         ORDER BY journal_seq DESC LIMIT 3",
    );
    assert_eq!(
        journal,
        ["CARRY", "STEP", "STEP"],
        "the exit's commit carries the refused tick's inputs too"
    );
    let family_of = |rig: &mut Rig| {
        rig.runner()
            .scan()
            .snapshot()
            .families
            .iter()
            .any(|fact| fact.instrument.as_str() == OTHER)
    };
    assert!(
        !family_of(&mut rig),
        "an exits-first tick takes no decision input"
    );
    rig.tick(day(9, 20, 4));
    assert!(family_of(&mut rig), "the tick after it does");
}

// ── restart ─────────────────────────────────────────────────────────────────

/// A runtime process dropped before the trigger and again after the entry's
/// fill, and booted on the same directories each time, commits exactly what
/// the uninterrupted one commits — the same tick numbers, journal, rows,
/// links and plans, the same seal and the same trial — and holds the same
/// derived session activity: the journal rebuilt common truth, the bar store,
/// the weekly roll-up and the derivation of the morning.
#[test]
fn a_restarted_runner_commits_what_the_uninterrupted_one_commits() {
    let lake = lake();
    let mut continuous = Rig::new(&lake.0);
    let straight = session(&mut continuous, Restarts::None);
    let mut restarted = Rig::new(&lake.0);
    let resumed = session(&mut restarted, Restarts::Twice);
    let digests = |reports: &[(&str, TickReport)]| -> Vec<(String, Option<String>, Option<u64>)> {
        reports
            .iter()
            .map(|(name, report)| {
                (
                    name.to_string(),
                    report.commit_digest.clone(),
                    report.tick_seq,
                )
            })
            .collect()
    };
    assert_eq!(digests(&resumed), digests(&straight));
    let sealed = |reports: &[(&str, TickReport)]| report(reports, "seal").sealed.clone();
    assert_eq!(sealed(&resumed), sealed(&straight));
    let trials = |reports: &[(&str, TickReport)]| report(reports, "seal").trials.clone();
    assert_eq!(trials(&resumed), trials(&straight));
    let first_boot = day(8, 55, 0);
    assert_eq!(
        *restarted.backfilled.borrow(),
        [first_boot, first_boot, first_boot],
        "every boot backfills up to what the journal's runner held: the first boot's instant, \
         carried in the journal"
    );
    assert_eq!(
        restarted.activity(day(15, 40, 0)),
        continuous.activity(day(15, 40, 0)),
        "the replay derived the morning's session activity again"
    );
}

// ── ③.42 역신호 on the runner ───────────────────────────────────────────────

/// The scenario's structural level: between the 10 050 stop and the 10 860
/// limit, so the lot freezes it.
const STRUCTURE_FLOOR: i64 = 10_300;

/// Today's prints without the breach: the open, the breakout and one print
/// under the structure before the 09:30 bar closes.
fn reverse_prints() -> Vec<BarRow> {
    vec![
        print(day(9, 0, 59), 10_000),
        print(day(9, 1, 59), 10_000),
        print(day(9, 15, 0), 10_560),
        print(day(9, 29, 0), 10_200),
    ]
}

/// The 09:15–09:30 `M15` bar: down from the breakout to 10 200 — under the
/// frozen 10 300, above the 10 050 stop, at the bottom of the day's range.
fn reverse_bar() -> NormalizedFact {
    let end = day(9, 30, 0);
    fact(
        "kr-m15",
        "KIS_WS",
        (end, end, end + NS),
        bar(10_400, 10_420, 10_180, 10_200, 3_000),
    )
}

fn reverse_config_with(
    lake: &Path,
    until: &Rc<RefCell<Vec<i64>>>,
    floor: Option<i64>,
) -> RunnerConfig {
    let mut config = config(lake, until);
    config.inputs =
        Box::new(JsonlDecisionInputs::parse(&decisions_with(floor)).expect("decision lines"));
    config.sources = vec![NamedSource {
        name: "tape".into(),
        source: Box::new(Tape::with(vec![reverse_bar()])),
    }];
    config
}

fn reverse_config(lake: &Path, until: &Rc<RefCell<Vec<i64>>>) -> RunnerConfig {
    reverse_config_with(lake, until, Some(STRUCTURE_FLOOR))
}

fn no_floor_config(lake: &Path, until: &Rc<RefCell<Vec<i64>>>) -> RunnerConfig {
    reverse_config_with(lake, until, None)
}

/// The morning, broker truth stating the lot's 61 shares, and the tick that
/// closes the 09:30 bar.
fn reverse_day(rig: &mut Rig, restarts: Restarts) -> Vec<(&'static str, TickReport)> {
    let mut reports = morning(rig, restarts);
    let orders = rig.mirror();
    rig.reconcile(SHARES, orders, day(9, 29, 30));
    reports.push(("bar", rig.tick(day(9, 30, 1))));
    reports
}

/// `STRATEGY.md` §7-1 ③.42 end to end: the injected scenario states its
/// structural level, the runner's entry freezes it into the lot's sidecar,
/// and the 09:30 close under it — above the stop, a loser, the forecast
/// leaning EXIT on its structure (under the level, the day's low end) and its
/// dried-up RVOL — sells the lot `REVERSE_SIGNAL`. A runner restarted before
/// the trigger and after the fill commits the same ticks; the same day on a
/// scenario that states no level holds.
#[test]
fn the_frozen_structure_level_fires_the_reverse_signal_on_the_runner_across_a_restart() {
    let lake = lake_of(reverse_prints());
    let mut straight = Rig::new(&lake.0);
    straight.make = reverse_config;
    let straight_day = reverse_day(&mut straight, Restarts::None);
    let exit = admitted(&straight_day).expect("the reverse-signal exit was admitted");
    assert!(exit.contains(":REVERSE_SIGNAL:"), "{exit}");
    let sidecars = straight.strings("SELECT sidecar_json FROM position_state");
    let [sidecar] = sidecars.as_slice() else {
        panic!("one lot: {sidecars:?}");
    };
    let sidecar: Value = serde_json::from_str(sidecar).expect("sidecar");
    // The judgment layer's shape (design §12-1 C): `pm` keeps the frozen level.
    assert_eq!(
        sidecar["judge"]["machines"]["pm"]["values"]["entry_structure_lo"],
        json!({"raw": STRUCTURE_FLOOR, "scale": 0}),
        "{sidecar}"
    );

    let mut restarted = Rig::new(&lake.0);
    restarted.make = reverse_config;
    let restarted_day = reverse_day(&mut restarted, Restarts::Twice);
    let digests = |reports: &[(&str, TickReport)]| -> Vec<(String, Option<String>)> {
        reports
            .iter()
            .map(|(name, report)| (name.to_string(), report.commit_digest.clone()))
            .collect()
    };
    assert_eq!(digests(&restarted_day), digests(&straight_day));
    assert_eq!(admitted(&restarted_day), Some(exit));

    let mut plain = Rig::new(&lake.0);
    plain.make = no_floor_config;
    let plain_day = reverse_day(&mut plain, Restarts::None);
    assert_eq!(admitted(&plain_day), None, "no level, no reverse signal");
    // The judgment layer's display (design §14-2): the held lot's rows, one a machine.
    let machines = plain.strings(
        "SELECT machine FROM judge_view WHERE entity_kind = 'LOT' ORDER BY entity_id, machine",
    );
    for machine in ["exit", "extended", "gate.freeze", "pm"] {
        assert!(
            machines.contains(&machine.to_owned()),
            "{machine}: {machines:?}"
        );
    }
    let sidecars = plain.strings("SELECT sidecar_json FROM position_state");
    let sidecar: Value = serde_json::from_str(&sidecars[0]).expect("sidecar");
    assert!(
        sidecar["judge"]["machines"]["pm"]["values"]["entry_structure_lo"].is_null(),
        "{sidecar}"
    );
}

// ── the seal ────────────────────────────────────────────────────────────────

/// The session close waits for the sources to be drained to its instant, and
/// the run is sealed only once the session is over and its close applied:
/// 15:39:59 is not over; 15:40 is. Nothing is discovered in this one.
#[test]
fn the_run_is_sealed_when_its_session_is_over() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    let mut quiet = rig.config();
    quiet.inputs = Box::new(NoDecisionInputs);
    rig.boot_with(quiet, day(8, 55, 0)).expect("boots");
    rig.tick(day(9, 0, 1));
    assert_eq!(
        rig.runner().run_of(ACCOUNT),
        Some("run:KR-RUNNER-1:2026-09-22")
    );
    let mut closing = rig.tick(day(15, 30, 0));
    let mut at = day(15, 30, 0);
    while closing.inputs == BUDGET {
        at += NS;
        closing = rig.tick(at);
    }
    let closed = rig.count(
        "SELECT count(*) FROM runner_journal, json_each(runner_journal.recorded_json, '$.inputs') \
         WHERE json_extract(json_each.value, '$.input.kind') = 'SESSION_CLOSE'",
    );
    assert_eq!(closed, 1, "one session close, journaled like any input");
    let early = rig.tick(day(15, 39, 59));
    assert!(early.sealed.is_empty());
    assert_eq!(
        rig.runner().run_of(ACCOUNT),
        Some("run:KR-RUNNER-1:2026-09-22")
    );
    let late = rig.tick(day(15, 40, 0));
    assert_eq!(late.sealed.len(), 1);
    assert_eq!(late.trials.len(), 1);
    assert_eq!(rig.runner().run_of(ACCOUNT), None);
    let next = rig.tick(day(15, 41, 0));
    assert!(next.receipt.is_some(), "the carry forgets the sealed run");
    assert_eq!(
        rig.runner().run_of(ACCOUNT),
        None,
        "no run before the next open"
    );
}

/// runner.rs "A run left open" (lead 46, 2026-10-12): a runner stopped
/// during its session never applies that session's close. Booted 13 days
/// later (Monday 2026-10-05, before the open), it adopts the 09-22 run
/// overdue and seals it at its first tick — flat, its trial registered as
/// declared — and the 10-05 session opens a run of its own date; nothing of
/// 10-05 is taped under 09-22.
#[test]
fn a_run_left_open_by_a_stop_is_sealed_at_the_first_tick_after_the_boot() {
    let lake = lake();
    let mut rig = quiet_rig(&lake.0);
    rig.tick(day(9, 0, 1));
    assert_eq!(
        rig.runner().run_of(ACCOUNT),
        Some("run:KR-RUNNER-1:2026-09-22")
    );
    // Stopped at 10:00 on 09-22; the 15:30 close is never applied. Thirteen
    // days on, the whole stack starts again (execd included).
    let later = date("2026-10-05");
    let mut quiet = rig.config();
    quiet.inputs = Box::new(NoDecisionInputs);
    rig.restart_stack_with(kst(later, 8, 30, 0), quiet);
    assert_eq!(
        rig.runner().run_of(ACCOUNT),
        Some("run:KR-RUNNER-1:2026-09-22"),
        "adopted at the boot"
    );
    let first = rig.tick(kst(later, 8, 30, 1));
    assert_eq!(first.sealed.len(), 1, "{:?}", first.refusals);
    assert_eq!(first.sealed[0].run_id, "run:KR-RUNNER-1:2026-09-22");
    assert_eq!(first.trials.len(), 1, "its trial, as declared");
    assert_eq!(rig.runner().run_of(ACCOUNT), None);
    let open = rig.tick(kst(later, 9, 0, 1));
    assert!(open.sealed.is_empty());
    assert_eq!(
        rig.runner().run_of(ACCOUNT),
        Some("run:KR-RUNNER-1:2026-10-05"),
        "the new session's run"
    );
    assert_eq!(
        rig.count(
            "SELECT count(*) FROM decision_tape_seal WHERE run_id = 'run:KR-RUNNER-1:2026-09-22'"
        ),
        1
    );
}

/// The same-day guard of "A run left open": a restart inside the run's own
/// session adopts it as before — not overdue, not sealed — and the day's
/// close seals it at 15:40 as any run.
#[test]
fn a_restart_inside_the_session_keeps_the_run_open() {
    let lake = lake();
    let mut rig = quiet_rig(&lake.0);
    rig.tick(day(9, 0, 1));
    let mut quiet = rig.config();
    quiet.inputs = Box::new(NoDecisionInputs);
    rig.restart_with(day(10, 0, 0), quiet);
    let first = rig.tick(day(10, 0, 1));
    assert!(first.sealed.is_empty());
    assert_eq!(
        rig.runner().run_of(ACCOUNT),
        Some("run:KR-RUNNER-1:2026-09-22")
    );
    close_the_day(&mut rig);
    let late = rig.tick(day(15, 40, 0));
    assert_eq!(late.sealed.len(), 1);
    assert_eq!(late.sealed[0].run_id, "run:KR-RUNNER-1:2026-09-22");
}

// ── research preregistration ────────────────────────────────────────────────

/// A rig booted with no decision inputs: a quiet day, sealed at 15:40.
fn quiet_rig(lake: &Path) -> Rig {
    let mut rig = Rig::new(lake);
    let mut quiet = rig.config();
    quiet.inputs = Box::new(NoDecisionInputs);
    rig.boot_with(quiet, day(8, 55, 0)).expect("boots");
    rig
}

/// What the runner declares for the account from the boot to `end_ns`,
/// pinning `pins` (the inputs as booted when `None`), as specs.
fn research_specs(rig: &mut Rig, end_ns: i64, pins: Option<Vec<String>>) -> Vec<TrialSpec> {
    let runner = rig.runner();
    let pins = pins.unwrap_or_else(|| runner.input_generations(MarketId::Kr).into_iter().collect());
    runner
        .trial_drafts(ACCOUNT, day(8, 55, 0), end_ns, &pins)
        .expect("the account's drafts")
        .into_iter()
        .map(|draft| TrialSpec::try_from(draft).expect("a whole spec"))
        .collect()
}

/// Ticks through the close until the sources are drained to it.
fn close_the_day(rig: &mut Rig) {
    let mut at = day(15, 30, 0);
    while rig.tick(at).inputs == BUDGET {
        at += NS;
    }
}

/// `plan/MEA.md` MEA-15 §1 (runner.rs "Research runs"): a trial preregistered
/// before the first tick is recorded then, and the run's seal records that
/// same trial again — no `shadow:` trial is invented beside it.
#[test]
fn a_preregistered_trial_is_the_one_its_sealed_run_records() {
    let lake = lake();
    let mut rig = quiet_rig(&lake.0);
    let specs = research_specs(&mut rig, day(15, 40, 0), None);
    assert_eq!(specs.len(), 1, "one trial per active package");
    let hash = TrialSpecHash::derive(&specs[0]);
    let recorded = rig
        .preregister(specs.clone(), day(8, 56, 0))
        .expect("preregistered before the run");
    assert_eq!(recorded, vec![(hash.clone(), Recorded::Inserted)]);
    assert_eq!(rig.count("SELECT count(*) FROM trial_registry"), 1);
    assert!(
        matches!(
            rig.preregister(specs, day(8, 57, 0)),
            Err(HostError::Contract(_))
        ),
        "an account is preregistered once"
    );

    rig.tick(day(9, 0, 1));
    close_the_day(&mut rig);
    let late = rig.tick(day(15, 40, 0));
    assert_eq!(late.sealed.len(), 1);
    assert_eq!(late.trials.len(), 1);
    assert_eq!(late.trials[0].trial_spec_hash, hash.as_str());
    assert_eq!(late.trials[0].recorded, Recorded::AlreadyRecorded);
    assert_eq!(
        rig.count("SELECT count(*) FROM trial_registry"),
        1,
        "the seal invents no shadow trial"
    );
}

/// Preregistration is closed once a tick has run, and on a runner that
/// adopted a journal — the trial is registered before the run, structurally.
#[test]
fn preregistration_is_refused_after_a_tick_and_after_a_restart() {
    let lake = lake();
    let mut rig = quiet_rig(&lake.0);
    rig.tick(day(9, 0, 1));
    let specs = research_specs(&mut rig, day(15, 40, 0), None);
    assert!(matches!(
        rig.preregister(specs, day(9, 0, 2)),
        Err(HostError::Contract(_))
    ));

    rig.restart(day(9, 1, 0));
    let specs = research_specs(&mut rig, day(15, 40, 0), None);
    assert!(matches!(
        rig.preregister(specs, day(9, 1, 1)),
        Err(HostError::Contract(_))
    ));
    assert_eq!(rig.count("SELECT count(*) FROM trial_registry"), 0);
}

/// A spec this runner would not declare, or a window ending inside a
/// session, is refused before anything is recorded.
#[test]
fn a_preregistration_the_runner_would_not_run_is_refused() {
    let lake = lake();
    let mut rig = quiet_rig(&lake.0);
    let inside = research_specs(&mut rig, day(15, 0, 0), None);
    assert!(matches!(
        rig.preregister(inside, day(8, 56, 0)),
        Err(HostError::Contract(_))
    ));

    let pins: Vec<String> = rig
        .runner()
        .input_generations(MarketId::Kr)
        .into_iter()
        .collect();
    let mut draft = rig
        .runner()
        .trial_drafts(ACCOUNT, day(8, 55, 0), day(15, 40, 0), &pins)
        .expect("drafts")
        .remove(0);
    draft.preregistered_change_axis = "PM_POLICY".into();
    let other = TrialSpec::try_from(draft).expect("a whole spec");
    match rig.preregister(vec![other], day(8, 56, 0)) {
        Err(HostError::Composition(reason)) => {
            assert!(reason.contains("preregistered_change_axis"), "{reason}");
        }
        other => panic!("expected the axis named, got {other:?}"),
    }
    assert_eq!(rig.count("SELECT count(*) FROM trial_registry"), 0);
}

/// A run that reads a lake generation outside its trial's pins departs from
/// it: the seal refuses the trial (`TRIAL_DEVIATES`) and records nothing
/// more than the preregistration did.
#[test]
fn a_run_reading_outside_its_pins_deviates_at_the_seal() {
    let lake = lake();
    let mut rig = quiet_rig(&lake.0);
    let elsewhere = LakeGenerationRef::new("bars", "market=KR/tf=S1/date=2026-01-02", 1)
        .and_then(|reference| reference.generation_id())
        .expect("a generation id");
    let specs = research_specs(&mut rig, day(15, 40, 0), Some(vec![elsewhere]));
    rig.preregister(specs, day(8, 56, 0))
        .expect("the pins are the driver's to state");

    rig.tick(day(9, 0, 1));
    close_the_day(&mut rig);
    let late = rig
        .tick_with(day(15, 40, 0), BUDGET)
        .expect("the seal tick");
    assert_eq!(late.sealed.len(), 1, "the run itself is sealed");
    assert!(late.trials.is_empty());
    assert!(
        late.refusals
            .iter()
            .any(|refusal| refusal.contains("TRIAL_DEVIATES")
                && refusal.contains("data_generations")),
        "{:?}",
        late.refusals
    );
    assert_eq!(rig.count("SELECT count(*) FROM trial_registry"), 1);
}

// ── an escalation ───────────────────────────────────────────────────────────

/// A protective exit the venue's preflight refuses `STALE_POSITION_REVISION`
/// (manage module doc, "Re-issue backoff"): the first refusal is issued again
/// at the next tick under a new intent, with no new price. The venue still
/// states another revision until its reconcile, so that one is refused too —
/// the second in a row, escalated `REISSUE_BACKOFF` with its count, surfaced
/// once. The reconcile restores broker truth, which does not end a stale
/// backoff (a reconcile does not answer a stale revision): the exit waits out
/// the 2 s, then goes again under a new intent, fills on the venue's revision
/// and closes the lot.
#[test]
fn a_protective_exit_refused_at_preflight_is_escalated_and_issued_again() {
    let lake = lake_with(&[print(day(9, 20, 1), 9_845)]);
    let mut rig = Rig::new(&lake.0);
    morning(&mut rig, Restarts::None);

    let breach = rig.tick(day(9, 20, 1));
    let first = breach.receipt.as_ref().expect("committed").admitted[0].clone();
    rig.pump(day(9, 20, 1) + 100 * MS);
    // The venue's account states another position revision: preflight refuses.
    rig.drive(
        &first,
        &mut ScriptAdapter::filling_at("F-OUT", 9_850, 10),
        day(9, 20, 1) + 300 * MS,
    );

    // The first stale refusal: issued again at the next tick, no new price.
    let again = rig.tick(day(9, 20, 2));
    assert_eq!(again.exits, 1, "re-issued at the next tick");
    assert!(
        again.escalations.is_empty(),
        "a first refusal escalates nothing"
    );
    let second = only_admitted(&again);
    assert_ne!(second, first, "a new intent");
    rig.pump(day(9, 20, 2) + 100 * MS);
    // The venue still states another revision until its reconcile.
    rig.drive(
        &second,
        &mut ScriptAdapter::filling_at("F-OUT", 9_850, 10),
        day(9, 20, 2) + 300 * MS,
    );
    let orders = rig.mirror();
    rig.reconcile(SHARES, orders, day(9, 20, 2) + 500 * MS);

    // The second in a row is escalated with its count, and its wait stands
    // although the reconcile restored broker truth.
    let held = rig.tick(day(9, 20, 3));
    assert_eq!(held.exits, 0, "no sell inside the backoff");
    let [escalation] = held.escalations.as_slice() else {
        panic!("one escalation: {:?}", held.escalations)
    };
    assert_eq!(escalation.reason, HoldReason::ReissueBackoff);
    assert!(
        escalation
            .position_id
            .ends_with(&format!("lot:{}@{}", candidate(), day(9, 15, 1))),
        "{escalation:?}"
    );
    assert!(
        escalation
            .detail
            .starts_with("STALE_POSITION_REVISION 2 times in a row"),
        "the refusal is its evidence: {escalation:?}"
    );
    let still = rig.tick(day(9, 20, 4));
    assert_eq!(still.exits, 0, "still inside the backoff");
    assert!(still.escalations.is_empty(), "surfaced once");

    let reissued = rig.tick(day(9, 20, 5));
    assert!(reissued.escalations.is_empty(), "surfaced once");
    assert_eq!(reissued.exits, 1, "the wait over: issued again");
    let exit = only_admitted(&reissued);
    assert!(exit != first && exit != second, "a new intent");
    rig.pump(day(9, 20, 5) + 100 * MS);
    let mut venue = ScriptAdapter::filling_at("F-OUT-2", 9_840, 10);
    venue.position_revision = rig.lot_revision();
    rig.drive(&exit, &mut venue, day(9, 20, 5) + 300 * MS);
    let closed = rig.tick(day(9, 20, 6));
    assert!(closed.escalations.is_empty(), "surfaced once");
    assert_eq!(closed.closed.len(), 1, "the exit closes the lot");
}

/// A venue that keeps refusing a protective exit `STALE_POSITION_REVISION`,
/// with no reconcile and no matching revision ever: the loop guard. The first
/// refusal is issued again at the next tick; every refusal after it in a row
/// waits out the doubling backoff (2 s, then 4 s) and is escalated with its
/// count exactly once, with one durable `manage_hold_record` row — nothing is
/// issued at every tick, nothing is silent, nothing is reported twice.
#[test]
fn a_venue_that_keeps_refusing_a_protective_exit_meets_the_backoff_and_the_escalation() {
    let lake = lake_with(&[print(day(9, 20, 1), 9_845)]);
    let mut rig = Rig::new(&lake.0);
    morning(&mut rig, Restarts::None);

    let breach = rig.tick(day(9, 20, 1));
    let mut pending = Some(only_admitted(&breach));
    let mut exits = vec![(1, 1)];
    let mut escalations: Vec<(u32, String)> = Vec::new();
    for second in 2..=9 {
        if let Some(exit) = pending.take() {
            let at = day(9, 20, second - 1);
            rig.pump(at + 100 * MS);
            rig.drive(
                &exit,
                &mut ScriptAdapter::filling_at("F-OUT", 9_850, 10),
                at + 300 * MS,
            );
        }
        let report = rig.tick(day(9, 20, second));
        exits.push((second, report.exits));
        for escalation in &report.escalations {
            assert_eq!(
                escalation.reason,
                HoldReason::ReissueBackoff,
                "{escalation:?}"
            );
            escalations.push((second, escalation.detail.clone()));
        }
        if report.exits > 0 {
            pending = Some(only_admitted(&report));
        }
    }
    assert_eq!(
        exits,
        vec![
            (1, 1),
            (2, 1),
            (3, 0),
            (4, 0),
            (5, 1),
            (6, 0),
            (7, 0),
            (8, 0),
            (9, 0)
        ],
        "issued at once after the first refusal, then only after each wait"
    );
    let at = |second: u32| -> Vec<&str> {
        escalations
            .iter()
            .filter(|(at, _)| *at == second)
            .map(|(_, detail)| detail.as_str())
            .collect()
    };
    let one = |second: u32, count: &str| {
        let details = at(second);
        assert!(
            details.len() == 1
                && details[0]
                    .starts_with(&format!("STALE_POSITION_REVISION {count} times in a row")),
            "exactly one escalation at :{second:02}: {escalations:?}"
        );
    };
    one(3, "2");
    one(6, "3");
    for quiet in [2, 4, 5, 7, 8, 9] {
        assert!(
            at(quiet).is_empty(),
            "surfaced once per repeat: {escalations:?}"
        );
    }
    assert_eq!(
        rig.count("SELECT count(*) FROM manage_hold_record WHERE reason = 'REISSUE_BACKOFF'"),
        2,
        "one durable row per repeat"
    );
}

/// The one intent a tick admitted.
fn only_admitted(report: &TickReport) -> String {
    let receipt = report.receipt.as_ref().expect("committed");
    let [intent] = receipt.admitted.as_slice() else {
        panic!("one intent: {receipt:?}")
    };
    intent.clone()
}

// ── the daily feed ──────────────────────────────────────────────────────────

/// The provider commits a new generation of the month's daily bars mid-session
/// — a corrected Monday bar: the feed is reopened at its next probe and
/// spliced at its watermark, so only the bar at the watermark is offered again
/// and the correction when it is due, never the month again; a restart then
/// continues from the new generation's cursor, and a boot the next morning
/// still finds the month's daily bars — applied by an earlier day, outside
/// its journal — in common truth.
#[test]
fn a_daily_feed_is_spliced_at_its_watermark_when_a_new_generation_is_committed() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    rig.boot(day(8, 55, 0));
    rig.tick(day(9, 0, 1));
    rig.tick(day(9, 0, 2));
    let first = journaled_from(&rig, "daily:KR");
    assert_eq!(first.len(), september().len(), "the month, once");

    let monday = date("2026-09-21");
    let mut month = september();
    month.push(daily_row(monday, 10_010, 1, day(9, 30, 0)));
    LakeWriter::new(lake.0.clone(), "runner-golden")
        .commit(&CommitUnit {
            partition: DAILY.to_string(),
            rows: month,
            source_revisions: Vec::new(),
        })
        .expect("a new generation");

    // Inside the probe interval nothing is reopened.
    assert!(rig.tick(day(9, 0, 30)).daily_opened.is_empty());
    assert_eq!(journaled_from(&rig, "daily:KR"), first);
    // The next probe splices, and the tick reports the generation it opened;
    // the correction waits for its ingest instant.
    let reopened = rig.tick(day(9, 1, 3)).daily_opened;
    assert_eq!(
        reopened
            .iter()
            .map(|(name, provenance)| (name.as_str(), provenance.rows))
            .collect::<Vec<_>>(),
        [("daily:KR", september().len() + 1)]
    );
    let monday_close = kst(monday, 15, 30, 0);
    assert_eq!(
        journaled_from(&rig, "daily:KR")[first.len()..],
        [(monday_close, 0)],
        "only the bar at the watermark again"
    );
    rig.restart(day(9, 10, 0));
    rig.tick(day(9, 30, 2));
    assert_eq!(
        journaled_from(&rig, "daily:KR")[first.len()..],
        [(monday_close, 0), (monday_close, 1)],
        "the restart continued the new generation's cursor: the correction, once"
    );

    // The next morning's boot finds the month's daily bars in common truth,
    // though its journal of the day holds none of them.
    let morning = kst(date("2026-09-23"), 8, 55, 0);
    rig.restart(morning);
    let view = rig
        .runner()
        .truth()
        .view(MarketId::Kr, INSTRUMENT, 0, morning + NS)
        .expect("a view");
    let daily = view
        .facts
        .get(&CapabilityId("OHLCV.D1".into()))
        .expect("the daily bars are in common truth");
    assert_eq!(
        (
            daily.occurred_at_ns,
            daily.revision,
            daily.values.get("close")
        ),
        (monday_close, 1, Some(&fixed(10_010))),
        "the latest of them, corrected"
    );
    assert!(
        view.facts.contains_key(&CapabilityId("OHLCV.W1".into())),
        "and the weeks rolled up from them"
    );
}

/// Every instrument a journaled input names.
fn journaled_instruments(rig: &Rig) -> BTreeSet<String> {
    rig.strings(
        "SELECT DISTINCT json_extract(input.value, '$.input.fact.instrument') \
         FROM runner_journal, json_each(runner_journal.recorded_json, '$.inputs') AS input \
         WHERE json_extract(input.value, '$.input.fact.instrument') IS NOT NULL",
    )
    .into_iter()
    .collect()
}

/// The month's daily partition also holds an instrument the universe does not
/// name — its bar of every session, a `NO_TRADE` and a `MISSING` about it.
/// The feed reads the universe only: the day journals the same daily facts,
/// commits the same decisions, seals the same run and registers the same
/// trial as over the partition without it, and a restarted runner commits
/// what the uninterrupted one commits over it. The left-out rows, statements
/// and instrument are counted in the feed's provenance, and common truth
/// holds nothing of the instrument.
#[test]
fn a_daily_feed_reads_the_universe_and_counts_what_it_left_out() {
    let clean = lake();
    let mixed = lake_mixed();
    let mut plain = Rig::new(&clean.0);
    let straight = session(&mut plain, Restarts::None);
    let mut continuous = Rig::new(&mixed.0);
    let beside = session(&mut continuous, Restarts::None);
    let mut restarted = Rig::new(&mixed.0);
    let resumed = session(&mut restarted, Restarts::Twice);

    // Restart = continuous over the mixed partition, commit for commit.
    let digests = |reports: &[(&str, TickReport)]| -> Vec<(String, Option<String>, Option<u64>)> {
        reports
            .iter()
            .map(|(name, report)| {
                (
                    name.to_string(),
                    report.commit_digest.clone(),
                    report.tick_seq,
                )
            })
            .collect()
    };
    assert_eq!(digests(&resumed), digests(&beside));

    // The same day as over the partition without the instrument. (The
    // commits' digests differ only by the feed's provenance in the journal's
    // carry, which names what was left out.)
    for rig in [&continuous, &restarted] {
        assert_eq!(
            journaled_from(rig, "daily:KR"),
            journaled_from(&plain, "daily:KR"),
            "the daily facts journaled"
        );
        assert!(
            !journaled_instruments(rig).contains(OUTSIDE),
            "nothing of the left-out instrument is journaled"
        );
    }
    let decided = |reports: &[(&str, TickReport)]| -> Vec<_> {
        reports
            .iter()
            .map(|(name, report)| {
                (
                    name.to_string(),
                    report.tick_seq,
                    report
                        .receipt
                        .as_ref()
                        .map(|receipt| receipt.admitted.clone()),
                    report.no_trades,
                    report.entries,
                    report.exits,
                    report.cancels,
                    report.refusals.clone(),
                )
            })
            .collect()
    };
    assert_eq!(decided(&beside), decided(&straight));
    assert_eq!(decided(&resumed), decided(&straight));
    let sealed = |reports: &[(&str, TickReport)]| report(reports, "seal").sealed.clone();
    assert_eq!(sealed(&beside), sealed(&straight));
    let trials = |reports: &[(&str, TickReport)]| report(reports, "seal").trials.clone();
    assert_eq!(trials(&beside), trials(&straight));
    assert_eq!(
        restarted.activity(day(15, 40, 0)),
        plain.activity(day(15, 40, 0)),
        "the same session activity"
    );

    // What each feed left out, in its provenance.
    let scope = |rig: &mut Rig| {
        let feeds = rig.runner().daily_feeds();
        let [(name, provenance)] = feeds.as_slice() else {
            panic!("one daily feed: {feeds:?}")
        };
        assert_eq!(name, "daily:KR");
        assert_eq!(provenance.rows, september().len(), "the universe's rows");
        provenance.universe.clone().expect("a universe")
    };
    let left_out = scope(&mut restarted);
    let none_left = scope(&mut plain);
    assert_eq!(
        (
            left_out.instruments,
            left_out.outside_rows,
            left_out.outside_statements,
            left_out.outside_instruments,
        ),
        (2, september().len(), OUTSIDE_STATEMENTS.len(), 1)
    );
    assert_eq!(
        (
            none_left.outside_rows,
            none_left.outside_statements,
            none_left.outside_instruments
        ),
        (0, 0, 0),
        "nothing left out is stated as nothing, not omitted"
    );
    assert_eq!(left_out.universe_sha256, none_left.universe_sha256);

    // Common truth holds nothing of the instrument.
    let at = day(15, 40, 0);
    let held = restarted
        .runner()
        .truth()
        .view(MarketId::Kr, OUTSIDE, 0, at)
        .map(|view| view.facts.contains_key(&CapabilityId("OHLCV.D1".into())));
    assert!(
        !matches!(held, Ok(true)),
        "no daily fact of the left-out instrument: {held:?}"
    );
}

/// A daily feed without an instrument does not boot: the universe is stated,
/// never read as "every row the partition holds".
#[test]
fn a_daily_feed_without_a_universe_is_refused() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    let mut config = rig.config();
    config.daily_feeds[0].instruments = BTreeSet::new();
    let refused = rig.boot_with(config, day(8, 55, 0));
    assert!(
        matches!(&refused, Err(HostError::Composition(reason)) if reason.contains("at least one instrument")),
        "{refused:?}"
    );
}

// ── bounds ──────────────────────────────────────────────────────────────────

/// A tick applies at most its budget, and the backlog drains in order: a
/// budget of zero and one past the queue capacity are refused.
#[test]
fn a_tick_applies_at_most_its_budget() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    rig.boot(day(8, 55, 0));
    for (at, budget) in [(day(9, 0, 1), 0), (day(9, 0, 1), BUDGET + 1)] {
        assert!(matches!(
            rig.tick_with(at, budget),
            Err(HostError::Contract(
                "a tick applies 1..=queue_capacity inputs"
            ))
        ));
    }
    let mut applied = 0;
    let mut at = day(9, 0, 1);
    loop {
        let report = rig.tick_with(at, 100).expect("tick");
        assert!(report.inputs <= 100);
        applied += report.inputs;
        if report.inputs < 100 {
            break;
        }
        at += MS;
    }
    assert_eq!(
        applied,
        warmup_inputs(),
        "every warm-up input is applied once"
    );
    let idle = rig.tick_with(at + MS, BUDGET).expect("tick");
    assert_eq!(idle.inputs, 0);
    assert!(
        idle.receipt.is_none(),
        "a tick that changed nothing commits nothing"
    );
}

// ── history ─────────────────────────────────────────────────────────────────

/// Yesterday's partition warms the bar store through the declared `M15` lane
/// before today's first input; common truth is not fed by it.
#[test]
fn past_sessions_warm_the_bar_store_and_nothing_else() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    let mut config = rig.config();
    config.sources = Vec::new();
    config.feeds = Vec::new();
    config.daily_feeds = Vec::new();
    config.daily = None;
    config.derivations = Derivations::default();
    config.inputs = Box::new(NoDecisionInputs);
    config.quotes = Box::new(NoQuotes);
    config.history = vec![LakeFeed {
        partition: HISTORY.into(),
        route: "kr-s1".into(),
        provider: provider("KIS_WS"),
        ingest: IngestClock::Row,
    }];
    config.bar_lanes = Some(LaneDeclaration {
        timeframes: vec![Timeframe::M15],
        policy: SessionPolicy::RegularOnly,
        sources: Vec::new(),
    });
    rig.boot_with(config, day(8, 55, 0)).expect("boots");
    let bars = rig.runner().bars();
    let latest = bars
        .latest_completed(INSTRUMENT, Timeframe::M15)
        .expect("yesterday's M15 bars");
    assert_eq!(
        latest.provenance.occurred_at_ns,
        kst(date("2026-09-21"), 10, 15, 0),
        "the session close cut the last interval"
    );
    assert!(bars.bars(INSTRUMENT, Timeframe::M15, 4).is_ok());
    let report = rig.tick(day(9, 0, 1));
    assert_eq!(report.inputs, 0, "history is not today's market");
}

// ── the tail ────────────────────────────────────────────────────────────────

/// One `S1` bar of `instrument` at `ts` and `revision`, knowable and received
/// at `received`.
fn tail_bar(instrument: &str, ts: i64, revision: u32, received: i64) -> BarRow {
    BarRow {
        instrument_id: instrument.to_string(),
        revision,
        pit_available_at_ns: received,
        ingested_at_ns: Some(received),
        ..print(ts, 10_000 + i64::from(revision))
    }
}

/// The day as the collector commits it: three flushes of two bucket
/// partitions (`KRX:005930` in bucket 03, `KRX:000660` in 02). The second
/// carries a correction of an earlier second; the third a bar received long
/// after the tick that first reads its generation.
fn flushes() -> [Vec<BarRow>; 3] {
    let at = |s: u32, ms: i64| day(9, 0, s) + ms * MS;
    [
        vec![
            tail_bar(INSTRUMENT, at(0, 0), 0, at(1, 0)),
            tail_bar(OTHER, at(0, 0), 0, at(1, 500)),
            tail_bar(INSTRUMENT, at(1, 0), 0, at(2, 0)),
            tail_bar(OTHER, at(1, 0), 0, at(2, 500)),
        ],
        vec![
            tail_bar(INSTRUMENT, at(2, 0), 0, at(3, 200)),
            tail_bar(INSTRUMENT, at(1, 0), 1, at(4, 0)),
            tail_bar(OTHER, at(2, 0), 0, at(4, 500)),
            tail_bar(INSTRUMENT, at(3, 0), 0, at(5, 0)),
        ],
        vec![
            tail_bar(OTHER, at(3, 0), 0, at(7, 0)),
            tail_bar(INSTRUMENT, at(4, 0), 0, at(8, 0)),
            tail_bar(INSTRUMENT, at(5, 0), 0, at(30, 0)),
        ],
    ]
}

/// One flush of the collector's writer: each partition's next generation.
fn flush(writer: &mut LakeWriter, rows: &[BarRow]) {
    let mut units: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
    for row in rows {
        let bucket = if row.instrument_id == INSTRUMENT {
            3
        } else {
            2
        };
        units
            .entry(format!(
                "market=KR/tf=S1/date=2026-09-22/bucket={bucket:02}"
            ))
            .or_default()
            .push(row.clone());
    }
    for (partition, rows) in units {
        writer
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .expect("a new generation");
    }
}

/// The runner of a runtime started before the open on a tail of the day:
/// nothing but the prints, the account and the S04 package.
fn tail_config(rig: &Rig) -> RunnerConfig {
    let mut config = rig.config();
    config.feeds = Vec::new();
    config.tails = vec![TailFeed {
        market: MarketId::Kr,
        route: "kr-s1".into(),
        provider: provider("KIS_WS"),
        timeframe: Timeframe::S1,
    }];
    config.sources = Vec::new();
    config.daily_feeds = Vec::new();
    config.daily = None;
    config.derivations = Derivations::default();
    config.inputs = Box::new(NoDecisionInputs);
    config.quotes = Box::new(NoQuotes);
    config
}

/// Every input journaled from `source`, in journal order, with its step's
/// tick and instant.
fn journal_of(rig: &Rig, source: &str) -> Vec<Value> {
    let db = rig.db("runtime.sqlite");
    let mut stmt = db
        .prepare(
            "SELECT runner_journal.journal_seq, \
                    json_extract(runner_journal.recorded_json, '$.tick_seq'), \
                    json_extract(runner_journal.recorded_json, '$.now.unix_ns'), \
                    input.value \
             FROM runner_journal, json_each(runner_journal.recorded_json, '$.inputs') AS input \
             WHERE json_extract(input.value, '$.source') = ?1 \
             ORDER BY runner_journal.journal_seq, input.key",
        )
        .unwrap();
    stmt.query_map([source], |r| {
        let journaled: String = r.get(3)?;
        Ok(json!({
            "journal_seq": r.get::<_, i64>(0)?,
            "tick_seq": r.get::<_, i64>(1)?,
            "applied_at_ns": r.get::<_, i64>(2)?,
            "journaled": serde_json::from_str::<Value>(&journaled).expect("an input"),
        }))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// `(instrument, event instant, revision)` of a journaled fact.
fn fact_id(entry: &Value) -> (String, i64, i64) {
    let fact = &entry["journaled"]["input"]["fact"];
    (
        fact["instrument"].as_str().expect("instrument").to_owned(),
        fact["occurred_at_ns"].as_i64().expect("occurred"),
        fact["revision"].as_i64().expect("revision"),
    )
}

/// The day on a tail, the runtime booted at 08:50 before any commit and — when
/// `restart` — dropped and booted again between the second and the third
/// flush: the tail's journal and the lake generations the run's trial pinned.
fn follow_the_day(restart: bool) -> (Vec<Value>, Vec<String>) {
    let lake = Temp::new();
    let mut rig = Rig::new(&lake.0);
    let config = tail_config(&rig);
    rig.boot_with(config, day(8, 50, 0))
        .expect("the runner boots before the day's first commit");
    assert_eq!(rig.tick(day(8, 55, 0)).inputs, 0, "no data yet");
    let mut writer = LakeWriter::new(lake.0.clone(), "runner-tail-golden");
    let [first, second, third] = flushes();
    flush(&mut writer, &first);
    assert_eq!(rig.tick(day(9, 0, 3)).inputs, 4);
    flush(&mut writer, &second);
    assert_eq!(rig.tick(day(9, 0, 6)).inputs, 4);
    if restart {
        let config = tail_config(&rig);
        rig.restart_with(day(9, 0, 7), config);
    }
    flush(&mut writer, &third);
    assert_eq!(
        rig.tick(day(9, 0, 10)).inputs,
        2,
        "the bar received at 09:00:30 is not due"
    );
    assert_eq!(rig.tick(day(9, 0, 31)).inputs, 1);
    rig.tick(day(15, 30, 0));
    let seal = rig.tick(day(15, 40, 0));
    assert_eq!(
        seal.trials.len(),
        1,
        "the run is sealed and its trial registered"
    );
    let spec: Value = serde_json::from_str(&rig.strings("SELECT spec_json FROM trial_registry")[0])
        .expect("a spec");
    let generations = spec["data_generations"]
        .as_array()
        .expect("generations")
        .iter()
        .map(|id| id.as_str().expect("an id").to_owned())
        .collect();
    (journal_of(&rig, "tail:KR"), generations)
}

/// A runtime started at 08:50, before the collector's first commit, follows
/// the day on a tail: every bar of three generations of two bucket partitions
/// reaches its journal exactly once, in the order it became knowable — the
/// correction of an earlier second included, the bar received late only once
/// it is due — and a runtime dropped and booted again mid-morning journals
/// the same inputs. The run's trial pins the newest generation of each
/// partition, which holds every bar it read. The journal is left in
/// `target/tmp/runner/lake_tail_journal.jsonl`.
#[test]
fn a_runtime_booted_before_the_open_follows_the_day_as_it_is_committed() {
    let (restarted, generations) = follow_the_day(true);
    let (continuous, continuous_generations) = follow_the_day(false);

    let expected: Vec<(String, i64, i64)> = {
        let mut rows: Vec<BarRow> = flushes().into_iter().flatten().collect();
        rows.sort_by_key(|row| row.pit_available_at_ns);
        rows.iter()
            .map(|row| {
                (
                    row.instrument_id.clone(),
                    row.ts_ns + NS,
                    i64::from(row.revision),
                )
            })
            .collect()
    };
    let ids: Vec<(String, i64, i64)> = restarted.iter().map(fact_id).collect();
    assert_eq!(
        ids, expected,
        "every committed bar once, as it became knowable"
    );
    assert_eq!(
        ids.iter().collect::<BTreeSet<_>>().len(),
        ids.len(),
        "never twice"
    );
    for entry in &restarted {
        let fact = &entry["journaled"]["input"]["fact"];
        assert!(
            fact["ingested_at_ns"].as_i64() <= entry["applied_at_ns"].as_i64(),
            "never before its receipt: {entry}"
        );
        assert_eq!(entry["journaled"]["outcome"]["code"], json!("APPLIED"));
    }
    let strip = |journal: &[Value]| -> Vec<Value> {
        journal
            .iter()
            .map(|entry| entry["journaled"].clone())
            .collect()
    };
    assert_eq!(
        strip(&restarted),
        strip(&continuous),
        "the restart journals exactly what the uninterrupted runtime journals"
    );

    let prints: Vec<&String> = generations
        .iter()
        .filter(|id| id.contains("tf=S1"))
        .collect();
    assert_eq!(
        prints.len(),
        2,
        "one generation per partition: {generations:?}"
    );
    for bucket in ["bucket=02", "bucket=03"] {
        assert!(
            prints
                .iter()
                .any(|id| id.contains(bucket) && id.contains("\"generation\":3")),
            "{bucket}'s newest generation: {generations:?}"
        );
    }
    assert_eq!(generations, continuous_generations);

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("runner");
    std::fs::create_dir_all(&dir).expect("artifact directory");
    let mut lines = String::new();
    for entry in &restarted {
        lines.push_str(&entry.to_string());
        lines.push('\n');
    }
    std::fs::write(dir.join("lake_tail_journal.jsonl"), lines).expect("artifact written");
}

// ── paper accounts (`plan/LIVE.md` LIVE-13 U4) ──────────────────────────────

/// The KIS 모의투자 account the runner plans beside the Shadow account.
const PAPER: &str = "KR-PAPER-1";

fn paper_key() -> AccountKey {
    AccountKey::new(PAPER, MarketId::Kr).expect("the paper account")
}

/// Both of the fixture's instruments are on the contest's list.
fn on_the_list() -> std::result::Result<BTreeSet<String>, String> {
    Ok(BTreeSet::from([INSTRUMENT.to_owned(), OTHER.to_owned()]))
}

/// The trigger's instant, and the ids its entry is ordered under.
fn trigger_at() -> i64 {
    day(9, 15, 1)
}

fn shadow_entry() -> String {
    stock_host::composition::plan::entry_intent_id(&candidate(), trigger_at())
}

fn paper_entry() -> String {
    format!("{}#{PAPER}", shadow_entry())
}

impl Rig {
    /// A rig whose runner plans [`PAPER`] beside the Shadow account, the
    /// paper ledger opened with the Shadow account's cash before the boot —
    /// as the deployment opens every account it declares.
    fn with_paper(lake: &Path, tradable: std::result::Result<BTreeSet<String>, String>) -> Rig {
        let mut rig = Rig::new(lake);
        rig.runtime()
            .initialize_execution_account(
                &paper_key(),
                Money::new(OPENING, 0).unwrap(),
                time(day(8, 50, 0)),
            )
            .expect("the paper ledger opens");
        rig.paper = vec![RunnerPaperAccount {
            key: paper_key(),
            fees: fees(),
            tradable,
        }];
        rig
    }

    /// execd states the paper account's broker cash as of `at`
    /// (`Wire::BrokerCash`), valid for a minute.
    fn broker_cash(&mut self, quality: Quality, orderable: i64, at: i64) {
        self.broker_cash_of(PAPER, "KIS_PAPER", quality, orderable, at);
    }

    /// [`Rig::broker_cash`] of `account` at `venue`.
    fn broker_cash_of(
        &mut self,
        account: &str,
        venue: &str,
        quality: Quality,
        orderable: i64,
        at: i64,
    ) {
        let cash = Money::new(orderable, 0).unwrap();
        let observation = stock_host::execution::BrokerCashObservation {
            account_id: account.to_owned(),
            market: MarketId::Kr,
            venue: venue.to_owned(),
            orderable_cash: Some(cash),
            deposit: Some(cash),
            as_of_ns: Some(at),
            observed_at_ns: at,
            valid_until_ns: at + MINUTE,
            source_tr: "VTTC8908R".to_owned(),
            quality,
            reason: (quality != Quality::Healthy)
                .then(|| "older than the venue's tolerance".to_owned()),
            balance: None,
        };
        assert!(
            self.execd()
                .publish_broker_cash(observation, time(at))
                .expect("published")
        );
        self.pump(at);
    }

    fn execd_strings(&self, sql: &str) -> Vec<String> {
        let db = self.db("execution.sqlite");
        let mut stmt = db.prepare(sql).unwrap();
        stmt.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }
}

/// The morning up to the trigger with both accounts reconciled flat and, when
/// `cash` names a quality, the paper account's broker cash stated just before
/// it; returns the trigger's report.
fn paper_trigger(rig: &mut Rig, cash: Option<Quality>) -> TickReport {
    rig.boot(day(8, 55, 0));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    let before = day(9, 15, 0) + NS / 2;
    rig.reconcile(0, Vec::new(), before);
    rig.reconcile_account(PAPER, 0, Vec::new(), before);
    if let Some(quality) = cash {
        rig.broker_cash(quality, OPENING, before);
    }
    rig.tick(trigger_at())
}

/// `account`'s broker truth for the instrument, observed at `observed`, valid for `validity`.
fn truth_of(rig: &mut Rig, account: &str, observed: i64, validity: i64) {
    let observation = ReconcileObservation {
        observation_id: format!("obs-{account}-{observed}"),
        account_id: account.to_string(),
        instrument_id: InstrumentId::new(INSTRUMENT).unwrap(),
        observed_at_ns: observed,
        valid_until_ns: observed + validity,
        position_qty: Some(qty(0)),
        orders: Vec::new(),
        scope: ObservationScope::AllOrders,
    };
    rig.execd()
        .reconcile_execution(observation, time(observed))
        .expect("reconciled");
    rig.pump(observed);
    rig.execd()
        .flush_truth_renewals(time(observed + NS))
        .expect("renewals flushed");
    rig.pump(observed + NS);
}

/// RUNNER-LOOP-1020 A4: a paper trigger its planner refused for lapsed broker truth is not
/// refused once and for all — while the Shadow account holds the trigger for truth, the paper
/// account judges it again at each tick (noted `HELD_FOR_TRUTH`, no row), and enters once fresh
/// truth is on record, under the trigger's own intent id. 2026-10-20 every paper trigger was
/// judged once and refused.
#[test]
fn a_paper_trigger_refused_for_lapsed_truth_is_judged_again_while_the_shadow_holds_it() {
    let lake = lake();
    let mut rig = Rig::with_paper(&lake.0, on_the_list());
    rig.boot(day(8, 55, 0));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    // Older than five minutes at the trigger (FIX-1021 A1: only a silent reconcile lapses).
    let lapsed = trigger_at() - stock_features::TRUTH_MAX_AGE_NS - 2 * RECONCILE_VALIDITY_NS;
    // One account after the other: execd's clock never steps back.
    truth_of(&mut rig, ACCOUNT, lapsed, RECONCILE_VALIDITY_NS);
    truth_of(&mut rig, PAPER, lapsed + 2 * NS, RECONCILE_VALIDITY_NS);
    rig.broker_cash(Quality::Healthy, OPENING, trigger_at() - NS / 2);
    let trigger = rig.tick(trigger_at());
    assert_eq!(
        trigger.truth_holds, 1,
        "the Shadow account holds: {trigger:?}"
    );
    assert!(
        trigger
            .receipt
            .as_ref()
            .is_none_or(|receipt| receipt.admitted.is_empty()),
        "nothing enters on lapsed truth: {trigger:?}"
    );
    let notes = format!("{:?}", trigger.account_notes);
    assert!(notes.contains("HELD_FOR_TRUTH"), "{notes}");
    assert!(!notes.contains("NO_TRADE"), "{notes}");
    let fresh = trigger_at() + NS;
    truth_of(&mut rig, ACCOUNT, fresh, RECONCILE_VALIDITY_NS);
    truth_of(&mut rig, PAPER, fresh + 2 * NS, RECONCILE_VALIDITY_NS);
    rig.broker_cash(Quality::Healthy, OPENING, fresh + 4 * NS);
    let next = rig.tick(fresh + 5 * NS);
    let receipt = next.receipt.as_ref().unwrap_or_else(|| {
        panic!(
            "the retry committed nothing: {next:?}
{}",
            explain(&rig)
        )
    });
    assert!(
        receipt.admitted.contains(&paper_entry()),
        "the paper account enters on fresh truth: {next:?}\n{}",
        explain(&rig)
    );
}

/// A scripted KIS paper broker: every send gets `outcome`.
struct PaperBroker(stock_host::execution::BrokerSubmitOutcome);

impl stock_host::execution::BrokerAdapter for PaperBroker {
    fn venue(&self) -> stock_execution::PaperVenue {
        stock_execution::PaperVenue::KisPaper
    }

    fn admit(
        &self,
        _order: &stock_execution::OrderIntent,
        _purpose: stock_position::Purpose,
    ) -> std::result::Result<(), stock_host::execution::VenueDeny> {
        Ok(())
    }

    fn payload(
        &mut self,
        order: &stock_execution::OrderIntent,
    ) -> std::result::Result<Value, String> {
        Ok(json!({"tr_id": "VTTC0012U", "body": {"ORD_QTY": order.qty().raw().to_string()}}))
    }

    fn submit(
        &mut self,
        _order: &stock_execution::OrderIntent,
        _now_ns: i64,
    ) -> stock_host::execution::BrokerSubmitOutcome {
        self.0.clone()
    }

    fn cancel(
        &mut self,
        _record: &OrderRecord,
        _now_ns: i64,
    ) -> stock_host::execution::BrokerCancelOutcome {
        stock_host::execution::BrokerCancelOutcome::Answered(Vec::new())
    }
}

/// execd sends the paper intent to `broker` under the account's paper
/// authority, and the frames settle.
fn drive_paper(rig: &mut Rig, intent: &str, broker: &mut PaperBroker, at: i64) {
    let authority = stock_execution::PaperVenueAuthority::new(
        stock_execution::PaperVenue::KisPaper,
        PAPER,
        true,
        Some("owner"),
    );
    let mut never = ScriptAdapter::new(vec![Err("a paper order is never simulated".into())]);
    rig.execd()
        .drive_broker_execution(
            intent,
            &mut never,
            broker,
            Some(&authority),
            time(at),
            CrashPoint::None,
        )
        .expect("driven");
    rig.pump(at);
}

/// U4: the trigger is judged once — one entry decision, on both accounts'
/// tapes — and planned once per account: two intents, the Shadow one under
/// the id it always had and the paper one suffixed with its account, two
/// lots, each handed off in its account's mode (`SHADOW`, `PAPER`) in the
/// tick's one commit. The candidate is the Shadow account's: `ORDER_PENDING`
/// under the Shadow intent. The paper run declares no Shadow trial.
#[test]
fn one_trigger_is_planned_once_per_account_and_handed_off_in_each_accounts_mode() {
    let lake = lake();
    let mut rig = Rig::with_paper(&lake.0, on_the_list());
    let report = paper_trigger(&mut rig, Some(Quality::Healthy));
    let receipt = report.receipt.as_ref().expect("the trigger committed");
    assert_eq!(
        receipt.admitted,
        vec![shadow_entry(), paper_entry()],
        "{report:?}\n{}",
        explain(&rig)
    );
    assert!(report.account_not_ready.is_empty(), "{report:?}");
    assert!(
        report.account_notes.is_empty(),
        "{:?}",
        report.account_notes
    );
    assert_eq!(rig.entry(), Some(EntryState::OrderPending));
    assert_eq!(
        rig.strings("SELECT json_extract(record_json, '$.order.intent_id') FROM candidate_record"),
        [shadow_entry()],
        "the candidate is ordered under the Shadow intent"
    );

    // One judgement: the trigger's entry decision is one link id, carried on
    // each account's run.
    assert_eq!(
        rig.strings(
            "SELECT DISTINCT link_id FROM decision_tape_link WHERE kind = 'ENTRY_PM_INTENT'"
        )
        .len(),
        1
    );
    assert_eq!(
        rig.strings(
            "SELECT DISTINCT r.account_id FROM decision_tape_link l \
             JOIN decision_run r ON r.run_id = l.run_id \
             WHERE l.kind = 'ENTRY_PM_INTENT' ORDER BY 1"
        ),
        [PAPER, ACCOUNT]
    );
    // One lot per account, the paper one's id suffixed.
    let lot = stock_host::composition::plan::entry_lot_id(&candidate(), trigger_at());
    assert_eq!(
        rig.strings("SELECT account_id || ' ' || lot_id FROM position_state ORDER BY account_id"),
        [format!("{PAPER} {lot}#{PAPER}"), format!("{ACCOUNT} {lot}")]
    );
    assert_eq!(
        rig.count(&format!(
            "SELECT count(*) FROM no_trade_record WHERE decided_at_ns = {}",
            trigger_at()
        )),
        0,
        "no row for the trigger"
    );

    // The hand-off: each intent in its account's mode.
    rig.pump(trigger_at() + 100 * MS);
    assert_eq!(
        rig.execd_strings(
            "SELECT intent_id || ' ' || execution_mode FROM orders ORDER BY intent_id"
        ),
        [
            format!("{} SHADOW", shadow_entry()),
            format!("{} PAPER", paper_entry())
        ]
    );
    // The paper account's run is open, and declares no trial.
    let runs = rig.runner().accounts();
    assert_eq!(
        runs.iter()
            .map(|(key, mode)| (key.account_id().to_owned(), *mode))
            .collect::<Vec<_>>(),
        [
            (ACCOUNT.to_owned(), ExecutionMode::Shadow),
            (PAPER.to_owned(), ExecutionMode::Paper)
        ]
    );
    assert!(rig.runner().run_of(PAPER).is_some());
}

/// U4: the candidate follows the Shadow account's fills only. The broker
/// refuses the paper entry: its lot closes unfilled and the candidate stays
/// `ORDER_PENDING` under the Shadow intent; the Shadow entry fills: `ACTIVE`.
#[test]
fn the_candidate_follows_the_shadow_fill_and_never_the_paper_rejection() {
    let lake = lake();
    let mut rig = Rig::with_paper(&lake.0, on_the_list());
    paper_trigger(&mut rig, Some(Quality::Healthy));
    rig.pump(trigger_at() + 100 * MS);

    let mut broker = PaperBroker(stock_host::execution::BrokerSubmitOutcome::Refused {
        refusal: stock_host::execution::BrokerRefusal::PermanentReject,
        code: "40650000".to_owned(),
        msg: "golden refusal".to_owned(),
    });
    drive_paper(
        &mut rig,
        &paper_entry(),
        &mut broker,
        trigger_at() + 200 * MS,
    );
    let after = rig.tick(day(9, 15, 2));
    assert_eq!(
        rig.entry(),
        Some(EntryState::OrderPending),
        "a paper rejection moves no candidate: {after:?}"
    );
    assert_eq!(
        rig.strings(
            "SELECT json_extract(state_json, '$.phase') FROM position_state \
             WHERE account_id = 'KR-PAPER-1'"
        ),
        ["CLOSED"],
        "the paper lot ended unfilled"
    );

    rig.drive(
        &shadow_entry(),
        &mut ScriptAdapter::filling_at("F-IN", 10_560, 10),
        day(9, 15, 2) + 200 * MS,
    );
    rig.tick(day(9, 15, 3));
    assert_eq!(
        rig.entry(),
        Some(EntryState::Active),
        "the Shadow fill does"
    );
}

/// U4: a paper account's new risk needs usable broker cash. None stated, or
/// one `STALE`: the paper account is `NOT_READY` with the reason, plans
/// nothing and writes nothing — and the Shadow account plans exactly as
/// alone.
#[test]
fn a_paper_account_without_usable_broker_cash_holds_its_new_risk_and_nothing_else() {
    for (cash, code) in [
        (None, "BROKER_CASH_ABSENT"),
        (Some(Quality::Stale), "BROKER_CASH_STALE"),
    ] {
        let lake = lake();
        let mut rig = Rig::with_paper(&lake.0, on_the_list());
        let report = paper_trigger(&mut rig, cash);
        let receipt = report.receipt.as_ref().expect("the trigger committed");
        assert_eq!(receipt.admitted, vec![shadow_entry()], "{code}");
        let why = report.account_not_ready.get(PAPER).expect("NOT_READY");
        assert!(why.starts_with(code), "{why}");
        assert_eq!(rig.entry(), Some(EntryState::OrderPending));
        assert_eq!(
            rig.count("SELECT count(*) FROM position_state WHERE account_id = 'KR-PAPER-1'"),
            0
        );
        assert_eq!(
            rig.count(&format!(
                "SELECT count(*) FROM no_trade_record WHERE decided_at_ns = {}",
                trigger_at()
            )),
            0,
            "no row for the trigger"
        );
    }
}

/// U4: a paper account opens new risk only in its contest's list. An
/// instrument off the list: no paper intent, the Shadow one as ever. No list
/// at all: the paper account is `NOT_READY`.
#[test]
fn a_paper_entry_needs_the_instrument_on_the_tradable_list() {
    let lake = lake();
    let mut rig = Rig::with_paper(&lake.0, Ok(BTreeSet::from([OTHER.to_owned()])));
    let report = paper_trigger(&mut rig, Some(Quality::Healthy));
    let receipt = report.receipt.as_ref().expect("the trigger committed");
    assert_eq!(receipt.admitted, vec![shadow_entry()]);
    assert!(report.account_not_ready.is_empty(), "{report:?}");
    assert_eq!(
        report
            .account_notes
            .iter()
            .map(|note| (note.account_id.as_str(), note.code))
            .collect::<Vec<_>>(),
        [(PAPER, "NOT_TRADABLE")]
    );

    let second = crate::lake();
    let mut rig = Rig::with_paper(&second.0, Err("relations partition not committed".into()));
    let report = paper_trigger(&mut rig, Some(Quality::Healthy));
    assert_eq!(
        report.receipt.as_ref().expect("committed").admitted,
        vec![shadow_entry()]
    );
    let why = report.account_not_ready.get(PAPER).expect("NOT_READY");
    assert!(why.starts_with("PAPER_UNIVERSE_NOT_READY"), "{why}");
}

/// U4: every gate applies per account. The paper account's kill reads
/// engaged: only its entry is refused (reported, not committed as a row).
/// The Shadow account's: the Shadow entry is refused and the trigger
/// released, and the paper account still enters — its working order is the
/// instrument's HOT demand, so the collector keeps polling its VI (a paper
/// lot or order the demand left out would hold the paper account's next
/// entry `VI_UNKNOWN`).
#[test]
fn a_kill_holds_its_own_account_and_a_paper_order_keeps_the_instrument_hot() {
    use stock_host::composition::hot_set::demand;
    use stock_stream::hot_demand::{DemandReason, HotDemandDocument};

    // A control row no receipt wrote reads as an unreadable kill: active.
    let kill = |rig: &Rig, account: &str| {
        rig.db("runtime.sqlite")
            .execute(
                "INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor) \
                 VALUES (?1, 1, 'golden', 0, 'golden')",
                [account],
            )
            .expect("kill row");
    };

    let lake = lake();
    let mut rig = Rig::with_paper(&lake.0, on_the_list());
    kill(&rig, PAPER);
    let report = paper_trigger(&mut rig, Some(Quality::Healthy));
    assert_eq!(
        report.receipt.as_ref().expect("committed").admitted,
        vec![shadow_entry()]
    );
    assert!(
        report
            .account_notes
            .iter()
            .any(|note| note.account_id == PAPER
                && note.code == "NO_TRADE"
                && note.detail.contains("SAFETY_DENY")),
        "{:?}",
        report.account_notes
    );
    assert_eq!(rig.entry(), Some(EntryState::OrderPending));

    let second = crate::lake();
    let mut rig = Rig::with_paper(&second.0, on_the_list());
    kill(&rig, ACCOUNT);
    let report = paper_trigger(&mut rig, Some(Quality::Healthy));
    assert_eq!(
        report.receipt.as_ref().expect("committed").admitted,
        vec![paper_entry()]
    );
    assert_ne!(
        rig.entry(),
        Some(EntryState::OrderPending),
        "the Shadow refusal released the trigger"
    );
    let runner: &Runner = rig.runner();
    let mut seen = BTreeMap::new();
    let (entries, unplaced) = demand(
        runner.scan(),
        runner.manage(),
        &|instrument| runner.instrument_market(instrument),
        trigger_at(),
        &mut seen,
    );
    assert!(unplaced.is_empty(), "{unplaced:?}");
    assert_eq!(
        entries
            .iter()
            .map(|entry| (entry.instrument_id.as_str(), entry.market, entry.reason))
            .collect::<Vec<_>>(),
        [(INSTRUMENT, MarketId::Kr, DemandReason::PendingOrder)],
        "the paper account's working entry claims the instrument"
    );
    let document = HotDemandDocument::new(trigger_at(), "runner-golden", entries, unplaced);
    let demands = document.demands(MarketId::Kr).expect("demands");
    assert_eq!(
        stock_stream::vi::vi_targets(MarketId::Kr, &demands, &[]),
        [INSTRUMENT.to_owned()],
        "its VI is polled"
    );
}

/// U4: a restart finds the Shadow intent under the id it always had — the
/// trigger is not released — and the paper lot with its suffixed id; the
/// Shadow fill after the restart makes the candidate `ACTIVE`.
#[test]
fn a_restart_finds_the_shadow_intent_where_it_always_did() {
    let lake = lake();
    let mut rig = Rig::with_paper(&lake.0, on_the_list());
    paper_trigger(&mut rig, Some(Quality::Healthy));
    rig.pump(trigger_at() + 100 * MS);
    rig.restart(trigger_at() + 300 * MS);
    assert_eq!(rig.entry(), Some(EntryState::OrderPending));
    assert!(
        rig.runner()
            .manage()
            .lots()
            .any(|lot| lot.lot_id().as_str().ends_with("#KR-PAPER-1") && !lot.moves_candidate())
    );
    rig.drive(
        &shadow_entry(),
        &mut ScriptAdapter::filling_at("F-IN", 10_560, 10),
        trigger_at() + 400 * MS,
    );
    rig.tick(day(9, 15, 2));
    assert_eq!(rig.entry(), Some(EntryState::Active));
}

/// U4: each account's lot is protected on its own: both entries fill, the
/// print breaks the stop, and each lot's protective exit goes out on its own
/// account — the paper one in `PAPER`, though the paper account's broker cash
/// is long past its validity (an exit never reads it).
#[test]
fn each_accounts_lot_takes_its_own_protective_exit() {
    let lake = lake();
    let mut rig = Rig::with_paper(&lake.0, on_the_list());
    paper_trigger(&mut rig, Some(Quality::Healthy));
    rig.pump(trigger_at() + 100 * MS);
    let mut broker = PaperBroker(stock_host::execution::BrokerSubmitOutcome::Accepted {
        broker_order_id: stock_position::OrderId::new("0000032341").unwrap(),
        msg_cd: "40600000".to_owned(),
        broker_org_no: Some("00950".to_owned()),
    });
    drive_paper(
        &mut rig,
        &paper_entry(),
        &mut broker,
        trigger_at() + 200 * MS,
    );
    let filled_at = trigger_at() + 300 * MS;
    rig.execd()
        .intake_execution(
            "kis-paper-notice-1",
            &paper_entry(),
            stock_execution::OrderEvent::Fill {
                fill_id: FillId::new("kis-paper:F-IN").unwrap(),
                qty: qty(SHARES),
                price: price(10_560),
                fee: Money::new(10, 0).unwrap(),
            },
            time(filled_at),
            CrashPoint::None,
        )
        .expect("the paper fill");
    rig.pump(filled_at);
    rig.drive(
        &shadow_entry(),
        &mut ScriptAdapter::filling_at("F-IN", 10_560, 10),
        filled_at + 100 * MS,
    );
    rig.tick(day(9, 15, 2));
    assert_eq!(rig.entry(), Some(EntryState::Active));

    let breach = rig.tick(day(9, 20, 1));
    assert!(breach.account_not_ready.contains_key(PAPER), "{breach:?}");
    let admitted = &breach.receipt.as_ref().expect("committed").admitted;
    assert_eq!(admitted.len(), 2, "{admitted:?}");
    let lot = stock_host::composition::plan::entry_lot_id(&candidate(), trigger_at());
    assert!(
        admitted
            .iter()
            .any(|id| id.starts_with(&format!("pm:{lot}:")) && !id.contains('#')),
        "{admitted:?}"
    );
    assert!(
        admitted
            .iter()
            .any(|id| id.starts_with(&format!("pm:{lot}#{PAPER}:"))),
        "{admitted:?}"
    );
    rig.pump(day(9, 20, 1) + 100 * MS);
    let modes = rig.execd_strings(
        "SELECT execution_mode || ' ' || (instr(intent_id, '#') > 0) FROM orders \
         WHERE intent_id LIKE 'pm:%' ORDER BY execution_mode",
    );
    assert_eq!(modes, ["PAPER 1", "SHADOW 0"]);
}

/// A lone kill row for the paper account — no control row, no receipt, so not
/// what `stockctl kill --account KR-PAPER-1` writes (the audited path and the
/// rows it leaves are `tests/stockctl.rs`). The runner's gates read it as an
/// unreadable kill and treat it as engaged, which is all its per-account kill
/// handling needs here (LIVE-13).
fn kill_paper(rig: &Rig) {
    rig.db("runtime.sqlite")
        .execute(
            "INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor) \
             VALUES (?1, 1, 'golden', 0, 'golden')",
            [PAPER],
        )
        .expect("kill row");
}

/// `ARCHITECTURE.md` §5-8 on the paper account (LIVE-13 kill path): its kill
/// asks the venue to cancel the paper entry working there
/// (`KILL_RESTING_BUY`), and the Shadow account's working entry is not asked —
/// the kill is the account's own.
#[test]
fn a_paper_kill_cancels_its_resting_buy_and_leaves_the_shadow_order_working() {
    let lake = lake();
    let mut rig = Rig::with_paper(&lake.0, on_the_list());
    paper_trigger(&mut rig, Some(Quality::Healthy));
    rig.pump(trigger_at() + 100 * MS);
    let mut broker = PaperBroker(stock_host::execution::BrokerSubmitOutcome::Accepted {
        broker_order_id: stock_position::OrderId::new("0000032351").unwrap(),
        msg_cd: "40600000".to_owned(),
        broker_org_no: Some("00950".to_owned()),
    });
    drive_paper(
        &mut rig,
        &paper_entry(),
        &mut broker,
        trigger_at() + 200 * MS,
    );
    rig.drive(
        &shadow_entry(),
        &mut ScriptAdapter::new(vec![Ok(vec![stock_execution::OrderEvent::Ack])]),
        trigger_at() + 300 * MS,
    );
    let state = |rig: &Rig, intent: &str| {
        rig.execd_strings(&format!(
            "SELECT state FROM orders WHERE intent_id = '{intent}'"
        ))
    };
    assert_eq!(state(&rig, &paper_entry()), ["ACK"]);
    assert_eq!(state(&rig, &shadow_entry()), ["ACK"]);

    kill_paper(&rig);
    let killed = rig.tick(day(9, 15, 3));
    assert_eq!(killed.cancels, 1, "the paper entry alone: {killed:?}");
    drive_paper(
        &mut rig,
        &paper_entry(),
        &mut broker,
        day(9, 15, 3) + 100 * MS,
    );
    assert_eq!(state(&rig, &paper_entry()), ["PENDING_CANCEL"]);
    assert_eq!(state(&rig, &shadow_entry()), ["ACK"]);
}

/// The paper account's kill holds its new risk only (`STRATEGY.md` §8): its
/// filled lot's protective exit still goes out, in `PAPER`, beside the Shadow
/// lot's.
#[test]
fn a_paper_kill_keeps_the_paper_lots_protective_exit() {
    let lake = lake();
    let mut rig = Rig::with_paper(&lake.0, on_the_list());
    paper_trigger(&mut rig, Some(Quality::Healthy));
    rig.pump(trigger_at() + 100 * MS);
    let mut broker = PaperBroker(stock_host::execution::BrokerSubmitOutcome::Accepted {
        broker_order_id: stock_position::OrderId::new("0000032361").unwrap(),
        msg_cd: "40600000".to_owned(),
        broker_org_no: Some("00950".to_owned()),
    });
    drive_paper(
        &mut rig,
        &paper_entry(),
        &mut broker,
        trigger_at() + 200 * MS,
    );
    let filled_at = trigger_at() + 300 * MS;
    rig.execd()
        .intake_execution(
            "kis-paper-notice-1",
            &paper_entry(),
            stock_execution::OrderEvent::Fill {
                fill_id: FillId::new("kis-paper:F-IN").unwrap(),
                qty: qty(SHARES),
                price: price(10_560),
                fee: Money::new(10, 0).unwrap(),
            },
            time(filled_at),
            CrashPoint::None,
        )
        .expect("the paper fill");
    rig.pump(filled_at);
    rig.drive(
        &shadow_entry(),
        &mut ScriptAdapter::filling_at("F-IN", 10_560, 10),
        filled_at + 100 * MS,
    );
    rig.tick(day(9, 15, 2));
    assert_eq!(rig.entry(), Some(EntryState::Active));

    kill_paper(&rig);
    let breach = rig.tick(day(9, 20, 1));
    let admitted = &breach.receipt.as_ref().expect("committed").admitted;
    let lot = stock_host::composition::plan::entry_lot_id(&candidate(), trigger_at());
    assert!(
        admitted
            .iter()
            .any(|id| id.starts_with(&format!("pm:{lot}#{PAPER}:"))),
        "the paper lot's exit goes out under its kill: {admitted:?}"
    );
    assert!(
        admitted
            .iter()
            .any(|id| id.starts_with(&format!("pm:{lot}:")) && !id.contains('#')),
        "{admitted:?}"
    );
}

// ── a paper ledger opened by the broker's cash (`plan/LIVE.md` LIVE-13 U5c) ──

use stock_host::execution::{BrokerBalanceFacts, BrokerCashObservation};
use stock_host::shadow_config::{
    PAPER_ACCOUNT_EXCLUDED, PAPER_ACCOUNT_HOLDINGS_PRESENT, PAPER_ACCOUNT_NOT_OPENED,
    PAPER_ACCOUNT_OPEN, PAPER_ACCOUNT_OPENINGS_FILE, PaperOpeningRecord, RunnerPaper,
};

/// The paper account's deposit (예수금) at the contest's start.
const DEPOSIT: i64 = 5_000_000;

/// [`PAPER`] as the runtime declares it: the contest list holds both
/// instruments, its money at the KRW scale.
fn declared_paper() -> Vec<(RunnerPaperAccount, u8)> {
    vec![(
        RunnerPaperAccount {
            key: paper_key(),
            fees: fees(),
            tradable: on_the_list(),
        },
        0,
    )]
}

/// execd's cash observation of [`PAPER`] at `at`: `quality`, the deposit,
/// and the balance's holdings (`None` = no fresh balance answer).
fn paper_cash(quality: Quality, at: i64, held: Option<Option<u32>>) -> BrokerCashObservation {
    let healthy = quality == Quality::Healthy;
    BrokerCashObservation {
        account_id: PAPER.to_owned(),
        market: MarketId::Kr,
        venue: "KIS_PAPER".to_owned(),
        orderable_cash: Some(Money::new(DEPOSIT, 0).unwrap()),
        deposit: Some(Money::new(DEPOSIT, 0).unwrap()),
        as_of_ns: Some(at - 2 * NS),
        observed_at_ns: at,
        valid_until_ns: if healthy { at + MINUTE } else { at },
        source_tr: "VTTC8908R".to_owned(),
        quality,
        reason: (!healthy).then(|| "older than the venue's tolerance".to_owned()),
        balance: held.map(|held_instruments| BrokerBalanceFacts {
            source_tr: "VTTC8434R".to_owned(),
            as_of_ns: at - NS,
            held_instruments,
        }),
    }
}

impl Rig {
    /// execd states `observation` (`Wire::BrokerCash`) and the runtime takes it.
    fn send_cash(&mut self, observation: BrokerCashObservation) {
        let at = observation.observed_at_ns;
        assert!(
            self.execd()
                .publish_broker_cash(observation, time(at))
                .expect("published")
        );
        self.pump(at);
    }

    /// One [`RunnerPaper::step`] at `at`; its status lines.
    fn paper_step(&mut self, paper: &mut RunnerPaper, at: i64) -> Vec<String> {
        let runtime = self.runtime.as_mut().expect("runtime");
        let runner = self.runner.as_mut().expect("runner");
        paper.step(runtime, runner, time(at)).expect("a paper step")
    }
}

/// Each status line's `(state, reason_code)`.
fn states(lines: &[String]) -> Vec<(String, Option<String>)> {
    lines
        .iter()
        .map(|line| {
            let line: Value = serde_json::from_str(line).expect("a JSON line");
            assert_eq!(line["event"], "PAPER_ACCOUNT_STATUS", "{line}");
            assert_eq!(line["execution_mode"], "PAPER", "{line}");
            (
                line["state"].as_str().expect("state").to_owned(),
                line["reason_code"].as_str().map(str::to_owned),
            )
        })
        .collect()
}

/// U5c: the runtime boots without the paper account it has no ledger for
/// and leaves it out while the broker's cash cannot open one — none sent,
/// `STALE`, a balance not fresh, a balance holding an instrument (never
/// adopted) — and opens it on the first usable observation whose fresh
/// balance holds nothing: the opening cash is the deposit, recorded with its
/// sources before the ledger opens, and the trigger after it is planned for
/// the paper account too. A restart finds the ledger and its record.
#[test]
fn a_paper_ledger_opens_on_the_first_usable_cash_holding_nothing() {
    let lake = lake();
    let state = Temp::new();
    let mut rig = Rig::new(&lake.0);
    let boot = day(8, 55, 0);
    let mut paper = RunnerPaper::new(
        rig.runtime(),
        declared_paper(),
        &state.0,
        "config-sha",
        time(boot),
    )
    .expect("the paper account is read");
    assert!(paper.boot_accounts().is_empty(), "no ledger, no boot");
    rig.boot(boot);
    let ledger = |rig: &mut Rig, at: i64| rig.runtime().capital_view(&paper_key(), time(at));

    // Nothing sent yet: out, its reason stated once.
    let lines = rig.paper_step(&mut paper, day(8, 55, 1));
    assert_eq!(
        states(&lines),
        [(
            PAPER_ACCOUNT_EXCLUDED.to_owned(),
            Some(PAPER_ACCOUNT_NOT_OPENED.to_owned())
        )]
    );
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }

    // STALE, or HEALTHY without a fresh balance: still out, no ledger.
    rig.send_cash(paper_cash(Quality::Stale, day(9, 10, 0), Some(Some(0))));
    let not_opened = [(
        PAPER_ACCOUNT_EXCLUDED.to_owned(),
        Some(PAPER_ACCOUNT_NOT_OPENED.to_owned()),
    )];
    let lines = rig.paper_step(&mut paper, day(9, 10, 0) + MS);
    assert_eq!(states(&lines), not_opened);
    assert!(lines[0].contains("STALE"), "{lines:?}");
    rig.send_cash(paper_cash(Quality::Healthy, day(9, 11, 0), None));
    let lines = rig.paper_step(&mut paper, day(9, 11, 0) + MS);
    assert_eq!(states(&lines), not_opened);
    assert!(lines[0].contains("holdings unconfirmed"), "{lines:?}");
    // A balance row whose quantity does not read is not "none held".
    rig.send_cash(paper_cash(Quality::Healthy, day(9, 11, 30), Some(None)));
    let lines = rig.paper_step(&mut paper, day(9, 11, 30) + MS);
    assert_eq!(states(&lines), not_opened);
    assert!(lines[0].contains("unreadable"), "{lines:?}");
    assert!(ledger(&mut rig, day(9, 11, 31)).is_err());

    // The balance holds an instrument: held out, never adopted.
    rig.send_cash(paper_cash(Quality::Healthy, day(9, 12, 0), Some(Some(1))));
    let lines = rig.paper_step(&mut paper, day(9, 12, 0) + MS);
    assert_eq!(
        states(&lines),
        [(
            PAPER_ACCOUNT_EXCLUDED.to_owned(),
            Some(PAPER_ACCOUNT_HOLDINGS_PRESENT.to_owned())
        )]
    );
    assert!(ledger(&mut rig, day(9, 12, 1)).is_err());
    assert!(!state.0.join(PAPER_ACCOUNT_OPENINGS_FILE).exists());

    // HEALTHY, nothing held: the ledger opens on the deposit.
    let opened_at = day(9, 15, 0);
    rig.send_cash(paper_cash(Quality::Healthy, opened_at, Some(Some(0))));
    let lines = rig.paper_step(&mut paper, opened_at + MS);
    assert_eq!(
        states(&lines),
        [(PAPER_ACCOUNT_OPEN.to_owned(), None)],
        "{lines:?}"
    );
    let view = ledger(&mut rig, opened_at + 2 * MS).expect("the paper ledger is open");
    assert_eq!(view.opening, Money::new(DEPOSIT, 0).unwrap());
    let records: Vec<PaperOpeningRecord> =
        std::fs::read_to_string(state.0.join(PAPER_ACCOUNT_OPENINGS_FILE))
            .expect("the opening record")
            .lines()
            .map(|line| serde_json::from_str(line).expect("a record"))
            .collect();
    let [record] = records.as_slice() else {
        panic!("one opening: {records:?}")
    };
    assert_eq!(
        (
            record.account_id.as_str(),
            record.execution_mode.as_str(),
            record.opening_cash,
            record.deposit_source_tr.as_str(),
            record.deposit_as_of_ns,
            record.held_instruments,
            record.cash_source_tr.as_str(),
            record.cash_as_of_ns,
            record.observed_at_ns,
            record.opened_at_ns,
        ),
        (
            PAPER,
            "PAPER",
            Money::new(DEPOSIT, 0).unwrap(),
            "VTTC8434R",
            opened_at - NS,
            0,
            "VTTC8908R",
            opened_at - 2 * NS,
            opened_at,
            opened_at + MS,
        )
    );
    assert!(
        rig.paper_step(&mut paper, opened_at + 3 * MS).is_empty(),
        "opened once"
    );

    // The next decision plans the paper account beside the Shadow one.
    let before = day(9, 15, 0) + NS / 2;
    rig.reconcile(0, Vec::new(), before);
    rig.reconcile_account(PAPER, 0, Vec::new(), before);
    rig.send_cash(paper_cash(Quality::Healthy, before, Some(Some(0))));
    let report = rig.tick(trigger_at());
    let receipt = report.receipt.as_ref().expect("the trigger committed");
    assert_eq!(
        receipt.admitted,
        vec![shadow_entry(), paper_entry()],
        "{report:?}\n{}",
        explain(&rig)
    );
    assert!(report.account_not_ready.is_empty(), "{report:?}");

    // A restart finds the ledger and the record it was opened on.
    let again = RunnerPaper::new(
        rig.runtime(),
        declared_paper(),
        &state.0,
        "config-sha",
        time(trigger_at() + NS),
    )
    .expect("the paper account is read");
    assert_eq!(again.boot_accounts().len(), 1);
    let [status] = again.statuses().try_into().expect("one account");
    assert_eq!(
        (status.state, status.reason_code, status.opening.as_ref()),
        (PAPER_ACCOUNT_OPEN, None, Some(record))
    );
}

/// LIVE-5 row 16 (audit 2026-10-11): the opening record comes first — when
/// it cannot be written (a directory stands at its path) no ledger opens and
/// the account stays out with why; once the path is free, the next usable
/// cash opens it.
#[test]
fn a_paper_ledger_never_opens_without_its_opening_record() {
    let lake = lake();
    let state = Temp::new();
    let mut rig = Rig::new(&lake.0);
    let boot = day(8, 55, 0);
    let mut paper = RunnerPaper::new(
        rig.runtime(),
        declared_paper(),
        &state.0,
        "config-sha",
        time(boot),
    )
    .expect("the paper account is read");
    rig.boot(boot);
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    let blocked = state.0.join(PAPER_ACCOUNT_OPENINGS_FILE);
    std::fs::create_dir(&blocked).expect("a directory at the record's path");
    let at = day(9, 15, 0);
    rig.send_cash(paper_cash(Quality::Healthy, at, Some(Some(0))));
    let lines = rig.paper_step(&mut paper, at + MS);
    assert_eq!(
        states(&lines),
        [(
            PAPER_ACCOUNT_EXCLUDED.to_owned(),
            Some(PAPER_ACCOUNT_NOT_OPENED.to_owned())
        )],
        "{lines:?}"
    );
    assert!(
        lines[0].contains("the opening record was not written"),
        "{lines:?}"
    );
    assert!(
        rig.runtime()
            .capital_view(&paper_key(), time(at + 2 * MS))
            .is_err(),
        "no ledger without its record"
    );

    std::fs::remove_dir(&blocked).expect("the path freed");
    let later = day(9, 16, 0);
    rig.send_cash(paper_cash(Quality::Healthy, later, Some(Some(0))));
    let lines = rig.paper_step(&mut paper, later + MS);
    assert_eq!(
        states(&lines),
        [(PAPER_ACCOUNT_OPEN.to_owned(), None)],
        "{lines:?}"
    );
}

// ── capital actions on the held lot (LIVE-12, plan/LIVE.md) ─────────────────

/// Commits one `kis_ksd` split row of the master id `id`: `ratio` new shares for old,
/// ex `ex`, public and received at `known_ns`.
fn commit_split(lake: &Path, id: &str, ex: NaiveDate, ratio: (i64, i64), known_ns: i64) {
    use stock_domain::canonical::{CorporateActionRow, corporate_actions_batch};
    use stock_lake::commit::{CommitRequest, commit_partition};
    let ex_days = i32::try_from((ex - date("1970-01-01")).num_days()).expect("date");
    let row = CorporateActionRow {
        action_row_id: "kis_ksd:runner:split:r0",
        action_id: "kis_ksd:runner:split",
        record_kind: "RAW_EVENT",
        instrument_id: id,
        action_kind: "SPLIT",
        ex_date: Some(ex_days),
        record_date: None,
        pay_date: None,
        ratio_num: Some(ratio.0),
        ratio_den: Some(ratio.1),
        cash_amount_raw: None,
        cash_amount_scale: None,
        currency: None,
        announced_at_ns: None,
        effective_at_ns: None,
        available_at_ns: Some(known_ns),
        available_date: None,
        availability_policy: "EXACT",
        ingested_at_ns: known_ns,
        factor_price_num: None,
        factor_price_den: None,
        factor_qty_num: None,
        factor_qty_den: None,
        factor_policy_version: None,
        derived_from_action_id: None,
        source_id: "kis_ksd",
        source_revision: "kis_ksd:runner:0",
        revision: 0,
        supersedes: None,
        quality: "HEALTHY",
    };
    commit_partition(&CommitRequest {
        root: lake,
        dataset: "corporate_actions",
        partition: &format!("market=KR/period={}", ex.year()),
        batches: &[corporate_actions_batch(&[row]).expect("batch")],
        schema_version: stock_lake::schema::CORPORATE_ACTIONS_V1,
        key_columns: &["action_row_id"],
        expected_prev: 0,
        writer_id: "runner-golden",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("corporate actions committed");
}

/// A 2:1 split of the held instrument, ex the next session and public the evening
/// before: the runner's first tick past the ex-date's midnight, before the open,
/// re-bases the lot — the runtime's open position doubles and the action is recorded
/// once — and the gates read the re-based book (no `LEDGER_BEHIND`, no refusal). A
/// later tick applies nothing again.
#[test]
fn a_split_of_the_held_instrument_rebases_the_lot_before_the_ex_session() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    morning(&mut rig, Restarts::None);
    assert_eq!(
        rig.count("SELECT COALESCE(sum(qty_raw), 0) FROM open_positions"),
        SHARES
    );
    let ids = kr_status::list_tickers(&lake.0, &[INSTRUMENT], day(18, 0, 0));
    let ex = date("2026-09-23");
    commit_split(&lake.0, &ids[INSTRUMENT], ex, (2, 1), day(18, 0, 0));

    let before_open = rig.tick(kst(ex, 8, 0, 0));
    assert!(
        before_open.escalations.is_empty(),
        "{:?}",
        before_open.escalations
    );
    assert_eq!(
        rig.count("SELECT COALESCE(sum(qty_raw), 0) FROM open_positions"),
        2 * SHARES
    );
    assert_eq!(rig.count("SELECT count(*) FROM execution_lot_actions"), 1);

    let later = rig.tick(kst(ex, 8, 2, 0));
    assert!(later.escalations.is_empty(), "{:?}", later.escalations);
    assert_eq!(rig.count("SELECT count(*) FROM execution_lot_actions"), 1);
    assert_eq!(
        rig.count("SELECT COALESCE(sum(qty_raw), 0) FROM open_positions"),
        2 * SHARES
    );
}

/// The ex session's S1 partition: what [`split_config`] feeds beside the day's.
const EX_PARTITION: &str = "market=KR/tf=S1/date=2026-09-23/bucket=00";

/// [`config`] and the ex session's prints.
fn split_config(lake: &Path, until: &Rc<RefCell<Vec<i64>>>) -> RunnerConfig {
    let mut config = config(lake, until);
    config.feeds.push(LakeFeed {
        partition: EX_PARTITION.into(),
        route: "kr-s1".into(),
        provider: provider("KIS_WS"),
        ingest: IngestClock::Row,
    });
    config
}

/// A provisional split on the runner (LIVE-12): from the pre-open tick that re-bases
/// the lot, the gates hold adds on the instrument (`CORPORATE_ACTION_UNRESOLVED`) —
/// and in the ex session's tick that still holds them, a print under the re-based stop
/// (10,050 → 5,025; 4,900) is a protective exit of the 122 shares the lot now holds.
#[test]
fn a_provisional_split_holds_adds_and_never_the_protective_exit_on_the_runner() {
    let ex = date("2026-09-23");
    let lake = lake();
    let mut writer = LakeWriter::new(lake.0.clone(), "runner-golden");
    let breach = print(kst(ex, 9, 5, 0), 4_900);
    writer
        .commit(&CommitUnit {
            partition: EX_PARTITION.to_string(),
            rows: vec![breach],
            source_revisions: Vec::new(),
        })
        .expect("the ex session's prints");
    let mut rig = Rig::new(&lake.0);
    rig.make = split_config;
    morning(&mut rig, Restarts::None);
    let ids = kr_status::list_tickers(&lake.0, &[INSTRUMENT], day(18, 0, 0));
    commit_split(&lake.0, &ids[INSTRUMENT], ex, (2, 1), day(18, 0, 0));

    let rebased = rig.tick(kst(ex, 8, 0, 0));
    assert_eq!(
        rebased.exits, 0,
        "the day before's prints are of the old basis"
    );
    let blocked = |report: &TickReport| {
        report
            .add_blocks
            .get(ACCOUNT)
            .and_then(|blocks| blocks.get(INSTRUMENT))
            .cloned()
    };
    assert!(
        blocked(&rebased).is_some_and(|why| why.contains("CORPORATE_ACTION_UNRESOLVED")),
        "{:?}",
        rebased.add_blocks
    );
    assert_eq!(
        rig.count("SELECT COALESCE(sum(qty_raw), 0) FROM open_positions"),
        2 * SHARES
    );

    let session = rig.tick(kst(ex, 9, 5, 1));
    assert!(
        blocked(&session).is_some_and(|why| why.contains("CORPORATE_ACTION_UNRESOLVED")),
        "adds still hold: {:?}",
        session.add_blocks
    );
    assert_eq!(session.exits, 1, "the protective exit goes out");
    let exit = only_admitted(&session);
    rig.pump(kst(ex, 9, 5, 1) + 100 * MS);
    assert_eq!(
        rig.execd_strings(&format!(
            "SELECT CAST(qty_raw AS TEXT) FROM orders WHERE intent_id = '{exit}'"
        )),
        [(2 * SHARES).to_string()],
        "the lot's shares on the new basis"
    );
}

// ── a live account (`plan/impl/STAGE-BOUNDARIES.md` §9-1) ───────────────────

/// The Toss account the runner plans beside the Shadow account.
const LIVE: &str = "KR-LIVE-1";

fn live_key() -> AccountKey {
    AccountKey::new(LIVE, MarketId::Kr).expect("the live account")
}

/// The live account's declared terms, as the deployment states them with the live link open.
fn live_declared() -> stock_host::live_on::LiveDeclared {
    stock_host::live_on::LiveDeclared {
        venue: "TOSS".to_owned(),
        declaration_sha256: "0".repeat(64),
        cash_validity_ns: 60 * NS,
    }
}

/// An account's ON as a test states it: the runtime's ON source (`LiveApprovalSource`).
struct ScriptedOn(bool);

impl stock_host::execution::live_approval::LiveApprovalSource for ScriptedOn {
    fn approval(
        &self,
        _account_id: &str,
        _venue: stock_execution::BrokerVenue,
    ) -> stock_host::execution::live_approval::LiveApprovalRead {
        use stock_host::execution::live_approval::LiveApprovalRead;
        if self.0 {
            LiveApprovalRead::On {
                command_id: "cmd_live_on".to_owned(),
                actor: "test-os-principal".to_owned(),
                approved_at_ns: day(8, 30, 0),
            }
        } else {
            LiveApprovalRead::Off {
                command_id: None,
                revoked_at_ns: None,
                code: None,
            }
        }
    }
}

/// §9-1: a live account the deployment admits after the boot (`Runner::admit_live`, its
/// ledger opened before) and declares live (`declare_live_accounts`, its ON terms
/// `declare_live_on`), ON as the runtime reads it, plans the trigger as a paper account does —
/// once, on its own ledger, its intent and lot suffixed with its account, its new risk ready on
/// its broker's cash — and the tick's one commit hands it off `LIMITED_LIVE`; the candidate
/// stays the Shadow account's. The rig has one execd: without the live link a declared
/// account's frames go to it (`DurableExecution::link_of`), and whether one is sent stays
/// execd's (the account's ON, check 5).
#[test]
fn a_live_account_plans_the_trigger_and_hands_it_off_limited_live() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    rig.runtime()
        .initialize_execution_account(
            &live_key(),
            Money::new(OPENING, 0).unwrap(),
            time(day(8, 50, 0)),
        )
        .expect("the live ledger opens");
    rig.boot(day(8, 55, 0));
    {
        let runtime = rig.runtime.as_mut().expect("runtime");
        let runner = rig.runner.as_mut().expect("runner");
        runner
            .admit_live(
                runtime,
                RunnerLiveAccount {
                    key: live_key(),
                    fees: fees(),
                    order_notional_cap: Money::new(OPENING, 0).unwrap(),
                    daily_new_risk_cap: Money::new(OPENING, 0).unwrap(),
                    venue: stock_execution::BrokerVenue::Toss,
                },
                time(day(8, 55, 0)),
            )
            .expect("the live account is admitted");
        runtime.declare_live_accounts([LIVE.to_owned()]);
        runtime.declare_live_on([(LIVE.to_owned(), live_declared())]);
        runtime.read_live_approvals_from(std::sync::Arc::new(ScriptedOn(true)));
    }
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    let before = day(9, 15, 0) + NS / 2;
    rig.reconcile(0, Vec::new(), before);
    rig.reconcile_account(LIVE, 0, Vec::new(), before);
    rig.broker_cash_of(LIVE, "TOSS", Quality::Healthy, OPENING, before);
    let report = rig.tick(trigger_at());

    let live_entry = format!("{}#{LIVE}", shadow_entry());
    let receipt = report.receipt.as_ref().expect("the trigger committed");
    assert_eq!(
        receipt.admitted,
        vec![shadow_entry(), live_entry.clone()],
        "{report:?}\n{}",
        explain(&rig)
    );
    assert!(report.account_not_ready.is_empty(), "{report:?}");
    assert_eq!(rig.entry(), Some(EntryState::OrderPending));
    rig.pump(trigger_at() + 100 * MS);
    assert_eq!(
        rig.execd_strings(
            "SELECT intent_id || ' ' || execution_mode FROM orders ORDER BY intent_id"
        ),
        [
            format!("{} SHADOW", shadow_entry()),
            format!("{live_entry} LIMITED_LIVE")
        ]
    );
    assert_eq!(
        rig.runner()
            .accounts()
            .iter()
            .map(|(key, mode)| (key.account_id().to_owned(), *mode))
            .collect::<Vec<_>>(),
        [
            (ACCOUNT.to_owned(), ExecutionMode::Shadow),
            (LIVE.to_owned(), ExecutionMode::LimitedLive)
        ]
    );
}

/// Audit #3 LOW-4: a live account that is not ON — here never turned ON, read from the
/// runtime's own ledger against its declaration — plans nothing new: the trigger is the Shadow
/// account's alone, the tick's plan notes say `LIVE_OFF` (never a cap clip), and none of the
/// day's new-risk room is taken, so an ON later the same day finds all of it.
#[test]
fn an_off_live_account_plans_no_new_risk_and_keeps_its_daily_room() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    rig.runtime()
        .initialize_execution_account(
            &live_key(),
            Money::new(OPENING, 0).unwrap(),
            time(day(8, 50, 0)),
        )
        .expect("the live ledger opens");
    rig.boot(day(8, 55, 0));
    {
        let runtime = rig.runtime.as_mut().expect("runtime");
        let runner = rig.runner.as_mut().expect("runner");
        runner
            .admit_live(
                runtime,
                RunnerLiveAccount {
                    key: live_key(),
                    fees: fees(),
                    order_notional_cap: Money::new(OPENING, 0).unwrap(),
                    daily_new_risk_cap: Money::new(OPENING, 0).unwrap(),
                    venue: stock_execution::BrokerVenue::Toss,
                },
                time(day(8, 55, 0)),
            )
            .expect("the live account is admitted");
        runtime.declare_live_accounts([LIVE.to_owned()]);
        runtime.declare_live_on([(LIVE.to_owned(), live_declared())]);
    }
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    let before = day(9, 15, 0) + NS / 2;
    rig.reconcile(0, Vec::new(), before);
    rig.reconcile_account(LIVE, 0, Vec::new(), before);
    rig.broker_cash_of(LIVE, "TOSS", Quality::Healthy, OPENING, before);
    let report = rig.tick(trigger_at());

    let receipt = report.receipt.as_ref().expect("the trigger committed");
    assert_eq!(
        receipt.admitted,
        vec![shadow_entry()],
        "the Shadow account's alone: {report:?}\n{}",
        explain(&rig)
    );
    let off = report
        .account_not_ready
        .get(LIVE)
        .expect("the live account's new risk is not ready");
    assert!(
        off.starts_with("LIVE_OFF: ") && off.contains("never turned ON"),
        "{off}"
    );
    assert_eq!(
        rig.runtime()
            .live_new_risk_today(LIVE, 0, time(trigger_at()))
            .expect("the day's live new risk"),
        0,
        "no room taken by an order check 5 would refuse"
    );
    assert_eq!(
        rig.runtime().live_off(LIVE).as_deref(),
        Some(off.as_str()),
        "the runner's reason is the runtime's read"
    );
}

/// §9-1: a live account is admitted as a paper account is — refused for a market no Shadow
/// account trades, a label taken, another market's fees, or a ledger the runtime never
/// opened — and an account never admitted plans nothing.
#[test]
fn a_live_account_is_refused_as_a_paper_account_is() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    rig.boot(day(8, 55, 0));
    let at = time(day(8, 55, 0));
    let runtime = rig.runtime.as_mut().expect("runtime");
    let runner = rig.runner.as_mut().expect("runner");
    let admit = |runner: &mut Runner, runtime: &HostService, key: AccountKey, fees: FeeSchedule| {
        runner
            .admit_live(
                runtime,
                RunnerLiveAccount {
                    key,
                    fees,
                    order_notional_cap: Money::new(OPENING, 0).unwrap(),
                    daily_new_risk_cap: Money::new(OPENING, 0).unwrap(),
                    venue: stock_execution::BrokerVenue::Toss,
                },
                at,
            )
            .expect_err("refused")
            .to_string()
    };
    let us = AccountKey::new(LIVE, MarketId::Us).expect("a US label");
    assert!(
        admit(runner, runtime, us, fees())
            .contains("a live account's market has no Shadow account")
    );
    assert!(
        admit(
            runner,
            runtime,
            AccountKey::new(ACCOUNT, MarketId::Kr).unwrap(),
            fees()
        )
        .contains("an account label is taken twice")
    );
    assert!(
        admit(
            runner,
            runtime,
            live_key(),
            FeeSchedule::Us(stock_data::cost::UsCostModel::default_2026().unwrap())
        )
        .contains("another market's")
    );
    assert!(
        admit(runner, runtime, live_key(), fees()).contains("not initialized"),
        "a ledger the runtime never opened"
    );
    assert_eq!(runner.accounts().len(), 1, "nothing admitted");
}

// ── a person's orders (`plan/impl/STAGE-BOUNDARIES.md` §9-3) ────────────────

/// The package of every lot a person opens (`strategies/packages/HUMAN_MANUAL`).
fn human_manual_source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../strategies/packages/HUMAN_MANUAL/1.0.0/strategy.toml")
}

/// A person's `LIMIT` price for [`INSTRUMENT`]: on the 10-won grid, inside the
/// session's band around the 10 000 closes, below the book — the buy rests.
const PERSON_LIMIT: i64 = 10_000;
/// The person's stop line, 500 below the limit.
const PERSON_STOP: i64 = 9_500;
/// The person's whole shares: 100 000 won, well inside the account's cash.
const PERSON_SHARES: i64 = 10;

impl Rig {
    /// [`Rig::new`] with the repository's `HUMAN_MANUAL@1.0.0` registered and
    /// active beside S04, as every release set keeps it (lead 6e X4).
    fn with_human(lake: &Path) -> Rig {
        Rig::deploying(
            lake,
            &[s04_source(), human_manual_source()],
            &[format!("{S04}@1.0.0"), "HUMAN_MANUAL@1.0.0".to_owned()],
        )
    }
}

/// A person's `NEW_ENTRY` of [`INSTRUMENT`] on the Shadow account, as the
/// runtime's evaluate records one (`DurableExecution::apply_human`): its
/// receipt — the runner reads neither JSON column — and its handoff, a `LIMIT`
/// `DAY` buy of [`PERSON_SHARES`] at [`PERSON_LIMIT`] with the stop line
/// [`PERSON_STOP`], no take-profit, no playbook, open until `expires_at_ns`.
fn person_entry(rig: &Rig, command: &str, expires_at_ns: i64) {
    person_entry_on(rig, ACCOUNT, command, expires_at_ns);
}

/// [`person_entry`] on `account`: the handoff, its receipt and its row all
/// name it.
fn person_entry_on(rig: &Rig, account: &str, command: &str, expires_at_ns: i64) {
    use stock_runtime::human::{HumanOrder, HumanOrderType, HumanTif};

    let order = HumanOrder {
        order_type: HumanOrderType::Limit,
        limit_price: Some(fixed(PERSON_LIMIT)),
        tif: HumanTif::Day,
    };
    person_entry_with(rig, account, command, order, expires_at_ns);
}

/// [`person_entry_on`] priced by `order`.
fn person_entry_with(
    rig: &Rig,
    account: &str,
    command: &str,
    order: stock_runtime::human::HumanOrder,
    expires_at_ns: i64,
) {
    use stock_runtime::human::HumanHandoff;
    use stock_surface::{AccountId, CommandId};

    let handoff = HumanHandoff::Entry {
        command_id: CommandId::new(command).expect("command id"),
        account: AccountId::new(account).expect("account id"),
        instrument_id: INSTRUMENT.to_owned(),
        quantity: fixed(PERSON_SHARES),
        order,
        stop_line: fixed(PERSON_STOP),
        tp_line: None,
        legs: Vec::new(),
        stop_lines: Vec::new(),
        tp_lines: Vec::new(),
        invalidation: None,
        playbook: None,
        confirm_high_value: false,
        expires_at_ns,
    };
    let handoff = serde_json::to_string(&handoff).expect("the handoff's document");
    let db = rig.db("runtime.sqlite");
    db.execute(
        "INSERT INTO human_runtime_receipts VALUES (?1, ?2, '{}', '{}')",
        [command, account],
    )
    .expect("the receipt");
    db.execute(
        "INSERT INTO human_execution_handoffs (command_id, account_id, handoff_json) \
         VALUES (?1, ?2, ?3)",
        [command, account, handoff.as_str()],
    )
    .expect("the handoff");
}

/// The Shadow account's kill engaged at `at` as a person engages it:
/// `KILL_ACTIVATE` taken in and dispatched by the human store, applied by the
/// runtime (`HostService::apply_human`). Its control row, kill row and receipt
/// agree, so the gates read the kill `ENGAGED` — a lone `kill_switch` row
/// ([`kill_paper`]) reads unreadable instead.
fn engage_kill(rig: &mut Rig, at: i64) {
    use stock_host::human::HumanStore;
    use stock_runtime::human::HumanRequest;
    use stock_surface::{
        AccountId, ActorAuth, ActorId, AuthMethod, CommandId, EntityId, EntityKind, EntityRef,
        HumanCommand, HumanCommandKind, HumanPayload, RiskApproval, RiskReducing,
    };

    let auth = |at_ns: i64| {
        ActorAuth::new(
            ActorId::new("test-os-principal").expect("actor id"),
            AuthMethod::WindowsSid,
            "test-os-principal",
            at_ns,
        )
        .expect("an authenticated actor")
    };
    let id = CommandId::new("cmd_kill").expect("command id");
    let request = HumanRequest {
        account: AccountId::new(ACCOUNT).expect("account id"),
        command: HumanCommand::new(
            id.clone(),
            auth(at).actor().clone(),
            HumanCommandKind::RiskReducing(RiskReducing::KillActivate),
            EntityRef::new(
                EntityKind::System,
                EntityId::new(ACCOUNT).expect("entity id"),
            )
            .expect("the account"),
            0,
            at,
            at + MINUTE,
            HumanPayload::empty(),
        )
        .expect("the command"),
        evidence: RiskApproval::none().with_actor_auth(auth(at)),
        received_at_ns: at,
        intake_revision: 0,
    };
    let mut store = HumanStore::open(&rig.dir.0, at, lease()).expect("the human store opens");
    assert!(
        store
            .receive(request.clone(), &auth(at), at)
            .expect("taken in")
            .is_first()
    );
    let dispatched = store
        .prepare(&id, at + MS, 0)
        .expect("dispatched")
        .expect("a command to apply");
    let receipt = rig
        .runtime()
        .apply_human(&dispatched, &auth(at + MS), time(at + MS))
        .expect("applied");
    assert!(receipt.result.is_ok(), "{:?}", receipt.result);
    store.finish(&receipt).expect("finished");
    store.release().expect("released");
}

/// A `human_handoff_resolutions` row: how a tick resolved a person's handoff.
#[derive(Debug)]
struct Resolved {
    account_id: String,
    position_id: String,
    resolution: String,
    cause: String,
    resolved_at_ns: i64,
    code: Option<String>,
}

/// The resolution of `command`'s handoff.
fn resolved(rig: &Rig, command: &str) -> Resolved {
    rig.db("runtime.sqlite")
        .query_row(
            "SELECT account_id, position_id, resolution, cause, resolved_at_ns, code \
             FROM human_handoff_resolutions WHERE command_id = ?1",
            [command],
            |r| {
                Ok(Resolved {
                    account_id: r.get(0)?,
                    position_id: r.get(1)?,
                    resolution: r.get(2)?,
                    cause: r.get(3)?,
                    resolved_at_ns: r.get(4)?,
                    code: r.get(5)?,
                })
            },
        )
        .unwrap_or_else(|error| panic!("{command} is not resolved: {error}\n{}", explain(rig)))
}

/// §9-3 (lead 6e D1/D2/X5, 2026-10-14): a person's `NEW_ENTRY` is placed by the
/// first deciding tick that reads its handoff, and the handoff is resolved in
/// that tick's commit. At 09:05 — no market input, the broker's truth fresh —
/// the `LIMIT` `BUY` is the tick's one admitted intent: the planner's id on the
/// person's candidate (`<instrument>:HUMAN_MANUAL@1.0.0:CMD-<command>:DAYS:1`)
/// with the account's suffix, in the Shadow account's person's book (`SHADOW`,
/// actor `HUMAN`); its lot, pinned to `HUMAN_MANUAL`, is committed and managed;
/// the handoff is `ISSUED` (`HUMAN_ORDER_ISSUED`), the intent its cause and the
/// lot its position. On another morning, the account killed by a person before
/// the open (`KILL_ACTIVATE`, read `ENGAGED`), the trigger's commit resolves two
/// more: a `NEW_ENTRY` `REFUSED` (`HUMAN_ORDER_BLOCKED`, `KILL_ENGAGED`) that
/// issues nothing, and one past its TTL `EXPIRY`, its command the cause and no
/// code. The kill gets a rig of its own: the first one's resting buy stays out
/// of the kill's way.
#[test]
fn a_persons_limit_entry_is_placed_in_the_tick_and_its_handoff_resolved_with_it() {
    use stock_host::composition::human::{
        HUMAN_MANUAL, HUMAN_ORDER_BLOCKED, HUMAN_ORDER_ISSUED, KILL_ENGAGED,
    };

    const PLACED: &str = "cmd_person_1";
    const BLOCKED: &str = "cmd_person_2";
    const LAPSED: &str = "cmd_person_3";
    let warm = |rig: &mut Rig| {
        rig.boot(day(8, 55, 0));
        for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
            rig.tick(at);
        }
    };

    // The person's order is read at 09:05: a deciding tick with no market
    // input, the broker's truth half a second old.
    let lake = lake();
    let mut rig = Rig::with_human(&lake.0);
    warm(&mut rig);
    let placed_at = day(9, 5, 0);
    person_entry(&rig, PLACED, day(15, 30, 0));
    rig.reconcile(0, Vec::new(), placed_at - NS / 2);
    let report = rig.tick(placed_at);
    assert!(
        report.refused.is_none(),
        "{:?}\n{}",
        report.refused,
        explain(&rig)
    );
    let issued = resolved(&rig, PLACED);
    let candidate = format!("{INSTRUMENT}:{HUMAN_MANUAL}@1.0.0:CMD-{PLACED}:DAYS:1");
    let intent = issued.cause.clone();
    assert!(
        intent.starts_with(&format!("buy:{candidate}@"))
            && intent.ends_with(&format!("#{ACCOUNT}")),
        "the planner's id on the person's candidate, with the account's suffix: {issued:?}"
    );
    assert_eq!(
        (
            issued.account_id.as_str(),
            issued.resolution.as_str(),
            issued.code.as_deref(),
            issued.resolved_at_ns
        ),
        (ACCOUNT, "ISSUED", Some(HUMAN_ORDER_ISSUED), placed_at),
        "{issued:?}"
    );
    let lot = intent.replacen("buy:", "lot:", 1);
    assert_eq!(
        issued.position_id,
        format!("{ACCOUNT}:{lot}"),
        "the handoff names the lot its order opens"
    );
    assert_eq!(
        report
            .receipt
            .as_ref()
            .expect("the tick committed")
            .admitted,
        std::slice::from_ref(&intent),
        "the person's buy and nothing else: {report:?}"
    );
    assert_eq!(
        rig.strings(&format!(
            "SELECT json_extract(request_json, '$.plan.intents[0].provenance.book') || ' ' || \
                    json_extract(request_json, '$.plan.intents[0].provenance.actor') \
             FROM execution_intents WHERE intent_id = '{intent}'"
        )),
        ["SHADOW HUMAN"],
        "the Shadow account's person's book, the person's actor"
    );
    assert_eq!(
        rig.strings(&format!(
            "SELECT lot_id FROM position_state WHERE position_id = '{}'",
            issued.position_id
        )),
        [lot],
        "the lot is committed with its order"
    );
    let managed: Vec<(String, String)> = rig
        .runner()
        .manage()
        .lots()
        .filter(|held| held.lot_id().as_str().ends_with(&format!("#{ACCOUNT}")))
        .map(|held| {
            (
                held.position_id().to_owned(),
                held.state().pin().management_owner_strategy().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        managed,
        [(issued.position_id, HUMAN_MANUAL.to_owned())],
        "management holds the person's lot, pinned to HUMAN_MANUAL"
    );
    assert!(
        rig.runtime()
            .unresolved_order_handoffs()
            .expect("the handoffs are read")
            .is_empty(),
        "nothing is left to resolve"
    );

    // Another morning: a person killed the account before the open. The
    // trigger's deciding tick meets one more entry under the brake, and one
    // whose TTL ran out at 09:10.
    let second = crate::lake();
    let mut rig = Rig::with_human(&second.0);
    engage_kill(&mut rig, day(8, 52, 0));
    warm(&mut rig);
    person_entry(&rig, BLOCKED, day(15, 30, 0));
    person_entry(&rig, LAPSED, day(9, 10, 0));
    rig.reconcile(0, Vec::new(), day(9, 15, 0) + NS / 2);
    let report = rig.tick(trigger_at());
    assert!(
        report.refused.is_none(),
        "{:?}\n{}",
        report.refused,
        explain(&rig)
    );
    let blocked = resolved(&rig, BLOCKED);
    assert_eq!(
        (
            blocked.resolution.as_str(),
            blocked.cause.as_str(),
            blocked.code.as_deref()
        ),
        ("REFUSED", KILL_ENGAGED, Some(HUMAN_ORDER_BLOCKED)),
        "{blocked:?}"
    );
    let lapsed = resolved(&rig, LAPSED);
    assert_eq!(
        (
            lapsed.resolution.as_str(),
            lapsed.cause.as_str(),
            lapsed.code.as_deref()
        ),
        ("EXPIRY", LAPSED, None),
        "{lapsed:?}"
    );
    assert_eq!(
        rig.count(
            "SELECT count(*) FROM execution_intents \
             WHERE instr(intent_id, ':HUMAN_MANUAL@') > 0"
        ),
        0,
        "the kill issues no order of a person's"
    );
}

/// Lead 6e 10-15 (the brake split): a person's `NEW_ENTRY` on an account whose
/// new risk is not ready for a reason that clears by itself — the paper
/// account, its instrument on its list, with no broker cash stated
/// (`BROKER_CASH_ABSENT`), not `LIVE_OFF` — is not resolved by a deciding
/// tick. The tick states what it waits on instead (`human_handoff_waits`:
/// `HUMAN_ORDER_BLOCKED`, `NEW_RISK_NOT_READY: …`), and a later deciding tick
/// held back by the same brake restates nothing. The first tick past its TTL,
/// still waiting, resolves it `REFUSED` with that code and cause — never
/// `EXPIRY` — on the lot its placing would have opened; the wait is gone and
/// no order of the person's went out.
#[test]
fn a_persons_entry_waits_on_new_risk_not_ready_and_its_ttl_refuses_it_with_that_cause() {
    use stock_host::composition::human::{HUMAN_ORDER_BLOCKED, NEW_RISK_NOT_READY, entry_position};

    const WAITING: &str = "cmd_person_wait";
    let expires_at = day(9, 10, 0);
    // What the paper account's new risk waits on (`paper_cash`), and the
    // refusal the entry would be.
    let why = "BROKER_CASH_ABSENT: execd has sent no broker cash for the account";
    let cause = format!("{NEW_RISK_NOT_READY}: {why}");
    let waits = |rig: &Rig| -> Vec<(String, String, String, i64, i64)> {
        let db = rig.db("runtime.sqlite");
        let mut stmt = db
            .prepare(
                "SELECT account_id, code, cause, since_ns, updated_at_ns \
                 FROM human_handoff_waits WHERE command_id = ?1",
            )
            .unwrap();
        stmt.query_map([WAITING], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    };
    let resolutions = |rig: &Rig| {
        rig.count(&format!(
            "SELECT count(*) FROM human_handoff_resolutions WHERE command_id = '{WAITING}'"
        ))
    };
    let persons_orders = |rig: &Rig| {
        rig.count(
            "SELECT count(*) FROM execution_intents \
             WHERE instr(intent_id, ':HUMAN_MANUAL@') > 0",
        )
    };

    // HUMAN_MANUAL active, and the paper account planned beside the Shadow
    // one as `Rig::with_paper` plans it; no broker cash is ever stated.
    let lake = lake();
    let mut rig = Rig::with_human(&lake.0);
    rig.runtime()
        .initialize_execution_account(
            &paper_key(),
            Money::new(OPENING, 0).unwrap(),
            time(day(8, 50, 0)),
        )
        .expect("the paper ledger opens");
    rig.paper = vec![RunnerPaperAccount {
        key: paper_key(),
        fees: fees(),
        tradable: on_the_list(),
    }];
    rig.boot(day(8, 55, 0));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }

    // 09:05, a deciding tick: the paper account's entry waits.
    let waits_at = day(9, 5, 0);
    person_entry_on(&rig, PAPER, WAITING, expires_at);
    rig.reconcile(0, Vec::new(), waits_at - NS / 2);
    rig.reconcile_account(PAPER, 0, Vec::new(), waits_at - NS / 2);
    let report = rig.tick(waits_at);
    assert!(
        report.refused.is_none(),
        "{:?}\n{}",
        report.refused,
        explain(&rig)
    );
    assert!(
        !report.exits_first && !report.catching_up,
        "a deciding tick: {report:?}"
    );
    assert_eq!(
        report.account_not_ready.get(PAPER).map(String::as_str),
        Some(why),
        "the paper account's new risk is NOT_READY, and not LIVE_OFF"
    );
    assert_eq!(resolutions(&rig), 0, "not resolved: {report:?}");
    assert_eq!(
        waits(&rig),
        [(
            PAPER.to_owned(),
            HUMAN_ORDER_BLOCKED.to_owned(),
            cause.clone(),
            waits_at,
            waits_at
        )],
        "the tick states what the handoff waits on\n{}",
        explain(&rig)
    );
    let read = rig
        .runtime()
        .human_handoff_waits()
        .expect("the waits are read");
    assert_eq!(read.len(), 1, "{read:?}");
    let wait = read.get(WAITING).expect("the service reads the wait");
    assert_eq!(
        (wait.code.as_str(), wait.cause.as_str()),
        (HUMAN_ORDER_BLOCKED, cause.as_str())
    );
    assert_eq!(
        rig.runtime()
            .unresolved_order_handoffs()
            .expect("the handoffs are read")
            .len(),
        1,
        "the handoff is still open"
    );
    assert_eq!(persons_orders(&rig), 0, "nothing is issued while it waits");

    // 09:08, deciding again under the same brake: nothing restated.
    let report = rig.tick(day(9, 8, 0));
    assert!(report.refused.is_none(), "{:?}", report.refused);
    assert!(!report.exits_first && !report.catching_up, "{report:?}");
    assert_eq!(resolutions(&rig), 0, "still waiting: {report:?}");
    assert_eq!(
        waits(&rig),
        [(
            PAPER.to_owned(),
            HUMAN_ORDER_BLOCKED.to_owned(),
            cause.clone(),
            waits_at,
            waits_at
        )],
        "the same brake is not restated"
    );

    // 09:10:01, past its TTL and still waiting: that brake's refusal.
    let lapsed_at = day(9, 10, 1);
    let report = rig.tick(lapsed_at);
    assert!(
        report.refused.is_none(),
        "{:?}\n{}",
        report.refused,
        explain(&rig)
    );
    let refused = resolved(&rig, WAITING);
    assert_ne!(refused.resolution, "EXPIRY", "never EXPIRY: {refused:?}");
    assert_eq!(
        (
            refused.account_id.as_str(),
            refused.resolution.as_str(),
            refused.cause.as_str(),
            refused.code.as_deref(),
            refused.resolved_at_ns
        ),
        (
            PAPER,
            "REFUSED",
            cause.as_str(),
            Some(HUMAN_ORDER_BLOCKED),
            lapsed_at
        ),
        "{refused:?}"
    );
    assert_eq!(
        refused.position_id,
        entry_position(PAPER, INSTRUMENT, "1.0.0", WAITING, lapsed_at),
        "the lot its placing would have opened"
    );
    assert_eq!(
        rig.count("SELECT count(*) FROM human_handoff_waits"),
        0,
        "a resolved handoff waits on nothing"
    );
    assert!(
        rig.runtime()
            .human_handoff_waits()
            .expect("the waits are read")
            .is_empty()
    );
    assert!(
        rig.runtime()
            .unresolved_order_handoffs()
            .expect("the handoffs are read")
            .is_empty(),
        "nothing is left to resolve"
    );
    assert_eq!(persons_orders(&rig), 0, "the refusal issues nothing");
}

/// Audit #4 HIGH-1 (lead 6e 10-15): a person's `NEW_ENTRY` on an instrument whose broker truth is
/// not `MATCHED` and valid — the popup's usual name, with no lot and no candidate, that no
/// reconcile has answered — waits for it instead of having the commit refuse the tick. The
/// deciding tick commits, issues nothing and states the wait (`HUMAN_ORDER_BLOCKED`,
/// `NEW_RISK_NOT_READY: TRUTH_…` naming the instrument); the HOT demand claims the instrument
/// `PENDING_ENTRY` for `HUMAN_MANUAL`, which has execd reconcile it. Once the truth is fresh, the
/// next deciding tick issues the order (`HUMAN_ORDER_ISSUED`), the wait is gone, and the claim is
/// the lot's working entry's (`PENDING_ORDER`), not the person's handoff's. No tick is refused.
#[test]
fn a_persons_entry_waits_for_fresh_broker_truth_and_is_issued_once_it_arrives() {
    use stock_host::composition::hot_set::HotSetPublisher;
    use stock_host::composition::human::{
        HUMAN_MANUAL, HUMAN_ORDER_BLOCKED, HUMAN_ORDER_ISSUED, NEW_RISK_NOT_READY,
    };
    use stock_stream::hot_demand::{DemandReason, HotDemandDocument};

    const WAITING: &str = "cmd_person_truth";
    let persons_orders = |rig: &Rig| {
        rig.count(
            "SELECT count(*) FROM execution_intents \
             WHERE instr(intent_id, ':HUMAN_MANUAL@') > 0",
        )
    };
    let lake = lake();
    let mut rig = Rig::with_human(&lake.0);
    rig.boot(day(8, 55, 0));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }

    // 09:05, a deciding tick: no broker truth of the instrument answers.
    let waits_at = day(9, 5, 0);
    person_entry(&rig, WAITING, day(9, 10, 0));
    let report = rig.tick(waits_at);
    assert!(
        report.refused.is_none(),
        "the tick is not refused: {:?}\n{}",
        report.refused,
        explain(&rig)
    );
    assert!(
        !report.exits_first && !report.catching_up,
        "a deciding tick: {report:?}"
    );
    assert_eq!(
        rig.count(&format!(
            "SELECT count(*) FROM human_handoff_resolutions WHERE command_id = '{WAITING}'"
        )),
        0,
        "not resolved: {report:?}"
    );
    let waits = rig
        .runtime()
        .human_handoff_waits()
        .expect("the waits are read");
    let wait = waits
        .get(WAITING)
        .expect("the tick states what it waits on");
    assert_eq!(wait.code, HUMAN_ORDER_BLOCKED, "{wait:?}");
    assert!(
        wait.cause
            .starts_with(&format!("{NEW_RISK_NOT_READY}: TRUTH_"))
            && wait
                .cause
                .contains(&format!("broker truth of {INSTRUMENT} is not MATCHED")),
        "the instrument's broker truth, in the planner's words: {wait:?}"
    );
    assert_eq!(persons_orders(&rig), 0, "nothing is issued while it waits");

    // The HOT demand claims the instrument for the person's order.
    let dir = Temp::new();
    let mut publisher = HotSetPublisher::new(&dir.0, "runner-golden");
    let mut claims = |rig: &mut Rig, at: i64| -> Vec<(DemandReason, Option<String>)> {
        assert_eq!(publisher.publish(rig.runner(), at), None);
        HotDemandDocument::read(&dir.0)
            .expect("readable")
            .expect("written")
            .entries
            .into_iter()
            .filter(|entry| entry.instrument_id == INSTRUMENT)
            .map(|entry| (entry.reason, entry.strategy_id))
            .collect()
    };
    assert!(
        claims(&mut rig, waits_at + MS)
            .contains(&(DemandReason::PendingEntry, Some(HUMAN_MANUAL.to_owned()))),
        "the person's order is claimed PENDING_ENTRY"
    );

    // 09:06: execd's answer is on record; the next deciding tick issues the order.
    let issued_at = day(9, 6, 0);
    rig.reconcile(0, Vec::new(), issued_at - NS / 2);
    let report = rig.tick(issued_at);
    assert!(
        report.refused.is_none(),
        "{:?}\n{}",
        report.refused,
        explain(&rig)
    );
    let issued = resolved(&rig, WAITING);
    assert_eq!(
        (
            issued.resolution.as_str(),
            issued.code.as_deref(),
            issued.resolved_at_ns
        ),
        ("ISSUED", Some(HUMAN_ORDER_ISSUED), issued_at),
        "{issued:?}"
    );
    assert_eq!(
        report
            .receipt
            .as_ref()
            .expect("the tick committed")
            .admitted,
        std::slice::from_ref(&issued.cause),
        "the person's buy: {report:?}"
    );
    assert!(
        rig.runtime()
            .human_handoff_waits()
            .expect("the waits are read")
            .is_empty(),
        "the wait is gone with its resolution"
    );
    let after = claims(&mut rig, issued_at + MS);
    assert!(
        !after.contains(&(DemandReason::PendingEntry, Some(HUMAN_MANUAL.to_owned())))
            && after.contains(&(DemandReason::PendingOrder, Some(HUMAN_MANUAL.to_owned()))),
        "the lot's working entry claims it now: {after:?}"
    );
}

/// Lead 6e 10-15: a person's `MARKET` entry with no usable ask — the book a minute old — waits for
/// one, as an add does, instead of being refused at once: the deciding tick commits, issues nothing
/// and states the wait (`HUMAN_QUOTE_UNUSABLE`, `QUOTE_UNUSABLE`). Past its TTL, still without one,
/// it is `REFUSED` with that code and cause, never `EXPIRY`, and nothing of the person's went out.
#[test]
fn a_persons_market_entry_waits_for_a_usable_ask() {
    use stock_host::composition::human::{HUMAN_QUOTE_UNUSABLE, QUOTE_UNUSABLE};
    use stock_runtime::human::{HumanOrder, HumanOrderType, HumanTif};

    const WAITING: &str = "cmd_person_market";
    let lake = lake();
    let mut rig = Rig::with_human(&lake.0);
    let mut config = rig.config();
    config.quotes = Box::new(StaleBook);
    rig.boot_with(config, day(8, 55, 0))
        .expect("the runner boots");
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }

    // 09:05, a deciding tick, the broker's truth fresh and the book a minute old.
    let waits_at = day(9, 5, 0);
    let market = HumanOrder {
        order_type: HumanOrderType::Market,
        limit_price: None,
        tif: HumanTif::Day,
    };
    person_entry_with(&rig, ACCOUNT, WAITING, market, day(9, 10, 0));
    rig.reconcile(0, Vec::new(), waits_at - NS / 2);
    let report = rig.tick(waits_at);
    assert!(
        report.refused.is_none(),
        "{:?}\n{}",
        report.refused,
        explain(&rig)
    );
    assert!(
        !report.exits_first && !report.catching_up,
        "a deciding tick: {report:?}"
    );
    let waits = rig
        .runtime()
        .human_handoff_waits()
        .expect("the waits are read");
    let wait = waits
        .get(WAITING)
        .expect("the tick states what it waits on");
    assert_eq!(
        (wait.code.as_str(), wait.cause.as_str()),
        (HUMAN_QUOTE_UNUSABLE, QUOTE_UNUSABLE)
    );

    // 09:10:01, past its TTL and the book still stale: that wait's refusal.
    let report = rig.tick(day(9, 10, 1));
    assert!(report.refused.is_none(), "{:?}", report.refused);
    let refused = resolved(&rig, WAITING);
    assert_eq!(
        (
            refused.resolution.as_str(),
            refused.code.as_deref(),
            refused.cause.as_str()
        ),
        ("REFUSED", Some(HUMAN_QUOTE_UNUSABLE), QUOTE_UNUSABLE),
        "{refused:?}"
    );
    assert_eq!(
        rig.count(
            "SELECT count(*) FROM execution_intents \
             WHERE instr(intent_id, ':HUMAN_MANUAL@') > 0"
        ),
        0,
        "nothing of the person's went out"
    );
}

/// A person's command's handoff — an `ORDER_CANCEL` or an `ORDER_MODIFY` of an order of theirs, a
/// `TP_LINE` of a lot of theirs — recorded as [`person_entry_with`] records an entry: its receipt,
/// then its handoff, on the handoff's account.
fn person_order_command(rig: &Rig, command: &str, handoff: &stock_runtime::human::HumanHandoff) {
    assert_eq!(
        handoff.command_id().as_str(),
        command,
        "the rows are keyed by the handoff's own command"
    );
    let account = handoff.account().as_str();
    let document = serde_json::to_string(handoff).expect("the handoff's document");
    let db = rig.db("runtime.sqlite");
    db.execute(
        "INSERT INTO human_runtime_receipts VALUES (?1, ?2, '{}', '{}')",
        [command, account],
    )
    .expect("the receipt");
    db.execute(
        "INSERT INTO human_execution_handoffs (command_id, account_id, handoff_json) \
         VALUES (?1, ?2, ?3)",
        [command, account, document.as_str()],
    )
    .expect("the handoff");
}

/// The person's buy `issued` placed, as the runtime reads it when it evaluates an
/// `ORDER_CANCEL` or an `ORDER_MODIFY` of it (`OrderControl`): a `LIMIT` `BUY` of
/// [`PERSON_SHARES`] at [`PERSON_LIMIT`] for the lot it opened, nothing filled, working, a
/// person's.
fn person_order_control(issued: &Resolved) -> stock_runtime::human::OrderControl {
    use stock_runtime::human::{HumanOrderType, HumanSide, OrderControl};
    use stock_surface::AccountId;

    OrderControl {
        intent_id: issued.cause.clone(),
        account: AccountId::new(issued.account_id.as_str()).expect("account id"),
        instrument_id: INSTRUMENT.to_owned(),
        position_id: issued.position_id.clone(),
        side: HumanSide::Buy,
        order_type: HumanOrderType::Limit,
        limit_price: Some(fixed(PERSON_LIMIT)),
        quantity: fixed(PERSON_SHARES),
        filled: fixed(0),
        working: true,
        human: true,
        take_profit: false,
    }
}

/// A morning whose person placed a `LIMIT` buy that rests at the venue: the boot and the warm
/// ticks, [`person_entry`]'s `command` (open until 15:30) issued by the 09:05 deciding tick, the
/// broker's truth half a second old, and the venue's acknowledgement of it. Returns its
/// resolution and the venue, which answers a cancel of it with the whole remainder.
fn person_resting_buy(rig: &mut Rig, command: &str) -> (Resolved, ScriptAdapter) {
    use stock_host::composition::human::HUMAN_ORDER_ISSUED;

    rig.boot(day(8, 55, 0));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    let placed_at = day(9, 5, 0);
    person_entry(rig, command, day(15, 30, 0));
    rig.reconcile(0, Vec::new(), placed_at - NS / 2);
    let report = rig.tick(placed_at);
    assert!(
        report.refused.is_none(),
        "{:?}\n{}",
        report.refused,
        explain(rig)
    );
    let issued = resolved(rig, command);
    assert_eq!(
        (issued.resolution.as_str(), issued.code.as_deref()),
        ("ISSUED", Some(HUMAN_ORDER_ISSUED)),
        "{issued:?}"
    );
    let mut venue = ScriptAdapter::new(vec![Ok(vec![stock_execution::OrderEvent::Ack])]);
    rig.pump(placed_at + 100 * MS);
    rig.drive(&issued.cause, &mut venue, placed_at + 200 * MS);
    assert_eq!(
        order_state(rig, &issued.cause),
        ["ACK"],
        "the buy rests at the venue"
    );
    (issued, venue)
}

/// The state of the order of `intent` in execd's book.
fn order_state(rig: &Rig, intent: &str) -> Vec<String> {
    rig.execd_strings(&format!(
        "SELECT state FROM orders WHERE intent_id = '{intent}'"
    ))
}

/// The phase of the lot `position_id` as its committed state holds it.
fn lot_phase(rig: &Rig, position_id: &str) -> Vec<String> {
    rig.strings(&format!(
        "SELECT json_extract(state_json, '$.phase') FROM position_state \
         WHERE position_id = '{position_id}'"
    ))
}

/// The reasons the runtime's cancels of `intent` went to execd with, oldest first: the `CANCEL`
/// frames its commits put in the outbox.
fn cancel_reasons(rig: &Rig, intent: &str) -> Vec<String> {
    let db = rig.db("runtime.sqlite");
    let mut stmt = db
        .prepare("SELECT frame FROM ipc_outbox ORDER BY created_at_ns, seq")
        .unwrap();
    let frames: Vec<Vec<u8>> = stmt
        .query_map([], |r| r.get::<_, Vec<u8>>(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    frames
        .iter()
        .filter_map(|frame| frame.get(stock_ipc::HEADER_BYTES..))
        .filter_map(|body| serde_json::from_slice::<Value>(body).ok())
        .filter(|wire| wire["type"] == "CANCEL" && wire["intent_id"] == intent)
        .filter_map(|wire| wire["reason"].as_str().map(str::to_owned))
        .collect()
}

/// §9-3 U8 (lead 6e 10-15): a person's `ORDER_CANCEL` and `ORDER_MODIFY` of their resting `LIMIT`
/// entry go through the tick as every order of theirs does. The cancel goes out in the first tick
/// that reads its handoff: that tick's commit carries the order's cancel, `HUMAN_CANCEL`, and
/// resolves the handoff `ISSUED` `HUMAN_CANCEL_SENT`, the order its cause and the lot it opened its
/// position. Once the venue acknowledges the cancel the lot closes unfilled, and the person's
/// candidate moves no candidate of the scan. A correction is a cancel first: its tick sends the
/// order's cancel, `HUMAN_MODIFY`, and neither resolves the handoff nor states a wait. The first
/// deciding tick after the venue acknowledged it places the replacement — the new total, nothing
/// having filled, at the new limit, a new lot under the original command's candidate — and
/// resolves the correction `ISSUED` `MODIFY_REPLACED`, the new order its cause and the corrected
/// order's lot its position. Each command gets a rig of its own; no tick is refused.
#[test]
fn a_persons_cancel_and_correction_of_their_entry_resolve_in_the_tick() {
    use stock_host::composition::human::{
        HUMAN_CANCEL_SENT, HUMAN_MANUAL, MODIFY_REPLACED, lot_of_entry_intent,
    };
    use stock_runtime::human::HumanHandoff;
    use stock_surface::{AccountId, CommandId};

    const CANCELLED: &str = "cmd_person_cancelled";
    const CANCEL: &str = "cmd_person_cancel";
    const CORRECTED: &str = "cmd_person_corrected";
    const MODIFY: &str = "cmd_person_modify";
    // The correction: five shares more, 100 won lower — on the 10-won grid, inside the band.
    const CORRECTED_SHARES: i64 = PERSON_SHARES + 5;
    const CORRECTED_LIMIT: i64 = PERSON_LIMIT - 100;
    let expires_at = day(15, 30, 0);
    let deciding = |report: &TickReport, rig: &Rig| {
        assert!(
            report.refused.is_none(),
            "{:?}\n{}",
            report.refused,
            explain(rig)
        );
        assert!(
            !report.exits_first && !report.catching_up,
            "a deciding tick: {report:?}"
        );
    };

    // ORDER_CANCEL: the person's buy rests; at 09:06 they cancel it.
    let first = lake();
    let mut rig = Rig::with_human(&first.0);
    let (issued, mut venue) = person_resting_buy(&mut rig, CANCELLED);
    let buy = issued.cause.clone();
    let cancel_at = day(9, 6, 0);
    person_order_command(
        &rig,
        CANCEL,
        &HumanHandoff::Cancel {
            command_id: CommandId::new(CANCEL).expect("command id"),
            account: AccountId::new(ACCOUNT).expect("account id"),
            order: person_order_control(&issued),
            expires_at_ns: expires_at,
        },
    );
    let orders = rig.mirror();
    rig.reconcile(0, orders, cancel_at - NS / 2);
    let report = rig.tick(cancel_at);
    deciding(&report, &rig);
    let sent = resolved(&rig, CANCEL);
    assert_eq!(
        (
            sent.account_id.as_str(),
            sent.resolution.as_str(),
            sent.cause.as_str(),
            sent.code.as_deref(),
            sent.resolved_at_ns
        ),
        (
            ACCOUNT,
            "ISSUED",
            buy.as_str(),
            Some(HUMAN_CANCEL_SENT),
            cancel_at
        ),
        "{sent:?}"
    );
    assert_eq!(
        sent.position_id, issued.position_id,
        "the handoff names the lot the buy opened"
    );
    let receipt = report.receipt.as_ref().expect("the tick committed");
    assert!(receipt.admitted.is_empty(), "nothing is placed: {report:?}");
    assert_eq!(
        receipt.cancels,
        std::slice::from_ref(&buy),
        "the buy's cancel: {report:?}"
    );
    assert_eq!(
        cancel_reasons(&rig, &buy),
        ["HUMAN_CANCEL"],
        "asked as the person's cancel"
    );

    // The venue acknowledges the cancel; the next tick closes the lot unfilled.
    rig.pump(cancel_at + 100 * MS);
    assert_eq!(order_state(&rig, &buy), ["PENDING_CANCEL"]);
    rig.drive(&buy, &mut venue, cancel_at + 200 * MS);
    assert_eq!(venue.cancel_calls, 1, "the venue is asked once");
    assert_eq!(order_state(&rig, &buy), ["CANCELLED"]);
    let closed_at = day(9, 7, 0);
    let report = rig
        .tick_with(closed_at, BUDGET)
        .unwrap_or_else(|error| panic!("the tick at {closed_at} failed: {error:?}"));
    assert!(
        report.refused.is_none(),
        "{:?}\n{}",
        report.refused,
        explain(&rig)
    );
    assert!(
        !report
            .refusals
            .iter()
            .any(|refusal| refusal.starts_with("scan.")),
        "the person's candidate moves no candidate of the scan: {:?}",
        report.refusals
    );
    assert!(report.refusals.is_empty(), "{:?}", report.refusals);
    assert_eq!(
        lot_phase(&rig, &issued.position_id),
        ["CLOSED"],
        "the lot closes unfilled"
    );
    assert!(
        rig.runtime()
            .unresolved_order_handoffs()
            .expect("the handoffs are read")
            .is_empty(),
        "nothing is left to resolve"
    );

    // ORDER_MODIFY, on another morning: the person's buy rests; at 09:06 they correct it.
    let second = lake();
    let mut rig = Rig::with_human(&second.0);
    let (original, mut venue) = person_resting_buy(&mut rig, CORRECTED);
    let buy = original.cause.clone();
    let modify_at = day(9, 6, 0);
    person_order_command(
        &rig,
        MODIFY,
        &HumanHandoff::Modify {
            command_id: CommandId::new(MODIFY).expect("command id"),
            account: AccountId::new(ACCOUNT).expect("account id"),
            order: person_order_control(&original),
            quantity: Some(fixed(CORRECTED_SHARES)),
            limit_price: Some(fixed(CORRECTED_LIMIT)),
            confirm_high_value: false,
            expires_at_ns: expires_at,
        },
    );
    let orders = rig.mirror();
    rig.reconcile(0, orders, modify_at - NS / 2);
    let report = rig.tick(modify_at);
    deciding(&report, &rig);
    assert_eq!(
        rig.count(&format!(
            "SELECT count(*) FROM human_handoff_resolutions WHERE command_id = '{MODIFY}'"
        )),
        0,
        "not resolved while its cancel is on its way: {report:?}"
    );
    assert_eq!(
        rig.count(&format!(
            "SELECT count(*) FROM human_handoff_waits WHERE command_id = '{MODIFY}'"
        )),
        0,
        "and waiting on nothing"
    );
    assert!(
        !rig.runtime()
            .human_handoff_waits()
            .expect("the waits are read")
            .contains_key(MODIFY)
    );
    let receipt = report.receipt.as_ref().expect("the tick committed");
    assert!(
        receipt.admitted.is_empty(),
        "no replacement yet: {report:?}"
    );
    assert_eq!(
        receipt.cancels,
        std::slice::from_ref(&buy),
        "the buy's cancel: {report:?}"
    );
    assert_eq!(
        cancel_reasons(&rig, &buy),
        ["HUMAN_MODIFY"],
        "asked as the person's correction"
    );

    // The venue acknowledges the cancel, nothing filled. At 09:07, a deciding tick, the broker's
    // truth half a second old: the replacement.
    rig.pump(modify_at + 100 * MS);
    assert_eq!(order_state(&rig, &buy), ["PENDING_CANCEL"]);
    rig.drive(&buy, &mut venue, modify_at + 200 * MS);
    assert_eq!(venue.cancel_calls, 1, "the venue is asked once");
    assert_eq!(order_state(&rig, &buy), ["CANCELLED"]);
    let replaced_at = day(9, 7, 0);
    let orders = rig.mirror();
    rig.reconcile(0, orders, replaced_at - NS / 2);
    let report = rig.tick(replaced_at);
    deciding(&report, &rig);
    let replaced = resolved(&rig, MODIFY);
    assert_eq!(
        (
            replaced.account_id.as_str(),
            replaced.resolution.as_str(),
            replaced.code.as_deref(),
            replaced.resolved_at_ns
        ),
        (ACCOUNT, "ISSUED", Some(MODIFY_REPLACED), replaced_at),
        "{replaced:?}"
    );
    assert_eq!(
        replaced.position_id, original.position_id,
        "the handoff names the lot the corrected order was placed for"
    );
    let replacement = replaced.cause.clone();
    let candidate = format!("{INSTRUMENT}:{HUMAN_MANUAL}@1.0.0:CMD-{CORRECTED}:DAYS:1");
    assert!(
        replacement != buy && replacement.starts_with(&format!("buy:{candidate}@")),
        "a new buy under the original command's candidate: {replaced:?}"
    );
    let lot = lot_of_entry_intent(&replacement).expect("an entry's lot");
    assert_ne!(
        lot_of_entry_intent(&buy).as_deref(),
        Some(lot.as_str()),
        "the replacement opens a new lot"
    );
    assert_eq!(
        report
            .receipt
            .as_ref()
            .expect("the tick committed")
            .admitted,
        std::slice::from_ref(&replacement),
        "the replacement and nothing else: {report:?}"
    );
    assert_eq!(
        rig.strings(&format!(
            "SELECT json_extract(request_json, '$.order.qty.raw') || ' ' || \
                    json_extract(request_json, '$.order.limit_price.raw') \
             FROM execution_intents WHERE intent_id = '{replacement}'"
        )),
        [format!("{CORRECTED_SHARES} {CORRECTED_LIMIT}")],
        "the new total less nothing filled, at the new limit"
    );
    assert_eq!(
        rig.strings(&format!(
            "SELECT lot_id FROM position_state WHERE position_id = '{ACCOUNT}:{lot}'"
        )),
        std::slice::from_ref(&lot),
        "the replacement's lot is committed with its order"
    );
    assert_eq!(
        lot_phase(&rig, &original.position_id),
        ["CLOSED"],
        "the corrected order's lot closed unfilled"
    );
    assert!(
        rig.runtime()
            .human_handoff_waits()
            .expect("the waits are read")
            .is_empty(),
        "nothing waits"
    );
    assert!(
        rig.runtime()
            .unresolved_order_handoffs()
            .expect("the handoffs are read")
            .is_empty(),
        "nothing is left to resolve"
    );
}

/// A person's take-profit line for [`INSTRUMENT`] (`HUMAN_TP`, §9-3): 550 above [`PERSON_LIMIT`],
/// on the 10-won grid of 5 000–20 000 won (`stock_data::tick`), inside the session's band around
/// the 10 000 closes, and at [`Book`]'s bid of 10 550 — the bid touches it.
const PERSON_TP: i64 = 10_550;

/// [`Book`] whose bid a test moves between ticks: `bid` / `bid` + 10 for [`INSTRUMENT`], healthy,
/// as of every instant asked; the same VI answers.
struct MovingBook {
    bid: Rc<Cell<i64>>,
}

impl QuoteSource for MovingBook {
    fn vi(&mut self, market: MarketId, instrument: &str, at_ns: i64) -> ViState {
        Book.vi(market, instrument, at_ns)
    }

    fn vi_source(
        &mut self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> stock_features::ViSource {
        Book.vi_source(market, instrument, at_ns)
    }

    fn quote(
        &mut self,
        _market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> HostResult<Option<PreflightQuote>> {
        if instrument != INSTRUMENT {
            return Ok(None);
        }
        let bid = self.bid.get();
        PreflightQuote::new(
            price(bid),
            price(bid + 10),
            qty(1_000),
            qty(1_000),
            at_ns,
            Quality::Healthy,
        )
        .map(Some)
        .map_err(|deny| HostError::Composition(deny.to_string()))
    }
}

/// [`person_entry`] taking profit at `tp_line` when it names one: a `NEW_ENTRY` of [`INSTRUMENT`]
/// on the Shadow account, a `LIMIT` `DAY` buy of [`PERSON_SHARES`] at [`PERSON_LIMIT`] with the
/// stop line [`PERSON_STOP`], no playbook, open until `expires_at_ns` — its receipt and its
/// handoff as [`person_order_command`] records them.
fn person_entry_tp(rig: &Rig, command: &str, tp_line: Option<i64>, expires_at_ns: i64) {
    person_entry_tp_on(rig, ACCOUNT, command, tp_line, expires_at_ns);
}

/// [`person_entry_tp`] on `account`: the handoff, its receipt and its row all name it.
fn person_entry_tp_on(
    rig: &Rig,
    account: &str,
    command: &str,
    tp_line: Option<i64>,
    expires_at_ns: i64,
) {
    use stock_runtime::human::{HumanHandoff, HumanOrder, HumanOrderType, HumanTif};
    use stock_surface::{AccountId, CommandId};

    person_order_command(
        rig,
        command,
        &HumanHandoff::Entry {
            command_id: CommandId::new(command).expect("command id"),
            account: AccountId::new(account).expect("account id"),
            instrument_id: INSTRUMENT.to_owned(),
            quantity: fixed(PERSON_SHARES),
            order: HumanOrder {
                order_type: HumanOrderType::Limit,
                limit_price: Some(fixed(PERSON_LIMIT)),
                tif: HumanTif::Day,
            },
            stop_line: fixed(PERSON_STOP),
            tp_line: tp_line.map(fixed),
            legs: Vec::new(),
            stop_lines: Vec::new(),
            tp_lines: Vec::new(),
            invalidation: None,
            playbook: None,
            confirm_high_value: false,
            expires_at_ns,
        },
    );
}

/// A morning whose person's `LIMIT` buy filled whole: the boot and the warm ticks,
/// [`person_entry_tp`]'s `command` (open until 15:30, taking profit at `tp_line` when given)
/// issued by the 09:05 deciding tick — the broker's truth half a second old, the buy the tick's
/// one admitted intent — and the venue's acknowledgement and fill of all [`PERSON_SHARES`] at
/// [`PERSON_LIMIT`]. No tick runs after the fill: the runtime's book holds the lot's shares,
/// management hears of the fill at the next tick. Returns the entry's resolution.
fn person_filled_entry(rig: &mut Rig, command: &str, tp_line: Option<i64>) -> Resolved {
    let config = rig.config();
    person_filled_entry_with(rig, config, command, tp_line)
}

/// [`person_filled_entry`], the runner booted from `config`.
fn person_filled_entry_with(
    rig: &mut Rig,
    config: RunnerConfig,
    command: &str,
    tp_line: Option<i64>,
) -> Resolved {
    use stock_host::composition::human::HUMAN_ORDER_ISSUED;

    rig.boot_with(config, day(8, 55, 0))
        .expect("the runner boots");
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    let placed_at = day(9, 5, 0);
    person_entry_tp(rig, command, tp_line, day(15, 30, 0));
    rig.reconcile(0, Vec::new(), placed_at - NS / 2);
    let report = rig.tick(placed_at);
    assert!(
        report.refused.is_none(),
        "{:?}\n{}",
        report.refused,
        explain(rig)
    );
    let issued = resolved(rig, command);
    assert_eq!(
        (issued.resolution.as_str(), issued.code.as_deref()),
        ("ISSUED", Some(HUMAN_ORDER_ISSUED)),
        "{issued:?}"
    );
    assert_eq!(
        report
            .receipt
            .as_ref()
            .expect("the tick committed")
            .admitted,
        std::slice::from_ref(&issued.cause),
        "the person's buy and nothing beside it: {report:?}"
    );
    rig.pump(placed_at + 100 * MS);
    rig.drive(
        &issued.cause,
        &mut ScriptAdapter::filling_at("F-PERSON", PERSON_LIMIT, 10),
        placed_at + 200 * MS,
    );
    assert_eq!(
        order_state(rig, &issued.cause),
        ["FILLED"],
        "the buy filled whole at the venue"
    );
    assert_eq!(
        rig.count(&format!(
            "SELECT qty_raw FROM open_positions WHERE position_id = '{}'",
            issued.position_id
        )),
        PERSON_SHARES,
        "the person's lot holds the shares"
    );
    issued
}

/// The take-profit line management watches on the lot `position_id` (§9-3); `None` for a lot
/// without one.
fn watched_line(rig: &mut Rig, position_id: &str) -> Option<Price> {
    rig.runner()
        .manage()
        .lots()
        .find(|lot| lot.position_id() == position_id)
        .unwrap_or_else(|| panic!("management holds no lot {position_id}"))
        .memory()
        .human_tp()
}

/// §9-3 (audit #5 HIGH-2, lead 6e 10-15): a person's take-profit line is watched, and its order
/// rests only while the bid is near the line — here the touch rule: this rig derives no
/// `FEATURE.atr_14`, so the person's lot opens with no entry ATR and its rest band is band 0 (T2.5
/// lead decision 1: the line itself, withdrawn one tick under; the band on an entry ATR,
/// `line − TP_ARM`, is `tests/manage.rs`'s). After the person's buy filled, the first deciding
/// tick whose usable bid is at the line — 09:06, the broker's truth half a second old and holding
/// the shares — admits one `LIMIT` `DAY` `REDUCE` of the lot's whole quantity at the line, actor
/// `HUMAN`, its id `pm:<lot>:HUMAN_TP:<ns>`. While it rests, a second `NEW_ENTRY` of the
/// instrument waits (`HUMAN_ORDER_BLOCKED`, `HUMAN_SELL_RESTING: …` naming the sell and the
/// instrument): nothing is placed, and the person's sell is not cancelled for the buy. The bid one
/// tick under the line withdraws the touch order (`HUMAN_TP_UNTOUCHED`) and the entry still waits;
/// once the venue acknowledged the cancel, the next deciding tick issues the second buy
/// (`HUMAN_ORDER_ISSUED`) as a new lot, the first lot keeping its shares and its watched line. The
/// bid back at the line sends no take-profit while that buy rests. No tick is refused.
#[test]
fn a_persons_take_profit_rests_while_the_bid_touches_its_line_and_a_second_entry_waits_for_it() {
    use stock_host::composition::human::{
        HUMAN_MANUAL, HUMAN_ORDER_BLOCKED, HUMAN_ORDER_ISSUED, lot_of_entry_intent,
    };
    use stock_host::composition::manage::is_take_profit_intent;

    const TAKING: &str = "cmd_person_taking_profit";
    const AGAIN: &str = "cmd_person_buys_again";
    // One tick of the 10-won grid under the line.
    const UNDER: i64 = PERSON_TP - 10;
    let deciding = |report: &TickReport, rig: &Rig| {
        assert!(
            report.refused.is_none(),
            "{:?}\n{}",
            report.refused,
            explain(rig)
        );
        assert!(
            !report.exits_first && !report.catching_up,
            "a deciding tick: {report:?}"
        );
    };
    // Every take-profit ever handed off, in id order.
    let take_profits = |rig: &Rig| {
        rig.strings(
            "SELECT intent_id FROM execution_intents \
             WHERE instr(intent_id, ':HUMAN_TP:') > 0 ORDER BY intent_id",
        )
    };
    // How many resolutions the second entry's handoff has.
    let resolutions = |rig: &Rig| {
        rig.count(&format!(
            "SELECT count(*) FROM human_handoff_resolutions WHERE command_id = '{AGAIN}'"
        ))
    };

    // The person's buy, taking profit at PERSON_TP, filled whole at 09:05; the bid at the line.
    let lake = lake();
    let mut rig = Rig::with_human(&lake.0);
    let bid = Rc::new(Cell::new(PERSON_TP));
    let mut config = rig.config();
    config.quotes = Box::new(MovingBook {
        bid: Rc::clone(&bid),
    });
    let issued = person_filled_entry_with(&mut rig, config, TAKING, Some(PERSON_TP));
    let lot = lot_of_entry_intent(&issued.cause).expect("an entry's lot");
    assert_eq!(
        rig.runner()
            .manage()
            .lots()
            .find(|held| held.position_id() == issued.position_id)
            .expect("the person's lot")
            .memory()
            .atr_at_entry(),
        None,
        "no entry ATR in this rig: the take-profit's band is the touch rule"
    );

    // 09:06, a deciding tick, the broker's truth half a second old and holding the shares, the bid
    // at the line: the touch order.
    let rests_at = day(9, 6, 0);
    let orders = rig.mirror();
    rig.reconcile(PERSON_SHARES, orders, rests_at - NS / 2);
    let report = rig.tick(rests_at);
    deciding(&report, &rig);
    let tp = format!("pm:{lot}:HUMAN_TP:{rests_at}");
    assert!(is_take_profit_intent(&tp), "{tp}");
    let receipt = report.receipt.as_ref().expect("the tick committed");
    assert_eq!(
        receipt.admitted,
        std::slice::from_ref(&tp),
        "the lot's take-profit and nothing else: {report:?}"
    );
    assert!(
        receipt.cancels.is_empty(),
        "nothing is cancelled: {report:?}"
    );
    assert_eq!(
        rig.strings(&format!(
            "SELECT json_extract(request_json, '$.order.side') || ' ' || \
                    json_extract(request_json, '$.order.kind') || ' ' || \
                    json_extract(request_json, '$.order.tif') || ' ' || \
                    json_extract(request_json, '$.order.qty.raw') || ' ' || \
                    json_extract(request_json, '$.order.limit_price.raw') || ' ' || \
                    json_extract(request_json, '$.plan.purpose') || ' ' || \
                    json_extract(request_json, '$.plan.intents[0].provenance.actor') \
             FROM execution_intents WHERE intent_id = '{tp}'"
        )),
        [format!(
            "SELL LIMIT DAY {PERSON_SHARES} {PERSON_TP} REDUCE HUMAN"
        )],
        "a LIMIT DAY REDUCE of the lot's whole quantity at the line, the person's"
    );

    // The venue takes it: the touch order rests.
    rig.pump(rests_at + 100 * MS);
    let mut venue = ScriptAdapter::new(vec![Ok(vec![stock_execution::OrderEvent::Ack])]);
    venue.position_revision = rig.lot_revision();
    rig.drive(&tp, &mut venue, rests_at + 200 * MS);
    assert_eq!(
        order_state(&rig, &tp),
        ["ACK"],
        "the touch order rests at the venue"
    );

    // 09:07, a deciding tick, the bid still at the line: a second NEW_ENTRY of the instrument
    // waits for the person's resting sell and cancels nothing.
    let again_at = day(9, 7, 0);
    person_entry(&rig, AGAIN, day(15, 30, 0));
    let orders = rig.mirror();
    rig.reconcile(PERSON_SHARES, orders, again_at - NS / 2);
    let report = rig.tick(again_at);
    deciding(&report, &rig);
    assert_eq!(
        resolutions(&rig),
        0,
        "not resolved while the person's sell rests: {report:?}"
    );
    let waits = rig
        .runtime()
        .human_handoff_waits()
        .expect("the waits are read");
    let wait = waits.get(AGAIN).expect("the tick states what it waits on");
    assert_eq!(wait.code, HUMAN_ORDER_BLOCKED, "{wait:?}");
    assert!(
        wait.cause.starts_with("HUMAN_SELL_RESTING: ")
            && wait.cause.contains(tp.as_str())
            && wait.cause.contains(INSTRUMENT),
        "the person's resting sell, naming it and the instrument: {wait:?}"
    );
    let receipt = report.receipt.as_ref().expect("the tick committed");
    assert!(receipt.admitted.is_empty(), "nothing is placed: {report:?}");
    assert!(
        receipt.cancels.is_empty(),
        "the person's sell is not cancelled for the buy: {report:?}"
    );
    assert!(
        cancel_reasons(&rig, &tp).is_empty(),
        "no cancel of it is asked"
    );
    assert_eq!(order_state(&rig, &tp), ["ACK"], "it still rests");

    // 09:08, a deciding tick, the bid one tick under the line: the touch order is withdrawn, and
    // the entry still waits for it to end.
    bid.set(UNDER);
    let left_at = day(9, 8, 0);
    let orders = rig.mirror();
    rig.reconcile(PERSON_SHARES, orders, left_at - NS / 2);
    let report = rig.tick(left_at);
    deciding(&report, &rig);
    let receipt = report.receipt.as_ref().expect("the tick committed");
    assert_eq!(
        receipt.cancels,
        std::slice::from_ref(&tp),
        "the touch order's cancel: {report:?}"
    );
    assert!(receipt.admitted.is_empty(), "nothing is placed: {report:?}");
    assert_eq!(
        cancel_reasons(&rig, &tp),
        ["HUMAN_TP_UNTOUCHED"],
        "asked as the bid left the line"
    );
    assert_eq!(
        resolutions(&rig),
        0,
        "not resolved while the sell's cancel is on its way: {report:?}"
    );
    let waits = rig
        .runtime()
        .human_handoff_waits()
        .expect("the waits are read");
    let wait = waits.get(AGAIN).expect("the entry still waits");
    assert!(
        wait.code == HUMAN_ORDER_BLOCKED && wait.cause.starts_with("HUMAN_SELL_RESTING: "),
        "{wait:?}"
    );

    // The venue acknowledges the cancel.
    rig.pump(left_at + 100 * MS);
    assert_eq!(order_state(&rig, &tp), ["PENDING_CANCEL"]);
    rig.drive(&tp, &mut venue, left_at + 200 * MS);
    assert_eq!(venue.cancel_calls, 1, "the venue is asked once");
    assert_eq!(order_state(&rig, &tp), ["CANCELLED"]);

    // 09:09, a deciding tick, the bid still under the line, the broker's truth half a second old:
    // the second buy goes as a new lot, while the first keeps its shares and its line.
    let issued_at = day(9, 9, 0);
    let orders = rig.mirror();
    rig.reconcile(PERSON_SHARES, orders, issued_at - NS / 2);
    let report = rig.tick(issued_at);
    deciding(&report, &rig);
    let again = resolved(&rig, AGAIN);
    assert_eq!(
        (
            again.account_id.as_str(),
            again.resolution.as_str(),
            again.code.as_deref(),
            again.resolved_at_ns
        ),
        (ACCOUNT, "ISSUED", Some(HUMAN_ORDER_ISSUED), issued_at),
        "{again:?}"
    );
    let candidate = format!("{INSTRUMENT}:{HUMAN_MANUAL}@1.0.0:CMD-{AGAIN}:DAYS:1");
    assert!(
        again.cause.starts_with(&format!("buy:{candidate}@")),
        "a buy on the second command's candidate: {again:?}"
    );
    assert_ne!(
        lot_of_entry_intent(&again.cause).as_deref(),
        Some(lot.as_str()),
        "the second buy opens a new lot"
    );
    assert_eq!(
        report
            .receipt
            .as_ref()
            .expect("the tick committed")
            .admitted,
        std::slice::from_ref(&again.cause),
        "the second buy and nothing else: {report:?}"
    );
    assert!(
        rig.runtime()
            .human_handoff_waits()
            .expect("the waits are read")
            .is_empty(),
        "the wait is gone with its resolution"
    );
    assert_eq!(
        rig.count(&format!(
            "SELECT qty_raw FROM open_positions WHERE position_id = '{}'",
            issued.position_id
        )),
        PERSON_SHARES,
        "the first lot keeps its shares"
    );
    assert_eq!(
        watched_line(&mut rig, &issued.position_id),
        Some(price(PERSON_TP)),
        "and its line, watched again"
    );

    // The venue takes the second buy. 09:10, a deciding tick, the bid back at the line, the
    // broker's truth half a second old: no take-profit beside the working buy of the pair.
    rig.pump(issued_at + 100 * MS);
    let mut resting = ScriptAdapter::new(vec![Ok(vec![stock_execution::OrderEvent::Ack])]);
    rig.drive(&again.cause, &mut resting, issued_at + 200 * MS);
    assert_eq!(
        order_state(&rig, &again.cause),
        ["ACK"],
        "the second buy rests at the venue"
    );
    bid.set(PERSON_TP);
    let resting_at = day(9, 10, 0);
    let orders = rig.mirror();
    rig.reconcile(PERSON_SHARES, orders, resting_at - NS / 2);
    let report = rig.tick(resting_at);
    deciding(&report, &rig);
    assert!(
        report
            .receipt
            .as_ref()
            .is_none_or(|receipt| !receipt.admitted.iter().any(|id| is_take_profit_intent(id))),
        "no take-profit beside a working buy: {report:?}"
    );
    assert_eq!(
        take_profits(&rig),
        [tp],
        "one take-profit was ever handed off"
    );
}

/// The person's lot `position_id` as the runtime reads it when it evaluates a command on a
/// position (`PositionControl`, `service/durable/control.rs`): its `open_positions` row.
fn person_position_control(rig: &Rig, position_id: &str) -> stock_runtime::human::PositionControl {
    use stock_runtime::human::PositionControl;
    use stock_surface::AccountId;

    rig.db("runtime.sqlite")
        .query_row(
            "SELECT account_id, instrument_id, qty_raw, qty_scale, state_revision, \
                    management_owner_strategy, entry_decision_id \
             FROM open_positions WHERE position_id = ?1",
            [position_id],
            |r| {
                Ok(PositionControl {
                    position_id: position_id.to_owned(),
                    account: AccountId::new(r.get::<_, String>(0)?).expect("account id"),
                    instrument_id: r.get(1)?,
                    quantity: Fixed::new(r.get(2)?, r.get(3)?).expect("the lot's quantity"),
                    revision: u64::try_from(r.get::<_, i64>(4)?).expect("a revision"),
                    management_owner: r.get(5)?,
                    entry_decision_id: r.get(6)?,
                })
            },
        )
        .unwrap_or_else(|error| panic!("{position_id} has no row: {error}"))
}

/// Audit #5 HIGH-2 (lead 6e 10-15): a person's `TP_LINE` on their held lot is applied by the tick
/// that reads it and resolved in that tick's commit, the lot its position. On a lot that keeps no
/// line it sets one — `APPLIED` `HUMAN_TP_MOVED`, cause `-->{line}` — and management watches it; a
/// `TP_LINE` without a line retires it — `APPLIED` `TP_RETIRED`, cause `{line}->-` — and nothing
/// is watched any more. The line above the bid, no touch order goes. No tick is refused.
#[test]
fn a_persons_tp_line_sets_and_retires_the_take_profit_line_of_their_lot() {
    use stock_host::composition::human::{HUMAN_TP_MOVED, TP_RETIRED};
    use stock_runtime::human::HumanHandoff;
    use stock_surface::{AccountId, CommandId};

    const HOLDS: &str = "cmd_person_holds_a_line";
    const SET: &str = "cmd_person_tp_set";
    const RETIRE: &str = "cmd_person_tp_retire";
    // Above the book's bid of 10 550, on the 10-won grid: watched, never touched.
    const LINE: i64 = 11_000;
    let tp_line = |rig: &Rig, command: &str, position_id: &str, line: Option<i64>| {
        person_order_command(
            rig,
            command,
            &HumanHandoff::TpLine {
                command_id: CommandId::new(command).expect("command id"),
                account: AccountId::new(ACCOUNT).expect("account id"),
                position: person_position_control(rig, position_id),
                line: line.map(fixed),
                expires_at_ns: day(15, 30, 0),
            },
        );
    };
    // A tick at `at`, the broker's truth half a second old and holding the person's shares.
    let tick = |rig: &mut Rig, at: i64| {
        let orders = rig.mirror();
        rig.reconcile(PERSON_SHARES, orders, at - NS / 2);
        let report = rig.tick(at);
        assert!(
            report.refused.is_none(),
            "{:?}\n{}",
            report.refused,
            explain(rig)
        );
    };

    // The person's buy, no line, filled whole at 09:05.
    let lake = lake();
    let mut rig = Rig::with_human(&lake.0);
    let issued = person_filled_entry(&mut rig, HOLDS, None);
    let position = issued.position_id.as_str();
    assert_eq!(
        watched_line(&mut rig, position),
        None,
        "the person named no line"
    );

    // 09:06: TP_LINE at LINE sets it.
    let set_at = day(9, 6, 0);
    tp_line(&rig, SET, position, Some(LINE));
    tick(&mut rig, set_at);
    let set = resolved(&rig, SET);
    let set_cause = format!("-->{LINE}");
    assert_eq!(
        (
            set.account_id.as_str(),
            set.position_id.as_str(),
            set.resolution.as_str(),
            set.code.as_deref(),
            set.cause.as_str(),
            set.resolved_at_ns
        ),
        (
            ACCOUNT,
            position,
            "APPLIED",
            Some(HUMAN_TP_MOVED),
            set_cause.as_str(),
            set_at
        ),
        "{set:?}"
    );
    assert_eq!(
        watched_line(&mut rig, position),
        Some(price(LINE)),
        "management watches the line"
    );

    // 09:07: TP_LINE with none retires it.
    let retire_at = day(9, 7, 0);
    tp_line(&rig, RETIRE, position, None);
    tick(&mut rig, retire_at);
    let retired = resolved(&rig, RETIRE);
    let retired_cause = format!("{LINE}->-");
    assert_eq!(
        (
            retired.account_id.as_str(),
            retired.position_id.as_str(),
            retired.resolution.as_str(),
            retired.code.as_deref(),
            retired.cause.as_str(),
            retired.resolved_at_ns
        ),
        (
            ACCOUNT,
            position,
            "APPLIED",
            Some(TP_RETIRED),
            retired_cause.as_str(),
            retire_at
        ),
        "{retired:?}"
    );
    assert_eq!(
        watched_line(&mut rig, position),
        None,
        "nothing is watched any more"
    );
    assert!(
        rig.runtime()
            .unresolved_order_handoffs()
            .expect("the handoffs are read")
            .is_empty(),
        "nothing is left to resolve"
    );
    assert_eq!(
        rig.count(
            "SELECT count(*) FROM execution_intents WHERE instr(intent_id, ':HUMAN_TP:') > 0"
        ),
        0,
        "the line above the bid: no touch order went"
    );
}

/// Gate 3 `g12a` (one position per instrument, STR-31 §2-1) pinned on a person's lot: once a
/// person's buy of [`INSTRUMENT`] filled, S04's trigger on it at 09:15:01 — the broker's truth
/// half a second old and holding the person's shares, so nothing is held for it — plans no entry
/// and admits no buy: the planner refuses the draft `SAFETY_DENY`, `INSTRUMENT_HELD`, on the S04
/// candidate's row. The person's lot keeps its shares.
#[test]
fn the_planner_buys_no_instrument_a_person_holds() {
    const HELD: &str = "cmd_person_holds";
    let lake = lake();
    let mut rig = Rig::with_human(&lake.0);
    let issued = person_filled_entry(&mut rig, HELD, None);

    // The trigger's deciding tick, the broker's one answer half a second before it: the person's
    // shares and their filled buy.
    let orders = rig.mirror();
    rig.reconcile(PERSON_SHARES, orders, day(9, 15, 0) + NS / 2);
    let report = rig.tick(trigger_at());
    assert!(
        report.refused.is_none(),
        "{:?}\n{}",
        report.refused,
        explain(&rig)
    );
    assert!(
        !report.exits_first && !report.catching_up,
        "a deciding tick: {report:?}"
    );
    assert_eq!(
        report.truth_holds, 0,
        "the broker's truth is fresh: nothing is held for it: {report:?}"
    );
    assert_eq!(report.entries, 0, "no entry is planned: {report:?}");
    assert!(
        report.receipt.as_ref().is_none_or(|receipt| !receipt
            .admitted
            .iter()
            .any(|id| id.starts_with(&format!("buy:{INSTRUMENT}:")))),
        "no buy of the instrument is admitted: {report:?}"
    );
    assert_eq!(
        rig.count(&format!(
            "SELECT count(*) FROM execution_intents WHERE intent_id = '{}'",
            shadow_entry()
        )),
        0,
        "S04's entry is never handed off"
    );
    let rows = no_trade_rows(&rig, "INSTRUMENT_HELD");
    assert!(
        rows.iter().any(|row| {
            row.contains(candidate().as_str())
                && row.contains("SAFETY_DENY")
                && row.contains(&format!("INSTRUMENT_HELD: {INSTRUMENT} is already held"))
        }),
        "the planner's refusal names the held instrument: {rows:#?}\n{}",
        explain(&rig)
    );
    assert_eq!(
        rig.count(&format!(
            "SELECT qty_raw FROM open_positions WHERE position_id = '{}'",
            issued.position_id
        )),
        PERSON_SHARES,
        "the person's lot keeps its shares"
    );
}

// ── the live link's room (`plan/impl/STAGE-BOUNDARIES.md` §9-5, 8th audit I1-A) ─────────────

/// The second Toss account the room cases plan beside [`LIVE`].
const LIVE_TWO: &str = "KR-LIVE-2";

fn live_key_of(account: &str) -> AccountKey {
    AccountKey::new(account, MarketId::Kr).expect("a live account")
}

/// The live entry of `account` of the trigger: the Shadow entry's id suffixed with it.
fn live_entry_of(account: &str) -> String {
    format!("{}#{account}", shadow_entry())
}

/// Opens the ledger of each Toss account of `live` before the boot, as the deployment opens
/// every account it declares.
fn open_live_ledgers(rig: &mut Rig, live: &[&str]) {
    for account in live {
        rig.runtime()
            .initialize_execution_account(
                &live_key_of(account),
                Money::new(OPENING, 0).unwrap(),
                time(day(8, 50, 0)),
            )
            .expect("the live ledger opens");
    }
}

/// Each Toss account of `live` admitted after the boot (`Runner::admit_live`), declared live with
/// its ON terms and read ON — the single-execd world: without the live link their frames go to
/// the rig's one execd (`DurableExecution::link_of`), which places, fills and acknowledges them.
fn admit_live_accounts(rig: &mut Rig, live: &[&str]) {
    let runtime = rig.runtime.as_mut().expect("runtime");
    let runner = rig.runner.as_mut().expect("runner");
    for account in live {
        runner
            .admit_live(
                runtime,
                RunnerLiveAccount {
                    key: live_key_of(account),
                    fees: fees(),
                    order_notional_cap: Money::new(OPENING, 0).unwrap(),
                    daily_new_risk_cap: Money::new(OPENING, 0).unwrap(),
                    venue: stock_execution::BrokerVenue::Toss,
                },
                time(day(8, 55, 0)),
            )
            .expect("the live account is admitted");
    }
    runtime.declare_live_accounts(live.iter().map(|account| (*account).to_owned()));
    runtime.declare_live_on(
        live.iter()
            .map(|account| ((*account).to_owned(), live_declared())),
    );
    runtime.read_live_approvals_from(std::sync::Arc::new(ScriptedOn(true)));
}

/// The broker's answer for `account` at `at`, before a tick: its position of `held` shares with
/// every order the venue took, and its cash — valid for a minute.
fn live_truth(rig: &mut Rig, account: &str, held: i64, at: i64) {
    let orders = rig.mirror();
    rig.reconcile_account(account, held, orders, at);
    rig.broker_cash_of(account, "TOSS", Quality::Healthy, OPENING, at);
}

/// A scripted Toss broker: every send gets `outcome`.
struct LiveBroker(stock_host::execution::BrokerSubmitOutcome);

impl stock_host::execution::BrokerAdapter for LiveBroker {
    fn venue(&self) -> stock_execution::BrokerVenue {
        stock_execution::BrokerVenue::Toss
    }

    fn admit(
        &self,
        _order: &stock_execution::OrderIntent,
        _purpose: stock_position::Purpose,
    ) -> std::result::Result<(), stock_host::execution::VenueDeny> {
        Ok(())
    }

    fn payload(
        &mut self,
        order: &stock_execution::OrderIntent,
    ) -> std::result::Result<Value, String> {
        Ok(json!({"path": "/api/v1/orders", "body": {"quantity": order.qty().raw().to_string()}}))
    }

    fn submit(
        &mut self,
        _order: &stock_execution::OrderIntent,
        _now_ns: i64,
    ) -> stock_host::execution::BrokerSubmitOutcome {
        self.0.clone()
    }

    fn cancel(
        &mut self,
        _record: &OrderRecord,
        _now_ns: i64,
    ) -> stock_host::execution::BrokerCancelOutcome {
        stock_host::execution::BrokerCancelOutcome::Answered(Vec::new())
    }
}

/// execd sends `account`'s live intent `intent` to a Toss broker that takes it (`ACK`), under the
/// account's ON, the venue's account at the lots' `revision` (check 12); the frames settle.
fn drive_live(rig: &mut Rig, account: &str, intent: &str, revision: u64, at: i64) {
    let approval =
        stock_execution::ApprovalEvidence::new(true, true, Some("owner")).for_account(account);
    let mut broker = LiveBroker(stock_host::execution::BrokerSubmitOutcome::Accepted {
        broker_order_id: stock_position::OrderId::new(format!("toss-{intent}")).unwrap(),
        msg_cd: String::new(),
        broker_org_no: None,
    });
    let mut view = ScriptAdapter::new(vec![Err("a live order is never simulated".into())]);
    view.position_revision = revision;
    rig.execd()
        .drive_live_execution(
            intent,
            &mut view,
            &mut broker,
            &approval,
            time(at),
            CrashPoint::None,
        )
        .expect("driven");
    rig.pump(at);
}

/// The Toss venue's notice that `intent` filled `shares` at `price_raw`; the frames settle.
fn live_fill(rig: &mut Rig, intent: &str, fill: &str, shares: i64, price_raw: i64, at: i64) {
    rig.execd()
        .intake_execution(
            &format!("toss-notice-{fill}"),
            intent,
            stock_execution::OrderEvent::Fill {
                fill_id: FillId::new(format!("toss:{fill}")).unwrap(),
                qty: qty(shares),
                price: price(price_raw),
                fee: Money::new(10, 0).unwrap(),
            },
            time(at),
            CrashPoint::None,
        )
        .expect("the live fill");
    rig.pump(at);
}

/// 8th audit I1-A: the live link's outbox has room for one frame — 63 of its 64 unacknowledged,
/// the live execd absent — and the print below the stop breaches two live lots and the Shadow
/// lot. The tick commits: the first live lot's protective sell takes the last frame, the second's
/// is held `LIVE_OUTBOX_FULL` — its breach arming the protection deadline, the deadline's own sell
/// escalated once — and the Shadow lot's exit goes out in the same tick on the primary link. No
/// live frame past the room reaches the commit, so its backpressure check refuses nothing. The
/// room the runner last stated to management is the one the commit left, none: management's exit
/// (`pm:<lot>#<account>:<cause>:<ns>`, no account suffix at its end) is counted on its live
/// account's link (`Runner::rooms`).
///
/// The rig has one execd: the entries are placed and filled through it before the live link opens
/// (`DurableExecution::link_of`), and the 63 frames are a person's lapsed `NEW_ENTRY`s of a live
/// account that the runtime hands to the live link (`pump_human`) and no execd acknowledges.
#[test]
fn a_live_link_with_room_for_one_frame_holds_the_second_live_sell_and_the_tick_commits() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    open_live_ledgers(&mut rig, &[LIVE, LIVE_TWO]);
    rig.boot(day(8, 55, 0));
    admit_live_accounts(&mut rig, &[LIVE, LIVE_TWO]);
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    let before = day(9, 15, 0) + NS / 2;
    rig.reconcile(0, Vec::new(), before);
    for account in [LIVE, LIVE_TWO] {
        live_truth(&mut rig, account, 0, before);
    }
    let trigger = rig.tick(trigger_at());
    let admitted = &trigger
        .receipt
        .as_ref()
        .expect("the trigger committed")
        .admitted;
    for entry in [shadow_entry(), live_entry_of(LIVE), live_entry_of(LIVE_TWO)] {
        assert!(
            admitted.contains(&entry),
            "{entry}: {admitted:?}\n{}",
            explain(&rig)
        );
    }
    rig.pump(trigger_at() + 100 * MS);
    for (account, at) in [
        (LIVE, trigger_at() + 200 * MS),
        (LIVE_TWO, trigger_at() + 400 * MS),
    ] {
        let entry = live_entry_of(account);
        drive_live(&mut rig, account, &entry, 0, at);
        live_fill(
            &mut rig,
            &entry,
            &format!("F-IN-{account}"),
            SHARES,
            10_560,
            at + 100 * MS,
        );
    }
    rig.drive(
        &shadow_entry(),
        &mut ScriptAdapter::filling_at("F-IN", 10_560, 10),
        trigger_at() + 600 * MS,
    );
    rig.tick(day(9, 15, 2));
    assert_eq!(rig.entry(), Some(EntryState::Active));
    for account in [LIVE, LIVE_TWO] {
        let held: Vec<i64> = rig
            .runner()
            .manage()
            .lots()
            .filter(|each| each.account().account_id() == account)
            .map(|each| each.state().qty().raw())
            .collect();
        assert_eq!(held, [SHARES], "{account}'s lot holds its fill");
    }

    // The live link opens; 63 frames go out on it that no execd acknowledges.
    let opened_at = day(9, 16, 0);
    rig.runtime()
        .enable_live_link(time(opened_at))
        .expect("the live link opens");
    for n in 0..63 {
        person_entry_on(&rig, LIVE, &format!("cmd_lapsed_{n:02}"), day(9, 0, 0));
    }
    for step in 1..=8 {
        rig.runtime()
            .tick(time(opened_at + step * MS), Vec::new(), false)
            .expect("the runtime hands the person's orders on");
    }
    assert_eq!(
        rig.runtime().live_outbox_room().expect("the live room"),
        Some(1),
        "63 of the 64 frames unacknowledged"
    );

    // The breach: one live sell, one held, the Shadow exit — and the tick commits.
    let breach = rig.tick(day(9, 20, 1));
    assert!(
        breach.refused.is_none(),
        "the tick commits: {:?}",
        breach.refused
    );
    let receipt = breach.receipt.as_ref().expect("the breach committed");
    let lot = stock_host::composition::plan::entry_lot_id(&candidate(), trigger_at());
    let exits = |suffix: &str| {
        let prefix = format!("pm:{lot}{suffix}:");
        receipt
            .admitted
            .iter()
            .filter(|id| id.starts_with(&prefix))
            .count()
    };
    assert_eq!(
        (
            exits(""),
            exits(&format!("#{LIVE}")),
            exits(&format!("#{LIVE_TWO}"))
        ),
        (1, 1, 0),
        "the Shadow lot's exit and the first live lot's, none past the live room: {:?}",
        receipt.admitted
    );
    assert_eq!(receipt.admitted.len(), 2, "{:?}", receipt.admitted);
    assert!(
        breach
            .escalations
            .iter()
            .all(|escalation| escalation.reason != HoldReason::LiveOutboxFull),
        "the breach's own hold is a plain one: {:?}",
        breach.escalations
    );
    assert_eq!(
        rig.count("SELECT count(*) FROM manage_hold_record WHERE reason = 'LIVE_OUTBOX_FULL'"),
        1,
        "the second live lot's sell is held once"
    );
    let held = rig
        .runner()
        .manage()
        .lots()
        .find(|each| each.account().account_id() == LIVE_TWO)
        .map(|each| each.position_id().to_owned())
        .expect("the second live lot");
    assert!(
        rig.runner()
            .manage()
            .lot(&held)
            .and_then(|each| each.state().protection_due_ns())
            .is_some(),
        "the held breach arms the protection deadline"
    );
    assert_eq!(
        rig.runtime().live_outbox_room().expect("the live room"),
        Some(0),
        "the first live lot's sell took the last frame"
    );
    assert_eq!(
        rig.runner().manage().live_room().map(|room| room.frames),
        Some(0),
        "the room last stated to management: the live exit counted on its account's link"
    );

    // The deadline: the held lot's own sell is held too, and escalated once.
    let deadline = rig.tick(day(9, 20, 3));
    assert!(deadline.refused.is_none(), "{:?}", deadline.refused);
    let escalated: Vec<_> = deadline
        .escalations
        .iter()
        .filter(|escalation| escalation.reason == HoldReason::LiveOutboxFull)
        .collect();
    let [escalation] = escalated.as_slice() else {
        panic!(
            "one LIVE_OUTBOX_FULL escalation: {:?}",
            deadline.escalations
        );
    };
    assert_eq!(escalation.position_id, held);
    assert_eq!(
        escalation.cause,
        stock_host::composition::manage::Cause::ProtectionDeadline
    );
    assert!(
        escalation.detail.contains("protection deadline passed")
            && escalation.detail.contains("takes 0 more frame(s)"),
        "{escalation:?}"
    );
    let after = rig.tick(day(9, 20, 4));
    assert!(
        after
            .escalations
            .iter()
            .all(|escalation| escalation.reason != HoldReason::LiveOutboxFull),
        "escalated once: {:?}",
        after.escalations
    );
}

/// 8th audit I1-A (`Runner::rooms`): a cancel management sends for a live lot is counted on that
/// lot's account's link — its id, `pm:<lot>#<account>:HUMAN_TP:<ns>`, ends in no account suffix,
/// which the earlier suffix test missed, so the live room it left was over-stated by one. A
/// person's `LIMIT` buy on the live account with a take-profit line, placed and filled at 09:05;
/// at 09:06 the bid at the line sends the touch order, which the venue acknowledges — all through
/// the rig's one execd before the live link opens (`DurableExecution::link_of`). The live link
/// then opens, its outbox empty. At 09:08 the bid a tick under the line withdraws the touch
/// order: the cancel travels the live link (63 of 64 frames left), and the room the runner states
/// to management after its step is the same 63.
#[test]
fn a_management_cancel_of_a_live_lot_is_counted_on_the_live_link() {
    use stock_host::composition::human::{HUMAN_ORDER_ISSUED, lot_of_entry_intent};

    const TAKING: &str = "cmd_live_person_taking_profit";
    let lake = lake();
    let mut rig = Rig::with_human(&lake.0);
    let bid = Rc::new(Cell::new(PERSON_TP));
    let mut config = rig.config();
    config.quotes = Box::new(MovingBook {
        bid: Rc::clone(&bid),
    });
    open_live_ledgers(&mut rig, &[LIVE]);
    rig.boot_with(config, day(8, 55, 0))
        .expect("the runner boots");
    admit_live_accounts(&mut rig, &[LIVE]);
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }

    // 09:05: the person's buy, taking profit at the line, issued and filled whole.
    let placed_at = day(9, 5, 0);
    person_entry_tp_on(&rig, LIVE, TAKING, Some(PERSON_TP), day(15, 30, 0));
    live_truth(&mut rig, LIVE, 0, placed_at - NS / 2);
    let report = rig.tick(placed_at);
    let issued = resolved(&rig, TAKING);
    assert_eq!(
        (issued.resolution.as_str(), issued.code.as_deref()),
        ("ISSUED", Some(HUMAN_ORDER_ISSUED)),
        "{issued:?}\n{report:?}"
    );
    rig.pump(placed_at + 100 * MS);
    drive_live(&mut rig, LIVE, &issued.cause, 0, placed_at + 200 * MS);
    live_fill(
        &mut rig,
        &issued.cause,
        "F-PERSON-LIVE",
        PERSON_SHARES,
        PERSON_LIMIT,
        placed_at + 300 * MS,
    );
    assert_eq!(order_state(&rig, &issued.cause), ["FILLED"]);

    // 09:06: the bid at the line — the touch order, acknowledged at the venue.
    let rests_at = day(9, 6, 0);
    live_truth(&mut rig, LIVE, PERSON_SHARES, rests_at - NS / 2);
    let report = rig.tick(rests_at);
    let lot = lot_of_entry_intent(&issued.cause).expect("an entry's lot");
    let tp = format!("pm:{lot}:HUMAN_TP:{rests_at}");
    assert_eq!(
        report
            .receipt
            .as_ref()
            .expect("the tick committed")
            .admitted,
        std::slice::from_ref(&tp),
        "{report:?}"
    );
    rig.pump(rests_at + 100 * MS);
    let revision = rig.lot_revision();
    drive_live(&mut rig, LIVE, &tp, revision, rests_at + 200 * MS);
    assert_eq!(order_state(&rig, &tp), ["ACK"], "the touch order rests");

    // The live link opens, its outbox empty.
    rig.runtime()
        .enable_live_link(time(rests_at + 300 * MS))
        .expect("the live link opens");
    assert_eq!(
        rig.runtime().live_outbox_room().expect("the live room"),
        Some(64)
    );

    // 09:08: the bid a tick under the line withdraws the touch order on the live link.
    bid.set(PERSON_TP - 10);
    let left_at = day(9, 8, 0);
    live_truth(&mut rig, LIVE, PERSON_SHARES, left_at - NS / 2);
    let report = rig.tick(left_at);
    assert!(report.refused.is_none(), "{:?}", report.refused);
    assert!(
        !report.exits_first && !report.catching_up,
        "a deciding tick: {report:?}"
    );
    assert_eq!(
        report.receipt.as_ref().expect("the tick committed").cancels,
        std::slice::from_ref(&tp),
        "the touch order's cancel: {report:?}"
    );
    assert_eq!(
        rig.runtime().live_outbox_room().expect("the live room"),
        Some(63),
        "the cancel travels the live link"
    );
    assert_eq!(
        rig.runner().manage().live_room().map(|room| room.frames),
        Some(63),
        "the room stated after management's step counts the cancel on the lot's live account"
    );
}
