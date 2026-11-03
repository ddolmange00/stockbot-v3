//! End to end: STR-31 setup packages through the Shadow runner
//! (`composition::runner`, `plan/impl/STR-31-setups.md` §7 "End-to-end", WP-D)
//! — the production path of `tests/runner.rs` (lake partitions replayed as
//! the market, the daily feed and its backfill, the durable seam's two
//! services, a scripted venue), with the setup packages as the repository
//! ships them and the repository's capital priority table pinned
//! (`Derivations::setup_priority`), and no S04 in the active set unless a test
//! deploys one.
//!
//! The setup kernel's own lines are not what these tests rest on (a revision
//! of its definitions, rule `.4`, may move them): each candidate's discovery
//! signal and scenario — `E`, `X`, `H` chosen here ([`Pick`]) — are the S-4b
//! producers' injected lines ([`JsonlDecisionInputs`]), and `STRUCTURE.SETUPS`
//! is a provider route's fact, whose presence and freshness the scan reads
//! (`scan.rs` step 6) while the entry kernels read `E`, `X` and `H` from the
//! scenario. Every test leaves what it checked in the two state files and the
//! runner's books, and asserts on those. The setup factory's own test
//! ([`stop_too_wide_closes_at_scenario`]) runs the production discovery
//! planner instead, over the same injected `STRUCTURE.SETUPS` lines and the
//! `FEATURE.atr_14` the host derives.
//!
//! The fixture (KRW, scale 0, the 10-won grid of 5,000–20,000), the same for
//! both instruments (`KRX:005930`, `KRX:000660`) over three sessions,
//! 2026-09-22 to 09-24:
//!
//! | figure | value |
//! |---|---|
//! | scenario | `E` 9,900 · `X` 9,500 · `H` 9,300 (width 600 / 9,900 = 6.1 % ≤ 8 %) |
//! | C4 ladder | 9,900 · ⌊(9,900 + 9,500)/2⌋ = 9,700 · ⌊9,500 + 400/4⌋ = 9,600, equal shares |
//! | T4 band | a completed `M15` close in (9,500 × 0.995, 9,900 × 1.01] = (9,452.5, 9,999] |
//! | history | `M15` closes 10,000 up to 08:45 — outside the band, so the scenario tick fires nothing |
//! | 09:00–09:15 | the `M15` bar closing 9,950, in the band — each session |
//! | daily closes | 10,000 up to 09-21, then 9,950 (09-22, 09-23), each bar received at 16:05 |

#[path = "support/world.rs"]
mod world;

#[path = "support/kr_status.rs"]
mod kr_status;

#[path = "support/regular_history.rs"]
mod regular_history;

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
use stock_domain::instrument::InstrumentId;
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
    ATR_14, RVOL_BAND, SESSION_ACTIVITY, SESSION_TURNOVER, SETUP_BUCKET_READY,
    SETUP_DETECTED_AT_NS, SETUP_ENTRY, SETUP_FIRED, SETUP_INVALIDATION, SETUP_PROXIMITY_OK, SETUPS,
    SETUPS_AS_OF, SETUPS_JUDGED, TICK_RVOL, TURNOVER_FLOOR, setup_key,
};
use stock_host::composition::discovery::DiscoveryPlanner;
use stock_host::composition::gate_preview::{GatePreview, PREVIEW_EVERY_NS, PreviewOutcome};
use stock_host::composition::runner::{
    DailyBackfill, DailyFeed, DecisionInputs, Derivations, JsonlDecisionInputs, LakeFeed,
    NamedSource, PinnedBoot, QuoteSource, RestingPolicy, Runner, RunnerAccount, RunnerConfig,
    TickBudget, TickReport, TrialProvenance,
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
use stock_position::{FillId, RungStatus, Side};
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_runtime::lifecycle::ServiceKind;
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
const S09: &str = "S09_VALUE_PULLBACK_BUY";
const S08: &str = "S08_EVENT_CONTINUATION";
const S04: &str = "S04_SWING_BREAKOUT";
const VERSION: &str = "1.0.0";
/// S03S as the step o set deploys it (STR-31 v1.15: 1.0.0 plus the C3 ladder
/// profile).
const S03S_VERSION: &str = "1.1.0";
const INSTRUMENT: &str = "KRX:005930";
const OTHER: &str = "KRX:000660";
/// Both instruments of the fixture: each has the same history, bars, prints
/// and book.
const INSTRUMENTS: [&str; 2] = [INSTRUMENT, OTHER];
const ACCOUNT: &str = "KR-RUNNER-1";
const OPENING: i64 = 10_000_000;
const RELEASE: &str = "release-runner-setups";

/// The S1 partitions of the day, the next session and the one after, and
/// the month's daily one.
const PARTITION: &str = "market=KR/tf=S1/date=2026-09-22/bucket=00";
const NEXT_PARTITION: &str = "market=KR/tf=S1/date=2026-09-23/bucket=00";
const THIRD_PARTITION: &str = "market=KR/tf=S1/date=2026-09-24/bucket=00";
const DAILY: &str = "market=KR/tf=D1/period=2026-09";

/// Every scenario's lines (module doc).
const ENTRY: i64 = 9_900;
const FLOOR: i64 = 9_500;
const STOP: i64 = 9_300;
/// The C4 ladder's legs.
const LEG2: i64 = 9_700;
const LEG3: i64 = 9_600;
/// A completed `M15` close inside the T4 band.
const IN_BAND: i64 = 9_950;

/// The tick's input budget.
const BUDGET: usize = 512;
/// `W1` and `M15` history bars a boot and the tape deliver.
const WARMUP: usize = 200;
/// `D1` history bars before September: past the setup packages' 260-bar
/// warmup with the month's sessions on top.
const D1_HISTORY: usize = 300;
const DAILY_VOLUME: i64 = 1_000_000;
const PRINT_VOLUME: i64 = 100;

/// Route, capability, provider, freshness and freshness clock of every
/// binding. `M15` is aged on the engine clock (the history the tape delivers
/// at the open counts as observed then); `kr-setups` is a provider's
/// `STRUCTURE.SETUPS` (module doc) — the host derives none here; `kr-atr`
/// carries the `FEATURE.atr_14` the host derives for the discovery planner
/// ([`Fixture::planned`]), nothing otherwise; `kr-m1` the `M1` bars a T1
/// test tapes ([`m1`]), aged on the engine clock as `M15`; `kr-zones` the
/// level map's `STRUCTURE.ZONES` a test tapes ([`zones`]); `kr-h1`, `kr-m30`
/// and `kr-breakout` what S04 1.4.0 requires besides ([`breakout_tape`]).
const ROUTES: [(&str, &str, &str, i64, Freshness); 13] = [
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
    ("kr-atr", ATR_14, "KIS_WS", 5 * DAY, Freshness::Event),
    ("kr-m1", "OHLCV.M1", "KIS_WS", 2 * MINUTE, Freshness::Engine),
    (
        "kr-zones",
        "STRUCTURE.ZONES",
        "LEVEL_MAP",
        3 * HOUR,
        Freshness::Event,
    ),
    ("kr-h1", "OHLCV.H1", "KIS_WS", 2 * HOUR, Freshness::Event),
    ("kr-m30", "OHLCV.M30", "KIS_WS", HOUR, Freshness::Event),
    (
        "kr-breakout",
        "STRUCTURE.BREAKOUT",
        "LEVEL_MAP",
        5 * DAY,
        Freshness::Event,
    ),
    // The level engine's support bands a support revision reads ([`confluence`]).
    (
        "kr-confluence",
        "STRUCTURE.CONFLUENCE",
        "LEVEL_MAP",
        5 * DAY,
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

/// 2026-09-24 (the session after the next) at `h:m:s` KST.
fn third_day(h: u32, m: u32, s: u32) -> i64 {
    kst(date("2026-09-24"), h, m, s)
}

/// A session's instants: [`day`], [`next_day`] or [`third_day`].
type Session = fn(u32, u32, u32) -> i64;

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

/// One candidate a test injects: its package, instrument, pair and lines.
#[derive(Clone, Copy, Debug)]
struct Pick {
    strategy: &'static str,
    version: &'static str,
    instrument: &'static str,
    setup: &'static str,
    timing: Timing,
    entry: i64,
    floor: i64,
    stop: i64,
    /// S04 1.4.0's breakout (scope `D1_BREAKOUT`, a Family to be eligible),
    /// not a setup pair: no `STRUCTURE.SETUPS` line names it.
    breakout: bool,
}

impl Pick {
    /// `strategy`'s `setup` on `timing` on `instrument`, the module doc's
    /// lines.
    const fn of(
        strategy: &'static str,
        instrument: &'static str,
        setup: &'static str,
        timing: Timing,
    ) -> Pick {
        Pick {
            strategy,
            version: VERSION,
            instrument,
            setup,
            timing,
            entry: ENTRY,
            floor: FLOOR,
            stop: STOP,
            breakout: false,
        }
    }

    /// S03S 1.1.0's `setup` on `timing` on `instrument`.
    const fn s03s(instrument: &'static str, setup: &'static str, timing: Timing) -> Pick {
        Pick {
            version: S03S_VERSION,
            ..Pick::of(S03S, instrument, setup, timing)
        }
    }

    /// S09's `setup` on `timing` on `instrument`.
    const fn s09(instrument: &'static str, setup: &'static str, timing: Timing) -> Pick {
        Pick::of(S09, instrument, setup, timing)
    }

    /// S08's `setup` on `timing` on `instrument`.
    const fn s08(instrument: &'static str, setup: &'static str, timing: Timing) -> Pick {
        Pick::of(S08, instrument, setup, timing)
    }

    /// S04 1.5.1's `setup` on `timing` on `instrument` (decision c: 1.5.0 but
    /// A4 on T2).
    const fn s04(instrument: &'static str, setup: &'static str, timing: Timing) -> Pick {
        Pick {
            version: "1.5.1",
            ..Pick::of(S04, instrument, setup, timing)
        }
    }

    /// The same pick on its own lines `E`, `X`, `H`.
    const fn lines(self, entry: i64, floor: i64, stop: i64) -> Pick {
        Pick {
            entry,
            floor,
            stop,
            ..self
        }
    }

    /// The same pick with `X` at `floor` (`H` stays: the discovery planner
    /// derives its own from `X`).
    const fn floored(self, floor: i64) -> Pick {
        Pick { floor, ..self }
    }

    /// The pair's scope (`DiscoveryRule::scope_of`).
    fn scope(&self) -> String {
        if self.breakout {
            return BREAKOUT_SCOPE.to_owned();
        }
        format!("D1_SETUP_{}_{}", self.setup, self.timing.short())
    }

    fn candidate(&self) -> CandidateId {
        CandidateId::new(
            self.instrument,
            self.strategy,
            self.version,
            &self.scope(),
            Horizon::Days,
            1,
        )
        .expect("candidate id")
    }
}

/// S04 1.4.0's structural scope (its file, fingerprint and scope untouched by
/// STR-31, contract §0).
const BREAKOUT_SCOPE: &str = "D1_BREAKOUT";

/// S04 1.4.0's breakout on `INSTRUMENT`, on the box of
/// [`t2_box_breakout_fills_and_exits_by_avg`].
const S04_BREAKOUT: Pick = Pick {
    strategy: S04,
    version: "1.4.0",
    instrument: INSTRUMENT,
    setup: BREAKOUT_SCOPE,
    timing: Timing::LineCross,
    entry: BOX_TOP,
    floor: BOX_FLOOR,
    stop: BOX_STOP,
    breakout: true,
};

/// The C4 pair on `INSTRUMENT` (a ladder pair).
const C4: Pick = Pick::s03s(INSTRUMENT, "C4_SUPPORT_ZONE", Timing::LimitAtLine);

fn candidate() -> CandidateId {
    C4.candidate()
}

/// What a test runs: the packages deployed (`strategies/packages/<dir>`,
/// `ID@VERSION`), the candidates injected, the priority table pinned, what
/// the tape carries beyond the module doc's (the lake's extra prints are
/// [`lake_with`]'s), and who discovers: the injected lines, or the
/// discovery planner ([`Fixture::planned`]).
#[derive(Clone)]
struct Fixture {
    packages: Vec<(&'static str, &'static str)>,
    picks: Vec<Pick>,
    table: SetupPriorityTable,
    extra_tape: Vec<NormalizedFact>,
    planner: bool,
}

impl Fixture {
    /// `package` (its directory, `ID@VERSION`) alone, injecting `picks`, the
    /// repository's table.
    fn of(package: (&'static str, &'static str), picks: &[Pick]) -> Fixture {
        Fixture {
            packages: vec![package],
            picks: picks.to_vec(),
            table: priority_table(),
            extra_tape: Vec::new(),
            planner: false,
        }
    }

    /// S03S alone.
    fn s03s(picks: &[Pick]) -> Fixture {
        Fixture::of(
            (
                "S03S_SWING_PULLBACK_BUY/1.1.0",
                "S03S_SWING_PULLBACK_BUY@1.1.0",
            ),
            picks,
        )
    }

    /// S09 alone.
    fn s09(picks: &[Pick]) -> Fixture {
        Fixture::of(
            (
                "S09_VALUE_PULLBACK_BUY/1.0.0",
                "S09_VALUE_PULLBACK_BUY@1.0.0",
            ),
            picks,
        )
    }

    /// S04 1.4.0 alone (it requires `OHLCV.H1`, `OHLCV.M30`,
    /// `STRUCTURE.ZONES` and `STRUCTURE.BREAKOUT`, which a test tapes).
    fn s04_breakout(picks: &[Pick]) -> Fixture {
        Fixture::of(
            ("S04_SWING_BREAKOUT/1.4.0", "S04_SWING_BREAKOUT@1.4.0"),
            picks,
        )
    }

    /// With `package` deployed too.
    fn with(mut self, package: (&'static str, &'static str)) -> Fixture {
        self.packages.push(package);
        self
    }

    /// S04 1.5.1 alone (it requires `STRUCTURE.ZONES`, which a test tapes).
    fn s04(picks: &[Pick]) -> Fixture {
        Fixture::of(
            ("S04_SWING_BREAKOUT/1.5.1", "S04_SWING_BREAKOUT@1.5.1"),
            picks,
        )
    }

    /// S08 alone (its trigger lane `M1`, which a test tapes).
    fn s08(picks: &[Pick]) -> Fixture {
        Fixture::of(
            (
                "S08_EVENT_CONTINUATION/1.0.0",
                "S08_EVENT_CONTINUATION@1.0.0",
            ),
            picks,
        )
    }

    /// Discovered by the production planner (`DiscoveryPlanner`): candidates
    /// from the picks' `STRUCTURE.SETUPS` lines, scenarios from the setup
    /// factory over the `FEATURE.atr_14` the host derives — no injected line.
    fn planned(mut self) -> Fixture {
        self.planner = true;
        self
    }

    /// With `facts` on the tape too.
    fn taping(mut self, facts: Vec<NormalizedFact>) -> Fixture {
        self.extra_tape.extend(facts);
        self
    }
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
    for provider in ["KIS_WS", "SETUP_MAP", "LEVEL_MAP"] {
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

/// One `S1` print of `instrument` at `ts` — 100 shares at `close`, its
/// traded value stated (the session turnover sums it) — knowable and
/// received a second later.
fn print_on(instrument: &str, ts: i64, close: i64) -> BarRow {
    BarRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns: ts,
        open: close,
        high: close,
        low: close,
        close,
        price_scale: 0,
        volume: PRINT_VOLUME,
        turnover: Some(close * PRINT_VOLUME),
        pit_available_at_ns: ts + NS,
        quality: "HEALTHY".to_string(),
        source_id: SOURCE_ID.to_string(),
        revision: 0,
        ingested_at_ns: Some(ts + NS),
    }
}

/// [`print_on`] `INSTRUMENT`.
fn print(ts: i64, close: i64) -> BarRow {
    print_on(INSTRUMENT, ts, close)
}

/// [`print`] of `volume` shares.
fn heavy(ts: i64, close: i64, volume: i64) -> BarRow {
    BarRow {
        volume,
        turnover: Some(close * volume),
        ..print(ts, close)
    }
}

/// The day's prints of both instruments — one before each decision and one
/// with the trigger — and `extra`.
fn today(extra: &[BarRow]) -> Vec<BarRow> {
    let mut prints: Vec<BarRow> = INSTRUMENTS
        .iter()
        .flat_map(|instrument| {
            [
                print_on(instrument, day(9, 0, 59), 10_000),
                print_on(instrument, day(9, 1, 59), 10_000),
                print_on(instrument, day(9, 15, 0), IN_BAND),
            ]
        })
        .collect();
    prints.extend_from_slice(extra);
    prints.sort_by_key(|row| (row.ts_ns, row.instrument_id.clone()));
    prints
}

/// A later session's prints of both instruments — one at the open and one
/// with its trigger — `on` giving that session's instants.
fn later_session(on: Session) -> Vec<BarRow> {
    let mut prints: Vec<BarRow> = INSTRUMENTS
        .iter()
        .flat_map(|instrument| {
            [
                print_on(instrument, on(9, 0, 59), 10_000),
                print_on(instrument, on(9, 15, 0), IN_BAND),
            ]
        })
        .collect();
    prints.sort_by_key(|row| (row.ts_ns, row.instrument_id.clone()));
    prints
}

/// The exchange's daily bar of `instrument`'s `session`, labelled at the
/// regular open and received at 16:05.
fn daily_row(instrument: &str, session: NaiveDate, close: i64) -> BarRow {
    let received = kst(session, 16, 5, 0);
    BarRow {
        instrument_id: instrument.to_string(),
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

/// September's sessions before the fixture day, and the fixture day's and
/// the next session's own bars (each received after its close), of both
/// instruments: the daily feed's month.
fn september() -> Vec<BarRow> {
    let mut rows = Vec::new();
    for instrument in INSTRUMENTS {
        rows.extend(
            open_days()
                .range(date("2026-09-01")..date("2026-09-22"))
                .map(|session| daily_row(instrument, *session, 10_000)),
        );
        rows.push(daily_row(instrument, date("2026-09-22"), IN_BAND));
        rows.push(daily_row(instrument, date("2026-09-23"), IN_BAND));
    }
    rows
}

/// A lake holding the day's prints (with `extra`), the next two sessions'
/// and the month's daily bars.
fn lake_with(extra: &[BarRow]) -> Temp {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "runner-setups");
    for (partition, rows) in [
        (PARTITION, today(extra)),
        (NEXT_PARTITION, later_session(next_day)),
        (THIRD_PARTITION, later_session(third_day)),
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

/// [`lake_with`] with no extra print and September's daily rows edited by `edit`.
fn lake_with_daily(edit: impl FnOnce(&mut Vec<BarRow>)) -> Temp {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "runner-setups");
    let mut daily = september();
    edit(&mut daily);
    for (partition, rows) in [
        (PARTITION, today(&[])),
        (NEXT_PARTITION, later_session(next_day)),
        (THIRD_PARTITION, later_session(third_day)),
        (DAILY, daily),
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

/// `STRUCTURE.CONFLUENCE` of `instrument` stating the support bands `(k, lo, hi, strength)` —
/// twice, a microsecond apart (the first fact of a route is not served), received at `at`.
fn confluence(instrument: &str, at: i64, bands: &[(u8, i64, i64, i64)]) -> Vec<NormalizedFact> {
    (1..=2)
        .map(|offset| {
            let received = at + offset * MICRO;
            let mut pairs = Vec::new();
            for &(k, lo, hi, strength) in bands {
                pairs.push((format!("sup{k}_lo"), lo));
                pairs.push((format!("sup{k}_hi"), hi));
                pairs.push((format!("sup{k}_strength"), strength));
                pairs.push((format!("sup{k}_evidence_n"), 3));
            }
            let mut fact = fact(
                instrument,
                "kr-confluence",
                "LEVEL_MAP",
                (received, received, received),
                pairs
                    .iter()
                    .map(|(name, raw)| (name.clone(), fixed(*raw)))
                    .collect(),
            );
            for &(k, ..) in bands {
                fact.codes
                    .insert(format!("sup{k}_state"), "TESTED".to_owned());
                fact.codes.insert(format!("sup{k}_tfs"), "D1+H1".to_owned());
            }
            fact
        })
        .collect()
}

fn universe() -> BTreeSet<String> {
    INSTRUMENTS.into_iter().map(str::to_string).collect()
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

/// A fact of `instrument` on `route`.
fn fact(
    instrument: &str,
    route: &str,
    provider_id: &str,
    clocks: (i64, i64, i64),
    values: BTreeMap<String, Fixed>,
) -> NormalizedFact {
    NormalizedFact {
        provider: provider(provider_id),
        route: route.into(),
        instrument: instrument.into(),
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

/// The `M15` bar of `instrument` ending at `end`, delivered a second later.
fn m15(instrument: &str, end: i64, ohlc: [i64; 4]) -> NormalizedFact {
    fact(
        instrument,
        "kr-m15",
        "KIS_WS",
        (end, end, end + NS),
        bar(ohlc[0], ohlc[1], ohlc[2], ohlc[3], 5_000),
    )
}

/// The `M1` bar of `instrument` ending at `end`, delivered a second later.
fn m1(instrument: &str, end: i64, ohlc: [i64; 4]) -> NormalizedFact {
    fact(
        instrument,
        "kr-m1",
        "KIS_WS",
        (end, end, end + NS),
        bar(ohlc[0], ohlc[1], ohlc[2], ohlc[3], 500),
    )
}

/// The daily history a boot warms the store with, for both instruments:
/// `D1_HISTORY` `D1` bars before September and `WARMUP` `W1` bars before its
/// first week, every close 10,000 (no `X` break: 10,000 ≥ 9,500 × 0.995).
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
            let ends = history_ends(calendar, timeframe, before, count);
            for instrument in INSTRUMENTS {
                for end in &ends {
                    lanes.push((
                        CapabilityId(capability.into()),
                        fact(
                            instrument,
                            capability,
                            "KIS_WS",
                            (*end, *end, *end),
                            bar(10_000, 10_050, 9_950, 10_000, DAILY_VOLUME),
                        ),
                    ));
                }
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

/// The provider's setups fact of `instrument`, occurred at `occurred` and
/// delivered at `ingested`: the day judged, naming the pairs `picks` hold on
/// it with their own lines (module doc — the scan reads its presence and
/// freshness).
fn setups(instrument: &str, picks: &[Pick], occurred: i64, ingested: i64) -> NormalizedFact {
    let mut setups = fact(
        instrument,
        "kr-setups",
        "SETUP_MAP",
        (occurred, occurred, ingested),
        BTreeMap::new(),
    );
    setups.flags.insert(SETUPS_JUDGED.to_string(), true);
    setups
        .values
        .insert(SETUPS_AS_OF.to_string(), fixed(20_260_921));
    for pick in picks
        .iter()
        .filter(|pick| pick.instrument == instrument && !pick.breakout)
    {
        let id = fact_id(pick.setup, pick.timing);
        let key = |field: &str| setup_key(&id, field);
        setups.values.insert(key(SETUP_ENTRY), fixed(pick.entry));
        setups
            .values
            .insert(key(SETUP_INVALIDATION), fixed(pick.floor));
        setups
            .values
            .insert(key(SETUP_DETECTED_AT_NS), fixed(occurred));
        setups.flags.insert(key(SETUP_FIRED), false);
        setups.flags.insert(key(SETUP_BUCKET_READY), true);
        setups.flags.insert(key(SETUP_PROXIMITY_OK), true);
    }
    setups
}

/// What no lake partition carries, for both instruments: from the open, two
/// setups facts (the first fact of a route is not served) and `WARMUP + 1`
/// `M15` history bars up to 08:45, every close 10,000; the `M15` bar of
/// 09:00–09:15 closing in the T4 band; for each of the next two sessions
/// the setups fact republished after the close before it, a pre-open bar
/// (the route serves again only after two clean facts, its freshness having
/// lapsed overnight) and its own 09:00–09:15 bar in the band; then `extra`
/// — every fact in delivery order.
fn tape_facts(fixture: &Fixture) -> Vec<NormalizedFact> {
    let mut facts = Vec::new();
    let mut at = day(9, 0, 0);
    let judged = kst(date("2026-09-21"), 15, 30, 0);
    for instrument in INSTRUMENTS {
        // Two facts a microsecond apart (one fact twice would be one fact).
        for offset in [MICRO, 0] {
            at += MICRO;
            facts.push(setups(instrument, &fixture.picks, judged - offset, at));
        }
    }
    for index in 0..=WARMUP as i64 {
        let end = day(8, 45, 0) - (WARMUP as i64 - index) * 15 * MINUTE;
        for instrument in INSTRUMENTS {
            at += MICRO;
            facts.push(fact(
                instrument,
                "kr-m15",
                "KIS_WS",
                (end, end, at),
                bar(10_000, 10_050, 9_950, 10_000, 1_000),
            ));
        }
    }
    for instrument in INSTRUMENTS {
        facts.push(m15(
            instrument,
            day(9, 15, 0),
            [10_000, 10_010, 9_880, IN_BAND],
        ));
        let sessions: [(Session, Session); 2] = [(day, next_day), (next_day, third_day)];
        for (before, on) in sessions {
            facts.push(setups(
                instrument,
                &fixture.picks,
                before(15, 30, 0),
                before(15, 45, 0),
            ));
            let end = on(8, 45, 0);
            facts.push(fact(
                instrument,
                "kr-m15",
                "KIS_WS",
                (end, end, on(9, 0, 0) + MICRO),
                bar(10_000, 10_050, 9_950, 10_000, 1_000),
            ));
            facts.push(m15(
                instrument,
                on(9, 15, 0),
                [10_000, 10_010, 9_880, IN_BAND],
            ));
        }
    }
    facts.extend(fixture.extra_tape.iter().cloned());
    facts.sort_by_key(|fact| fact.ingested_at_ns);
    facts
}

/// The tape as a market source: each fact due at its ingest instant.
struct Tape {
    facts: VecDeque<NormalizedFact>,
    rows: usize,
}

impl Tape {
    fn new(fixture: &Fixture) -> Tape {
        let facts: VecDeque<NormalizedFact> = tape_facts(fixture).into();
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

/// A 10-won book under the band for both instruments, as of every instant
/// asked.
struct Book;

impl QuoteSource for Book {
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
        if !INSTRUMENTS.contains(&instrument) {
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

/// The S-4b producers' part, as injected lines: every pick's discovery
/// signal (and a breakout's Family) at 09:01 and its scenario at 09:02, in
/// pick order — `E`, `X`, `H`
/// of the pick, no target (the setup packages declare none), five sessions to
/// live.
fn decisions(picks: &[Pick]) -> String {
    let mut lines = Vec::new();
    for pick in picks {
        lines.push(json!({"due_ns": day(9, 1, 0), "signal": {
            "strategy_id": pick.strategy, "instrument_id": pick.instrument,
            "structural_scope": pick.scope(), "horizon": "DAYS", "at": pit(day(9, 1, 0))}}));
    }
    // A breakout's Family (its package's `eligible_families`).
    for pick in picks.iter().filter(|pick| pick.breakout) {
        lines.push(json!({"due_ns": day(9, 1, 0), "family": {
            "instrument": pick.instrument, "family": "F02_BREAKOUT_CONTINUATION",
            "at": pit(day(9, 1, 0))}}));
    }
    for (index, pick) in picks.iter().enumerate() {
        lines.push(json!({"due_ns": day(9, 2, 0), "scenario": {
            "candidate_id": pick.candidate().as_str(),
            "scenario_id": format!("scn-{index}-{}", pick.setup.to_lowercase()),
            "entry_price": {"raw": pick.entry, "scale": 0},
            "stop_price": {"raw": pick.stop, "scale": 0},
            "target_price": null,
            "structure_floor": {"raw": pick.floor, "scale": 0},
            "expiry_at_ns": kst(date("2026-09-29"), 15, 30, 0),
            "at": pit(day(9, 2, 0))}}));
    }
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

/// The repository's capital priority table (`strategies/capital`), as
/// deployed.
fn priority_table() -> SetupPriorityTable {
    SetupPriorityTable::parse(include_bytes!(
        "../../../strategies/capital/setup_priority.v1.json"
    ))
    .expect("the repository's table")
}

/// The rank and the concurrency cap the repository's table gives S03S's
/// `setup` on T4 — what the planner orders and caps by, read from the table
/// so a re-measured table changes no test.
fn s03s_t4(setup: &str) -> (i64, i64) {
    let table = priority_table();
    let row = table
        .row("S03S_SWING_PULLBACK_BUY@1.1.0", setup, Timing::LimitAtLine)
        .unwrap_or_else(|| panic!("the table ranks {setup} on T4"));
    (i64::from(row.rank), i64::from(row.max_concurrent))
}

/// The repository's table with `edit` applied to its document, identified by
/// the edited bytes' sha256.
fn edited_table(edit: impl FnOnce(&mut Value)) -> SetupPriorityTable {
    let mut document: Value = serde_json::from_slice(include_bytes!(
        "../../../strategies/capital/setup_priority.v1.json"
    ))
    .expect("json");
    edit(&mut document);
    let bytes = serde_json::to_vec(&document).expect("bytes");
    SetupPriorityTable::from_value(&document, &digest(&bytes)).expect("the edited table")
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
    for instrument in INSTRUMENTS {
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

/// Who discovers for `fixture`: its injected lines, or the planner.
fn inputs(fixture: &Fixture) -> Box<dyn DecisionInputs> {
    if fixture.planner {
        Box::new(DiscoveryPlanner)
    } else {
        Box::new(JsonlDecisionInputs::parse(&decisions(&fixture.picks)).expect("decision lines"))
    }
}

/// The three sessions' configuration: their prints, the daily feed, the
/// tape, the fixture's discovery and pinned table, the book.
fn config(lake: &Path, until: &Rc<RefCell<Vec<i64>>>, fixture: &Fixture) -> RunnerConfig {
    let (analysis, features) = kr_status::kr_universe(
        lake,
        &INSTRUMENTS,
        date("2026-09-01"),
        &[
            date("2026-09-21"),
            date("2026-09-22"),
            date("2026-09-23"),
            date("2026-09-24"),
        ],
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
        feeds: vec![s1(PARTITION), s1(NEXT_PARTITION), s1(THIRD_PARTITION)],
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
            source: Box::new(Tape::new(fixture)),
        }],
        bar_lanes: None,
        derivations: Derivations {
            weekly_from_daily: true,
            facts: if fixture.planner {
                vec![SESSION_ACTIVITY, ATR_14]
            } else {
                vec![SESSION_ACTIVITY]
            },
            tape_from_ns: day(9, 0, 0),
            benchmarks: Vec::new(),
            board_benchmarks: Vec::new(),
            acc_inputs: Some(acc_inputs(&lake.join("acc_inputs"))),
            analysis_lake: Some(analysis),
            features_lake: Some(features),
            regime_basis: None,
            setup_priority: Some(fixture.table.clone()),
            regular_cache: None,
        },
        release_identity: RELEASE.into(),
        mode: ExecutionMode::Shadow,
        trial: trial(),
        inputs: inputs(fixture),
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

/// A package as the repository ships it (`strategies/packages/<dir>`).
fn package_source(dir: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../strategies/packages")
        .join(dir)
        .join("strategy.toml")
}

/// A state directory whose runtime has the fixture's packages deployed —
/// and nothing else — both services open and connected, the account opened
/// with 10,000,000 won. Field order is drop order: the runner and the
/// services go before the directory.
struct Rig {
    runner: Option<Runner>,
    runtime: Option<HostService>,
    execd: Option<HostService>,
    clock: Script,
    lake: PathBuf,
    backfilled: Rc<RefCell<Vec<i64>>>,
    fixture: Fixture,
    dir: Temp,
    /// The no-trade records every tick reported, in decision order, as JSON (runtime generation
    /// 29 stores none — FIX-1025 B7, `TickReport::no_trade_rows`).
    no_trades: Vec<String>,
    /// The planner's links every tick reported, in issuance order — kind, parent link id and
    /// the item as JSON (no decision tape is stored since FIX-1025 B4, `TickReport::plan_links`).
    links: Vec<(String, Option<String>, String)>,
}

impl Rig {
    fn new(lake: &Path, fixture: Fixture) -> Rig {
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
        let sources: Vec<PathBuf> = fixture
            .packages
            .iter()
            .map(|(dir, _)| package_source(dir))
            .collect();
        packages::register(&dir.0, &sources, &At(day(8, 40, 0)), "runner-setups")
            .expect("the packages register");
        let members: Vec<Member> = fixture
            .packages
            .iter()
            .map(|(_, member)| Member::parse(member).expect("member"))
            .collect();
        packages::activate(&dir.0, &members, 0, &At(day(8, 41, 0)), "runner-setups")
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
            fixture,
            dir,
            no_trades: Vec::new(),
            links: Vec::new(),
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

    fn boot(&mut self, at: i64) {
        let config = config(&self.lake, &self.backfilled, &self.fixture);
        let runtime = self.runtime.as_mut().expect("runtime");
        let mut runner = Runner::boot(runtime, config, time(at)).expect("the runner boots");
        // The fixture's thin card grades its pairs C or D; these tests are about the scan's own
        // trigger path, so its triggers are kept on it, the entry grades admit C (FIX-1025 C1: one
        // set for the pass, the planner and the floor) and the pass seats nothing — the scan's
        // trigger is the one way in, as before the set was shared (the pass's own tests set
        // `every_grade`; the default A·B policy's is
        // `a_grade_d_candidate_enters_by_no_path_under_the_default_policy`).
        runner.set_resting_policy(scan_path_grades());
        self.runner = Some(runner);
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
        self.no_trades.extend(
            report
                .no_trade_rows
                .iter()
                .map(|row| serde_json::to_string(row).expect("a no-trade row")),
        );
        self.links.extend(report.plan_links.iter().map(|link| {
            (
                link.item.kind().code().to_owned(),
                link.parent.clone(),
                serde_json::to_string(&link.item).expect("a link item"),
            )
        }));
        report
    }

    /// The items of the reported links of `kind`, in issuance order.
    fn link_items(&self, kind: &str) -> Vec<String> {
        self.links
            .iter()
            .filter(|(of, _, _)| of == kind)
            .map(|(_, _, item)| item.clone())
            .collect()
    }

    /// Every reported link's item, in issuance order.
    fn all_link_items(&self) -> Vec<String> {
        self.links.iter().map(|(_, _, item)| item.clone()).collect()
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

    /// The broker's position of `instrument` and its orders — execd's own as
    /// the broker would state them ([`Rig::mirror`]) — handed to the runtime.
    fn reconcile_on(&mut self, instrument: &str, held: i64, at: i64) {
        let orders = self.mirror(instrument);
        let observation = ReconcileObservation {
            observation_id: format!("obs-{instrument}-{at}"),
            account_id: ACCOUNT.to_string(),
            instrument_id: InstrumentId::new(instrument).unwrap(),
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

    /// [`Rig::reconcile_on`] every instrument holding nothing.
    fn reconcile_flat(&mut self, at: i64) {
        for instrument in INSTRUMENTS {
            self.reconcile_on(instrument, 0, at);
        }
    }

    /// [`Rig::reconcile_flat`] again once truth is already `MATCHED`, pumped
    /// a second on.
    fn renew_flat(&mut self, at: i64) {
        self.reconcile_flat(at);
        self.pump(at + NS);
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

    /// execd's orders of `instrument` as the broker would state them: those a
    /// venue took.
    fn mirror(&self, instrument: &str) -> Vec<ObservedOrder> {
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
                record.intent().instrument_id().as_str() == instrument
                    && !matches!(record.state(), OrderState::Intent | OrderState::Preflight)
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

    /// The entry state of `id` as the scan holds it.
    fn entry_of(&mut self, id: &CandidateId) -> Option<EntryState> {
        self.runner()
            .scan()
            .candidates()
            .get(id)
            .and_then(|record| record.entry())
    }

    /// The C4 candidate's entry state.
    fn entry(&mut self) -> Option<EntryState> {
        self.entry_of(&candidate())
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

/// The intents the last tick's commit admitted, in admission order.
fn admitted_all(report: &TickReport) -> Vec<String> {
    report
        .receipt
        .as_ref()
        .map(|receipt| receipt.admitted.clone())
        .unwrap_or_default()
}

/// The one intent the last tick's commit admitted.
fn admitted(report: &TickReport) -> Option<String> {
    match admitted_all(report).as_slice() {
        [intent] => Some(intent.clone()),
        _ => None,
    }
}

/// What the file says about the candidates, the lots' holds and broker
/// truth, for a failure message.
fn explain(rig: &Rig) -> String {
    let records = rig.strings("SELECT record_json FROM candidate_record");
    let rows = &rig.no_trades;
    let holds = rig.strings(
        "SELECT decided_at_ns || ' ' || cause || ' ' || reason || ' ' || detail_json \
         FROM manage_hold_record ORDER BY decided_at_ns, ordinal",
    );
    let truth = rig.strings(
        "SELECT instrument_id || ' ' || state || ' ' || observed_at_ns || ' ' || valid_until_ns \
         || ' ' || evidence_json FROM execution_truth",
    );
    format!(
        "candidates: {records:#?}\nno-trade rows: {rows:#?}\nholds: {holds:#?}\ntruth: {truth:#?}"
    )
}

/// Each capability common truth holds for `instrument` at `at`, with the
/// instant its fact occurred — for a failure message.
fn held(rig: &mut Rig, instrument: &str, at: i64) -> Vec<(String, i64)> {
    let view = rig
        .runner()
        .truth()
        .view(MarketId::Kr, instrument, 0, at)
        .expect("a view");
    view.facts
        .iter()
        .map(|(id, fact)| (id.0.clone(), fact.occurred_at_ns))
        .collect()
}

/// The session activity common truth holds for `instrument` at `at`.
fn activity(rig: &mut Rig, instrument: &str, at: i64) -> NormalizedFact {
    let view = rig
        .runner()
        .truth()
        .view(MarketId::Kr, instrument, 0, at)
        .expect("a view");
    view.facts
        .get(&CapabilityId(SESSION_ACTIVITY.into()))
        .map(|fact| (**fact).clone())
        .expect("the session activity is derived")
}

/// The `CAPITAL_DECISION` link the runtime stored for `id` decided at `at`:
/// its engine delivery sequence and its numbers.
fn capital_link(rig: &Rig, id: &CandidateId, at: i64) -> (i64, BTreeMap<String, i64>) {
    link_by_id(rig, &format!("capital:{id}@{at}"))
}

/// The `CAPITAL_DECISION` link of a starter of `id` decided at `at` (decision h): it sizes the
/// whole plan — `qty` the starter, `planned_qty` the plan, the main leg the difference.
fn starter_capital_link(rig: &Rig, id: &CandidateId, at: i64) -> (i64, BTreeMap<String, i64>) {
    link_by_id(rig, &format!("capital:starter:{id}@{at}"))
}

/// The `CAPITAL_DECISION` link whose id is `wanted`.
fn link_by_id(rig: &Rig, wanted: &str) -> (i64, BTreeMap<String, i64>) {
    let items = rig.link_items("CAPITAL_DECISION");
    let item: Value = items
        .iter()
        .map(|item| serde_json::from_str::<Value>(item).expect("an item"))
        .find(|item| item["id"] == wanted)
        .unwrap_or_else(|| panic!("no capital link {wanted} among {items:?}"));
    let numbers = item["numeric"]
        .as_array()
        .expect("numbers")
        .iter()
        .map(|number| {
            (
                number["label"].as_str().expect("label").to_owned(),
                number["raw"].as_i64().expect("raw"),
            )
        })
        .collect();
    (
        item["ordering"]["engine_delivery_seq"]
            .as_i64()
            .expect("seq"),
        numbers,
    )
}

/// The numbers of the C4 candidate's `CAPITAL_DECISION` link decided at `at`.
fn capital_numbers(rig: &Rig, at: i64) -> BTreeMap<String, i64> {
    capital_link(rig, &candidate(), at).1
}

/// When an S04 starter of the morning goes out (FIX-1025 D2): the 09:02 tick its scenario
/// appears on, the 08:45 close inside its band ([`morning`]).
fn starter_at() -> i64 {
    day(9, 2, 0)
}

/// The no-trade rows the runner reported for `id`, in decision order: each
/// one's reasons, its missing condition and its decision instant.
fn conditions(rig: &Rig, id: &CandidateId) -> Vec<(Vec<String>, String, i64)> {
    rig.no_trades
        .iter()
        .map(|row| serde_json::from_str::<Value>(row).expect("a row"))
        .filter(|row| row["candidate_id"] == id.as_str())
        .map(|row| {
            (
                row["reasons"]
                    .as_array()
                    .expect("reasons")
                    .iter()
                    .map(|reason| reason.as_str().expect("a reason").to_owned())
                    .collect(),
                row["missing_condition"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                row["decided_at"]["decision_at_ns"]
                    .as_i64()
                    .expect("a decision instant"),
            )
        })
        .collect()
}

/// The morning up to the trigger: boot, warm-up, discovery at 09:01, the
/// scenarios at 09:02 (the 08:45 history close sits over every setup's band —
/// no setup fires), broker truth reconciled for both instruments. FIX-1025 D2
/// (정민님 2026-10-25): no pair waits for broker truth, so an S04 starter whose
/// band holds the 08:45 close is drafted at once, on the 09:02 tick — the one
/// admission before the trigger. Returns what the morning admitted.
fn morning(rig: &mut Rig) -> Vec<String> {
    rig.boot(day(8, 55, 0));
    let mut started = Vec::new();
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        let report = rig.tick(at);
        let admitted = admitted_all(&report);
        assert!(
            admitted
                .iter()
                .all(|intent| at == day(9, 2, 0) && intent.starts_with("starter:")),
            "nothing but a starter on the scenario tick before the trigger: {report:?}"
        );
        started.extend(admitted);
    }
    for pick in rig.fixture.picks.clone() {
        assert_eq!(
            rig.entry_of(&pick.candidate()),
            Some(EntryState::Watch),
            "{}",
            explain(rig)
        );
    }
    rig.reconcile_flat(day(9, 15, 0) + NS / 2);
    started
}

/// [`morning`], then the 09:15 bar closing in the band: T4 fires and the
/// planner orders the C4 ladder's first tranche at `E`. Returns the admitted
/// entry.
fn to_the_trigger(rig: &mut Rig) -> String {
    morning(rig);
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
    let lake = lake_with(&[]);
    let mut rig = Rig::new(&lake.0, Fixture::s03s(&[C4]));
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
    rig.reconcile_flat(next_day(9, 15, 0) + NS / 2);
    let again = rig.tick(next_day(9, 15, 1));
    let truth = held(&mut rig, INSTRUMENT, next_day(9, 15, 1));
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

/// The planning pass over every grade that enters (A, B and C — a D card is under the score's
/// threshold and parked, whatever the set): what the fixture's card grades the pair is not what
/// these tests rest on (the A/B default is `runner/resting.rs`'s unit test and
/// `a_grade_d_candidate_enters_by_no_path_under_the_default_policy`).
fn every_grade() -> RestingPolicy {
    RestingPolicy::new(["A", "B", "C"].map(str::to_owned), 5, 3).expect("a policy")
}

/// The scan's own trigger path ([`Rig::boot`]): entries admitted at A, B and C (FIX-1025 C1's one
/// set), no seat in the planning pass, the scan's triggers of a resting playbook kept.
fn scan_path_grades() -> RestingPolicy {
    RestingPolicy::new(["A", "B", "C"].map(str::to_owned), 0, 0)
        .expect("a policy")
        .keeping_scan_triggers()
}

/// The first of `ticks` whose commit admitted one intent — its instant, the intent and the
/// report; every tick before it admitted none.
fn first_admitted(rig: &mut Rig, ticks: &[i64]) -> Option<(i64, String, TickReport)> {
    for &at in ticks {
        let report = rig.tick(at);
        if let Some(entry) = admitted(&report) {
            return Some((at, entry, report));
        }
        assert!(admitted_all(&report).is_empty(), "{report:?}");
    }
    None
}

/// The planning pass's morning over every grade: boot, the warm-up and discovery ticks (the
/// fixture's scenario is made at 09:02), then the first tick that admits — the pass's draft,
/// there being no trigger: FIX-1025 D2, no pair waits for broker truth, so it is the 09:02 tick
/// the scenario appears on. Returns its instant, intent and report.
fn to_the_pass(rig: &mut Rig) -> (i64, String, TickReport) {
    rig.boot(day(8, 55, 0));
    rig.runner().set_resting_policy(every_grade());
    let placed = first_admitted(
        rig,
        &[day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)],
    )
    .unwrap_or_else(|| panic!("the pass placed nothing\n{}", explain(rig)));
    assert_eq!(placed.0, day(9, 2, 0), "the scenario's own tick (D2)");
    placed
}

/// FIX-1021 A3 (정민님 2026-10-21 "애초에 시나리오 세우고 주문 걸어두는거 아니야?"): the planning
/// pass rests the C4 pair's first tranche as a `DAY` limit at `E` the tick its scenario appears
/// (the fixture's scenario is made at 09:02 — no `M15` bar in its band, no trigger) and judges it
/// once: the next tick places nothing more. The close ends the `DAY` order, the candidate waits
/// again, and the next session's KR batch (from 08:45 inside the 08:30 call — OVERHAUL-1103 O-6 —
/// before any bar of the day) places it again: one order a session, never two; nothing is placed
/// at 08:31. (The window's 08:30 edge is `extended_hours`' unit test.)
#[test]
fn the_planning_pass_rests_the_entry_at_e_before_the_open_each_session() {
    let lake = lake_with(&[]);
    let mut rig = Rig::new(&lake.0, Fixture::s03s(&[C4]));
    let (at, entry, report) = to_the_pass(&mut rig);
    // Drafted and admitted on the 09:02 tick its scenario appeared (D2): the intent keeps its
    // draft's instant.
    assert!(
        entry.starts_with(&format!("buy:{}@", candidate())),
        "{entry}"
    );
    assert_eq!(report.resting[0].resting, [candidate().as_str().to_owned()]);
    rig.pump(at + 100 * MS);
    let numbers = capital_numbers(&rig, at);
    assert_eq!(numbers["limit"], ENTRY, "rests at E");
    assert_eq!(rig.entry(), Some(EntryState::OrderPending));

    // The venue takes it. Judged once: the next tick places nothing more.
    let mut venue = Resting::until(day(15, 30, 0));
    rig.drive(&entry, &mut venue, at + 200 * MS);
    assert_eq!(rig.order_state(&entry), OrderState::Ack);
    let again = rig.tick(at + 30 * NS);
    assert!(admitted_all(&again).is_empty(), "{again:?}");

    // The close ends the DAY order.
    rig.drive(&entry, &mut venue, day(15, 30, 0));
    assert_eq!(rig.order_state(&entry), OrderState::Cancelled);
    rig.tick(day(15, 30, 1));
    assert_eq!(rig.entry(), Some(EntryState::Watch), "{}", explain(&rig));
    dart_snapshot(&lake.0.join("acc_inputs"), "2026-09-22");

    // The next session's pre-open places it again — from the KR batch at 08:45 (OVERHAUL-1103
    // O-6: after the 08:15 D1, the main scan and the 08:33 AI selection), not at the opening
    // call's 08:30 start.
    rig.renew_flat(next_day(8, 30, 30));
    let early = rig.tick(next_day(8, 31, 0));
    assert!(
        admitted_all(&early).is_empty(),
        "nothing before the 08:45 batch: {early:?}"
    );
    rig.renew_flat(next_day(8, 44, 30));
    let window = [next_day(8, 45, 0), next_day(8, 46, 0), next_day(8, 47, 0)];
    let (next_at, next, _) = first_admitted(&mut rig, &window)
        .unwrap_or_else(|| panic!("not placed again\n{}", explain(&rig)));
    assert_eq!(next, format!("buy:{}@{next_at}", candidate()));
}

/// Commits one `kis_ksd` corporate action row of the fixture's instrument (its symbol master id):
/// `kind` with `ratio` new shares for old, ex `ex`, public and received at `known_ns`.
fn commit_basis_action(
    lake: &Path,
    kind: &'static str,
    ratio: (i64, i64),
    ex: NaiveDate,
    known_ns: i64,
) {
    use stock_domain::canonical::{CorporateActionRow, corporate_actions_batch};
    use stock_lake::commit::{CommitRequest, commit_partition};
    let ids = kr_status::list_tickers(lake, &[INSTRUMENT], known_ns);
    let ex_days = i32::try_from((ex - date("1970-01-01")).num_days()).expect("date");
    let row = CorporateActionRow {
        action_row_id: "kis_ksd:runner-setups:basis:r0",
        action_id: "kis_ksd:runner-setups:basis",
        record_kind: "RAW_EVENT",
        instrument_id: &ids[INSTRUMENT],
        action_kind: kind,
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
        source_revision: "kis_ksd:runner-setups:0",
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
        writer_id: "runner-setups",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("corporate actions committed");
}

/// OVERHAUL-1103 O-21: a waiting candidate's scenario is stated on the lane it was built on, and a
/// corporate action that re-bases the lane before it fills voids its numbers — a 5:1 split leaves
/// `E` five times the market, a 0.9 bonus issue 11 % over it. The C4 pair rests at `E` on 09-22 and
/// is ended by the close as in [`the_planning_pass_rests_the_entry_at_e_before_the_open_each_session`];
/// that evening an action ex 09-23 is published. The first tick of 09-23 closes the candidate
/// (`STRUCTURE_LOST`, `close_code:SCENARIO_BASIS_MOVED` with the action), and the 08:45 batch
/// places nothing on the old basis. With no action the candidate stays and is placed again.
#[test]
fn an_unfilled_candidate_closes_when_its_price_basis_moves() {
    for action in [
        Some(("SPLIT", (5, 1))),
        Some(("BONUS_ISSUE", (10, 9))),
        None,
    ] {
        let lake = lake_with(&[]);
        let mut rig = Rig::new(&lake.0, Fixture::s03s(&[C4]));
        let (at, entry, _) = to_the_pass(&mut rig);
        rig.pump(at + 100 * MS);
        let mut venue = Resting::until(day(15, 30, 0));
        rig.drive(&entry, &mut venue, at + 200 * MS);
        rig.drive(&entry, &mut venue, day(15, 30, 0));
        assert_eq!(rig.order_state(&entry), OrderState::Cancelled);
        rig.tick(day(15, 30, 1));
        assert_eq!(rig.entry(), Some(EntryState::Watch), "{}", explain(&rig));
        dart_snapshot(&lake.0.join("acc_inputs"), "2026-09-22");
        if let Some((kind, ratio)) = action {
            commit_basis_action(&lake.0, kind, ratio, date("2026-09-23"), day(18, 0, 0));
        }

        let morning = rig.tick(next_day(8, 0, 0));
        let open = |rig: &mut Rig| {
            rig.runner()
                .scan()
                .candidates()
                .get(&candidate())
                .is_some_and(|record| record.is_open())
        };
        match action {
            Some((kind, _)) => {
                let closed = morning
                    .candidates_closed
                    .iter()
                    .find(|closed| closed.candidate_id == candidate())
                    .unwrap_or_else(|| panic!("{kind}: not closed {morning:?}\n{}", explain(&rig)));
                assert_eq!(
                    closed.why,
                    stock_domain::candidate::CandidateTerminalReason::StructureLost,
                    "{kind}"
                );
                assert!(
                    closed
                        .evidence_refs
                        .iter()
                        .any(|evidence| evidence == "close_code:SCENARIO_BASIS_MOVED"),
                    "{kind}: {:?}",
                    closed.evidence_refs
                );
                assert!(
                    closed
                        .evidence_refs
                        .iter()
                        .any(|evidence| evidence.starts_with(&format!("ca:{kind}:"))),
                    "{kind}: {:?}",
                    closed.evidence_refs
                );
                assert!(!open(&mut rig), "{kind}");
            }
            None => assert!(open(&mut rig), "no action: the candidate stays"),
        }

        rig.renew_flat(next_day(8, 44, 30));
        let mut placed = Vec::new();
        for at in [next_day(8, 45, 0), next_day(8, 46, 0), next_day(8, 47, 0)] {
            placed.extend(admitted_all(&rig.tick(at)));
        }
        match action {
            Some((kind, _)) => assert!(
                placed.is_empty(),
                "{kind}: an order on the old basis: {placed:?}"
            ),
            None => assert_eq!(placed.len(), 1, "no action: placed again {placed:?}"),
        }
    }
}

/// OVERHAUL-1103 O-20 (11-03 22:25 KST: the first US pre-open batch after the 16:37 boot counted 9
/// seated US candidates `no_preview` — their instruments had shown no view since the boot — and
/// rested none of them): a restarted runner computes a ready candidate's list preview from common
/// truth's view of its instrument when no view has come since the boot, the view the boot's own
/// views read (`Runner::fill_list_view_facts`). The C4 pair rests at `E` and is ended by the
/// close as in [`the_planning_pass_rests_the_entry_at_e_before_the_open_each_session`]; the
/// runtime restarts in the evening and no tape of the instrument comes before the next session's
/// 08:45 batch, which places the entry again, nothing counted `no_preview`.
#[test]
fn a_restarted_runner_rests_a_seated_candidate_with_no_new_tape() {
    let lake = lake_with(&[]);
    let mut rig = Rig::new(&lake.0, Fixture::s03s(&[C4]));
    let (at, entry, _) = to_the_pass(&mut rig);
    rig.pump(at + 100 * MS);
    let mut venue = Resting::until(day(15, 30, 0));
    rig.drive(&entry, &mut venue, at + 200 * MS);
    rig.drive(&entry, &mut venue, day(15, 30, 0));
    assert_eq!(rig.order_state(&entry), OrderState::Cancelled);
    rig.tick(day(15, 30, 1));
    assert_eq!(rig.entry(), Some(EntryState::Watch), "{}", explain(&rig));
    dart_snapshot(&lake.0.join("acc_inputs"), "2026-09-22");

    // A new runtime process in the evening: nothing of the instrument comes after it.
    drop(rig.runner.take());
    drop(rig.runtime.take());
    rig.open_runtime(time(day(20, 0, 0)));
    rig.boot(day(20, 0, 0) + MS);
    rig.runner().set_resting_policy(every_grade());
    let first = rig.tick(day(20, 0, 1));
    assert_eq!(rig.entry(), Some(EntryState::Watch), "{}", explain(&rig));
    // No view of the instrument reaches the scan after the boot: the boot's views skip an
    // instrument with an open candidate, and nothing of it is delivered — the case the preview
    // facts are filled for.
    let no_view_of_it = |report: &TickReport| report.views == 0;
    assert!(no_view_of_it(&first), "{first:?}");

    rig.renew_flat(next_day(8, 44, 30));
    let window = [next_day(8, 45, 0), next_day(8, 46, 0), next_day(8, 47, 0)];
    let mut passes = Vec::new();
    let mut placed = None;
    for &at in &window {
        let report = rig.tick(at);
        assert!(no_view_of_it(&report), "a view came: {report:?}");
        passes.extend(report.resting.clone());
        if let Some(entry) = admitted(&report) {
            placed = Some((at, entry));
            break;
        }
    }
    assert!(
        passes.iter().all(|pass| pass.no_preview == 0),
        "a seated candidate counted without a preview: {passes:?}"
    );
    let (next_at, next) = placed.unwrap_or_else(|| {
        panic!(
            "not placed after the restart: {passes:?}\n{}",
            explain(&rig)
        )
    });
    assert_eq!(next, format!("buy:{}@{next_at}", candidate()));
}

/// OVERHAUL-1103 O-15 (2026-11-03, `plan/impl/OVERHAUL-1103.md`): a trigger the scan makes before
/// the entry window leaves the planning pass its draft basis. Live, KR's D1 lands at 08:15 and the
/// scan decides on it before the 08:45 batch: a resting candidate triggered, was refused outside
/// the window and went back to `WATCH` — and its trigger's decision had dropped the scan's
/// `PreviewSource` of it. No view of the instrument came inside the window to make another, so the
/// pass skipped every such candidate `NO_WAITING_DECISION`: no resting order went out before an
/// open from 10-26 to 11-03. Here the C4 pair is placed at `E` and ended by the close as in
/// [`the_planning_pass_rests_the_entry_at_e_before_the_open_each_session`]; the next session the
/// evening's facts and an 08:00 `M15` bar over the band make a waiting decision at 08:01, the 08:15
/// bar in the band fires T4 at 08:20 and, outside the window, it is refused or released unplanned,
/// and nothing of the instrument arrives after it: the 08:45 batch places the entry at `E`, drafted
/// from the 08:20 trigger's read set.
#[test]
fn a_trigger_before_the_window_leaves_the_pass_its_draft() {
    let lake = lake_with(&[]);
    // The next session's `M15` bars before the window — the route serves again after two clean
    // facts ([`tape_facts`]): 08:00 closing over the band, 08:15 in it.
    let fixture = Fixture::s03s(&[C4]).taping(vec![
        m15(
            INSTRUMENT,
            next_day(8, 0, 0),
            [10_000, 10_050, 9_950, 10_000],
        ),
        m15(
            INSTRUMENT,
            next_day(8, 15, 0),
            [10_000, 10_010, 9_880, IN_BAND],
        ),
    ]);
    let mut rig = Rig::new(&lake.0, fixture);
    let (at, entry, _) = to_the_pass(&mut rig);
    rig.pump(at + 100 * MS);
    let mut venue = Resting::until(day(15, 30, 0));
    rig.drive(&entry, &mut venue, at + 200 * MS);
    assert_eq!(rig.order_state(&entry), OrderState::Ack);
    rig.drive(&entry, &mut venue, day(15, 30, 0));
    assert_eq!(rig.order_state(&entry), OrderState::Cancelled);
    rig.tick(day(15, 30, 1));
    assert_eq!(rig.entry(), Some(EntryState::Watch), "{}", explain(&rig));
    dart_snapshot(&lake.0.join("acc_inputs"), "2026-09-22");
    let decided = |rig: &mut Rig| {
        rig.runner()
            .scan()
            .candidates()
            .get(&candidate())
            .and_then(|record| record.decision())
            .map(|mark| mark.at_ns)
    };

    // 08:01: the evening's facts and the 08:00 bar — a waiting decision.
    let waited = rig.tick(next_day(8, 1, 0));
    assert!(admitted_all(&waited).is_empty(), "{waited:?}");
    assert_eq!(
        decided(&mut rig),
        Some(next_day(8, 1, 0)),
        "{}",
        explain(&rig)
    );
    assert_eq!(rig.entry(), Some(EntryState::Watch));

    // 08:20: the 08:15 bar in the band fires T4 before the window; the trigger is refused or
    // released unplanned there and the candidate waits again.
    let fired_at = next_day(8, 20, 0);
    rig.renew_flat(next_day(8, 19, 30));
    let fired = rig.tick(fired_at);
    assert!(admitted_all(&fired).is_empty(), "{fired:?}");
    assert_eq!(decided(&mut rig), Some(fired_at), "{}", explain(&rig));
    assert_eq!(rig.entry(), Some(EntryState::Watch), "{}", explain(&rig));
    let refused = conditions(&rig, &candidate())
        .into_iter()
        .any(|(reasons, _, decided_at)| {
            decided_at == fired_at && reasons.iter().any(|reason| reason == "SAFETY_DENY")
        });
    let unplanned = fired
        .triggers_unplanned
        .contains(&candidate().as_str().to_owned());
    assert!(
        refused || unplanned,
        "the scan triggered at 08:20 and the trigger was released: {fired:?}\n{}",
        explain(&rig)
    );

    // The window's batch, broker truth renewed and no view of the instrument: the pass drafts
    // from the trigger's decision and rests the entry at E.
    rig.renew_flat(next_day(8, 44, 30));
    let batch_at = next_day(8, 45, 0);
    let batch = rig.tick(batch_at);
    let skipped: Vec<&(String, String)> = batch
        .resting
        .iter()
        .flat_map(|pass| &pass.skipped)
        .collect();
    assert!(
        skipped
            .iter()
            .all(|(_, why)| !why.contains("NO_WAITING_DECISION")),
        "the pass lost its draft basis: {skipped:?}"
    );
    let placed = admitted(&batch)
        .unwrap_or_else(|| panic!("not placed: {:?}\n{}", batch.resting, explain(&rig)));
    assert_eq!(placed, format!("buy:{}@{batch_at}", candidate()));
    assert_eq!(batch.resting[0].resting, [candidate().as_str().to_owned()]);
    assert_eq!(
        decided(&mut rig),
        Some(fired_at),
        "no decision inside the window: the draft is the trigger's"
    );
    rig.pump(batch_at + 100 * MS);
    assert_eq!(
        capital_numbers(&rig, batch_at)["limit"],
        ENTRY,
        "rests at E"
    );
}

/// FIX-1021 A3 (정민님 2026-10-21 "그래 그렇게 하고" — limits for A/B only, C/D watch; FIX-1025
/// C2/C3 2026-10-25 "매매 등급도 A,B등급만"): under the default policy the fixture's pair (its card
/// C) enters by no path — the grade floor parks it, the pass seats it nowhere, and a trigger of it
/// is refused or released unplanned.
#[test]
fn a_grade_d_candidate_enters_by_no_path_under_the_default_policy() {
    let lake = lake_with(&[]);
    let mut rig = Rig::new(&lake.0, Fixture::s03s(&[C4]));
    rig.boot(day(8, 55, 0));
    rig.runner().set_resting_policy(RestingPolicy::default());
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0)] {
        rig.tick(at);
    }
    rig.reconcile_flat(day(9, 1, 30));
    for at in [day(9, 2, 0), day(9, 3, 0), day(9, 15, 1), day(9, 30, 1)] {
        let report = rig.tick(at);
        assert!(admitted_all(&report).is_empty(), "{report:?}");
        assert!(
            report.resting.iter().all(|pass| pass.resting.is_empty()),
            "{report:?}"
        );
    }
}

/// FIX-1021 A3 (정민님 2026-10-21 "E 근처에서 그냥 무효화 조건 있는지만 판단"): the resting entry
/// the pass placed, nothing bought, meets a print at its hard stop (`H` 9,300 — 9,290 at 09:20):
/// the tick asks the entry to cancel (one cancel, never a sell — the lot holds nothing to protect)
/// and closes the candidate, so no later pass places it again.
#[test]
fn a_resting_entry_at_its_hard_stop_is_withdrawn_and_its_candidate_closes() {
    let lake = lake_with(&[print(day(9, 20, 0), STOP - 10)]);
    let mut rig = Rig::new(&lake.0, Fixture::s03s(&[C4]));
    let (at, entry, _) = to_the_pass(&mut rig);
    rig.pump(at + 100 * MS);
    let mut venue = Resting::until(day(15, 30, 0));
    rig.drive(&entry, &mut venue, at + 200 * MS);
    assert_eq!(rig.order_state(&entry), OrderState::Ack);
    for tick in [day(9, 10, 1), day(9, 15, 1)] {
        let report = rig.tick(tick);
        assert_eq!(report.cancels, 0, "{report:?}");
    }
    rig.reconcile_on(INSTRUMENT, 0, day(9, 19, 30));
    let breached = rig.tick(day(9, 20, 1));
    assert_eq!(breached.cancels, 1, "{breached:?}\n{}", explain(&rig));
    assert!(admitted_all(&breached).is_empty(), "no sell, no new entry");
    let closed = rig
        .runner()
        .scan()
        .candidates()
        .get(&candidate())
        .is_some_and(|record| !record.is_open());
    assert!(closed, "{}", explain(&rig));
}

// ── the ladder's legs ───────────────────────────────────────────────────────

/// STR-31 §4 "Ladders": once the first tranche fills the candidate is
/// `ACTIVE`, and a print inside leg2's 1 % band (9,700 × 1.01 = 9,797) rests
/// leg2 at its price for its planned shares — the legs fixed at discovery,
/// nothing added below them.
#[test]
fn a_filled_ladder_entry_rests_its_next_leg_on_the_band() {
    let lake = lake_with(&[print(day(9, 20, 0), 9_790)]);
    let mut rig = Rig::new(&lake.0, Fixture::s03s(&[C4]));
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

    rig.reconcile_on(INSTRUMENT, shares, day(9, 19, 0));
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

// ── T5 on a signal bar ──────────────────────────────────────────────────────

/// STR-31 §4 (T5 row): the C5 pair fires on any trigger-TF high at or over
/// `E` since the scenario was ready — the 09:00–09:15 bar began before it, so
/// the 09:15–09:30 bar's high fires it — and the order chases to its rule's
/// pullback cap, `⌊E × 1.01⌋` on the grid = 9,990, with no RVOL read: the
/// session activity has no RVOL baseline here at all.
#[test]
fn t5_touch_ignores_rvol() {
    let c5 = Pick::s03s(INSTRUMENT, "C5_H2_PULLBACK", Timing::SignalBar);
    let lake = lake_with(&[print(day(9, 30, 0), 9_920)]);
    let fixture = Fixture::s03s(&[c5]).taping(vec![m15(
        INSTRUMENT,
        day(9, 30, 0),
        [9_950, 9_960, 9_900, 9_920],
    )]);
    let mut rig = Rig::new(&lake.0, fixture);
    morning(&mut rig);
    let early = rig.tick(day(9, 15, 1));
    assert!(
        admitted_all(&early).is_empty(),
        "the bar that began before ready fires nothing: {early:?}"
    );
    // Broker truth is valid ten minutes: renewed before the touch.
    rig.renew_flat(day(9, 29, 59));
    let touch = rig.tick(day(9, 30, 1));
    let entry = admitted(&touch).unwrap_or_else(|| {
        panic!(
            "the T5 entry was not admitted: {touch:?}\n{}",
            explain(&rig)
        )
    });
    assert_eq!(entry, format!("buy:{}@{}", c5.candidate(), day(9, 30, 1)));
    let (_, numbers) = capital_link(&rig, &c5.candidate(), day(9, 30, 1));
    assert_eq!(
        numbers["limit"], 9_990,
        "pullback 100 bp, floored on the grid"
    );
    assert!(!numbers.contains_key("x_line"), "one tranche, no ladder");
    let activity = held(&mut rig, INSTRUMENT, day(9, 30, 1));
    assert!(
        activity
            .iter()
            .any(|(capability, _)| capability == SESSION_ACTIVITY),
        "the session activity is derived: {activity:?}"
    );
}

// ── the capital priority ────────────────────────────────────────────────────

/// The engine delivery sequence of the reported link of `kind` naming `id`.
fn link_seq(rig: &Rig, kind: &str, id: &str) -> i64 {
    let items = rig.link_items(kind);
    items
        .iter()
        .map(|item| serde_json::from_str::<Value>(item).expect("an item"))
        .find(|item| item["id"] == id)
        .unwrap_or_else(|| panic!("no {kind} link {id} among {items:?}"))["ordering"]
        ["engine_delivery_seq"]
        .as_i64()
        .expect("seq")
}

/// Lead 46 L5 (was STR-31 §5's rank order): two setup pairs trigger in one tick, D1's entry
/// key the earlier (the tape's `ENTRY_PM_INTENT` links say so), and the planner arbitrates them
/// by the cards' grade, then score, then the entry key — the table's rank (C3 first) orders
/// nothing. Both are granted, the tape states the order (the capital decision first arbitrated
/// takes the earlier delivery sequence), and each link still states its pair's rank and cap as
/// the table gives them.
#[test]
fn the_cards_then_the_entry_key_order_same_tick_requests() {
    let (c3_rank, c3_cap) = s03s_t4("C3_SMA50_FIRST_TOUCH");
    let (d1_rank, _) = s03s_t4("D1_BOX_BOTTOM");
    assert!(
        c3_rank < d1_rank,
        "the table ranks C3 first: {c3_rank} {d1_rank}"
    );
    let d1 = Pick::s03s(OTHER, "D1_BOX_BOTTOM", Timing::LimitAtLine);
    let c3 = Pick::s03s(INSTRUMENT, "C3_SMA50_FIRST_TOUCH", Timing::LimitAtLine);
    let lake = lake_with(&[]);
    let mut rig = Rig::new(&lake.0, Fixture::s03s(&[d1, c3]));
    morning(&mut rig);
    let at = day(9, 15, 1);
    let trigger = rig.tick(at);
    let admitted = admitted_all(&trigger);
    assert_eq!(admitted.len(), 2, "{trigger:?}\n{}", explain(&rig));
    let entry_of = |pick: &Pick| format!("entry:{}@{at}", pick.candidate());
    assert!(
        link_seq(&rig, "ENTRY_PM_INTENT", &entry_of(&d1))
            < link_seq(&rig, "ENTRY_PM_INTENT", &entry_of(&c3)),
        "D1's entry key is the earlier"
    );
    let (c3_seq, c3_numbers) = capital_link(&rig, &c3.candidate(), at);
    let (d1_seq, d1_numbers) = capital_link(&rig, &d1.candidate(), at);
    // Grade A → D (none stated: the base B), then the higher score; equal → D1's earlier key.
    let place = |numbers: &BTreeMap<String, i64>| {
        let grade = ["a", "b", "c", "d"]
            .iter()
            .position(|grade| numbers.get(&format!("score_grade_{grade}")) == Some(&1))
            .unwrap_or(1);
        (
            grade,
            std::cmp::Reverse(numbers.get("score_ppm").copied().unwrap_or(0)),
        )
    };
    let c3_first = place(&c3_numbers) < place(&d1_numbers);
    assert_eq!(
        c3_seq < d1_seq,
        c3_first,
        "grade, score, then the entry key: C3 {c3_numbers:?} D1 {d1_numbers:?}"
    );
    assert_eq!(c3_numbers["capital_rank"], c3_rank);
    assert_eq!(d1_numbers["capital_rank"], d1_rank);
    assert_eq!(c3_numbers["setup_cap"], c3_cap);
    assert_eq!(c3_numbers["setup_open"], 0);
}

/// No per-pair concurrency cap (정민님 2026-10-13 03:0x, the account limits
/// alone arbitrate) — here a table whose C4 row says `max_concurrent` 1. Two
/// C4 candidates trigger in one tick and both are ordered: the first in the
/// capital order (the same card's grade and score, so the earlier entry key) finds the pair
/// empty, `setup_open` 0; the second finds the first's grant, `setup_open` 1,
/// and its capital link records `setup_cap_reached` — a record, no
/// `CAPITAL_DENY` row.
#[test]
fn setup_cap_reached_is_recorded_not_refused() {
    let one = C4;
    let other = Pick::s03s(OTHER, "C4_SUPPORT_ZONE", Timing::LimitAtLine);
    let table = edited_table(|document| {
        for row in document["rows"].as_array_mut().expect("rows") {
            if row["setup"] == "C4_SUPPORT_ZONE"
                && row["package"] == "S03S_SWING_PULLBACK_BUY@1.1.0"
            {
                row["max_concurrent"] = json!(1);
            }
        }
    });
    let lake = lake_with(&[]);
    let mut fixture = Fixture::s03s(&[one, other]);
    fixture.table = table;
    let mut rig = Rig::new(&lake.0, fixture);
    morning(&mut rig);
    let at = day(9, 15, 1);
    let trigger = rig.tick(at);
    let mut entries = admitted_all(&trigger);
    entries.sort();
    let mut both = vec![
        format!("buy:{}@{at}", one.candidate()),
        format!("buy:{}@{at}", other.candidate()),
    ];
    both.sort();
    assert_eq!(entries, both, "{trigger:?}\n{}", explain(&rig));
    let (one_seq, one_numbers) = capital_link(&rig, &one.candidate(), at);
    let (other_seq, other_numbers) = capital_link(&rig, &other.candidate(), at);
    let (first, second) = if one_seq < other_seq {
        (one_numbers, other_numbers)
    } else {
        (other_numbers, one_numbers)
    };
    assert_eq!(first["setup_cap"], 1);
    assert_eq!(first["setup_open"], 0);
    assert!(!first.contains_key("setup_cap_reached"), "{first:?}");
    assert_eq!(second["setup_cap"], 1);
    assert_eq!(second["setup_open"], 1, "the first's grant counts");
    assert_eq!(second["setup_cap_reached"], 1, "{second:?}");
    assert_eq!(second["granted"], second["requested"], "granted in full");
    for pick in [one, other] {
        let rows = conditions(&rig, &pick.candidate());
        assert!(
            rows.iter().all(|(reasons, _, decided)| *decided != at
                || !reasons.iter().any(|reason| reason == "CAPITAL_DENY")),
            "{rows:?}"
        );
    }
}

// ── T3 and T6: the session after ready ──────────────────────────────────────

/// STR-31 §4 (T3 and T6 rows, S09): both wait for a regular session that
/// opened after the scenario was ready. The day the scenarios attach (09:02)
/// fires neither, though its 09:15 bar sits in every band and the last daily
/// close (10,000 on 09-21) is over `E`. The next session, once its trigger
/// lane is served (09:15), both order, chasing to the pullback cap
/// `⌊E × 1.01⌋` on the grid = 9,990: T3 on the latest completed daily close
/// (9,950 on 09-22, at or over `E` and over `X × (1 − b)`), its capital link
/// stamped `t3_next_session`, and T6 as the first session after ready. Their
/// `DAY` orders end unfilled at the close and both wait again; the session
/// after, T3 orders again on 09-23's close (9,950) and T6 does not — its one
/// session has passed: a decided `ENTRY_NOT_TRIGGERED` on the view T3 fired
/// on, not an undecidable input.
#[test]
fn t3_t6_orders_next_session_t6_once() {
    let t3 = Pick::s09(INSTRUMENT, "E3_CRR_RECLAIM", Timing::CloseConfirm);
    let t6 = Pick::s09(OTHER, "E4_RSI2_OVERSOLD", Timing::AtClose);
    let lake = lake_with(&[]);
    let mut rig = Rig::new(&lake.0, Fixture::s09(&[t3, t6]));
    morning(&mut rig);
    let ready_day = rig.tick(day(9, 15, 1));
    assert!(
        admitted_all(&ready_day).is_empty(),
        "the session ready fell in fires neither: {ready_day:?}\n{}",
        explain(&rig)
    );
    rig.tick(day(15, 30, 1));
    dart_snapshot(&lake.0.join("acc_inputs"), "2026-09-22");

    // The next session: both order.
    rig.tick(next_day(9, 0, 1));
    // Nothing changed at the broker since the last answer: a renewal.
    rig.renew_flat(next_day(9, 14, 59));
    let at = next_day(9, 15, 1);
    let next = rig.tick(at);
    let mut entries = admitted_all(&next);
    entries.sort();
    let mut expected = vec![
        format!("buy:{}@{at}", t3.candidate()),
        format!("buy:{}@{at}", t6.candidate()),
    ];
    expected.sort();
    assert_eq!(entries, expected, "{next:?}\n{}", explain(&rig));
    rig.pump(at + 100 * MS);
    let (_, t3_numbers) = capital_link(&rig, &t3.candidate(), at);
    let (_, t6_numbers) = capital_link(&rig, &t6.candidate(), at);
    assert_eq!(t3_numbers["limit"], 9_990, "the pullback cap, floored");
    assert_eq!(t6_numbers["limit"], 9_990);
    assert_eq!(t3_numbers["t3_next_session"], 1);
    assert!(!t6_numbers.contains_key("t3_next_session"));

    // Both rest and end unfilled at the close: both wait again.
    let mut venues: Vec<Resting> = entries
        .iter()
        .map(|_| Resting::until(next_day(15, 30, 0)))
        .collect();
    for (entry, venue) in entries.iter().zip(venues.iter_mut()) {
        rig.drive(entry, venue, at + 200 * MS);
        assert_eq!(rig.order_state(entry), OrderState::Ack);
    }
    rig.tick(at + NS);
    for pick in [t3, t6] {
        assert_eq!(
            rig.entry_of(&pick.candidate()),
            Some(EntryState::OrderPending)
        );
    }
    for (entry, venue) in entries.iter().zip(venues.iter_mut()) {
        rig.drive(entry, venue, next_day(15, 30, 0));
        assert_eq!(rig.order_state(entry), OrderState::Cancelled);
    }
    rig.tick(next_day(15, 30, 1));
    for pick in [t3, t6] {
        assert_eq!(
            rig.entry_of(&pick.candidate()),
            Some(EntryState::Watch),
            "{}",
            explain(&rig)
        );
    }
    dart_snapshot(&lake.0.join("acc_inputs"), "2026-09-23");

    // The session after: T3 again, T6 not.
    rig.tick(third_day(9, 0, 1));
    rig.renew_flat(third_day(9, 14, 59));
    let third = third_day(9, 15, 1);
    let again = rig.tick(third);
    assert_eq!(
        admitted_all(&again),
        [format!("buy:{}@{third}", t3.candidate())],
        "{again:?}\n{}",
        explain(&rig)
    );
    rig.pump(third + 100 * MS);
    assert_eq!(
        capital_link(&rig, &t3.candidate(), third).1["t3_next_session"],
        1
    );
    assert_eq!(rig.entry_of(&t6.candidate()), Some(EntryState::Watch));
    let rows = conditions(&rig, &t6.candidate());
    let last = rows.last().expect("T6's rows");
    assert_eq!(last.0, ["ENTRY_NOT_TRIGGERED"], "{rows:?}");
    assert_eq!(last.2, third, "decided on the view T3 fired on: {rows:?}");
}

// ── D3: the ladder fixed at discovery ───────────────────────────────────────

/// STR-31 §4 "Ladders" (D3 on T4, S09): the trigger plans the whole ladder
/// from the frozen `E`, `X`, `H` — the first tranche at `E`, legs at 9,700
/// and 9,600, equal shares. On the way down each leg rests when a print comes
/// inside its 1 % band (9,790 under 9,797; 9,690 under 9,696) and fills; a
/// print under the last leg (9,550 — over `X × (1 − b)` = 9,452.5 and `H`)
/// buys nothing more: the lot holds the three planned tranches, its legs
/// filled and nothing planned below them, its stop still `H`.
#[test]
fn d3_ladder_fixed_at_discovery_never_adds_below() {
    let d3 = Pick::s09(
        INSTRUMENT,
        "D3_DOWNTREND_SUPPORT_LADDER",
        Timing::LimitAtLine,
    );
    let lake = lake_with(&[
        print(day(9, 17, 0), 9_790),
        print(day(9, 19, 0), 9_690),
        print(day(9, 21, 0), 9_550),
    ]);
    let mut rig = Rig::new(&lake.0, Fixture::s09(&[d3]));
    morning(&mut rig);
    let at = day(9, 15, 1);
    let trigger = rig.tick(at);
    let entry = admitted(&trigger)
        .unwrap_or_else(|| panic!("the entry was not admitted: {trigger:?}\n{}", explain(&rig)));
    assert_eq!(entry, format!("buy:{}@{at}", d3.candidate()));
    rig.pump(at + 100 * MS);
    let (_, numbers) = capital_link(&rig, &d3.candidate(), at);
    assert_eq!(numbers["limit"], ENTRY, "T4 rests at E");
    assert_eq!(numbers["x_line"], FLOOR);
    assert_eq!(numbers["planned_rungs_ladder"], 2);
    let shares = numbers["qty"];
    assert_eq!(numbers["planned_qty"], 3 * shares, "equal tranches");
    rig.drive(
        &entry,
        &mut ScriptAdapter::filling_at("F-IN", ENTRY, 10),
        at + 200 * MS,
    );
    rig.tick(at + NS);
    assert_eq!(
        rig.entry_of(&d3.candidate()),
        Some(EntryState::Active),
        "{}",
        explain(&rig)
    );

    // Each leg rests on its band and fills.
    for (leg, printed, fill, held) in [
        (LEG2, day(9, 17, 0), "F-L2", shares),
        (LEG3, day(9, 19, 0), "F-L3", 2 * shares),
    ] {
        rig.reconcile_on(INSTRUMENT, held, printed - 30 * NS);
        let band = rig.tick(printed + NS);
        let order = admitted(&band)
            .unwrap_or_else(|| panic!("no leg at {leg}: {band:?}\n{}", explain(&rig)));
        rig.pump(printed + NS + 100 * MS);
        let record = rig.order(&order);
        assert_eq!(
            record.intent().limit_price(),
            Some(price(leg)),
            "{record:?}"
        );
        assert_eq!(record.intent().qty(), qty(shares), "{record:?}");
        // The venue states the lot's position as the books know it.
        let mut venue = ScriptAdapter::filling_at(fill, leg, 10);
        venue.position_revision = record.intent().expected_position_revision();
        rig.drive(&order, &mut venue, printed + NS + 200 * MS);
        assert_eq!(
            rig.order_state(&order),
            OrderState::Filled,
            "{:?}",
            rig.order(&order)
        );
        rig.tick(printed + 2 * NS);
    }

    // Under the last leg: nothing more.
    rig.reconcile_on(INSTRUMENT, 3 * shares, day(9, 20, 30));
    let under = rig.tick(day(9, 21, 1));
    assert!(
        admitted_all(&under).is_empty(),
        "nothing is added below the plan: {under:?}"
    );
    let lot = rig
        .runner()
        .manage()
        .lots()
        .find(|lot| lot.memory().candidate_id() == &d3.candidate())
        .expect("the lot");
    assert_eq!(lot.state().qty(), qty(3 * shares));
    assert_eq!(lot.state().stop(), Some(price(STOP)));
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
            ("leg2".to_owned(), LEG2, shares, RungStatus::Filled),
            ("leg3".to_owned(), LEG3, shares, RungStatus::Filled),
        ]
    );
}

/// STR-31 v1.15 §4 'C3 profile' (정민님 2026-10-12): C3 in KR enters by the
/// planned rising-quantity ladder — the setup ladder's prices E 9 900, 9 700,
/// 9 600 with the scenario's ATR read back from its cushion (X 9 500 − H
/// 9 300 = 0.5 ATR → ATR 400): 9 600 is 100 under 9 700, nearer than 0.5 ATR,
/// so it goes; money 2:1 on the two left (the planner's `PROFILE_LADDER_WEIGHTS` 2:1:1 over the
/// package's declared 1:2:2, lead 2026-10-22; 정민님 2026-10-25 "1차 비중은 2:1:1"), sized by L = 4 % of the base × the card's grade
/// step (score rule .8: the fixture's readings score C, × 0.75 = 3 %), under
/// the profile's 30 % notional cap (which binds at this narrow stop); the plan
/// is frozen DECLARED_RISING, the entry buys the most, and nothing is added
/// beyond it.
#[test]
fn c3_ladder_2_1_1_fixed_at_discovery() {
    let c3 = Pick::s03s(INSTRUMENT, "C3_SMA50_FIRST_TOUCH", Timing::LimitAtLine);
    let lake = lake_with(&[print(day(9, 17, 0), 9_790), print(day(9, 21, 0), 9_550)]);
    let mut rig = Rig::new(&lake.0, Fixture::s03s(&[c3]));
    morning(&mut rig);
    let at = day(9, 15, 1);
    let trigger = rig.tick(at);
    let entry = admitted(&trigger)
        .unwrap_or_else(|| panic!("the entry was not admitted: {trigger:?}\n{}", explain(&rig)));
    rig.pump(at + 100 * MS);
    let (_, numbers) = capital_link(&rig, &c3.candidate(), at);
    assert_eq!(numbers["limit"], ENTRY, "T4 rests at E");
    assert_eq!(numbers["x_line"], FLOOR);
    assert_eq!(
        numbers["planned_rungs_ladder"], 1,
        "the leg at 9 600 is nearer than 0.5 ATR"
    );
    // Score rule .8 (lead 46 C2 review 4): the grade is the score's — this fixture's readings
    // score C, so L = 4 % × 0.75 of the base (was the forced B under half coverage).
    assert_eq!(numbers["score_grade_c"], 1, "the fixture's card grades C");
    assert_eq!(
        numbers["ladder_profile_loss"],
        OPENING * 3 / 100,
        "L = 4 % × C 0.75 of the base"
    );
    assert_eq!(numbers["ladder_notional_capped"], 1);
    assert_eq!(numbers["final_mult"], 1_000_000, "no axis scales L");
    // FIX-1021 §2-3: the T4 entry hold is gone — the fire notes none.
    assert!(!numbers.contains_key("setup_hold_unjudged"), "{numbers:?}");
    assert!(!numbers.contains_key("setup_press"), "{numbers:?}");
    let shares = numbers["qty"];
    let leg_shares = numbers["planned_qty"] - shares;
    assert!(
        leg_shares < shares,
        "money 2:1 buys the most at E: {numbers:?}"
    );
    assert_eq!(numbers["ladder_weight_leg1"], 2);
    assert_eq!(numbers["ladder_weight_leg2"], 1);
    assert!(numbers["planned_notional"] * 100 <= 30 * OPENING);
    assert!(numbers["planned_risk"] <= OPENING * 4 / 100);
    rig.drive(
        &entry,
        &mut ScriptAdapter::filling_at("F-IN", ENTRY, 10),
        at + 200 * MS,
    );
    rig.tick(at + NS);
    let lot = rig
        .runner()
        .manage()
        .lots()
        .find(|lot| lot.memory().candidate_id() == &c3.candidate())
        .expect("the lot");
    assert_eq!(
        lot.state().ladder().quantities(),
        stock_position::LadderQuantities::DeclaredRising
    );
    let rungs: Vec<(String, i64, i64)> = lot
        .state()
        .ladder()
        .rungs()
        .iter()
        .map(|rung| {
            (
                rung.id().as_str().to_owned(),
                rung.trigger_price().raw(),
                rung.planned_qty().raw(),
            )
        })
        .collect();
    assert_eq!(rungs, [("leg2".to_owned(), LEG2, leg_shares)]);

    // The leg rests on its band and fills; under it nothing more.
    rig.reconcile_on(INSTRUMENT, shares, day(9, 17, 0) - 30 * NS);
    let band = rig.tick(day(9, 17, 0) + NS);
    let order =
        admitted(&band).unwrap_or_else(|| panic!("no leg at {LEG2}: {band:?}\n{}", explain(&rig)));
    rig.pump(day(9, 17, 0) + NS + 100 * MS);
    let record = rig.order(&order);
    assert_eq!(record.intent().limit_price(), Some(price(LEG2)));
    assert_eq!(record.intent().qty(), qty(leg_shares));
    let mut venue = ScriptAdapter::filling_at("F-L2", LEG2, 10);
    venue.position_revision = record.intent().expected_position_revision();
    rig.drive(&order, &mut venue, day(9, 17, 0) + NS + 200 * MS);
    rig.tick(day(9, 17, 0) + 2 * NS);
    rig.reconcile_on(INSTRUMENT, shares + leg_shares, day(9, 20, 30));
    let under = rig.tick(day(9, 21, 1));
    assert!(
        admitted_all(&under).is_empty(),
        "nothing is added below the plan: {under:?}"
    );
}

/// FIX-1021 §2-3 (정민님 2026-10-21 O4: "15분봉 3개를 쳐 보면 45분 뒤에나 매수가 되는건데 그러면
/// 또 다 놓치지"): the T4 entry hold is gone. C3 on its own lines (E 9 800, X 9 400, H 9 200: ATR
/// 400 read back from the cushion) on the tape that pressed the old hold — on the session's pace
/// the closes of the bars ending 09:30 … 10:15 fall 9 945 → 9 930 → 9 910 → 9 880 inside E + 1 ATR
/// — fires the moment the T4 band does (the 10:15 bar, ≤ 9 898): leg 1 goes at E then, not after a
/// release bar, and the fire notes no hold. (A published version's `NOT setup_hold` reads `TRUE`.)
#[test]
fn c3_falling_closes_no_longer_hold_leg_1() {
    let c3 = Pick::s03s(INSTRUMENT, "C3_SMA50_FIRST_TOUCH", Timing::LimitAtLine)
        .lines(9_800, 9_400, 9_200);
    let lake = lake_with(&[
        heavy(day(9, 29, 0), 9_945, 900_000),
        print(day(9, 44, 0), 9_930),
        print(day(9, 59, 0), 9_910),
        print(day(10, 14, 0), 9_880),
    ]);
    paced(&lake.0);
    let tape = vec![
        m15(INSTRUMENT, day(9, 30, 0), [9_950, 9_960, 9_935, 9_945]),
        m15(INSTRUMENT, day(9, 45, 0), [9_945, 9_950, 9_925, 9_930]),
        m15(INSTRUMENT, day(10, 0, 0), [9_930, 9_935, 9_900, 9_910]),
        m15(INSTRUMENT, day(10, 15, 0), [9_910, 9_915, 9_870, 9_880]),
    ];
    let mut rig = Rig::new(&lake.0, Fixture::s03s(&[c3]).taping(tape));
    morning(&mut rig);
    for at in [day(9, 15, 1), day(9, 30, 1), day(9, 45, 1), day(10, 0, 1)] {
        let report = rig.tick(at);
        assert!(
            admitted_all(&report).is_empty(),
            "above the band: {report:?}"
        );
    }
    rig.renew_flat(day(10, 14, 59));
    let at = day(10, 15, 1);
    let fired = rig.tick(at);
    let entry = admitted(&fired).unwrap_or_else(|| {
        panic!(
            "the falling closes hold nothing, leg 1 goes: {fired:?}
{}",
            explain(&rig)
        )
    });
    assert_eq!(entry, format!("buy:{}@{at}", c3.candidate()));
    rig.pump(at + 100 * MS);
    let (_, numbers) = capital_link(&rig, &c3.candidate(), at);
    assert_eq!(numbers["limit"], 9_800);
    assert!(!numbers.contains_key("setup_press"), "{numbers:?}");
    assert!(!numbers.contains_key("setup_hold_unjudged"), "{numbers:?}");
}

/// STR-31 v1.15 §3 step 5: under the C3 profile the factory's cap is 30 %, so
/// a stop the package's 8 % would refuse opens a scenario within it — and
/// (정민님 2026-11-03, `STOP_TOO_WIDE` before) one past 30 % opens its
/// scenario too, recorded over the cap, never closed for it.
#[test]
fn c3_stop_width_past_30_opens_its_scenario() {
    let wide = Pick::s03s(INSTRUMENT, "C3_SMA50_FIRST_TOUCH", Timing::LimitAtLine).floored(9_000);
    let deep = Pick::s03s(OTHER, "C3_SMA50_FIRST_TOUCH", Timing::LimitAtLine).floored(6_500);
    let lake = lake_with(&[]);
    let mut rig = Rig::new(&lake.0, Fixture::s03s(&[wide, deep]).planned());
    rig.boot(day(8, 55, 0));
    let mut closed = Vec::new();
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        closed.extend(rig.tick(at).candidates_closed);
    }
    assert!(
        closed
            .iter()
            .all(|close| close.candidate_id != wide.candidate()
                && close.candidate_id != deep.candidate()),
        "{closed:?}"
    );
    let stop_of = |rig: &mut Rig, pick: &Pick| {
        rig.runner()
            .scan()
            .candidates()
            .get(&pick.candidate())
            .and_then(|record| record.scenario())
            .map(|scenario| scenario.coordinates().stop().expect("H").raw())
            .unwrap_or_else(|| panic!("the pair's scenario\n{}", explain(rig)))
    };
    let stop = stop_of(&mut rig, &wide);
    assert!(
        (ENTRY - stop) * 100 > 8 * ENTRY && (ENTRY - stop) * 100 <= 30 * ENTRY,
        "H {stop}: wider than 8 %, inside 30 %"
    );
    let stop = stop_of(&mut rig, &deep);
    assert!((ENTRY - stop) * 100 > 30 * ENTRY, "H {stop}: past 30 %");
}

/// Lead 46 L2 end to end (TRADING-PIPELINE §7-3, decision d): S03S 1.2.0's C2 T4 on `INSTRUMENT`
/// (E 9,900, X 9,500) is attached on the fixture day; the next session's D1 bar — the first that
/// began after it was ready — closes at 9,400, under X × (1 − 50 bp) = 9,452.5, before any entry.
/// The third morning the level engine states a support band 9,000–9,200 under it: the discovery
/// planner revises the scenario before the scan judges the break — revision 2, a support scenario
/// (`SCENARIO_NEXT_SUPPORT`, PB-PULL on T4, depth 1) with E = 9,200 and X = ⌊9,000 × 0.995⌋₁₀ =
/// 8,950 — and the candidate stays open (no THESIS_INVALIDATED). The V2 factory reads its last
/// price on the package's price lane (`OHLCV.M1`): two M1 bars closing 10,300 (over the T4 band, so
/// nothing fires) attach the scenario on the fixture day; the third morning has no M1 bar yet
/// when the break is judged — the revision reads the break's D1 close instead.
#[test]
fn an_x_broken_before_entry_revises_to_the_next_support() {
    let (pick, fixture, lake) = x_broken_setup();
    let mut rig = Rig::new(&lake.0, fixture);
    rig.boot(day(8, 55, 0));
    x_broken_continues(pick, rig);
}

/// [`an_x_broken_before_entry_revises_to_the_next_support`]'s pair, fixture and lake: S03S 1.2.0's
/// C2 T4 on `INSTRUMENT`, two fixture-day M1 bars closing 10,300, the third morning's support band
/// 9,000–9,200 and the next session's D1 bar closing 9,400 under X.
fn x_broken_setup() -> (Pick, Fixture, Temp) {
    let pick = Pick {
        version: "1.2.0",
        ..Pick::s03s(INSTRUMENT, "C2_EMA21_PULLBACK", Timing::LimitAtLine)
    };
    let fixture = Fixture::of(
        (
            "S03S_SWING_PULLBACK_BUY/1.2.0",
            "S03S_SWING_PULLBACK_BUY@1.2.0",
        ),
        &[pick],
    )
    .planned()
    .taping(confluence(
        INSTRUMENT,
        third_day(8, 50, 0),
        &[(1, 9_000, 9_200, 2_000)],
    ))
    .taping(vec![
        m1(INSTRUMENT, day(9, 1, 0), [10_300, 10_310, 10_290, 10_300]),
        m1(INSTRUMENT, day(9, 2, 0), [10_300, 10_310, 10_290, 10_300]),
    ]);
    let lake = lake_with_daily(|rows| {
        for row in rows.iter_mut() {
            if row.instrument_id == INSTRUMENT && row.ts_ns == kst(date("2026-09-23"), 9, 0, 0) {
                row.close = 9_400;
                row.low = 9_350;
                row.turnover = Some(9_400 * DAILY_VOLUME);
            }
        }
    });
    (pick, fixture, lake)
}

/// FIX-1025 B6 (store's review, lead 2026-10-25): S03S 1.2.0's scenario on the X-broken pair forms
/// and triggers in one tick — the tick whose M1 bar gives the V2 factory its last price attaches it
/// and rests its T4 limit, so no list preview ever graded it — and the
/// card the planner judged that trigger on is in the day's records with the tick's own commit.
#[test]
fn a_scenario_formed_and_triggered_in_one_tick_records_its_card() {
    let (pick, fixture, lake) = x_broken_setup();
    let mut rig = Rig::new(&lake.0, fixture);
    rig.boot(day(8, 55, 0));
    let mut formed = None;
    let mut placed = None;
    for at in [
        day(9, 0, 1),
        day(9, 0, 2),
        day(9, 1, 1),
        day(9, 2, 1),
        day(9, 3, 0),
    ] {
        let report = rig.tick(at);
        let attached = rig
            .runner()
            .scan()
            .candidates()
            .get(&pick.candidate())
            .is_some_and(|record| record.scenario().is_some());
        if attached && formed.is_none() {
            formed = Some(at);
        }
        if placed.is_none() && !admitted_all(&report).is_empty() {
            placed = Some(at);
        }
    }
    assert!(placed.is_some(), "the T4 limit rests\n{}", explain(&rig));
    assert_eq!(
        formed, placed,
        "the scenario forms on the tick that triggers it\n{}",
        explain(&rig)
    );
    let db = rig.db(packages::RUNTIME_DATABASE);
    let recorded: i64 = db
        .query_row(
            "SELECT (SELECT count(*) FROM candidate_day WHERE symbol = ?1) + \
             (SELECT count(*) FROM candidate_day_names, json_each(symbols_json) \
              WHERE json_each.value = ?1)",
            [INSTRUMENT],
            |r| r.get(0),
        )
        .unwrap();
    assert!(recorded >= 1, "the trigger's card is in the day's records");
}

/// 정민님 2026-11-03 (`composition/card_tape.rs`): the serving runner keeps every card it grades
/// in the analysis lake's `card_day` — the trigger's thin C/D card here, which the day records
/// keep only as a name — one row per component, each without `f` with its cause; the runner's
/// end commits it. A runner nobody started the tape on (a probe's) writes none.
#[test]
fn the_serving_runner_keeps_the_trigger_card_in_card_day() {
    use arrow::array::{Array, StringArray};

    let (_, fixture, lake) = x_broken_setup();
    let ticks = [
        day(9, 0, 1),
        day(9, 0, 2),
        day(9, 1, 1),
        day(9, 2, 1),
        day(9, 3, 0),
    ];
    let mut rig = Rig::new(&lake.0, fixture);
    rig.boot(day(8, 55, 0));
    rig.runner().keep_card_day();
    for at in ticks {
        rig.tick(at);
    }
    drop(rig.runner.take());
    let analysis = lake.0.join("analysis");
    let market = analysis.join("card_day").join("market=KR");
    let dates: Vec<String> = std::fs::read_dir(&market)
        .unwrap_or_else(|error| panic!("a card_day partition at {}: {error}", market.display()))
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(dates.len(), 1, "{dates:?}");
    let read = stock_lake::reader::read_partition(
        &analysis,
        "card_day",
        &format!("market=KR/{}", dates[0]),
        stock_lake::reader::Verify::Sha256,
    )
    .expect("readable");
    let text = |batch: &arrow::array::RecordBatch, name: &str| {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<StringArray>())
            .unwrap_or_else(|| panic!("{name}"))
            .clone()
    };
    let mut planned = 0;
    for batch in &read.batches {
        let (instrument, source, grade) = (
            text(batch, "instrument_id"),
            text(batch, "source"),
            text(batch, "card_grade"),
        );
        let (status, cause) = (text(batch, "status"), text(batch, "cause_code"));
        let f_ppm = batch.column_by_name("f_ppm").expect("f_ppm");
        for row in 0..batch.num_rows() {
            assert!(["A", "B", "C", "D"].contains(&grade.value(row)));
            if instrument.value(row) == INSTRUMENT && source.value(row) == "PLANNED" {
                planned += 1;
            }
            if f_ppm.is_null(row) && status.value(row) != "COUNTED_IN_STORY" {
                assert!(
                    cause.is_valid(row),
                    "a row without f states its cause: {}",
                    status.value(row)
                );
            }
        }
    }
    assert!(planned > 0, "the trigger's card is in the file");

    // The same ticks on a runner whose tape nobody started: no file.
    let (_, fixture, quiet) = x_broken_setup();
    let mut rig = Rig::new(&quiet.0, fixture);
    rig.boot(day(8, 55, 0));
    for at in ticks {
        rig.tick(at);
    }
    drop(rig.runner.take());
    assert!(!quiet.0.join("analysis").join("card_day").exists());
}

/// Store's review (lead 2026-10-25): the X-broken pair's T4 limit rests in
/// [`an_x_broken_before_entry_revises_to_the_next_support`] although its planner card grades C
/// because [`Rig::boot`] admits A, B and C (`scan_path_grades`) — the fixture's policy, not a
/// second grade rule. Under the default A·B policy the same ticks place nothing: the trigger's gate
/// refuses the C card (`GATE_GRADE_NOT_ADMITTED`), or the grade floor parks the pair first — the
/// one set every path reads (`plan::EntryGrades`).
#[test]
fn the_x_broken_pairs_grade_c_card_places_nothing_under_the_default_policy() {
    let (_, fixture, lake) = x_broken_setup();
    let mut rig = Rig::new(&lake.0, fixture);
    rig.boot(day(8, 55, 0));
    rig.runner().set_resting_policy(RestingPolicy::default());
    let mut placed = Vec::new();
    let mut parked = false;
    for at in [
        day(9, 0, 1),
        day(9, 0, 2),
        day(9, 1, 1),
        day(9, 2, 1),
        day(9, 3, 0),
    ] {
        let report = rig.tick(at);
        parked |= report.grade_parked > 0;
        placed.extend(admitted_all(&report));
    }
    assert!(placed.is_empty(), "{placed:?}\n{}", explain(&rig));
    let refused: Vec<&String> = rig
        .no_trades
        .iter()
        .filter(|row| row.contains("GATE_GRADE_NOT_ADMITTED"))
        .collect();
    assert!(
        parked || !refused.is_empty(),
        "refused by grade or parked by it\n{}",
        explain(&rig)
    );
    assert!(
        refused.iter().all(|row| row.contains("grade C")),
        "the card is a C: {refused:?}"
    );
}

/// [`an_x_broken_before_entry_revises_to_the_next_support`] from the booted rig on.
fn x_broken_continues(pick: Pick, mut rig: Rig) {
    // FIX-1025 D2: no pair waits for broker truth, so the pair's T4 limit rests at `E` on the
    // 09:02:01 tick (before D2 it waited there for truth); the close below ends the unfilled DAY
    // order and the pair waits again — the break meets it before any entry.
    let mut placed = Vec::new();
    for at in [
        day(9, 0, 1),
        day(9, 0, 2),
        day(9, 1, 1),
        day(9, 2, 1),
        day(9, 3, 0),
    ] {
        placed.extend(admitted_all(&rig.tick(at)));
    }
    assert_eq!(placed.len(), 1, "one resting entry: {placed:?}");
    let entry = placed[0].clone();
    assert!(
        entry.starts_with(&format!("buy:{}@", pick.candidate())),
        "{entry}"
    );
    let scenario = |rig: &mut Rig| {
        let found = rig
            .runner()
            .scan()
            .candidates()
            .get(&pick.candidate())
            .and_then(|record| record.scenario())
            .cloned();
        found.unwrap_or_else(|| panic!("C2's scenario\n{}", explain(rig)))
    };
    let attached = scenario(&mut rig);
    assert_eq!(attached.revision(), 1);
    assert!(attached.coordinates().support().is_none());
    rig.pump(day(9, 3, 0) + 100 * MS);
    let mut venue = Resting::until(day(15, 30, 0));
    rig.drive(&entry, &mut venue, day(9, 3, 0) + 200 * MS);
    rig.drive(&entry, &mut venue, day(15, 30, 0));
    assert_eq!(rig.order_state(&entry), OrderState::Cancelled);
    rig.tick(day(15, 30, 1));
    assert_eq!(
        rig.entry_of(&pick.candidate()),
        Some(EntryState::Watch),
        "the unfilled DAY order ended: {}",
        explain(&rig)
    );

    // The next session opens before its own D1 bar (received at 16:05) exists, so nothing is
    // judged; the tick keeps the runtime's lease, which a 48-hour jump lets lapse (three missed
    // 12-hour heartbeats fence the writer — Mac n12 `Fenced`).
    let mut closed = rig.tick(next_day(9, 0, 1)).candidates_closed;
    // What each third-morning tick read and planned, and what common truth holds of the
    // instrument after them — a failure's evidence (the D1 break, the support band).
    let mut third = Vec::new();
    for at in [third_day(9, 0, 1), third_day(9, 0, 2), third_day(9, 1, 0)] {
        let report = rig.tick(at);
        third.push(format!(
            "{at}: inputs {} derived {} views {} scan_outputs {} catching_up {} \
             daily_opened {:?} scenario_notes {:?} discovery_faults {:?} setups_not_healthy {:?} \
             refused {:?}",
            report.inputs,
            report.derived,
            report.views,
            report.scan_outputs,
            report.catching_up,
            report.daily_opened,
            report.scenario_notes,
            report.discovery_faults,
            report.setups_not_healthy,
            report.refused,
        ));
        closed.extend(report.candidates_closed);
    }
    let truth = held(&mut rig, INSTRUMENT, third_day(9, 1, 0));
    assert!(
        closed
            .iter()
            .all(|close| close.candidate_id != pick.candidate()),
        "revised, not invalidated: {closed:?}\n{third:#?}\n{}",
        explain(&rig)
    );
    let revised = scenario(&mut rig);
    assert_eq!(
        revised.revision(),
        2,
        "{third:#?}\nheld: {truth:?}\n{}",
        explain(&rig)
    );
    let coordinates = revised.coordinates();
    assert_eq!(coordinates.entry(), price(9_200));
    assert_eq!(coordinates.structure_floor(), Some(price(8_950)));
    assert!(coordinates.stop().is_some_and(|stop| stop.raw() < 8_950));
    let support = coordinates.support().expect("a support scenario");
    assert_eq!(
        (
            support.cause.as_str(),
            support.playbook.as_str(),
            support.timing.as_str()
        ),
        ("SCENARIO_NEXT_SUPPORT", "PB_PULL", "T4_LIMIT_AT_LINE")
    );
    assert_eq!((support.from_entry, support.depth), (price(ENTRY), 1));
}

// ── replays ─────────────────────────────────────────────────────────────────

/// What one run of [`capital_rank_orders_same_tick_requests`]'s morning
/// decided: each tick's commit digest and admitted intents, the candidates,
/// no-trade rows and tape links the runtime file holds, and the engine
/// delivery sequences of C3's and D1's capital decisions.
type Decided = (
    Vec<(Option<String>, Vec<String>)>,
    Vec<Vec<String>>,
    (i64, i64),
);

/// The morning of C3 (`INSTRUMENT`) and D1 (`OTHER`) triggering in one tick
/// under `table`, over `lake`, on a fresh state directory.
fn run_ranked(lake: &Path, table: SetupPriorityTable) -> Decided {
    let d1 = Pick::s03s(OTHER, "D1_BOX_BOTTOM", Timing::LimitAtLine);
    let c3 = Pick::s03s(INSTRUMENT, "C3_SMA50_FIRST_TOUCH", Timing::LimitAtLine);
    let mut fixture = Fixture::s03s(&[d1, c3]);
    fixture.table = table;
    let mut rig = Rig::new(lake, fixture);
    rig.boot(day(8, 55, 0));
    let mut commits = Vec::new();
    let mut note = |report: TickReport| {
        commits.push((report.commit_digest.clone(), admitted_all(&report)));
    };
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        note(rig.tick(at));
    }
    rig.reconcile_flat(day(9, 15, 0) + NS / 2);
    let at = day(9, 15, 1);
    note(rig.tick(at));
    rig.pump(at + 100 * MS);
    let tables = vec![
        rig.strings("SELECT record_json FROM candidate_record ORDER BY rowid"),
        rig.no_trades.clone(),
        rig.all_link_items(),
    ];
    let seqs = (
        capital_link(&rig, &c3.candidate(), at).0,
        capital_link(&rig, &d1.candidate(), at).0,
    );
    (commits, tables, seqs)
}

/// STR-31 §5: the capital priority table a run orders by is the
/// deployment's pin — the runner reads no repository file — so replaying a
/// run under the same pin decides the same, byte for byte. C3 and D1 (the
/// table ranks C3 first) trigger in one tick: the run under the repository's
/// table and its replay — a fresh state directory over the same lake and tape, the
/// table rebuilt from what the deployment pins (`runner.derivations.
/// setup_priority`'s `table` and `sha256`, as `ShadowConfig::load` rebuilds
/// it) — commit the same bytes at every tick, admit the same intents and
/// leave the same candidates, no-trade rows and tape links. The pin orders
/// nothing (lead 46 L5: grade, score, then the entry key — the rank is stated on
/// the link only): under a table with the two ranks swapped the two are
/// arbitrated in the same order.
#[test]
fn replay_identical_with_pinned_priority_table() {
    let (c3_rank, _) = s03s_t4("C3_SMA50_FIRST_TOUCH");
    let (d1_rank, _) = s03s_t4("D1_BOX_BOTTOM");
    assert!(
        c3_rank < d1_rank,
        "the table ranks C3 first: {c3_rank} {d1_rank}"
    );
    let lake = lake_with(&[]);
    let pinned = priority_table();
    let run = run_ranked(&lake.0, pinned.clone());
    let document: Value = serde_json::from_slice(include_bytes!(
        "../../../strategies/capital/setup_priority.v1.json"
    ))
    .expect("json");
    let deployed =
        SetupPriorityTable::from_value(&document, pinned.sha256()).expect("the pinned table");
    let replay = run_ranked(&lake.0, deployed);
    assert_eq!(replay.0, run.0, "every tick commits the same bytes");
    assert_eq!(replay.1, run.1, "the same decisions in the file");
    assert_eq!(replay.2, run.2);
    let entries: Vec<&Vec<String>> = run
        .0
        .iter()
        .map(|(_, admitted)| admitted)
        .filter(|admitted| !admitted.is_empty())
        .collect();
    assert_eq!(entries.len(), 1, "one tick orders: {entries:?}");
    assert_eq!(entries[0].len(), 2, "both pairs: {entries:?}");

    let swapped = edited_table(|document| {
        for row in document["rows"].as_array_mut().expect("rows") {
            if row["package"] != "S03S_SWING_PULLBACK_BUY@1.1.0" {
                continue;
            }
            if row["setup"] == "C3_SMA50_FIRST_TOUCH" {
                row["rank"] = json!(d1_rank);
            } else if row["setup"] == "D1_BOX_BOTTOM" {
                row["rank"] = json!(c3_rank);
            }
        }
    });
    let other = run_ranked(&lake.0, swapped);
    assert_eq!(
        other.2.0 < other.2.1,
        run.2.0 < run.2.1,
        "the same order under another pin (L5): {:?} {:?}",
        run.2,
        other.2
    );
}

// ── the setup factory ───────────────────────────────────────────────────────

/// STR-31 §3 step 5 (`SETUP_SCENARIO_FACTORY_V1`), through the production
/// discovery planner — candidates from the `STRUCTURE.SETUPS` lines,
/// scenarios from the setup factory over the `FEATURE.atr_14` the host
/// derives: a pair whose `X` is so deep that `E − H` exceeds the package's
/// 8 % stop width (`X` 9,000 under `E` 9,900, `H` = `X` − ⌈0.5 ATR⌉ — over
/// 9 %) is no longer closed (정민님 2026-11-03, `STOP_TOO_WIDE` before): it
/// gets its scenario on that `H` and its T4 trigger orders, sized on 1R, its
/// capital link recording `stop_over_cap`. The pair on the other instrument
/// (`X` 9,500) gets its scenario from the same factory — `E` and `X` as
/// published, `H` under `X` within the cap — and orders with nothing recorded.
#[test]
fn a_stop_over_the_cap_opens_its_scenario_and_orders() {
    let deep = C4.floored(9_000);
    let narrow = Pick::s03s(OTHER, "C4_SUPPORT_ZONE", Timing::LimitAtLine);
    let lake = lake_with(&[]);
    let mut rig = Rig::new(&lake.0, Fixture::s03s(&[deep, narrow]).planned());
    rig.boot(day(8, 55, 0));
    let mut closed = Vec::new();
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        let report = rig.tick(at);
        assert!(admitted_all(&report).is_empty(), "{report:?}");
        closed.extend(report.candidates_closed);
    }
    assert!(
        closed
            .iter()
            .all(|close| close.candidate_id != deep.candidate()
                && close.candidate_id != narrow.candidate()),
        "{closed:?}"
    );
    let (wide, scenario) = {
        let candidates = rig.runner().scan().candidates();
        (
            candidates
                .get(&deep.candidate())
                .and_then(|record| record.scenario())
                .cloned(),
            candidates
                .get(&narrow.candidate())
                .and_then(|record| record.scenario())
                .cloned(),
        )
    };

    // The deep pair: its scenario on the wide H.
    let wide = wide.unwrap_or_else(|| panic!("the deep pair's scenario\n{}", explain(&rig)));
    let coordinates = wide.coordinates();
    assert_eq!(coordinates.entry(), price(ENTRY));
    assert_eq!(coordinates.structure_floor(), Some(price(9_000)));
    let stop = coordinates.stop().expect("H").raw();
    assert!(
        stop < 9_000 && (ENTRY - stop) * 100 > 8 * ENTRY,
        "H {stop}: over the 8 % cap"
    );
    assert_eq!(rig.entry_of(&deep.candidate()), Some(EntryState::Watch));

    // The other pair: the same factory, within the cap.
    let scenario =
        scenario.unwrap_or_else(|| panic!("the narrow pair's scenario\n{}", explain(&rig)));
    let coordinates = scenario.coordinates();
    assert_eq!(coordinates.entry(), price(ENTRY));
    assert_eq!(coordinates.structure_floor(), Some(price(FLOOR)));
    let stop = coordinates.stop().expect("H").raw();
    assert!(
        stop < FLOOR && (ENTRY - stop) * 100 <= 8 * ENTRY,
        "H {stop}"
    );
    assert_eq!(rig.entry_of(&narrow.candidate()), Some(EntryState::Watch));

    // The band: both pairs order; only the deep one's capital link records the width.
    rig.reconcile_flat(day(9, 15, 0) + NS / 2);
    let at = day(9, 15, 1);
    let trigger = rig.tick(at);
    let mut admitted = admitted_all(&trigger);
    admitted.sort();
    let mut wanted = vec![
        format!("buy:{}@{at}", deep.candidate()),
        format!("buy:{}@{at}", narrow.candidate()),
    ];
    wanted.sort();
    assert_eq!(admitted, wanted, "{trigger:?}\n{}", explain(&rig));
    rig.pump(at + 100 * MS);
    let (_, numbers) = capital_link(&rig, &deep.candidate(), at);
    assert_eq!(numbers["stop_over_cap"], 1, "{numbers:?}");
    assert_eq!(numbers["stop_width_cap_ppm"], 80_000, "{numbers:?}");
    let (_, numbers) = capital_link(&rig, &narrow.candidate(), at);
    assert!(!numbers.contains_key("stop_over_cap"), "{numbers:?}");
}

// ── T1: the opening range ───────────────────────────────────────────────────

/// A session's first six `M1` bars of `instrument` (`on` its instants): the
/// opening range 09:00–09:05, every high 9,950, then the 09:05 bar reaching
/// 9,980 — over `max(E, ORH)` = 9,950.
fn opening(instrument: &str, on: Session) -> Vec<NormalizedFact> {
    (0..6)
        .map(|minute| {
            let ohlc = if minute < 5 {
                [9_900, 9_950, 9_880, 9_920]
            } else {
                [9_920, 9_980, 9_910, 9_970]
            };
            m1(instrument, on(9, minute + 1, 0), ohlc)
        })
        .collect()
}

/// STR-31 §4 (T1 row, S08's F1 on `M1`): the opening range breaks only in a
/// regular session that opened after the scenario was ready. The day the
/// scenario attaches (09:02) the 09:05 bar reaching 9,980 — over
/// `max(E, ORH)` = 9,950, ORH the first five minutes' high — fires nothing,
/// decided on that bar's view; the next session the same break fires at
/// 09:06 and the planner orders a `DAY` limit at the breakout cap
/// `⌊E × 1.03⌋` on the grid = 10,190, one tranche.
#[test]
fn t1_opening_range_break_next_session() {
    let t1 = Pick::s08(INSTRUMENT, "F1_EPISODIC_PIVOT", Timing::OpenRange);
    let mut tape = opening(INSTRUMENT, day);
    tape.extend(opening(INSTRUMENT, next_day));
    // The next session's `M15` lane serves from its second fact (it lapsed
    // overnight): one more pre-open bar ahead of the tape's own, so the
    // required `M15` is served by the opening range's end.
    let end = next_day(8, 30, 0);
    tape.push(fact(
        INSTRUMENT,
        "kr-m15",
        "KIS_WS",
        (end, end, next_day(9, 0, 0)),
        bar(10_000, 10_050, 9_950, 10_000, 1_000),
    ));
    let lake = lake_with(&[]);
    let mut rig = Rig::new(&lake.0, Fixture::s08(&[t1]).taping(tape));
    rig.boot(day(8, 55, 0));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        let report = rig.tick(at);
        assert!(admitted_all(&report).is_empty(), "{report:?}");
    }
    rig.reconcile_flat(day(9, 5, 30));
    let at = day(9, 6, 1);
    let ready_day = rig.tick(at);
    assert!(
        admitted_all(&ready_day).is_empty(),
        "the session ready fell in breaks nothing: {ready_day:?}\n{}",
        explain(&rig)
    );
    let ready_at = rig
        .runner()
        .scan()
        .candidates()
        .get(&t1.candidate())
        .and_then(|record| record.ready_at_ns());
    assert_eq!(ready_at, Some(day(9, 2, 0)), "{}", explain(&rig));
    assert_eq!(rig.entry_of(&t1.candidate()), Some(EntryState::Watch));
    let rows = conditions(&rig, &t1.candidate());
    let last = rows.last().expect("T1's rows");
    assert_eq!(last.0, ["ENTRY_NOT_TRIGGERED"], "{rows:?}");
    assert_eq!(last.2, at, "decided on the break's view: {rows:?}");
    rig.tick(day(15, 30, 1));
    dart_snapshot(&lake.0.join("acc_inputs"), "2026-09-22");

    // The next session: the same break fires.
    rig.tick(next_day(9, 0, 1));
    rig.renew_flat(next_day(9, 5, 59));
    let at = next_day(9, 6, 1);
    let next = rig.tick(at);
    assert_eq!(
        admitted_all(&next),
        [format!("buy:{}@{at}", t1.candidate())],
        "{next:?}\n{}",
        explain(&rig)
    );
    rig.pump(at + 100 * MS);
    let (_, numbers) = capital_link(&rig, &t1.candidate(), at);
    assert_eq!(numbers["limit"], 10_190, "the breakout cap, floored");
    assert!(!numbers.contains_key("x_line"), "one tranche");
}

// ── T2: the line cross, filled, exited by the average ───────────────────────

/// The box of [`t2_box_breakout_fills_and_exits_by_avg`]: `E` its top over
/// every history close, `X` its floor, `H` under it — the stop width at the
/// breakout cap's limit (10,400 − 9,700) / 10,400 = 6.7 % ≤ 8 %.
const BOX_TOP: i64 = 10_100;
const BOX_FLOOR: i64 = 9_800;
const BOX_STOP: i64 = 9_700;

/// The level map's zones of `instrument` at the open: two facts a
/// microsecond apart (a route serves its second), the box as a zone.
fn zones(instrument: &str) -> Vec<NormalizedFact> {
    (1..=2)
        .map(|offset| {
            let at = day(9, 0, 0) + 100 * MICRO + offset * MICRO;
            fact(
                instrument,
                "kr-zones",
                "LEVEL_MAP",
                (at, at, at),
                values(&[("zone_hi", BOX_TOP), ("zone_lo", BOX_FLOOR)]),
            )
        })
        .collect()
}

/// The regular-session inputs the session activity paces and floors on
/// (`regular_sessions.rs`), committed into `lake`: thirty past sessions of
/// minutes for both instruments at the daily volume — the RVOL baseline
/// 1,000,000 shares — beside a 500-wide cap-eligible cohort whose turnover
/// puts the X-1 floor at its 10억 clamp (as `tests/runner.rs`
/// `the_first_print_of_a_session_measures_it_against_its_regular_inputs`).
fn paced(lake: &Path) {
    let cohort = regular_history::kr_cohort(500, 10);
    let days: Vec<(NaiveDate, Vec<regular_history::Day>)> = open_days()
        .range(..date("2026-09-22"))
        .rev()
        .take(30)
        .map(|session| {
            let mut rows = cohort.clone();
            for instrument in INSTRUMENTS {
                rows.push((instrument.to_owned(), 10_000, DAILY_VOLUME));
            }
            (*session, rows)
        })
        .collect();
    regular_history::commit_sessions(lake, MarketId::Kr, &days);
    let analysis = lake.join("analysis");
    std::fs::create_dir_all(&analysis).expect("analysis lake");
    let ids: Vec<&str> = cohort.iter().map(|(id, _, _)| id.as_str()).collect();
    kr_status::board_caps(
        &analysis,
        &ids,
        date("2026-08-01"),
        2e11,
        kst(date("2026-08-01"), 18, 0, 0),
    );
}

/// STR-31 §4 (T2 row, S04 1.5.1's A2 — a `SETUP_SCENARIO_FACTORY_V1` version, its `E` the pivot)
/// and `STRATEGY.md` §4-1 EXIT_BY_AVG: the box breakout arms and fires on a completed `M15` close
/// over `E × 1.001` only with the session's pace confirmed — the 09:15 bar closes under the box
/// and fires no breakout (2026-10-28: no setup pair takes a starter any more, so nothing goes out
/// in the band either; and a PB-BRK scenario whose `E` is the pivot is no resting kind — the
/// planning pass rests only the V2 factory's pre-breakout line); a print of 200,000 shares at 09:29
/// puts the RVOL over 2 (against the 1,000,000-share baseline at 29/390 of the session) and the
/// turnover over the 10억 floor, and the 09:30 bar closing 10,150 arms and fires: the pair's own
/// entry, its capital decision at that tick, a `DAY` limit at the breakout cap `⌊E × 1.03⌋` on the
/// grid = 10,400, its lot `lot:<candidate>@<09:30>`. Filled at 10,150, the lot is judged in the
/// closing call: the day's latest print, 9,740, is under `X × (1 − 50 bp)` = 9,751 and over `H` —
/// the break is confirmed (one day) and, under the lot's average, sells the whole lot
/// `EXIT_BY_AVG_STOP_LOSS` into the call — and not before it (15:19:40 judges nothing).
#[test]
fn t2_box_breakout_fills_and_exits_by_avg() {
    let t2 = Pick::s04(INSTRUMENT, "A2_BOX_BREAKOUT", Timing::LineCross)
        .lines(BOX_TOP, BOX_FLOOR, BOX_STOP);
    let lake = lake_with(&[
        heavy(day(9, 29, 0), 10_150, 200_000),
        print(day(15, 19, 0), 9_740),
    ]);
    paced(&lake.0);
    let mut tape = zones(INSTRUMENT);
    tape.push(m15(
        INSTRUMENT,
        day(9, 30, 0),
        [10_000, 10_200, 9_990, 10_150],
    ));
    let mut rig = Rig::new(&lake.0, Fixture::s04(&[t2]).taping(tape));
    let started = morning(&mut rig);
    // 2026-10-28: no starter in the band (no setup pair takes one) and no resting limit at the
    // pivot; the 09:15 close under the box fires nothing.
    assert!(
        started.is_empty(),
        "no starter, no resting limit at the pivot: {started:?}"
    );
    let under = rig.tick(day(9, 15, 1));
    assert!(
        admitted_all(&under).is_empty(),
        "no breakout under the box: {under:?}"
    );

    // The breakout on the session's pace.
    rig.renew_flat(day(9, 29, 59));
    let at = day(9, 30, 1);
    let trigger = rig.tick(at);
    let entry = admitted(&trigger).unwrap_or_else(|| {
        panic!(
            "the breakout was not admitted: {trigger:?}\n{}",
            explain(&rig)
        )
    });
    assert_eq!(entry, format!("buy:{}@{at}", t2.candidate()));
    // FIX-1025 E10: the arm's instant is its alert row, written once with the tick that armed.
    let arms = format!(
        "SELECT CAST(at_ns AS TEXT) FROM alert_event WHERE kind = 'CANDIDATE_ARMED' \
         AND subject = '{}' ORDER BY at_ns",
        t2.candidate()
    );
    assert_eq!(
        rig.strings(&arms),
        [at.to_string()],
        "one arm, at the 09:30 tick"
    );
    rig.pump(at + 100 * MS);
    // The pair's own entry: its capital decision at the 09:30 tick, at the breakout cap.
    let (_, numbers) = capital_link(&rig, &t2.candidate(), at);
    assert_eq!(
        rig.order(&entry).intent().limit_price(),
        Some(price(10_400)),
        "the breakout cap, floored"
    );
    // Lead 46 item 6: the BRK pair is carded on PB-BRK's table — its playbook, the rule, each
    // table row's weight — and the grade that admitted it is above D.
    assert_eq!(
        numbers.get("score_playbook_pb_brk"),
        Some(&1),
        "{numbers:?}"
    );
    assert!(
        numbers.keys().any(|label| label.starts_with("score_w_")),
        "every table row's weight: {numbers:?}"
    );
    assert!(
        numbers.keys().any(|label| label.starts_with("score_rule_")),
        "{numbers:?}"
    );
    assert!(
        ["a", "b", "c"]
            .iter()
            .any(|grade| numbers.get(&format!("score_grade_{grade}")) == Some(&1)),
        "{numbers:?}"
    );
    // What the T2 guard read: the pace confirmed, over 2, the turnover over
    // its floor.
    let activity = activity(&mut rig, INSTRUMENT, at);
    assert_eq!(activity.codes[RVOL_BAND], "CONFIRMED", "{activity:?}");
    let rvol = activity.values[TICK_RVOL];
    assert!(
        rvol.raw() >= 2 * 10_i64.pow(u32::from(rvol.scale())),
        "{activity:?}"
    );
    let floor = activity.values[TURNOVER_FLOOR];
    assert_eq!(floor, fixed(1_000_000_000), "the 10억 clamp");
    let turnover = activity.values[SESSION_TURNOVER];
    assert_eq!(turnover.scale(), floor.scale());
    assert!(turnover.raw() >= floor.raw(), "{activity:?}");
    // The whole plan.
    let shares = numbers["qty"];
    assert_eq!(rig.order(&entry).intent().qty(), qty(shares));
    rig.drive(
        &entry,
        &mut ScriptAdapter::filling_at("F-T2", 10_150, 10),
        at + 200 * MS,
    );
    rig.tick(at + NS);
    assert_eq!(
        rig.entry_of(&t2.candidate()),
        Some(EntryState::Active),
        "{}",
        explain(&rig)
    );

    // The closing call judges the day's latest print against X — not before it: at 15:19:40 the
    // 15:19 print under the line decides nothing (③ is the closing call's, 51f87cd4a).
    rig.reconcile_on(INSTRUMENT, shares, day(15, 19, 30));
    let before = rig.tick(day(15, 19, 40));
    assert!(
        !admitted_all(&before)
            .iter()
            .any(|intent| intent.contains(":EXIT_BY_AVG_")),
        "nothing before the closing call: {before:?}\n{}",
        explain(&rig)
    );
    let close = day(15, 20, 1);
    let exit = rig.tick(close);
    // The entry's own lot.
    let sell = format!(
        "pm:lot:{}@{at}:EXIT_BY_AVG_STOP_LOSS:{close}",
        t2.candidate()
    );
    assert_eq!(
        admitted_all(&exit),
        std::slice::from_ref(&sell),
        "{exit:?}\n{}",
        explain(&rig)
    );
    rig.pump(close + 100 * MS);
    let order = rig.order(&sell);
    assert_eq!(order.intent().side(), Side::Sell, "{order:?}");
    assert_eq!(
        order.intent().qty(),
        qty(shares),
        "the whole lot: {order:?}"
    );
}

// ── S04 1.4.0 beside the setup packages ─────────────────────────────────────

/// What S04 1.4.0 requires besides the module doc's tape, for `INSTRUMENT`
/// at the open (each route served from its second fact): bursts of 201 `H1`
/// and `M30` bars a microsecond apart, the breakout fact twice and the
/// zones; then the 09:30 `M15` bars — `INSTRUMENT` closing 10,150 over the
/// box, `OTHER` closing 9,850.
fn breakout_tape() -> Vec<NormalizedFact> {
    let mut facts = Vec::new();
    let mut at = day(9, 0, 0) + 200 * MICRO;
    for _ in 0..=WARMUP {
        for route in ["kr-h1", "kr-m30"] {
            at += MICRO;
            facts.push(fact(
                INSTRUMENT,
                route,
                "KIS_WS",
                (at, at, at),
                bar(10_000, 10_050, 9_950, 10_000, 1_000),
            ));
        }
    }
    for _ in 0..2 {
        at += MICRO;
        let mut breakout = fact(
            INSTRUMENT,
            "kr-breakout",
            "LEVEL_MAP",
            (at, at, at),
            values(&[("breakout_level", BOX_TOP), ("base_low", BOX_FLOOR)]),
        );
        breakout
            .codes
            .insert("breakout_detector".to_owned(), "RECTANGLE".to_owned());
        breakout.flags.insert("breakout_detected".to_owned(), true);
        facts.push(breakout);
    }
    facts.extend(zones(INSTRUMENT));
    facts.push(m15(
        INSTRUMENT,
        day(9, 30, 0),
        [10_000, 10_200, 9_990, 10_150],
    ));
    facts.push(m15(OTHER, day(9, 30, 0), [9_900, 9_920, 9_840, 9_850]));
    facts
}

/// What a run decided for one candidate: the intents admitted for it at
/// each tick after the morning, its candidate record, its no-trade rows and
/// its tape links — each `(kind, parent link, item)`, the item without its
/// `ordering` (the engine sequence, which every other decision of the run
/// advances).
#[derive(Debug, PartialEq)]
struct CandidateTrace {
    admitted: Vec<Vec<String>>,
    record: Option<Value>,
    rows: Vec<String>,
    links: Vec<(String, Option<String>, Value)>,
}

/// [`CandidateTrace`] of `id` in `rig`, `admitted` each tick's admissions.
fn trace_of(rig: &Rig, id: &CandidateId, admitted: Vec<Vec<String>>) -> CandidateTrace {
    let mine = id.as_str();
    let record = rig
        .strings("SELECT record_json FROM candidate_record")
        .iter()
        .map(|record| serde_json::from_str::<Value>(record).expect("a record"))
        .find(|record| record["id"] == mine);
    let rows = rig
        .no_trades
        .iter()
        .filter(|row| serde_json::from_str::<Value>(row).expect("a row")["candidate_id"] == mine)
        .cloned()
        .collect();
    let links = rig
        .links
        .iter()
        .cloned()
        .filter_map(|(kind, parent, item)| {
            let mut item: Value = serde_json::from_str(&item).expect("an item");
            if !item["id"].as_str().is_some_and(|text| text.contains(mine)) {
                return None;
            }
            item.as_object_mut().expect("an item").remove("ordering");
            Some((kind, parent, item))
        })
        .collect();
    CandidateTrace {
        admitted: admitted
            .into_iter()
            .map(|tick| {
                tick.into_iter()
                    .filter(|intent| intent.contains(mine))
                    .collect()
            })
            .collect(),
        record,
        rows,
        links,
    }
}

/// S04 1.4.0's breakout over `lake` under `fixture`: the morning, the 09:15
/// bar under the box, broker truth renewed, the 09:30 breakout on the
/// session's pace. The rig, and what was decided for the S04 candidate.
fn breakout_run(lake: &Path, fixture: Fixture) -> (Rig, CandidateTrace) {
    let mut rig = Rig::new(lake, fixture);
    let mut admitted = vec![morning(&mut rig), admitted_all(&rig.tick(day(9, 15, 1)))];
    rig.renew_flat(day(9, 29, 59));
    let at = day(9, 30, 1);
    admitted.push(admitted_all(&rig.tick(at)));
    rig.pump(at + 100 * MS);
    let decided = trace_of(&rig, &S04_BREAKOUT.candidate(), admitted);
    (rig, decided)
}

/// STR-31 §0 and §5: S04 1.4.0 — its file, fingerprint and `D1_BREAKOUT`
/// scope untouched — decides the same beside a setup package. The same
/// breakout (the box, the 09:30 bar over it on the session's pace) runs with
/// S04 1.4.0 alone and with S03S deployed beside it, whose C4 on the other
/// instrument (`E` 9,800: the 09:15 close of 9,950 is over its band, the
/// 09:30 close of 9,850 in it) triggers in the same tick. S04's admitted
/// intents, candidate record, no-trade rows and tape links — its capital
/// decision's numbers among them — are the same, and its order the same
/// limit and size. Under decision h a close inside the breakout band (under `E` 10,100) takes
/// S04's starter, alone and beside S03S alike — since FIX-1025 D2 (no wait for broker truth) on
/// the 09:02 tick its scenario appears on, the 08:45 close in the band, where it waited for truth
/// until the 09:15 tick before; its sizing is unchanged (the same capital numbers). Its capital
/// decision (`capital:starter:…@09:02`) sizes the whole plan, and the 09:30 breakout is
/// that starter lot's main entry (`manage.on_main_trigger`), not a draft — so in the shared tick
/// the planner arbitrates C4 (its card grades C, score rule .8) alone, and S04 states no 09:30
/// capital decision. The grade arbitration across same-tick drafts is
/// `the_cards_then_the_entry_key_order_same_tick_requests`.
#[test]
fn s04_1_4_0_decisions_unchanged() {
    // The other instrument prints too before 09:30: new risk stops on a
    // market event 15 minutes old (`STRATEGY.md` §8).
    let lake = lake_with(&[
        heavy(day(9, 29, 0), 10_150, 200_000),
        print_on(OTHER, day(9, 29, 30), 9_850),
    ]);
    paced(&lake.0);
    let c4 = Pick::s03s(OTHER, "C4_SUPPORT_ZONE", Timing::LimitAtLine).lines(9_800, FLOOR, STOP);
    let alone = Fixture::s04_breakout(&[S04_BREAKOUT]).taping(breakout_tape());
    let beside = Fixture::s04_breakout(&[S04_BREAKOUT, c4])
        .with((
            "S03S_SWING_PULLBACK_BUY/1.1.0",
            "S03S_SWING_PULLBACK_BUY@1.1.0",
        ))
        .taping(breakout_tape());
    let (alone_rig, alone_decided) = breakout_run(&lake.0, alone);
    let (beside_rig, beside_decided) = breakout_run(&lake.0, beside);

    let at = day(9, 30, 1);
    let entry = format!("buy:{}@{at}", S04_BREAKOUT.candidate());
    let starter = format!("starter:{}@{}", S04_BREAKOUT.candidate(), starter_at());
    assert_eq!(
        alone_decided.admitted,
        [vec![starter], Vec::new(), vec![entry.clone()]],
        "S04's starter on the 09:02 scenario tick (D2), nothing at 09:15, its order on the \
         breakout at 09:30\n{}",
        explain(&alone_rig)
    );
    assert!(
        alone_decided
            .links
            .iter()
            .any(|(kind, _, _)| kind == "CAPITAL_DECISION"),
        "a capital decision: {:?}",
        alone_decided.links
    );
    assert_eq!(
        beside_decided, alone_decided,
        "S04 decides the same beside S03S"
    );
    let (alone_order, beside_order) = (alone_rig.order(&entry), beside_rig.order(&entry));
    // Decision h: the order is the starter plan's main leg, at the breakout cap.
    assert_eq!(
        alone_order.intent().limit_price(),
        Some(price(10_400)),
        "the breakout cap, floored"
    );
    assert_eq!(
        beside_order.intent().limit_price(),
        alone_order.intent().limit_price()
    );
    assert_eq!(beside_order.intent().qty(), alone_order.intent().qty());

    // The shared tick: the setup pair first.
    let shared = format!("buy:{}@{at}", c4.candidate());
    let c4_capital = format!("capital:{}@{at}", c4.candidate());
    assert!(
        beside_rig
            .link_items("CAPITAL_DECISION")
            .iter()
            .any(|item| item.contains(&c4_capital)),
        "C4 decides in the shared tick\n{}",
        explain(&beside_rig)
    );
    let (c4_seq, c4_numbers) = capital_link(&beside_rig, &c4.candidate(), at);
    let (s04_seq, s04_numbers) =
        starter_capital_link(&beside_rig, &S04_BREAKOUT.candidate(), starter_at());
    // The starter's sizing as the 09:15 one had it (D2 moved its instant only).
    eprintln!("S04 starter capital numbers at 09:02: {s04_numbers:?}");
    assert_eq!(c4_numbers["score_grade_c"], 1, "C4's card grades C");
    assert!(
        s04_seq < c4_seq,
        "S04's starter (09:02) decided before C4 (09:30): {s04_seq} {c4_seq}"
    );
    let s04_at = format!("capital:{}@{at}", S04_BREAKOUT.candidate());
    let capital_ids: Vec<String> = beside_rig
        .link_items("CAPITAL_DECISION")
        .iter()
        .map(|item| {
            let item: Value = serde_json::from_str(item).expect("an item");
            item["id"].as_str().expect("an id").to_owned()
        })
        .collect();
    assert!(
        !capital_ids.contains(&s04_at),
        "S04's 09:30 order is its starter lot's main entry, not a draft: {capital_ids:?}"
    );
    assert_eq!(
        beside_rig.order(&shared).intent().limit_price(),
        Some(price(9_800)),
        "C4 rests at its E"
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
/// did judge: at 09:02 the waiting candidate (the scenario's tick waited) passes
/// the gates and is sized — FIX-1025 D2, no pair waits for broker truth; its
/// trigger is the 09:15 bar; within 15 s of a preview nothing is due; an ordered candidate is not
/// previewed; after its order ended unfilled it is previewed from its trigger's decision
/// (OVERHAUL-1103 O-15, 2026-11-03: a trigger's decision keeps the draft basis) — at 15:30:01 its
/// `M15` lane is stale, so the preview names the scan's data wait.
#[test]
fn the_gate_preview_never_changes_a_decision() {
    let lake = lake_with(&[]);
    let mut twins = Twins {
        off: Rig::new(&lake.0, Fixture::s03s(&[C4])),
        on: Rig::new(&lake.0, Fixture::s03s(&[C4])),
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
    twins.both(|rig| rig.reconcile_flat(day(9, 15, 0) + NS / 2));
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
    twins.both(|rig| rig.reconcile_flat(next_day(9, 15, 0) + NS / 2));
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
    let sql = "SELECT record_json FROM candidate_record ORDER BY rowid";
    assert_eq!(twins.on.strings(sql), twins.off.strings(sql), "{sql}");
    // FIX-1025 E9 · E10: the runner's alert instants and the gate's name verdicts are the
    // decisions' — the same with the preview or without it; a runner that never previews
    // writes no verdict on a day row.
    for sql in [
        "SELECT kind || ' ' || subject || ' ' || at_ns || ' ' || code FROM alert_event \
         ORDER BY at_ns, kind, subject",
        "SELECT session || ' ' || symbol || ' ' || kind || ' ' || code FROM candidate_day_gate \
         ORDER BY session, symbol, kind",
    ] {
        assert_eq!(twins.on.strings(sql), twins.off.strings(sql), "{sql}");
    }
    let gated = "SELECT symbol FROM candidate_day WHERE gate_codes IS NOT NULL";
    assert!(twins.off.strings(gated).is_empty(), "off previews nothing");
    assert_eq!(twins.on.no_trades, twins.off.no_trades, "the no-trade rows");
    assert_eq!(twins.on.links, twins.off.links, "the planner's links");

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
        matches!(&waiting.outcome, PreviewOutcome::Passes(sized) if sized.limit == Fixed::new(ENTRY, 0).unwrap()),
        "sized at E, no broker-truth wait (D2): {waiting:?}"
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
                code: "SCAN_DATA_NOT_READY",
                ..
            }
        ),
        "{ended:?}"
    );
    assert_eq!(
        ended.source_decided_at_ns,
        Some(day(9, 15, 1)),
        "previewed from its trigger's decision (O-15): {ended:?}"
    );
}

/// Timing (the 5a slot's measurement ②, lead 97 2026-10-11; not a gate): what one gate preview
/// run with one waiting candidate adds to its tick — the lockstep test's 09:02 tick of the T4
/// morning on two runners, the preview off and on, each on its own fresh lake (no digest is
/// compared here), six rounds with the order swapped every other round; then 09:02:01, where no
/// preview is due on either, as the noise floor. The difference is the one candidate's
/// preview — readiness, facts, the draft, gates 0–5 — on the test book: no lake quote read
/// (`quotes.rs` `timing_lake_quotes_decode` measures those). The rig's engine clock is
/// scripted, so the tick's own `tick.preview` stage reads nothing real: wall time is taken
/// around the ticks. Debug build: an upper bound of the release runner's.
#[test]
#[ignore = "timing: --ignored --nocapture"]
fn timing_one_candidates_gate_preview() {
    let timed = |rig: &mut Rig, at: i64| {
        let t = std::time::Instant::now();
        let report = rig.tick(at);
        (t.elapsed(), report)
    };
    let mut deltas: Vec<i128> = Vec::new();
    let mut floors: Vec<i128> = Vec::new();
    for round in 0..6 {
        let (lake_off, lake_on) = (lake_with(&[]), lake_with(&[]));
        let mut off = Rig::new(&lake_off.0, Fixture::s03s(&[C4]));
        let mut on = Rig::new(&lake_on.0, Fixture::s03s(&[C4]));
        off.boot(day(8, 55, 0));
        on.boot(day(8, 55, 0));
        on.runner()
            .set_gate_preview(preview(Some(PREVIEW_EVERY_NS)));
        for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0)] {
            off.tick(at);
            on.tick(at);
        }
        let mut pair = |at: i64| {
            if round % 2 == 0 {
                let (without, _) = timed(&mut off, at);
                let (with, report) = timed(&mut on, at);
                (without, with, report)
            } else {
                let (with, report) = timed(&mut on, at);
                let (without, _) = timed(&mut off, at);
                (without, with, report)
            }
        };
        let (without, with, report) = pair(day(9, 2, 0));
        let previewed = report.gate_preview.as_ref().map_or(0, Vec::len);
        let (floor_without, floor_with, floor_report) = pair(day(9, 2, 1));
        println!(
            "TIMING round {round} ({} first): 09:02 tick without the preview {without:?}, with \
             {with:?} ({previewed} previewed); 09:02:01 (none due) {floor_without:?} / {floor_with:?}",
            if round % 2 == 0 { "off" } else { "on" }
        );
        assert!(previewed > 0, "09:02 previewed: {:?}", report.gate_preview);
        assert!(
            floor_report.gate_preview.is_none(),
            "09:02:01 is a second after a preview"
        );
        deltas.push(with.as_micros() as i128 - without.as_micros() as i128);
        floors.push(floor_with.as_micros() as i128 - floor_without.as_micros() as i128);
    }
    deltas.sort_unstable();
    floors.sort_unstable();
    println!(
        "TIMING one candidate's preview, median of {}: {} us (each {deltas:?}); the noise floor's \
         median {} us (each {floors:?})",
        deltas.len(),
        deltas[deltas.len() / 2],
        floors[floors.len() / 2]
    );
}

// ── FIX-1021 A6: a resting entry needs no intraday bar ──

/// FIX-1021 §2-5 · A6 (정민님 2026-10-21 O3; S03S 1.4.0: `OHLCV.M15` optional, the setup kernels
/// bound on `OHLCV.D1`, PB-PULL resting at `E`): two C2 T4 candidates, an M1 bar in the band taped
/// for [`INSTRUMENT`] only at 09:14 and 09:15. Before then — from the session's open, with no M15
/// and no M1 bar of the session — neither candidate is `DATA_NOT_READY`: each is judged on its
/// scenario and the D1 lane, and fires (the limit at `E` needs no minute bar); [`OTHER`], which
/// never gets an M1 bar, fires as [`INSTRUMENT`] does. No row of either says `DATA_NOT_READY`, and
/// neither waits `ENTRY_NOT_TRIGGERED` (what capital then makes of the trigger is the planner's).
#[test]
fn a_resting_entry_needs_no_intraday_bar() {
    let version = "1.4.0";
    let with_m1 = Pick {
        version,
        ..Pick::of(S03S, INSTRUMENT, "C2_EMA21_PULLBACK", Timing::LimitAtLine)
    };
    let without_m1 = Pick {
        version,
        ..Pick::of(S03S, OTHER, "C2_EMA21_PULLBACK", Timing::LimitAtLine)
    };
    let fixture = Fixture::of(
        (
            "S03S_SWING_PULLBACK_BUY/1.4.0",
            "S03S_SWING_PULLBACK_BUY@1.4.0",
        ),
        &[with_m1, without_m1],
    )
    .taping(vec![
        m1(INSTRUMENT, day(9, 14, 0), [10_000, 10_010, 9_880, IN_BAND]),
        m1(INSTRUMENT, day(9, 15, 0), [10_000, 10_010, 9_880, IN_BAND]),
    ]);
    let lake = lake_with(&[]);
    let mut rig = Rig::new(&lake.0, fixture);
    rig.boot(day(8, 55, 0));
    rig.reconcile_flat(day(8, 59, 59));
    for at in [day(9, 0, 1), day(9, 0, 2), day(9, 1, 0), day(9, 2, 0)] {
        rig.tick(at);
    }
    for pick in [with_m1, without_m1] {
        let why = rig
            .runner()
            .scan()
            .candidates()
            .get(&pick.candidate())
            .and_then(|record| record.last_why_not().map(str::to_owned));
        assert!(
            !matches!(
                why.as_deref(),
                Some("DATA_NOT_READY" | "ENTRY_NOT_TRIGGERED")
            ),
            "{} fired before any minute bar of the session: {why:?}\n{}",
            pick.instrument,
            explain(&rig)
        );
        let rows = conditions(&rig, &pick.candidate());
        assert!(
            rows.iter()
                .all(|(reasons, _, _)| reasons.iter().all(|reason| reason != "DATA_NOT_READY")),
            "{}: {rows:?}",
            pick.instrument
        );
    }
}

// ── the standing capital rank (정민님 2026-10-21) ────────────────────────────

/// C4 on [`OTHER`] on its own lines — `E` 9,800 · `X` 9,400 · `H` 9,200: the 09:15 bar's 9,950
/// is above its band (9,353, 9,898], so it waits 150 won above its line, within its scenario's
/// ATR (the cushion `X − H` over the package's `hard_stop_cushion_atr`).
const C4_OTHER: Pick =
    Pick::s03s(OTHER, "C4_SUPPORT_ZONE", Timing::LimitAtLine).lines(9_800, 9_400, 9_200);

/// 정민님 2026-10-21 "미리 순위를 정해둬야지", end to end through the Shadow runner: two C4
/// candidates, [`OTHER`]'s ranked first. At 09:15 only [`INSTRUMENT`]'s bar is in its band: it
/// triggers while the better one waits near its line, and its capital link states its rank (2),
/// the one holder above it and that holder's first tranche set aside (FIX-1025 C5, D6 — 정민님
/// O3 10-25; its legs hold cash only within an ATR of the print, once its lot is open) — the
/// runner's own sizing of the waiting candidate. At 09:30 [`OTHER`]'s bar comes into its band: it
/// triggers ranked first with nothing above it, and its request is the very first tranche that
/// was held for it, its legs planned beyond it.
#[test]
fn a_better_ranked_candidate_near_its_line_holds_its_first_tranche_until_it_triggers() {
    // The better one prints before 09:30: new risk stops on a market event 15 minutes old.
    let lake = lake_with(&[print_on(OTHER, day(9, 29, 30), 9_850)]);
    let fixture = Fixture::s03s(&[C4, C4_OTHER]).taping(vec![m15(
        OTHER,
        day(9, 30, 0),
        [9_950, 9_960, 9_840, 9_850],
    )]);
    let mut rig = Rig::new(&lake.0, fixture);
    morning(&mut rig);
    let low = candidate();
    let high = C4_OTHER.candidate();

    let first = rig.tick(day(9, 15, 1));
    assert_eq!(
        admitted_all(&first),
        [format!("buy:{low}@{}", day(9, 15, 1))],
        "{}",
        explain(&rig)
    );
    assert_eq!(rig.entry_of(&high), Some(EntryState::Watch));
    let (_, ranked) = capital_link(&rig, &low, day(9, 15, 1));
    assert_eq!(ranked["standing_rank"], 2, "{ranked:?}");
    assert_eq!(ranked["standing_holders_above"], 1, "{ranked:?}");
    let reserved = ranked["reserved_above"];
    assert!(reserved > 0, "{ranked:?}");
    assert_eq!(ranked["cash_after_rank"], OPENING - reserved, "{ranked:?}");
    assert!(
        ranked["requested"] <= OPENING - reserved,
        "the request fitted the cash the hold left"
    );

    // The better one's bar in its band: its truth answered again, it triggers first.
    rig.pump(day(9, 15, 1) + 100 * MS);
    rig.reconcile_on(OTHER, 0, day(9, 29, 0));
    rig.pump(day(9, 29, 1));
    let second = rig.tick(day(9, 30, 1));
    assert_eq!(
        admitted_all(&second),
        [format!("buy:{high}@{}", day(9, 30, 1))],
        "{}",
        explain(&rig)
    );
    let (_, own) = capital_link(&rig, &high, day(9, 30, 1));
    assert_eq!(own["standing_rank"], 1, "{own:?}");
    assert_eq!(own["standing_holders_above"], 0, "{own:?}");
    assert_eq!(
        own["requested"], reserved,
        "what it held is what its trigger requests: its first tranche"
    );
    assert!(own["plan_beyond_entry"] > 0, "{own:?}");
    assert!(own["planned_notional"] > own["requested"], "{own:?}");
}
