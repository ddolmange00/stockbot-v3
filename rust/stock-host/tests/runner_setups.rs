//! End to end: STR-31 setup packages through the Shadow runner
//! (`composition::runner`, `plan/impl/STR-31-setups.md` §7 "End-to-end", WP-D)
//! — the production path of `tests/runner.rs` (lake partitions replayed as
//! the market, the daily feed and its backfill, the durable seam's two
//! services, a scripted venue), with `S03S_SWING_PULLBACK_BUY@1.0.0` as the
//! repository ships it and the repository's capital priority table pinned
//! (`Derivations::setup_priority`), and no S04 in the active set.
//!
//! The setup kernel's own lines are not what these tests rest on (a revision
//! of its definitions, rule `.4`, may move them): the discovery signal and
//! the scenario — `E`, `X`, `H` chosen here — are the S-4b producers'
//! injected lines ([`JsonlDecisionInputs`]), and `STRUCTURE.SETUPS` is a
//! provider route's fact, whose presence and freshness the scan reads
//! (`scan.rs` step 6) while the entry kernels read `E`, `X` and `H` from the
//! scenario. Every test leaves what it checked in the two state files and the
//! runner's books, and asserts on those.
//!
//! The fixture (KRW, scale 0, the 10-won grid of 5,000–20,000):
//!
//! | figure | value |
//! |---|---|
//! | pair | `C4_SUPPORT_ZONE` on T4, a ladder pair (contract §4 "Ladders") |
//! | scenario | `E` 9,900 · `X` 9,500 · `H` 9,300 (width 600 / 9,900 = 6.1 % ≤ 8 %) |
//! | ladder | 9,900 · ⌊(9,900 + 9,500)/2⌋ = 9,700 · ⌊9,500 + 400/4⌋ = 9,600, equal shares |
//! | T4 band | a completed `M15` close in (9,500 × 0.995, 9,900 × 1.01] = (9,452.5, 9,999] |
//! | history | `M15` closes 10,000 up to 08:45 — outside the band, so the scenario tick fires nothing |

#[path = "support/world.rs"]
mod world;

#[path = "support/kr_status.rs"]
mod kr_status;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use chrono::{Datelike, Days, FixedOffset, NaiveDate, TimeZone, Weekday};
use rusqlite::Connection;
use serde_json::{Value, json};
use stock_data::calendar::MarketCalendar;
use stock_data::cost::KrCostModel;
use stock_data::resample::session_interval;
use stock_data::screen::setups::{Timing, fact_id};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::CandidateId;
use stock_domain::entry::EntryState;
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty};
use stock_domain::quality::Quality;
use stock_domain::scenario::Horizon;
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterId};
use stock_domain::time::Clock as Freshness;
use stock_execution::{
    AccountKey, FeeSchedule, OrderEvent, OrderIntent, OrderRecord, PreflightQuote,
};
use stock_host::composition::derive::{
    SESSION_ACTIVITY, SETUP_BUCKET_READY, SETUP_DETECTED_AT_NS, SETUP_ENTRY, SETUP_FIRED,
    SETUP_INVALIDATION, SETUP_PROXIMITY_OK, SETUPS, SETUPS_AS_OF, SETUPS_JUDGED, setup_key,
};
use stock_host::composition::gate_preview::{GatePreview, PREVIEW_EVERY_NS, PreviewOutcome};
use stock_host::composition::runner::{
    DailyBackfill, DailyFeed, Derivations, JsonlDecisionInputs, LakeFeed, NamedSource, PinnedBoot,
    QuoteSource, Runner, RunnerAccount, RunnerConfig, TickBudget, TickReport, TrialProvenance,
};
use stock_host::composition::setup_priority::SetupPriorityTable;
use stock_host::composition::vi::ViState;
use stock_host::composition::{
    Admitted, BarStore, BootDocument, CalendarInput, IngestClock, KrCalendarInput, MarketSource,
    RuntimeInput, SourceError, SourceProvenance, session_revision,
};
use stock_host::execution::{
    CrashPoint, ExecutionAdapter, IntentHandoff, ObservationScope, ObservedFill, ObservedOrder,
    PreflightInput, ReconcileObservation,
};
use stock_host::packages::{self, Member};
use stock_host::service::{Clock, HostError, HostService, Result as HostResult, Time};
use stock_position::{FillId, RungStatus};
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::no_trade::NoTradeReason;
use stock_strategy::registry::capability::CapabilityId;
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter, SOURCE_ID};
use world::{ScriptAdapter, Temp, clock_policy, synchronized};

// ── the fixture ─────────────────────────────────────────────────────────────

const NS: i64 = 1_000_000_000;
const MS: i64 = 1_000_000;
const MICRO: i64 = 1_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

const S03S: &str = "S03S_SWING_PULLBACK_BUY";
const VERSION: &str = "1.0.0";
const INSTRUMENT: &str = "KRX:005930";
const OTHER: &str = "KRX:000660";
const ACCOUNT: &str = "KR-RUNNER-1";
const OPENING: i64 = 10_000_000;
const RELEASE: &str = "release-runner-setups";

/// The day's and the next day's S1 partitions, and the month's daily one.
const PARTITION: &str = "market=KR/tf=S1/date=2026-09-22/bucket=00";
const NEXT_PARTITION: &str = "market=KR/tf=S1/date=2026-09-23/bucket=00";
const DAILY: &str = "market=KR/tf=D1/period=2026-09";

/// The C4 scenario's lines (module doc).
const ENTRY: i64 = 9_900;
const FLOOR: i64 = 9_500;
const STOP: i64 = 9_300;
const LEG2: i64 = 9_700;
const LEG3: i64 = 9_600;
/// A completed `M15` close inside the T4 band.
const IN_BAND: i64 = 9_950;

/// The tick's input budget.
const BUDGET: usize = 512;
/// `W1` and `M15` history bars a boot and the tape deliver.
const WARMUP: usize = 200;
/// `D1` history bars before September: past S03S's 260-bar warmup with the
/// month's sessions on top.
const D1_HISTORY: usize = 300;
const DAILY_VOLUME: i64 = 1_000_000;
const PRINT_VOLUME: i64 = 100;

/// Route, capability, provider, freshness and freshness clock of every
/// binding. `M15` is aged on the engine clock (the history the tape delivers
/// at the open counts as observed then); `kr-setups` is a provider's
/// `STRUCTURE.SETUPS` (module doc) — the host derives none here.
const ROUTES: [(&str, &str, &str, i64, Freshness); 6] = [
    ("kr-s1", "OHLCV.S1", "KIS_WS", 5 * MINUTE, Freshness::Event),
    (
        "kr-m15",
        "OHLCV.M15",
        "KIS_WS",
        30 * MINUTE,
        Freshness::Engine,
    ),
    ("kr-d1", "OHLCV.D1", "KIS_WS", 5 * DAY, Freshness::Event),
    ("kr-w1", "OHLCV.W1", "KIS_WS", 21 * DAY, Freshness::Event),
    ("kr-setups", SETUPS, "SETUP_MAP", 5 * DAY, Freshness::Event),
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

/// 2026-09-23 (the next session) at `h:m:s` KST.
fn next_day(h: u32, m: u32, s: u32) -> i64 {
    kst(date("2026-09-23"), h, m, s)
}

/// One frame for every instant: unix ns, and a monotonic clock that started
/// on 2026-09-20.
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

/// The C4 pair's scope (`DiscoveryRule::scope_of`).
const SCOPE: &str = "D1_SETUP_C4_SUPPORT_ZONE_T4";

fn candidate() -> CandidateId {
    CandidateId::new(INSTRUMENT, S03S, VERSION, SCOPE, Horizon::Days, 1).expect("candidate id")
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
    for provider in ["KIS_WS", "SETUP_MAP"] {
        budgets.insert(provider.to_string(), budget.clone());
        rows.insert(provider.to_string(), row.clone());
    }
    let registry = json!({"route": routes, "budget": budgets});
    let profile = json!({"provider": rows});
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-runner-setups-v1".into(),
            start: date("2022-01-01"),
            end: date("2026-12-31"),
            open_days: open_days(),
        },
        us_revision: "nyse-runner-setups-v1".into(),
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

/// One `S1` print of `INSTRUMENT` at `ts`, knowable and received a second
/// later.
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

/// The day's prints: one before each decision, and `extra`.
fn today(extra: &[BarRow]) -> Vec<BarRow> {
    let mut prints = vec![
        print(day(9, 0, 59), 10_000),
        print(day(9, 1, 59), 10_000),
        print(day(9, 15, 0), IN_BAND),
    ];
    prints.extend_from_slice(extra);
    prints.sort_by_key(|row| row.ts_ns);
    prints
}

/// The next session's prints: one at the open and one with its trigger.
fn tomorrow() -> Vec<BarRow> {
    vec![
        print(next_day(9, 0, 59), 10_000),
        print(next_day(9, 15, 0), IN_BAND),
    ]
}

/// The exchange's daily bar of `session`, labelled at the regular open and
/// received at 16:05.
fn daily_row(session: NaiveDate, close: i64) -> BarRow {
    let received = kst(session, 16, 5, 0);
    BarRow {
        instrument_id: INSTRUMENT.to_string(),
        market: "KR".to_string(),
        ts_ns: kst(session, 9, 0, 0),
        open: 10_000,
        high: 10_050,
        low: 9_900,
        close,
        price_scale: 0,
        volume: DAILY_VOLUME,
        turnover: Some(close * DAILY_VOLUME),
        pit_available_at_ns: received,
        quality: "HEALTHY".to_string(),
        source_id: "krx_openapi".to_string(),
        revision: 0,
        ingested_at_ns: Some(received + NS),
    }
}

/// September's sessions before the fixture day, and the fixture day's own
/// bar (received after its close): the daily feed's month.
fn september() -> Vec<BarRow> {
    let mut rows: Vec<BarRow> = open_days()
        .range(date("2026-09-01")..date("2026-09-22"))
        .map(|session| daily_row(*session, 10_000))
        .collect();
    rows.push(daily_row(date("2026-09-22"), IN_BAND));
    rows
}

/// A lake holding the day's prints (with `extra`), the next session's and
/// the month's daily bars.
fn lake_with(extra: &[BarRow]) -> Temp {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "runner-setups");
    for (partition, rows) in [
        (PARTITION, today(extra)),
        (NEXT_PARTITION, tomorrow()),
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

fn universe() -> BTreeSet<String> {
    [INSTRUMENT, OTHER]
        .into_iter()
        .map(str::to_string)
        .collect()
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

fn values(pairs: &[(&str, i64)]) -> BTreeMap<String, Fixed> {
    pairs
        .iter()
        .map(|(name, raw)| ((*name).to_string(), fixed(*raw)))
        .collect()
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

/// The daily history a boot warms the store with: `D1_HISTORY` `D1` bars
/// before September and `WARMUP` `W1` bars before its first week, every
/// close 10,000 (no `X` break: 10,000 ≥ 9,500 × 0.995).
struct History {
    until: Rc<RefCell<Vec<i64>>>,
}

impl DailyBackfill for History {
    fn backfill(&mut self, bars: &mut BarStore, until_ns: i64) -> HostResult<usize> {
        self.until.borrow_mut().push(until_ns);
        let calendar = bars.calendar(MarketId::Kr).expect("the KR calendar");
        let mut lanes = Vec::new();
        for (timeframe, capability, before, count) in [
            (Timeframe::D1, "OHLCV.D1", "2026-09-01", D1_HISTORY),
            (Timeframe::W1, "OHLCV.W1", "2026-08-31", WARMUP),
        ] {
            for end in history_ends(calendar, timeframe, before, count) {
                lanes.push((
                    CapabilityId(capability.into()),
                    fact(
                        capability,
                        "KIS_WS",
                        (end, end, end),
                        bar(10_000, 10_050, 9_950, 10_000, DAILY_VOLUME),
                    ),
                ));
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

/// The provider's setups fact, occurred at `occurred` and delivered at
/// `ingested`: the day judged, naming the C4 pair with the scenario's own
/// lines (module doc — the scan reads its presence and freshness).
fn setups(occurred: i64, ingested: i64) -> NormalizedFact {
    let mut setups = fact(
        "kr-setups",
        "SETUP_MAP",
        (occurred, occurred, ingested),
        BTreeMap::new(),
    );
    setups.flags.insert(SETUPS_JUDGED.to_string(), true);
    setups
        .values
        .insert(SETUPS_AS_OF.to_string(), fixed(20_260_921));
    let id = fact_id("C4_SUPPORT_ZONE", Timing::LimitAtLine);
    let key = |field: &str| setup_key(&id, field);
    setups.values.insert(key(SETUP_ENTRY), fixed(ENTRY));
    setups.values.insert(key(SETUP_INVALIDATION), fixed(FLOOR));
    setups
        .values
        .insert(key(SETUP_DETECTED_AT_NS), fixed(occurred));
    setups.flags.insert(key(SETUP_FIRED), false);
    setups.flags.insert(key(SETUP_BUCKET_READY), true);
    setups.flags.insert(key(SETUP_PROXIMITY_OK), true);
    setups
}

/// What no lake partition carries: from the open, two setups facts (the
/// first fact of a route is not served) and `WARMUP + 1` `M15` history bars
/// up to 08:45, every close 10,000; the `M15` bar of 09:00–09:15 closing in
/// the T4 band; and for the next session the setups fact republished after
/// the close and its own 09:00–09:15 bar in the band.
fn tape_facts() -> Vec<NormalizedFact> {
    let mut facts = Vec::new();
    let mut at = day(9, 0, 0);
    let judged = kst(date("2026-09-21"), 15, 30, 0);
    // Two facts a microsecond apart (one fact twice would be one fact).
    for offset in [MICRO, 0] {
        at += MICRO;
        facts.push(setups(judged - offset, at));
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
        bar(10_000, 10_010, 9_880, IN_BAND, 5_000),
    ));
    let republished = day(15, 45, 0);
    facts.push(setups(day(15, 30, 0), republished));
    // The next morning the route serves again only after two clean facts
    // (its freshness lapsed overnight): the pre-open bar to 08:45, outside
    // the band, then the 09:00–09:15 bar in it.
    let end = next_day(8, 45, 0);
    facts.push(fact(
        "kr-m15",
        "KIS_WS",
        (end, end, next_day(9, 0, 0) + MICRO),
        bar(10_000, 10_050, 9_950, 10_000, 1_000),
    ));
    let end = next_day(9, 15, 0);
    facts.push(fact(
        "kr-m15",
        "KIS_WS",
        (end, end, end + NS),
        bar(10_000, 10_010, 9_880, IN_BAND, 5_000),
    ));
    facts
}

/// The tape as a market source: each fact due at its ingest instant.
struct Tape {
    facts: VecDeque<NormalizedFact>,
    rows: usize,
}

impl Tape {
    fn new() -> Tape {
        let facts: VecDeque<NormalizedFact> = tape_facts().into();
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
            partition: "runner-setups".into(),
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

/// A 10-won book under the band, as of every instant asked.
struct Book;

impl QuoteSource for Book {
    fn vi(&mut self, _market: MarketId, _instrument: &str, _at_ns: i64) -> ViState {
        ViState::Clear {
            last_active_ns: None,
        }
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
            price(IN_BAND - 10),
            price(IN_BAND),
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

/// The S-4b producers' part, as injected lines: the C4 pair's discovery
/// signal at 09:01 and its scenario at 09:02 — `E`, `X`, `H` of the module
/// doc, no target (S03S declares none), five sessions to live.
fn decisions() -> String {
    let lines = [
        json!({"due_ns": day(9, 1, 0), "signal": {
            "strategy_id": S03S, "instrument_id": INSTRUMENT, "structural_scope": SCOPE,
            "horizon": "DAYS", "at": pit(day(9, 1, 0))}}),
        json!({"due_ns": day(9, 2, 0), "scenario": {
            "candidate_id": candidate().as_str(), "scenario_id": "scn-005930-c4",
            "entry_price": {"raw": ENTRY, "scale": 0},
            "stop_price": {"raw": STOP, "scale": 0},
            "target_price": null,
            "structure_floor": {"raw": FLOOR, "scale": 0},
            "expiry_at_ns": kst(date("2026-09-29"), 15, 30, 0),
            "at": pit(day(9, 2, 0))}}),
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

/// The venue's quote tolerance.
const QUOTE_MAX_AGE: i64 = 5 * NS;

fn trial() -> TrialProvenance {
    TrialProvenance {
        universe_snapshot: "universe-runner-setups".into(),
        corporate_action_revision: "ca-runner-setups".into(),
        execution_model_version: "realistic_fill.v3".into(),
        preregistered_change_axis: "NONE".into(),
    }
}

/// The repository's capital priority table (`strategies/capital`), pinned.
fn priority_table() -> SetupPriorityTable {
    SetupPriorityTable::parse(include_bytes!(
        "../../../strategies/capital/setup_priority.v1.json"
    ))
    .expect("the repository's table")
}

/// The `acc_inputs.v1` KR snapshot (the A11 gate's DART list) of `as_of`,
/// produced that evening at 19:40, with no filing, written under `dir`. A
/// host refuses a file it finds before its `produced_at_ns`, so a test
/// writes each one once its evening has passed.
fn dart_snapshot(dir: &Path, as_of: &str) {
    let produced = kst(date(as_of), 19, 40, 0);
    let feed = json!({
        "status": "PRESENT", "quality": "HEALTHY",
        "complete_from": "2026-06-01", "complete_through": as_of,
        "records": [],
    });
    let mut instruments = serde_json::Map::new();
    for instrument in [INSTRUMENT, OTHER] {
        instruments.insert(
            instrument.to_owned(),
            json!({ "disclosures": feed.clone() }),
        );
    }
    let snapshot = json!({
        "schema": "acc_inputs.v1", "market": "KR", "as_of_date": as_of,
        "as_of_ns": kst(date(as_of), 15, 30, 0), "produced_at_ns": produced,
        "producer": {"job": "runner-setups", "version": "1"}, "sources": [],
        "instruments": instruments,
    });
    let folder = dir.join("KR");
    std::fs::create_dir_all(&folder).expect("acc_inputs folder");
    std::fs::write(
        folder.join(format!("{as_of}.{produced}.acc_inputs.v1.json")),
        serde_json::to_vec(&snapshot).expect("snapshot bytes"),
    )
    .expect("the snapshot is written");
}

/// The acc_inputs directory as the fixture day finds it: the list of
/// 2026-09-21.
fn acc_inputs(dir: &Path) -> PathBuf {
    dart_snapshot(dir, "2026-09-21");
    dir.to_path_buf()
}

/// The two sessions' configuration: both days' prints, the daily feed, the
/// tape, the injected lines, the book, the pinned priority table.
fn config(lake: &Path, until: &Rc<RefCell<Vec<i64>>>) -> RunnerConfig {
    let (analysis, features) = kr_status::kr_universe(
        lake,
        &[INSTRUMENT, OTHER],
        date("2026-09-01"),
        &[date("2026-09-21"), date("2026-09-22"), date("2026-09-23")],
    );
    let s1 = |partition: &str| LakeFeed {
        partition: partition.into(),
        route: "kr-s1".into(),
        provider: provider("KIS_WS"),
        ingest: IngestClock::Row,
    };
    RunnerConfig {
        boot: pinned_boot(),
        accounts: vec![RunnerAccount {
            key: account(),
            fees: fees(),
        }],
        quote_max_age_ns: QUOTE_MAX_AGE,
        lake_root: Some(lake.to_path_buf()),
        feeds: vec![s1(PARTITION), s1(NEXT_PARTITION)],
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
            acc_inputs: Some(acc_inputs(&lake.join("acc_inputs"))),
            analysis_lake: Some(analysis),
            features_lake: Some(features),
            regime_basis: None,
            setup_priority: Some(priority_table()),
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

// ── the venue ───────────────────────────────────────────────────────────────

/// A venue that acknowledges the order and lets it rest; at `close_ns` its
/// `DAY` life ends — whatever still works is cancelled, as the Shadow venue
/// states a `DAY` order's end (`CancelRequested`, then `CancelAck` of the
/// remainder).
struct Resting {
    script: ScriptAdapter,
    close_ns: i64,
}

impl Resting {
    fn until(close_ns: i64) -> Resting {
        Resting {
            script: ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]),
            close_ns,
        }
    }
}

impl ExecutionAdapter for Resting {
    fn preflight(
        &mut self,
        handoff: &IntentHandoff,
        now_ns: i64,
    ) -> Result<PreflightInput, String> {
        self.script.preflight(handoff, now_ns)
    }

    fn build_payload(&mut self, order: &OrderIntent) -> Result<Value, String> {
        self.script.build_payload(order)
    }

    fn simulate(&mut self, order: &OrderRecord) -> Result<Vec<OrderEvent>, String> {
        self.script.simulate(order)
    }

    fn cancel(&mut self, order: &OrderRecord) -> Result<Vec<OrderEvent>, String> {
        self.script.cancel(order)
    }

    fn progress(&mut self, order: &OrderRecord, now_ns: i64) -> Result<Vec<OrderEvent>, String> {
        if now_ns < self.close_ns {
            return Ok(Vec::new());
        }
        Ok(vec![
            OrderEvent::CancelRequested,
            OrderEvent::CancelAck {
                cancelled_qty: order.remaining(),
            },
        ])
    }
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

/// A lease no scripted jump of this file outlives.
fn lease() -> LeasePolicy {
    LeasePolicy::new(30 * DAY, 12 * HOUR, 5_000).expect("lease")
}

/// S03S as the repository ships it.
fn s03s_source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../strategies/packages/S03S_SWING_PULLBACK_BUY/1.0.0/strategy.toml")
}

/// A state directory whose runtime has S03S deployed — and no S04 — both
/// services open and connected, the account opened with 10,000,000 won.
/// Field order is drop order: the runner and the services go before the
/// directory.
struct Rig {
    runner: Option<Runner>,
    runtime: Option<HostService>,
    execd: Option<HostService>,
    clock: Script,
    lake: PathBuf,
    backfilled: Rc<RefCell<Vec<i64>>>,
    dir: Temp,
}

impl Rig {
    fn new(lake: &Path) -> Rig {
        let dir = Temp::new();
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
        packages::register(
            &dir.0,
            &[s03s_source()],
            &At(day(8, 40, 0)),
            "runner-setups",
        )
        .expect("S03S registers");
        packages::activate(
            &dir.0,
            &[Member::parse(&format!("{S03S}@{VERSION}")).expect("member")],
            0,
            &At(day(8, 41, 0)),
            "runner-setups",
        )
        .expect("S03S activates");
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
            dir,
        };
        rig.open_runtime(now);
        rig.runtime()
            .initialize_execution_account(
                &account(),
                stock_domain::numeric::Money::new(OPENING, 0).unwrap(),
                now,
            )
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

    fn boot(&mut self, at: i64) {
        let config = config(&self.lake, &self.backfilled);
        let runtime = self.runtime.as_mut().expect("runtime");
        self.runner = Some(Runner::boot(runtime, config, time(at)).expect("the runner boots"));
    }

    /// One tick of the full budget; a producer's refusal fails the test.
    fn tick(&mut self, at: i64) -> TickReport {
        self.clock.0 = time(at);
        let runtime = self.runtime.as_mut().expect("runtime");
        let runner = self.runner.as_mut().expect("runner");
        let report = runner
            .tick(runtime, &mut self.clock, TickBudget { inputs: BUDGET })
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

    /// The broker's position and orders, handed to the runtime.
    fn reconcile(&mut self, held: i64, orders: Vec<ObservedOrder>, at: i64) {
        let observation = ReconcileObservation {
            observation_id: format!("obs-{at}"),
            account_id: ACCOUNT.to_string(),
            instrument_id: stock_domain::instrument::InstrumentId::new(INSTRUMENT).unwrap(),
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

    fn drive(&mut self, intent: &str, adapter: &mut impl ExecutionAdapter, at: i64) {
        self.execd()
            .drive_execution(intent, adapter, time(at), CrashPoint::None)
            .expect("driven");
        self.pump(at);
    }

    fn db(&self, name: &str) -> Connection {
        Connection::open(self.dir.0.join(name)).unwrap()
    }

    fn strings(&self, sql: &str) -> Vec<String> {
        let db = self.db("runtime.sqlite");
        let mut stmt = db.prepare(sql).unwrap();
        stmt.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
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

    /// The candidate's entry state as the scan holds it.
    fn entry(&mut self) -> Option<EntryState> {
        self.runner()
            .scan()
            .candidates()
            .get(&candidate())
            .and_then(|record| record.entry())
    }

    /// execd's record of `intent`.
    fn order(&self, intent: &str) -> OrderRecord {
        let record: String = self
            .db("execution.sqlite")
            .query_row(
                "SELECT record_json FROM execution_intents WHERE intent_id=?1",
                [intent],
                |r| r.get(0),
            )
            .unwrap_or_else(|error| panic!("no order {intent}: {error}"));
        serde_json::from_str(&record).expect("an order record")
    }

    /// execd's state of `intent`.
    fn order_state(&self, intent: &str) -> OrderState {
        self.order(intent).state()
    }
}

/// The intent the last tick's commit admitted.
fn admitted(report: &TickReport) -> Option<String> {
    let receipt = report.receipt.as_ref()?;
    match receipt.admitted.as_slice() {
        [intent] => Some(intent.clone()),
        _ => None,
    }
}

/// What the file says about the candidate, for a failure message.
fn explain(rig: &Rig) -> String {
    let records = rig.strings("SELECT record_json FROM candidate_record");
    let rows = rig.strings("SELECT record_json FROM no_trade_record ORDER BY decided_at_ns");
    format!("candidates: {records:#?}\nno-trade rows: {rows:#?}")
}

/// Each capability common truth holds for the instrument at `at`, with the
/// instant its fact occurred — for a failure message.
fn held(rig: &mut Rig, at: i64) -> Vec<(String, i64)> {
    let view = rig
        .runner()
        .truth()
        .view(MarketId::Kr, INSTRUMENT, 0, at)
        .expect("a view");
    view.facts
        .iter()
        .map(|(id, fact)| (id.0.clone(), fact.occurred_at_ns))
        .collect()
}

/// The numbers of the `CAPITAL_DECISION` link the runtime stored for
/// `candidate` decided at `at`.
fn capital_numbers(rig: &Rig, at: i64) -> BTreeMap<String, i64> {
    let wanted = format!("capital:{}@{at}", candidate());
    let items =
        rig.strings("SELECT item_json FROM decision_tape_link WHERE kind = 'CAPITAL_DECISION'");
    let item: Value = items
        .iter()
        .map(|item| serde_json::from_str::<Value>(item).expect("an item"))
        .find(|item| item["id"] == wanted.as_str())
        .unwrap_or_else(|| panic!("no capital link {wanted} among {items:?}"));
    item["numeric"]
        .as_array()
        .expect("numbers")
        .iter()
        .map(|number| {
            (
                number["label"].as_str().expect("label").to_owned(),
                number["raw"].as_i64().expect("raw"),
            )
        })
        .collect()
}

/// The morning to the trigger: boot, warm-up, discovery at 09:01, the
/// scenario at 09:02 (the 08:45 history close sits over the band — nothing
/// fires), broker truth reconciled, and the 09:15 bar closing in the band:
/// T4 fires and the planner orders the ladder's first tranche at `E`.
/// Returns the admitted entry.
fn to_the_trigger(rig: &mut Rig) -> String {
    rig.boot(day(8, 55, 0));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        let report = rig.tick(at);
        assert!(
            report
                .receipt
                .as_ref()
                .is_none_or(|receipt| receipt.admitted.is_empty()),
            "nothing is ordered before the trigger: {report:?}"
        );
    }
    assert_eq!(rig.entry(), Some(EntryState::Watch), "{}", explain(rig));
    rig.reconcile(0, Vec::new(), day(9, 15, 0) + NS / 2);
    let trigger = rig.tick(day(9, 15, 1));
    let entry = admitted(&trigger)
        .unwrap_or_else(|| panic!("the entry was not admitted: {trigger:?}\n{}", explain(rig)));
    assert_eq!(entry, format!("buy:{}@{}", candidate(), day(9, 15, 1)));
    entry
}

// ── T4 on a support zone: the ladder rests at E and re-arms ────────────────

/// STR-31 §4 (T4 row, "Ladders"): the C4 pair fires on a completed `M15`
/// close in its band and the planner orders the ladder's first tranche as a
/// `DAY` limit at `E` — never above it — with the two legs below planned on
/// the lot (equal shares, fixed by the frozen `E`, `X`, `H`). Unfilled, the
/// order ends at the session close: the candidate goes back to `WATCH`
/// (`ENTRY_ORDER_ENDED_UNFILLED`) and the next session's bar in the band
/// fires it again, the same ladder.
#[test]
fn t4_support_zone_rests_at_entry_and_rearms() {
    let lake = lake();
    let mut rig = Rig::new(&lake.0);
    let entry = to_the_trigger(&mut rig);
    rig.pump(day(9, 15, 1) + 100 * MS);
    let numbers = capital_numbers(&rig, day(9, 15, 1));
    assert_eq!(numbers["limit"], ENTRY, "T4 rests at E");
    assert_eq!(numbers["x_line"], FLOOR);
    assert_eq!(numbers["planned_rungs_ladder"], 2);
    let shares = numbers["qty"];
    assert_eq!(numbers["planned_qty"], 3 * shares, "equal tranches");

    // The venue takes the order and it rests.
    let mut venue = Resting::until(day(15, 30, 0));
    rig.drive(&entry, &mut venue, day(9, 15, 1) + 200 * MS);
    assert_eq!(rig.order_state(&entry), OrderState::Ack);
    rig.tick(day(9, 15, 2));
    assert_eq!(rig.entry(), Some(EntryState::OrderPending));

    // The close ends the DAY order: the candidate waits again.
    rig.drive(&entry, &mut venue, day(15, 30, 0));
    assert_eq!(rig.order_state(&entry), OrderState::Cancelled);
    rig.tick(day(15, 30, 1));
    assert_eq!(rig.entry(), Some(EntryState::Watch), "{}", explain(&rig));
    // That evening's DART list, which the next probe reads (A11).
    dart_snapshot(&lake.0.join("acc_inputs"), "2026-09-22");

    // The next session's bar in the band fires it again: the same ladder.
    rig.tick(next_day(9, 0, 1));
    let orders = rig.mirror();
    rig.reconcile(0, orders, next_day(9, 15, 0) + NS / 2);
    let again = rig.tick(next_day(9, 15, 1));
    let truth = held(&mut rig, next_day(9, 15, 1));
    let rearmed = admitted(&again).unwrap_or_else(|| {
        panic!(
            "no second entry: {again:?}\ntruth: {truth:?}\n{}",
            explain(&rig)
        )
    });
    assert_eq!(
        rearmed,
        format!("buy:{}@{}", candidate(), next_day(9, 15, 1))
    );
    let numbers = capital_numbers(&rig, next_day(9, 15, 1));
    assert_eq!(numbers["limit"], ENTRY);
    assert_eq!(numbers["x_line"], FLOOR);
    assert_eq!(numbers["qty"], shares, "the plan of the frozen E, X, H");
}

// ── the ladder's legs ───────────────────────────────────────────────────────

/// STR-31 §4 "Ladders": once the first tranche fills the candidate is
/// `ACTIVE`, and a print inside leg2's 1 % band (9,700 × 1.01 = 9,797) rests
/// leg2 at its price for its planned shares — the legs fixed at discovery,
/// nothing added below them.
#[test]
fn a_filled_ladder_entry_rests_its_next_leg_on_the_band() {
    let lake = lake_with(&[print(day(9, 20, 0), 9_790)]);
    let mut rig = Rig::new(&lake.0);
    let entry = to_the_trigger(&mut rig);
    rig.pump(day(9, 15, 1) + 100 * MS);
    let shares = capital_numbers(&rig, day(9, 15, 1))["qty"];
    rig.drive(
        &entry,
        &mut ScriptAdapter::filling_at("F-IN", ENTRY, 10),
        day(9, 15, 1) + 200 * MS,
    );
    rig.tick(day(9, 15, 2));
    assert_eq!(rig.entry(), Some(EntryState::Active), "{}", explain(&rig));

    let orders = rig.mirror();
    rig.reconcile(shares, orders, day(9, 19, 0));
    let band = rig.tick(day(9, 20, 1));
    let leg = admitted(&band).unwrap_or_else(|| panic!("no leg: {band:?}\n{}", explain(&rig)));
    rig.pump(day(9, 20, 1) + 100 * MS);
    let order = rig.order(&leg);
    assert_eq!(order.intent().limit_price(), Some(price(LEG2)), "{order:?}");
    assert_eq!(order.intent().qty(), qty(shares), "{order:?}");
    // leg3 waits under it at its own price and size: nothing below the plan.
    let lot = rig
        .runner()
        .manage()
        .lots()
        .find(|lot| lot.memory().candidate_id() == &candidate())
        .expect("the lot");
    let rungs: Vec<(String, i64, i64, RungStatus)> = lot
        .state()
        .ladder()
        .rungs()
        .iter()
        .map(|rung| {
            (
                rung.id().as_str().to_owned(),
                rung.trigger_price().raw(),
                rung.planned_qty().raw(),
                rung.status(),
            )
        })
        .collect();
    assert_eq!(
        rungs,
        [
            ("leg2".to_owned(), LEG2, shares, RungStatus::Working),
            ("leg3".to_owned(), LEG3, shares, RungStatus::Planned),
        ]
    );
}

// ── the gate preview never decides (desk <-> runner parity 5) ──────────────

/// The gate preview every `every` (`None` = off), reading the test book
/// through its own reader.
fn preview(every: Option<i64>) -> Option<(i64, Box<dyn QuoteSource>)> {
    every.map(|every| (every, Box::new(Book) as Box<dyn QuoteSource>))
}

/// Two runners on one lake — the gate preview off and on — driven in
/// lockstep. One lake: two lakes commit other bytes from the first tick (a
/// generation's own stamps; 2a measured it), and the evening's DART list is
/// written once, between the same two ticks of both.
struct Twins {
    off: Rig,
    on: Rig,
    /// The preview of each tick of `on`, in tick order.
    previews: Vec<Option<Vec<GatePreview>>>,
    /// Ticks whose commit admitted an intent.
    admissions: usize,
}

impl Twins {
    /// One tick of both: the same commit, byte for byte, and the same
    /// admissions; only `on` previews. Returns `on`'s report.
    fn tick(&mut self, at: i64) -> TickReport {
        let off = self.off.tick(at);
        let on = self.on.tick(at);
        assert_eq!(on.commit_digest, off.commit_digest, "the commit at {at}");
        let admitted = |report: &TickReport| {
            report
                .receipt
                .as_ref()
                .map(|receipt| receipt.admitted.clone())
                .unwrap_or_default()
        };
        assert_eq!(admitted(&on), admitted(&off), "the admissions at {at}");
        assert!(off.gate_preview.is_none(), "off, no tick previews");
        if !admitted(&off).is_empty() {
            self.admissions += 1;
        }
        self.previews.push(on.gate_preview.clone());
        on
    }

    /// The same act on both.
    fn both(&mut self, act: impl Fn(&mut Rig)) {
        act(&mut self.off);
        act(&mut self.on);
    }
}

/// Desk <-> runner parity 5 (`composition::gate_preview`): the preview is
/// never a decision. [`t4_support_zone_rests_at_entry_and_rearms`]'s two
/// sessions — the trigger at 09:15, the DAY order resting and ending at the
/// close, the next session's re-arm — and a new runtime process after them,
/// with the preview every 15 s and without it: every tick commits the same
/// bytes and admits the same intents, the restarted runner replays to the
/// same commit, and the file holds the same decisions. And the run with it
/// did judge: at 09:02 the waiting candidate (the scenario's tick waited) is
/// refused at gate 3 in the planner's own words, broker truth not reconciled
/// yet; within 15 s of a preview nothing is due; an ordered candidate is not
/// previewed; after its order ended unfilled it waits with no decision of
/// this process to draft from until its next one.
#[test]
fn the_gate_preview_never_changes_a_decision() {
    let lake = lake();
    let mut twins = Twins {
        off: Rig::new(&lake.0),
        on: Rig::new(&lake.0),
        previews: Vec::new(),
        admissions: 0,
    };
    twins.both(|rig| rig.boot(day(8, 55, 0)));
    twins
        .on
        .runner()
        .set_gate_preview(preview(Some(PREVIEW_EVERY_NS)));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        twins.tick(at);
    }
    twins.both(|rig| rig.reconcile(0, Vec::new(), day(9, 15, 0) + NS / 2));
    let trigger = twins.tick(day(9, 15, 1));
    let entry = admitted(&trigger).unwrap_or_else(|| {
        panic!(
            "the entry was not admitted: {trigger:?}\n{}",
            explain(&twins.on)
        )
    });
    twins.both(|rig| rig.pump(day(9, 15, 1) + 100 * MS));
    let mut venues = [
        Resting::until(day(15, 30, 0)),
        Resting::until(day(15, 30, 0)),
    ];
    let [off_venue, on_venue] = &mut venues;
    twins
        .off
        .drive(&entry, &mut *off_venue, day(9, 15, 1) + 200 * MS);
    twins
        .on
        .drive(&entry, &mut *on_venue, day(9, 15, 1) + 200 * MS);
    twins.tick(day(9, 15, 2));
    twins.off.drive(&entry, &mut *off_venue, day(15, 30, 0));
    twins.on.drive(&entry, &mut *on_venue, day(15, 30, 0));
    twins.tick(day(15, 30, 1));
    dart_snapshot(&lake.0.join("acc_inputs"), "2026-09-22");
    twins.tick(next_day(9, 0, 1));
    twins.both(|rig| {
        let orders = rig.mirror();
        rig.reconcile(0, orders, next_day(9, 15, 0) + NS / 2);
    });
    twins.tick(next_day(9, 15, 1));
    // A new runtime process on each directory: the journal replayed.
    twins.both(|rig| {
        drop(rig.runner.take());
        drop(rig.runtime.take());
        rig.open_runtime(time(next_day(9, 16, 0)));
        rig.boot(next_day(9, 16, 0) + MS);
    });
    twins
        .on
        .runner()
        .set_gate_preview(preview(Some(PREVIEW_EVERY_NS)));
    twins.tick(next_day(9, 16, 1));

    assert_eq!(twins.admissions, 2, "the entry and its re-arm");
    for sql in [
        "SELECT record_json FROM candidate_record ORDER BY rowid",
        "SELECT record_json FROM no_trade_record ORDER BY rowid",
        "SELECT item_json FROM decision_tape_link ORDER BY rowid",
    ] {
        assert_eq!(twins.on.strings(sql), twins.off.strings(sql), "{sql}");
    }

    // Ticks: 09:00:01 09:00:02 09:01 09:02 09:15:01 09:15:02 15:30:01, the
    // next session's 09:00:01 and 09:15:01, the restarted 09:16:01.
    let previews = &twins.previews;
    assert_eq!(previews.len(), 10);
    assert!(
        previews[1].is_none(),
        "09:00:02 is a second after a preview"
    );
    assert!(
        previews[5].is_none(),
        "09:15:02 is a second after a preview"
    );
    let at = |index: usize| -> &Vec<GatePreview> {
        previews[index]
            .as_ref()
            .unwrap_or_else(|| panic!("tick {index} previewed nothing: {previews:?}"))
    };
    let mine = |index: usize| -> Option<&GatePreview> {
        at(index)
            .iter()
            .find(|preview| preview.candidate_id == candidate())
    };
    let waiting = mine(3).unwrap_or_else(|| panic!("09:02: {:?}", at(3)));
    assert_eq!(waiting.account_id, ACCOUNT);
    assert_eq!(waiting.market, MarketId::Kr);
    assert_eq!(waiting.at_ns, day(9, 2, 0));
    assert_eq!(
        waiting.source_decided_at_ns,
        Some(day(9, 2, 0)),
        "the scenario tick waited"
    );
    assert!(
        matches!(
            &waiting.outcome,
            PreviewOutcome::Refused { gate: "3", reason: NoTradeReason::SafetyDeny, condition, .. }
                if condition.contains("broker truth")
        ),
        "{waiting:?}"
    );
    assert_eq!(
        waiting.code().split(';').take(2).collect::<Vec<_>>(),
        ["GATE_3", "SAFETY_DENY"]
    );
    assert!(
        mine(4).is_none(),
        "ordered at 09:15:01, no longer waiting: {:?}",
        at(4)
    );
    let ended = mine(6).unwrap_or_else(|| panic!("15:30:01: {:?}", at(6)));
    assert!(
        matches!(
            &ended.outcome,
            PreviewOutcome::NotPreviewed {
                code: "NO_WAITING_DECISION",
                ..
            }
        ),
        "{ended:?}"
    );
    assert_eq!(ended.source_decided_at_ns, None);
}
