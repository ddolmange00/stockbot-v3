//! Golden: the derived bar lanes (Shadow runner S-4b data plane) — `S1` bars
//! drained by common truth roll up into `M1` and every timeframe the caller
//! declares, and each declared one is published as an `OHLCV.<TF>` fact on the
//! route the boot binds it to (`RuntimeComposition::with_bar_lanes`,
//! `composition/bars.rs` "Derived lanes").
//!
//! Facts enter exactly as an adapter's would (`enqueue` + `drain`), and every
//! drained view feeds a `BarStore` that reads its `D1`/`W1` lanes against the
//! boot calendar (`calendar_handle`) — the path the scan reads. A derived
//! route is served from its first clean bar (`truth.rs` `derived_lane_profile`;
//! the provider's fault-profile hysteresis 2 is its source route's), so the
//! comparisons below start at each route's first bar.
//!
//! What this file proves:
//!
//! * the derived bars are the offline resample of the same `S1` tape, bar for
//!   bar, and nothing undeclared is published;
//! * no bar is emitted before the tape passes its interval's end — the `S1` bar
//!   starting exactly at the end is the witness, the one ending there is not;
//! * a late `S1` correction revises its `M1` bar and the `M15` bar holding it,
//!   one revision per level, and a correction older than the lanes still hold
//!   is a fault on every derived route it leaves uncorrected, not a silent
//!   skip;
//! * the same facts replayed yield the same derived facts, and a different
//!   drain cadence changes none of them: no derived clock reads the drain;
//! * `D1` and `W1` appear only after the session close, labelled by the
//!   calendar;
//! * the declaration is checked, a derived route takes no fact from outside,
//!   and an undeclared `D1` route stays the provider's;
//! * a recorded session close (`RuntimeInput::SessionClose`, over real KIS
//!   frames through the stream pipeline) releases the session's last traded
//!   second and closes the last `M15` bar and the day's `D1` at the close; the
//!   journal replays identically; the same close twice is one close; a close
//!   before its session ends, or naming no session, is refused and changes
//!   nothing; and the next session's first bar re-emits nothing already
//!   closed;
//! * an `H1` interval running past the close — KR `[15:00, 16:00)`, US
//!   `[15:30, 16:30)` and `[12:30, 13:30)` on an early close — is cut at the
//!   close: the hour's aggregate, labelled at its grid start, ending at the
//!   close and flagged `session_truncated`; a tape print in the closing
//!   auction cuts nothing, a correction re-derives it, still cut, the next
//!   session never reopens it, and the journal replays it identically; under
//!   a policy that admits what follows the close, the hour is not cut and
//!   closes at its own end.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use serde_json::json;
use stock_data::bar::Bar;
use stock_data::calendar::session::KR_CONTINUOUS_OPEN;
use stock_data::resample::{
    BarLabel, IntervalClosed, ResampleSpec, SessionContext, SessionPolicy, resample,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_domain::time::Clock;
use stock_host::composition::{
    Admission, BarRejected, BarStore, BootDocument, BootInputs, CalendarInput, KrCalendarInput,
    RecordedInput, RollupCheckpoint, RuntimeComposition, RuntimeInput, StreamCheckpoint, TruthView,
    session_revision,
};
use stock_host::service::Time;
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_stream::facts::NormalizedFact;

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const KST: i64 = 9 * HOUR;
const PROVIDER: &str = "KIS_WS";
const INSTRUMENT: &str = "KRX:005930";

/// Route, capability and freshness (event clock) of every binding. `M5` is
/// bound and never declared: nothing may ever reach it. The `H1` fixture's
/// tape leaves a gap of four hours, so its budget spans one. A daily bar is
/// published the next trading day, so its budget spans a weekend.
const ROUTES: [(&str, &str, i64); 7] = [
    ("kr-bars", "OHLCV.S1", 10 * MINUTE),
    ("kr-m1", "OHLCV.M1", 10 * MINUTE),
    ("kr-m5", "OHLCV.M5", HOUR),
    ("kr-m15", "OHLCV.M15", HOUR),
    ("kr-h1", "OHLCV.H1", 6 * HOUR),
    ("kr-d1", "OHLCV.D1", 5 * DAY),
    ("kr-w1", "OHLCV.W1", 14 * DAY),
];

/// A US source and its `H1` route: the boot binds them in the US market
/// (routes named `us-…`).
const US_ROUTES: [(&str, &str, i64); 2] = [
    ("us-bars", "OHLCV.S1", 10 * MINUTE),
    ("us-h1", "OHLCV.H1", 6 * HOUR),
];

fn date(text: &str) -> NaiveDate {
    text.parse().expect("fixture date")
}

/// KST `hh:mm:ss` on `day` as a UTC instant.
fn kst(day: &str, hour: u32, minute: u32, second: u32) -> i64 {
    date(day)
        .and_hms_opt(hour, minute, second)
        .expect("fixture time")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("in range")
        - KST
}

/// The composition's clock origin.
fn base() -> i64 {
    kst("2026-06-01", 8, 0, 0)
}

fn time(unix_ns: i64) -> Time {
    Time {
        unix_ns,
        monotonic_ns: unix_ns - base(),
    }
}

/// Weekdays of 2026-05-01 ..= 2027-01-27 but these holidays; 2026-06-03 is
/// listed open and closed by the calendar's own ad-hoc closures.
fn open_days() -> BTreeSet<NaiveDate> {
    let holidays = [
        "2026-05-05",
        "2026-09-24",
        "2026-09-25",
        "2026-12-25",
        "2026-12-31",
    ]
    .map(date);
    let mut open = BTreeSet::new();
    let mut day = date("2026-05-01");
    while day <= date("2027-01-27") {
        if day.weekday().num_days_from_monday() < 5
            && !holidays.contains(&day)
            && day != date("2027-01-01")
        {
            open.insert(day);
        }
        day = day.succ_opt().expect("next day");
    }
    open
}

/// The market a fixture route is bound in: `us-…` routes are US, the rest KR.
fn market_of(route: &str) -> MarketId {
    if route.starts_with("us-") {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

/// The boot document: `routes` all served by `provider` (the `kr-m15` route
/// by `m15_provider`, to test the declaration's provider check).
fn document_with(routes: &[(&str, &str, i64)], m15_provider: &str) -> BootDocument {
    let route = |id: &str, primary: &str| {
        let unit = match market_of(id) {
            MarketId::Kr => "KRW",
            MarketId::Us => "USD",
        };
        json!({
            "capability": id, "primary": primary, "fallback": [],
            "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
            "revision_policy": "append_revision", "unit": unit,
            "class": "NEW_ENTRY", "budget_priority": "REQUIRED_LIVE_TRUTH"
        })
    };
    let budget = json!({"req_per_sec": 100, "concurrent": 10, "daily_quota": 100000,
        "monthly_quota": 1000000, "monthly_cost_cap": {"raw": 0, "scale": 0},
        "cost_per_request": {"raw": 0, "scale": 0}});
    let row = json!({"auth": "KEYED", "hysteresis_n": 2, "requires_resync": true});
    let registry_routes: Vec<serde_json::Value> = routes
        .iter()
        .map(|(id, _, _)| {
            route(
                id,
                if *id == "kr-m15" {
                    m15_provider
                } else {
                    PROVIDER
                },
            )
        })
        .collect();
    let mut budgets = serde_json::Map::new();
    let mut rows = serde_json::Map::new();
    for provider in BTreeSet::from([PROVIDER, m15_provider]) {
        budgets.insert(provider.to_string(), budget.clone());
        rows.insert(provider.to_string(), row.clone());
    }
    let registry = json!({"route": registry_routes, "budget": budgets});
    let profile = json!({"provider": rows});
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-lanes-fixture-v1".into(),
            start: date("2026-05-01"),
            end: date("2027-01-27"),
            open_days: open_days(),
        },
        us_revision: "nyse-lanes-fixture-v1".into(),
        us: None,
    };
    let bindings = routes
        .iter()
        .map(|(route, capability, freshness_ns)| CapabilityBinding {
            route: (*route).into(),
            capability: (*capability).into(),
            market: market_of(route),
            freshness_ns: *freshness_ns,
            freshness_clock: Clock::Event,
            conflict_tolerance: Fixed::new(0, 0).expect("scale 0"),
        })
        .collect();
    BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode: ExecutionMode::Replay,
            provider_registry_hash: ProviderRegistry::from_json(&registry.to_string())
                .expect("registry")
                .config_hash()
                .expect("hash"),
            fault_profile_hash: digest(&serde_json::to_vec(&profile).expect("profile")),
            calendar_hash: digest(&serde_json::to_vec(&calendar).expect("calendar")),
            session_revision: session_revision(),
            bindings,
            common_required: Vec::new(),
            queue_capacity: 64,
            clock_tolerance_ns: NS,
        },
        provider_registry: registry,
        fault_profile: profile,
        calendar,
    }
}

fn composition(doc: &BootDocument) -> RuntimeComposition {
    let bytes = serde_json::to_vec(doc).expect("boot bytes");
    let boot = BootInputs::load(&bytes, &digest(&bytes)).expect("boot inputs");
    RuntimeComposition::new(boot, time(base())).expect("composition")
}

fn declared(timeframes: &[Timeframe]) -> RuntimeComposition {
    composition(&document_with(&ROUTES, PROVIDER))
        .with_bar_lanes(timeframes, SessionPolicy::RegularOnly)
        .expect("declared lanes")
}

fn price(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("scale 0")
}

/// One `S1` bar starting at `start_ns`, published at its end and received then.
fn s1(start_ns: i64, open: i64, high: i64, low: i64, close: i64, volume: i64) -> NormalizedFact {
    let end = start_ns + NS;
    NormalizedFact {
        provider: ProviderId::new(PROVIDER).expect("provider"),
        route: "kr-bars".into(),
        instrument: INSTRUMENT.into(),
        market: MarketId::Kr,
        occurred_at_ns: end,
        available_at_ns: end,
        ingested_at_ns: end,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([
            ("open".into(), price(open)),
            ("high".into(), price(high)),
            ("low".into(), price(low)),
            ("close".into(), price(close)),
            ("volume".into(), price(volume)),
        ]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// The bar a fact carries, labelled at its interval start.
fn bar_of(fact: &NormalizedFact, start_ns: i64) -> Bar {
    let value = |name: &str| fact.values[name];
    Bar::new(
        start_ns,
        value("open"),
        value("high"),
        value("low"),
        value("close"),
        value("volume").raw(),
    )
    .expect("a valid bar")
}

/// Offsets of the four `S1` bars in every `M15` interval of the intraday tape:
/// its first second, two inside, and its last.
const OFFSETS: [i64; 4] = [
    0,
    4 * MINUTE + 30 * NS,
    9 * MINUTE + 10 * NS,
    14 * MINUTE + 59 * NS,
];

/// The intraday tape on 2026-06-02: four bars in each of the `M15` intervals
/// from 09:00 on, `intervals` of them, then the 09:00 + 15·`intervals` second
/// that witnesses the last one over.
fn tape(intervals: i64) -> Vec<NormalizedFact> {
    let open = kst("2026-06-02", 9, 0, 0);
    let mut facts = Vec::new();
    for k in 0..intervals {
        for (j, offset) in OFFSETS.iter().enumerate() {
            let j = j as i64;
            let first = 1_000 + 7 * k + j;
            facts.push(s1(
                open + k * 15 * MINUTE + offset,
                first,
                first + 3,
                first - 2,
                first + 1,
                10 + j + k,
            ));
        }
    }
    let witness = open + intervals * 15 * MINUTE;
    facts.push(s1(witness, 900, 901, 899, 900, 1));
    facts
}

/// One process: common truth with declared lanes, and the bar store the scan
/// reads, fed every drained view.
struct World {
    truth: RuntimeComposition,
    bars: BarStore,
    views: Vec<TruthView>,
    /// Every input applied through [`World::apply`], as the runner journals it.
    journal: Vec<RecordedInput>,
}

impl World {
    fn new(timeframes: &[Timeframe]) -> World {
        World::over(
            &document_with(&ROUTES, PROVIDER),
            timeframes,
            SessionPolicy::RegularOnly,
        )
    }

    /// Common truth over `doc` with `timeframes` declared under `policy`, and
    /// a store on both boot calendars.
    fn over(doc: &BootDocument, timeframes: &[Timeframe], policy: SessionPolicy) -> World {
        let truth = composition(doc)
            .with_bar_lanes(timeframes, policy)
            .expect("declared lanes");
        let bars = BarStore::from_capabilities(&builtin())
            .with_calendar(truth.calendar_handle(MarketId::Kr))
            .and_then(|store| store.with_calendar(truth.calendar_handle(MarketId::Us)))
            .expect("the boot calendars")
            .with_capacity(Timeframe::S1, 512)
            .and_then(|store| store.with_capacity(Timeframe::M1, 512))
            .and_then(|store| store.with_capacity(Timeframe::M5, 64))
            .and_then(|store| store.with_capacity(Timeframe::M15, 64))
            .and_then(|store| store.with_capacity(Timeframe::H1, 64))
            .and_then(|store| store.with_capacity(Timeframe::W1, 16))
            .expect("capacities");
        World {
            truth,
            bars,
            views: Vec::new(),
            journal: Vec::new(),
        }
    }

    /// Admits `facts` at `now`, drains once, and feeds the store every view.
    fn feed_at(&mut self, facts: Vec<NormalizedFact>, now: i64) -> Vec<TruthView> {
        for fact in facts {
            assert!(matches!(
                self.truth.enqueue(fact, time(now)).expect("admitted"),
                Admission::Queued
            ));
        }
        self.drain_at(now)
    }

    /// Applies one runtime input at `now`, journals it, and drains.
    fn apply(&mut self, input: RuntimeInput, now: i64) -> Vec<TruthView> {
        let refused = self.truth.apply(input.clone(), time(now)).expect("applied");
        assert!(refused.is_empty(), "the fixture fits the queue");
        self.journal.push(RecordedInput {
            now: time(now),
            input,
        });
        self.drain_at(now)
    }

    /// Drains at `now` and feeds the store every view.
    fn drain_at(&mut self, now: i64) -> Vec<TruthView> {
        let views = self.truth.drain(time(now)).expect("drained");
        for view in &views {
            for (capability, outcome) in self.bars.observe(view) {
                if let Err(error) = outcome {
                    panic!("{capability}: {error}");
                }
            }
        }
        self.views.extend(views.iter().cloned());
        views
    }

    /// Admits one fact at its own ingest instant.
    fn feed(&mut self, fact: NormalizedFact) -> Vec<TruthView> {
        let now = fact.ingested_at_ns;
        self.feed_at(vec![fact], now)
    }

    /// Every distinct fact of `capability` any view carried, by
    /// `(occurred, revision)`.
    fn seen(&self, capability: &str) -> BTreeMap<(i64, u32), NormalizedFact> {
        let id = CapabilityId(capability.into());
        let mut seen = BTreeMap::new();
        for view in &self.views {
            if let Some(fact) = view.facts.get(&id) {
                seen.insert((fact.occurred_at_ns, fact.revision), (**fact).clone());
            }
        }
        seen
    }

    /// The current view of the instrument at `now`.
    fn view(&self, now: i64) -> TruthView {
        self.truth
            .view(MarketId::Kr, INSTRUMENT, 0, now)
            .expect("view")
    }
}

/// `resample(S1 tape → target)` offline, `RegularOnly`, KR.
fn offline(tape: &[NormalizedFact], target: Timeframe) -> Vec<Bar> {
    let bars: Vec<Bar> = tape
        .iter()
        .map(|fact| bar_of(fact, fact.occurred_at_ns - NS))
        .collect();
    let spec = ResampleSpec {
        source_tf: Timeframe::S1,
        target_tf: target,
        session_policy: SessionPolicy::RegularOnly,
        session: SessionContext {
            hours: None,
            market: MarketId::Kr,
            is_trading_day: true,
            early_close: false,
        },
        session_anchor_offset_ns: i64::from(KR_CONTINUOUS_OPEN.minutes_since_midnight()) * MINUTE,
        tz_offset_ns: KST,
        interval_closed: IntervalClosed::Left,
        label: BarLabel::Start,
        late_tick_grace_ns: 0,
    };
    resample(&bars, &spec)
        .expect("resamples")
        .into_bars()
        .into_iter()
        .map(|bar| bar.bar())
        .collect()
}

fn observations(view: &TruthView, capability: &str) -> u32 {
    view.capabilities[&CapabilityId(capability.into())].observations
}

/// Four `M15` intervals of `S1` bars: the derived `M1` and `M15` bars are the
/// offline resample of the same tape, bar for bar, every one with the PIT
/// clocks of the tape that closed it — and `M5`, bound but undeclared, never
/// sees a fact.
#[test]
fn the_derived_bars_are_the_offline_resample_of_the_tape() {
    let mut world = World::new(&[Timeframe::M1, Timeframe::M15]);
    let tape = tape(4);
    for fact in tape.clone() {
        world.feed(fact);
    }
    let minutes = offline(&tape, Timeframe::M1);
    let quarters = offline(&tape, Timeframe::M15);
    assert_eq!(
        minutes.len(),
        16,
        "one minute per S1 bar before the witness"
    );
    assert_eq!(quarters.len(), 4);

    // A derived route is served from its first bar: every one reached the
    // store exactly as the offline kernel builds it…
    assert_eq!(
        world.bars.bars(INSTRUMENT, Timeframe::M15, 4),
        Ok(&quarters[..])
    );
    assert_eq!(
        world.bars.bars(INSTRUMENT, Timeframe::M1, 16),
        Ok(&minutes[..])
    );
    // …and common truth counted each.
    let last = world.views.last().expect("views").clone();
    assert_eq!(observations(&last, "OHLCV.M15"), 4);
    assert_eq!(observations(&last, "OHLCV.M1"), 16);

    for (capability, route, width) in [
        ("OHLCV.M1", "kr-m1", MINUTE),
        ("OHLCV.M15", "kr-m15", 15 * MINUTE),
    ] {
        for ((occurred, revision), fact) in world.seen(capability) {
            assert_eq!(fact.route, route);
            assert_eq!(fact.provider.as_str(), PROVIDER);
            assert_eq!(revision, 0);
            assert_eq!(fact.quality, Quality::Healthy);
            assert!(fact.codes.is_empty() && fact.flags.is_empty());
            // Occurred at the interval end — on the grid anchored at 09:00 —
            // and knowable only once the witness, an S1 bar starting at or
            // after that end, was.
            assert_eq!((occurred - kst("2026-06-02", 9, 0, 0)).rem_euclid(width), 0);
            assert!(
                fact.available_at_ns > occurred,
                "{capability} {occurred}: available {}",
                fact.available_at_ns
            );
            assert!(fact.available_at_ns <= fact.ingested_at_ns);
        }
    }
    // The M15 bar of [09:15, 09:30) became knowable with the 09:30:00 witness.
    let second = &world.seen("OHLCV.M15")[&(kst("2026-06-02", 9, 30, 0), 0)];
    assert_eq!(second.available_at_ns, kst("2026-06-02", 9, 30, 1));
    assert_eq!(second.ingested_at_ns, kst("2026-06-02", 9, 30, 1));

    // Declared M1 and M15 only.
    assert!(
        world.seen("OHLCV.M5").is_empty(),
        "M5 is bound, not declared"
    );
    assert!(world.seen("OHLCV.D1").is_empty());
    assert!(world.seen("OHLCV.W1").is_empty());
    assert_eq!(observations(&last, "OHLCV.M5"), 0);
    assert!(world.bars.bars(INSTRUMENT, Timeframe::M5, 1).is_err());
}

/// An interval is never emitted before the tape passes its end: the S1 bar
/// ending exactly at 09:45:00 is a member of `[09:30, 09:45)`, the one
/// starting at 09:45:00 is its witness. At every step, no visible `M15` bar
/// ends after the newest S1 bar's start.
#[test]
fn no_bar_is_emitted_before_its_interval_closed() {
    let mut world = World::new(&[Timeframe::M15]);
    let tape = tape(4);
    let quarter_end = kst("2026-06-02", 9, 45, 0);
    for fact in tape {
        let start = fact.occurred_at_ns - NS;
        world.feed(fact);
        for ((occurred, _), _) in world.seen("OHLCV.M15") {
            assert!(
                occurred <= start,
                "an M15 bar ending {occurred} was visible after the S1 bar at {start}"
            );
        }
        let emitted = world.seen("OHLCV.M15").contains_key(&(quarter_end, 0));
        if start == quarter_end - NS {
            assert!(
                !emitted,
                "09:44:59 ends at 09:45:00 and is a member, not a witness"
            );
        }
        if start == quarter_end {
            assert!(emitted, "09:45:00 starts at the end: the witness");
        }
    }
}

/// A late `S1` correction revises its minute and the quarter that holds it —
/// one revision per level — and the store audits both corrections. A
/// correction older than the lanes still hold is refused and faults every
/// derived route it leaves uncorrected.
#[test]
fn a_late_correction_revises_every_level_that_holds_it() {
    let mut world = World::new(&[Timeframe::M1, Timeframe::M15]);
    // Two quarters and the 09:30:00 witness.
    let mut tape = tape(2);
    for fact in tape.clone() {
        world.feed(fact);
    }
    let minute_end = kst("2026-06-02", 9, 30, 0);
    assert_eq!(
        world.seen("OHLCV.M15")[&(minute_end, 0)].values["high"],
        price(1_013),
        "[09:15, 09:30): opens 1 007, highs up to 1 010 + 3"
    );

    // 09:29:59 corrected: a higher high, more volume, published after the
    // witness had closed both its minute and its quarter.
    let original = tape[7].clone();
    assert_eq!(original.occurred_at_ns, minute_end);
    let mut corrected = original.clone();
    corrected.revision = 1;
    corrected.values.insert("high".into(), price(1_050));
    corrected
        .values
        .insert("volume".into(), price(original.values["volume"].raw() + 5));
    corrected.available_at_ns = minute_end + 1_500_000_000;
    corrected.ingested_at_ns = corrected.available_at_ns;
    world.feed(corrected.clone());

    let minute = &world.seen("OHLCV.M1")[&(minute_end, 1)];
    let quarter = &world.seen("OHLCV.M15")[&(minute_end, 1)];
    for revised in [minute, quarter] {
        assert_eq!(revised.values["high"], price(1_050));
        assert_eq!(revised.available_at_ns, corrected.available_at_ns);
    }
    // Both equal the offline resample of the corrected tape.
    tape[7] = corrected.clone();
    assert_eq!(
        world
            .bars
            .latest_completed(INSTRUMENT, Timeframe::M15)
            .expect("held")
            .bar,
        &offline(&tape, Timeframe::M15)[1]
    );
    let audit: Vec<_> = world
        .bars
        .revisions()
        .iter()
        .map(|record| (record.timeframe, record.occurred_at_ns, record.to_revision))
        .collect();
    assert!(audit.contains(&(Timeframe::M1, minute_end, 1)));
    assert!(audit.contains(&(Timeframe::M15, minute_end, 1)));
    let now = corrected.ingested_at_ns;
    assert_eq!(
        world.view(now).capabilities[&CapabilityId("OHLCV.M15".into())].quality,
        Quality::Healthy
    );

    // 09:00:00 corrected: its minute is long out of the window. Common truth
    // keeps only the newest S1 sample, so the correction makes no view of its
    // own, and the lanes make no bar of it — only the fault below.
    let mut too_old = tape[0].clone();
    too_old.revision = 1;
    too_old.values.insert("high".into(), price(1_100));
    too_old.available_at_ns = now + NS;
    too_old.ingested_at_ns = now + NS;
    let later = too_old.ingested_at_ns;
    let (views, audited) = (world.views.len(), world.bars.revisions().len());
    assert!(
        world.feed(too_old).is_empty(),
        "not applied: nothing derived"
    );
    assert_eq!(world.views.len(), views);
    assert_eq!(world.bars.revisions().len(), audited);
    let view = world.view(later);
    for capability in ["OHLCV.M1", "OHLCV.M15"] {
        assert_eq!(
            view.capabilities[&CapabilityId(capability.into())].quality,
            Quality::Degraded,
            "{capability}: a correction the lane could not take is reported"
        );
    }
}

/// The same facts replayed yield the same derived facts and the same views;
/// draining two facts at a time instead of one changes no derived fact —
/// nothing a lane emits reads the drain's clock.
#[test]
fn replay_and_drain_cadence_leave_the_derived_facts_unchanged() {
    let run = |pairs: bool| {
        let mut world = World::new(&[Timeframe::M1, Timeframe::M15]);
        let tape = tape(4);
        if pairs {
            for chunk in tape.chunks(2) {
                let now = chunk.last().expect("non-empty").ingested_at_ns;
                world.feed_at(chunk.to_vec(), now);
            }
        } else {
            for fact in tape {
                world.feed(fact);
            }
        }
        world
    };
    let first = run(false);
    let again = run(false);
    let fingerprints = |world: &World| -> Vec<String> {
        world
            .views
            .iter()
            .map(|view| view.semantic_fingerprint().expect("fingerprint"))
            .collect()
    };
    assert_eq!(fingerprints(&first), fingerprints(&again));
    for capability in ["OHLCV.M1", "OHLCV.M15"] {
        assert_eq!(
            first.seen(capability),
            again.seen(capability),
            "{capability}"
        );
    }

    let paired = run(true);
    assert_ne!(
        fingerprints(&paired),
        fingerprints(&first),
        "the views were decided at other instants"
    );
    for capability in ["OHLCV.M1", "OHLCV.M15"] {
        let (continuous, cadenced) = (first.seen(capability), paired.seen(capability));
        assert_eq!(
            continuous.keys().collect::<Vec<_>>(),
            cadenced.keys().collect::<Vec<_>>(),
            "{capability}"
        );
        for (key, fact) in &continuous {
            assert_eq!(
                fact, &cadenced[key],
                "{capability} {key:?}: clocks included"
            );
        }
    }
}

/// `D1` and `W1`: a day's bar appears only once the tape reaches the next
/// trading day, ends at the session completion and is stored at the open; the
/// week's bar at the completion of its last trading day. Only the declared
/// ones are published — `M1` is the undeclared intermediate here.
#[test]
fn daily_and_weekly_bars_appear_only_after_the_session_close() {
    let mut world = World::new(&[Timeframe::D1, Timeframe::W1]);
    let days = [
        "2026-06-01",
        "2026-06-02",
        "2026-06-04", // 06-03 is the ad-hoc closure
        "2026-06-05",
        "2026-06-08",
        "2026-06-09",
        "2026-06-10",
        "2026-06-11",
        "2026-06-12",
        "2026-06-15",
    ];
    let session = |day: &str, index: i64| {
        let first = 2_000 + 10 * index;
        vec![
            s1(
                kst(day, 9, 0, 5),
                first,
                first + 4,
                first - 1,
                first + 2,
                10,
            ),
            s1(
                kst(day, 12, 0, 0),
                first + 2,
                first + 9,
                first,
                first + 5,
                20,
            ),
            s1(
                kst(day, 15, 19, 59),
                first + 5,
                first + 6,
                first - 3,
                first + 1,
                30,
            ),
        ]
    };
    let close = |day: &str| kst(day, 15, 30, 0);
    for (index, day) in days.iter().enumerate() {
        let index = index as i64;
        for fact in session(day, index) {
            let start = fact.occurred_at_ns - NS;
            world.feed(fact);
            // No daily bar of this day is visible while its session runs.
            assert!(
                world.seen("OHLCV.D1").keys().all(|(end, _)| *end < start),
                "a D1 bar was visible before its close ({day})"
            );
        }
    }
    let daily = world.seen("OHLCV.D1");
    // Every day but the last (still forming) is here, at its completion,
    // never 06-03 — 06-01's too: a derived route is served from its first
    // bar.
    let ends: Vec<i64> = daily.keys().map(|(end, _)| *end).collect();
    let expected: Vec<i64> = days[..days.len() - 1]
        .iter()
        .map(|day| close(day))
        .collect();
    assert_eq!(ends, expected);
    let tuesday = &daily[&(close("2026-06-02"), 0)];
    // Hand-computed from 06-02 (index 1): open 2 010, high 2 019, low 2 007,
    // close 2 011, volume 60.
    assert_eq!(
        ["open", "high", "low", "close", "volume"].map(|name| tuesday.values[name].raw()),
        [2_010, 2_019, 2_007, 2_011, 60]
    );
    // Knowable once 06-04's first second — the next trading day — closed.
    assert_eq!(tuesday.available_at_ns, kst("2026-06-04", 9, 0, 6));
    let held = world
        .bars
        .bars(INSTRUMENT, Timeframe::D1, 9)
        .expect("nine days");
    assert_eq!(
        held[0].ts_ns(),
        kst("2026-06-01", 9, 0, 0),
        "stored at the open"
    );

    // The week of 06-08 closed with 06-12's session; its bar appeared with
    // 06-15's first second and spans Monday's open to Friday's completion.
    let weekly = world.seen("OHLCV.W1");
    let week = &weekly[&(close("2026-06-12"), 0)];
    assert_eq!(week.available_at_ns, kst("2026-06-15", 9, 0, 6));
    assert_eq!(
        world
            .bars
            .latest_completed(INSTRUMENT, Timeframe::W1)
            .expect("held")
            .bar
            .ts_ns(),
        kst("2026-06-08", 9, 0, 0)
    );
    // Monday (index 4) opens it, Friday (index 8) closes it; 5 days × 60.
    assert_eq!(week.values["open"].raw(), 2_040);
    assert_eq!(week.values["close"].raw(), 2_081);
    assert_eq!(week.values["volume"].raw(), 300);
    assert!(world.seen("OHLCV.M1").is_empty(), "M1 is not declared here");
}

/// The declaration is checked, once, before any input; and a derived route
/// takes no fact from outside — a provider's own bars there would be a second
/// source of the same timeframe.
#[test]
fn the_declaration_is_checked_and_a_derived_route_is_closed_to_facts() {
    let doc = document_with(&ROUTES, PROVIDER);
    let refuse = |rt: RuntimeComposition, timeframes: &[Timeframe], policy: SessionPolicy| {
        assert!(
            rt.with_bar_lanes(timeframes, policy).is_err(),
            "{timeframes:?} under {policy:?}"
        );
    };
    refuse(composition(&doc), &[], SessionPolicy::RegularOnly);
    refuse(
        composition(&doc),
        &[Timeframe::S1, Timeframe::M15],
        SessionPolicy::RegularOnly,
    );
    refuse(composition(&doc), &[Timeframe::D1], SessionPolicy::Extended);
    refuse(
        composition(&doc),
        &[Timeframe::M30],
        SessionPolicy::RegularOnly,
    );
    // A derived route that does not admit the source's provider.
    refuse(
        composition(&document_with(&ROUTES, "OTHER_FEED")),
        &[Timeframe::M15],
        SessionPolicy::RegularOnly,
    );
    // No S1 binding to derive from.
    let without_source: Vec<_> = ROUTES
        .iter()
        .copied()
        .filter(|(route, _, _)| *route != "kr-bars")
        .collect();
    refuse(
        composition(&document_with(&without_source, PROVIDER)),
        &[Timeframe::M15],
        SessionPolicy::RegularOnly,
    );
    // Once, and only before the first input.
    let twice = declared(&[Timeframe::M15]);
    refuse(twice, &[Timeframe::M1], SessionPolicy::RegularOnly);
    let mut started = composition(&doc);
    let first = tape(1).remove(0);
    let now = first.ingested_at_ns;
    started.enqueue(first, time(now)).expect("admitted");
    refuse(started, &[Timeframe::M15], SessionPolicy::RegularOnly);
    // A repeat in the list is one declaration.
    assert!(
        composition(&doc)
            .with_bar_lanes(
                &[Timeframe::M15, Timeframe::M1, Timeframe::M15],
                SessionPolicy::RegularOnly
            )
            .is_ok()
    );

    // A fact from outside on a derived route is refused; the same fact on an
    // undeclared route is an ordinary input.
    let mut outside = s1(kst("2026-06-02", 9, 0, 0), 100, 101, 99, 100, 1);
    outside.route = "kr-m15".into();
    outside.occurred_at_ns = kst("2026-06-02", 9, 15, 0);
    outside.available_at_ns = outside.occurred_at_ns;
    outside.ingested_at_ns = outside.occurred_at_ns;
    let at = time(outside.ingested_at_ns);
    let mut lanes = declared(&[Timeframe::M15]);
    assert!(lanes.enqueue(outside.clone(), at).is_err());
    let mut undeclared = declared(&[Timeframe::M1]);
    assert!(matches!(
        undeclared.enqueue(outside, at).expect("an ordinary input"),
        Admission::Queued
    ));

    // The platform's daily bar is the exchange's: with intraday lanes
    // declared, the `D1` route still takes the provider's official bar.
    let mut official = s1(kst("2026-06-02", 9, 0, 0), 100, 101, 99, 100, 1);
    official.route = "kr-d1".into();
    official.occurred_at_ns = kst("2026-06-02", 15, 30, 0);
    official.available_at_ns = official.occurred_at_ns;
    official.ingested_at_ns = official.occurred_at_ns;
    let mut intraday = declared(&[Timeframe::M1, Timeframe::M15]);
    assert!(matches!(
        intraday
            .enqueue(official.clone(), time(official.ingested_at_ns))
            .expect("the provider's daily bar"),
        Admission::Queued
    ));
    // Declared, the same route takes derived bars only.
    assert!(
        declared(&[Timeframe::D1])
            .enqueue(official.clone(), time(official.ingested_at_ns))
            .is_err()
    );
}

/// A source the lanes cannot read — a bar fact missing its volume, or a second
/// claiming a session-close cut no second can have — is a fault on every
/// declared derived route, visible in the view; it is never skipped in
/// silence, and the bar store refuses it exactly as the lanes did.
#[test]
fn an_unreadable_source_bar_faults_the_derived_routes() {
    type Breaks = fn(&mut NormalizedFact);
    type Refusal = fn(&BarRejected) -> bool;
    let cases: [(&str, Breaks, Refusal); 2] = [
        (
            "no volume",
            |fact| {
                fact.values.remove("volume");
            },
            |refusal| matches!(refusal, BarRejected::Incomplete(_)),
        ),
        (
            "a cut second",
            |fact| {
                fact.flags.insert("session_truncated".into(), true);
            },
            |refusal| matches!(refusal, BarRejected::Malformed(_)),
        ),
    ];
    for (label, breaks, refusal) in cases {
        let mut world = World::new(&[Timeframe::M1, Timeframe::M15]);
        // Warm both derived routes: each served from its first bar.
        for fact in tape(2) {
            world.feed(fact);
        }
        let before = world.view(kst("2026-06-02", 9, 30, 1));
        for capability in ["OHLCV.M1", "OHLCV.M15"] {
            assert_eq!(
                before.capabilities[&CapabilityId(capability.into())].quality,
                Quality::Healthy,
                "{label}"
            );
        }
        let mut broken = s1(kst("2026-06-02", 9, 30, 30), 1_020, 1_021, 1_019, 1_020, 5);
        breaks(&mut broken);
        let now = broken.ingested_at_ns;
        assert!(matches!(
            world
                .truth
                .enqueue(broken, time(now))
                .expect("the gate checks shape, not bar completeness"),
            Admission::Queued
        ));
        // Common truth serves it as the newest S1 sample; the bar store
        // refuses it exactly as the lanes did.
        let views = world.truth.drain(time(now)).expect("drained");
        assert_eq!(views.len(), 1, "{label}: the S1 view, and no derived bar");
        let refused: Vec<_> = world
            .bars
            .observe(&views[0])
            .into_iter()
            .filter_map(|(capability, outcome)| outcome.err().map(|error| (capability, error)))
            .collect();
        assert_eq!(refused.len(), 1, "{label}");
        assert_eq!(refused[0].0, CapabilityId("OHLCV.S1".into()), "{label}");
        assert!(refusal(&refused[0].1), "{label}: {:?}", refused[0].1);
        let after = world.view(now);
        for capability in ["OHLCV.M1", "OHLCV.M15"] {
            assert_eq!(
                after.capabilities[&CapabilityId(capability.into())].quality,
                Quality::Degraded,
                "{label}: {capability}"
            );
        }
    }
}

// ── session close ───────────────────────────────────────────────────────────

/// The instrument key the stream pipeline gives a KRX print: the raw symbol.
const STREAMED: &str = "005930";
/// Delivery lag of every streamed print.
const DELIVERY: i64 = 50_000_000;

/// The payload fields of the first `H0STCNT0` line of the S8 E-3 fixture pack
/// — read from the pack, never copied, so one fixture set cannot drift into
/// two.
fn trade_template() -> Vec<String> {
    let text = include_str!("../../stock-provider/tests/fixtures/feed/kis_h0stcnt0_5.txt");
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .expect("a frame line");
    let payload = line.splitn(4, '|').nth(3).expect("a payload");
    payload.split('^').map(str::to_string).collect()
}

/// A KRX trade frame for 005930 at local `hms`: `price` won, `size` shares,
/// `total` the session volume so far (`STCK_CNTG_HOUR`, `STCK_PRPR`,
/// `CNTG_VOL`, `ACML_VOL`).
fn trade_frame(hms: (u32, u32, u32), price: i64, size: i64, total: i64) -> String {
    let mut fields = trade_template();
    fields[1] = format!("{:02}{:02}{:02}", hms.0, hms.1, hms.2);
    fields[2] = price.to_string();
    fields[12] = size.to_string();
    fields[13] = total.to_string();
    format!("0|H0STCNT0|1|{}", fields.join("^"))
}

/// Trading day `index` on `day`: four `S1` bars of 005930 delivered as facts —
/// flat at `base` 09:00:00 (×10), `base`+100 09:20:00 (×20), `base`+50
/// 15:14:30 (×30), `base`+200 15:15:10 (×40) — then four prints streamed as
/// KIS frames through the stream pipeline, three seconds apart: 15:19:50
/// `base`−50 (1), 15:19:53 `base`−20 (2), 15:19:56 `base`+10 (3) and 15:19:59
/// `base`−100 (4), the continuous session's last second. Each print releases
/// the previous one's second; nothing in the session releases the last.
fn session_day(world: &mut World, day: &str, index: i64) {
    let base = 70_000 + 1_000 * index;
    for ((hour, minute, second), close, volume) in [
        ((9, 0, 0), base, 10),
        ((9, 20, 0), base + 100, 20),
        ((15, 14, 30), base + 50, 30),
        ((15, 15, 10), base + 200, 40),
    ] {
        let start = kst(day, hour, minute, second);
        let mut fact = s1(start, close, close, close, close, volume);
        fact.instrument = STREAMED.into();
        world.apply(RuntimeInput::Fact { fact }, start + NS);
    }
    let mut total = 0;
    for (second, price, size) in [
        (50, base - 50, 1),
        (53, base - 20, 2),
        (56, base + 10, 3),
        (59, base - 100, 4),
    ] {
        total += size;
        world.apply(
            RuntimeInput::Frame {
                route: "kr-bars".into(),
                provider: ProviderId::new(PROVIDER).expect("provider"),
                line: trade_frame((15, 19, second), price, size, total),
            },
            kst(day, 15, 19, second) + DELIVERY,
        );
    }
}

fn session_close(day: &str) -> RuntimeInput {
    RuntimeInput::SessionClose {
        market: MarketId::Kr,
        session_close_ns: kst(day, 15, 30, 0),
    }
}

/// The instant the runner applies a close: two seconds after the completion.
fn close_applied(day: &str) -> i64 {
    kst(day, 15, 30, 2)
}

fn ohlcv_of(fact: &NormalizedFact) -> [i64; 5] {
    ["open", "high", "low", "close", "volume"].map(|name| fact.values[name].raw())
}

fn closing_world() -> World {
    World::new(&[Timeframe::M1, Timeframe::M15, Timeframe::D1])
}

/// Two trading days, each closed by the input.
fn two_closed_days() -> World {
    let mut world = closing_world();
    for (index, day) in ["2026-06-01", "2026-06-02"].into_iter().enumerate() {
        session_day(&mut world, day, index as i64);
        world.apply(session_close(day), close_applied(day));
    }
    world
}

/// The close releases the session's last traded second from the stream
/// aggregator and closes the bars that end at the session's completion — the
/// last `M15` and the day's `D1`, both holding that last second — at the
/// close, not at the next session's first print.
#[test]
fn a_session_close_releases_the_last_second_and_closes_the_day() {
    let mut world = closing_world();
    let last_second = kst("2026-06-01", 15, 20, 0);
    let quarter_end = kst("2026-06-01", 15, 30, 0);
    session_day(&mut world, "2026-06-01", 0);
    // The tape alone leaves 15:19:59 held by the aggregator and the last
    // quarter open in the lanes — while 15:19:56, released by 15:19:59, is in.
    assert!(
        world
            .seen("OHLCV.S1")
            .contains_key(&(kst("2026-06-01", 15, 19, 57), 0))
    );
    assert!(!world.seen("OHLCV.S1").contains_key(&(last_second, 0)));
    assert!(!world.seen("OHLCV.M15").contains_key(&(quarter_end, 0)));

    world.apply(session_close("2026-06-01"), close_applied("2026-06-01"));
    let second = &world.seen("OHLCV.S1")[&(last_second, 0)];
    assert_eq!(ohlcv_of(second), [69_900, 69_900, 69_900, 69_900, 4]);
    assert_eq!(second.available_at_ns, close_applied("2026-06-01"));
    let quarter = &world.seen("OHLCV.M15")[&(quarter_end, 0)];
    // [15:15, 15:30): 15:15:10 70 200 ×40, then 69 950 ×1, 69 980 ×2,
    // 70 010 ×3 and the released 69 900 ×4.
    assert_eq!(ohlcv_of(quarter), [70_200, 70_200, 69_900, 69_900, 50]);
    assert_eq!(quarter.quality, Quality::Healthy);
    assert_eq!(quarter.available_at_ns, close_applied("2026-06-01"));
    assert_eq!(quarter.ingested_at_ns, close_applied("2026-06-01"));
    assert_eq!(quarter.revision, 0);

    // Day two: the daily bar is served at the close.
    session_day(&mut world, "2026-06-02", 1);
    let day_end = kst("2026-06-02", 15, 30, 0);
    assert!(!world.seen("OHLCV.D1").contains_key(&(day_end, 0)));
    world.apply(session_close("2026-06-02"), close_applied("2026-06-02"));
    let daily = &world.seen("OHLCV.D1")[&(day_end, 0)];
    // All eight bars of 2026-06-02: open 71 000, high 71 200, low and close
    // 70 900 (the released 15:19:59), volume 100 + 10.
    assert_eq!(ohlcv_of(daily), [71_000, 71_200, 70_900, 70_900, 110]);
    assert_eq!(daily.available_at_ns, close_applied("2026-06-02"));
    let stored = world
        .bars
        .latest_completed(STREAMED, Timeframe::D1)
        .expect("stored");
    assert_eq!(stored.bar.ts_ns(), kst("2026-06-02", 9, 0, 0));
    assert_eq!(stored.provenance.occurred_at_ns, day_end);
}

/// The journal — facts, frames and closes, each with the instant it was
/// applied — replays to the same views, through JSON as well.
#[test]
fn a_journal_with_session_closes_replays_identically() {
    let world = two_closed_days();
    assert!(
        world
            .journal
            .iter()
            .any(|record| matches!(record.input, RuntimeInput::SessionClose { .. }))
    );
    let fingerprints = |views: &[TruthView]| -> Vec<String> {
        views
            .iter()
            .map(|view| view.semantic_fingerprint().expect("fingerprint"))
            .collect()
    };
    let replay = |journal: &[RecordedInput]| -> Vec<String> {
        let mut again = closing_world();
        for record in journal {
            again.apply(record.input.clone(), record.now.unix_ns);
        }
        fingerprints(&again.views)
    };
    let original = fingerprints(&world.views);
    assert!(
        world
            .seen("OHLCV.D1")
            .contains_key(&(kst("2026-06-02", 15, 30, 0), 0)),
        "the run being replayed closed a day"
    );
    assert_eq!(replay(&world.journal), original);
    let bytes = serde_json::to_vec(&world.journal).expect("serializes");
    assert!(
        String::from_utf8(bytes.clone())
            .expect("utf-8")
            .contains("\"SESSION_CLOSE\"")
    );
    let restored: Vec<RecordedInput> = serde_json::from_slice(&bytes).expect("round-trips");
    assert_eq!(replay(&restored), original);
}

/// The same close twice closes once; so does a close older than the latest.
#[test]
fn a_repeated_session_close_is_a_no_op() {
    let mut world = two_closed_days();
    let (views, audited) = (world.views.len(), world.bars.revisions().len());
    let d1 = world.seen("OHLCV.D1");
    assert!(
        world
            .apply(
                session_close("2026-06-02"),
                close_applied("2026-06-02") + NS
            )
            .is_empty()
    );
    assert!(
        world
            .apply(
                session_close("2026-06-01"),
                close_applied("2026-06-02") + 2 * NS
            )
            .is_empty()
    );
    assert_eq!(world.views.len(), views, "nothing released, nothing closed");
    assert_eq!(world.bars.revisions().len(), audited);
    assert_eq!(world.seen("OHLCV.D1"), d1);
}

/// A close before its session's completion, at an instant that is no session's
/// completion, or on a day the calendar closes or does not know, is refused —
/// and a refused close releases nothing.
#[test]
fn an_early_or_unfounded_session_close_is_refused() {
    let mut world = closing_world();
    session_day(&mut world, "2026-06-01", 0);
    let refused = |world: &mut World, input: RuntimeInput, now: i64| {
        assert!(
            world.truth.apply(input.clone(), time(now)).is_err(),
            "{input:?} at {now}"
        );
    };
    let last_second = kst("2026-06-01", 15, 20, 0);
    let completion = kst("2026-06-01", 15, 30, 0);
    // 15:20 ends continuous matching; the session completes at 15:30.
    refused(
        &mut world,
        RuntimeInput::SessionClose {
            market: MarketId::Kr,
            session_close_ns: last_second,
        },
        kst("2026-06-01", 15, 29, 59),
    );
    // One nanosecond before the completion it names.
    refused(&mut world, session_close("2026-06-01"), completion - 1);
    // Nothing moved: 15:19:59 is still held, no view was produced.
    assert!(world.drain_at(completion - 1).is_empty());
    assert!(!world.seen("OHLCV.S1").contains_key(&(last_second, 0)));
    // At the completion instant itself the close is accepted.
    world.apply(session_close("2026-06-01"), completion);
    assert!(world.seen("OHLCV.S1").contains_key(&(last_second, 0)));
    assert!(world.seen("OHLCV.M15").contains_key(&(completion, 0)));

    // A day the calendar closes (the 2026-06-03 ad-hoc closure), and one it
    // does not know, name no session.
    let mut later = closing_world();
    refused(
        &mut later,
        session_close("2026-06-03"),
        close_applied("2026-06-03"),
    );
    refused(
        &mut later,
        session_close("2027-02-01"),
        close_applied("2027-02-01"),
    );
}

/// After the close, the next session's first bars close nothing of the
/// previous one again: every bar up to 2026-06-02's completion exists in one
/// revision only, and none appears anew.
#[test]
fn the_next_sessions_first_bar_reemits_nothing_already_closed() {
    let mut world = two_closed_days();
    let closed_through = kst("2026-06-02", 15, 30, 0);
    let before: BTreeMap<&str, Vec<(i64, u32)>> = ["OHLCV.M1", "OHLCV.M15", "OHLCV.D1"]
        .into_iter()
        .map(|capability| (capability, world.seen(capability).into_keys().collect()))
        .collect();
    // 2026-06-03 is closed; 2026-06-04 opens with two bars, the second
    // witnessing the first's minute and quarter over.
    for (hour, minute) in [(9, 0), (9, 20)] {
        let start = kst("2026-06-04", hour, minute, 0);
        let mut fact = s1(start, 72_000, 72_000, 72_000, 72_000, 10);
        fact.instrument = STREAMED.into();
        world.apply(RuntimeInput::Fact { fact }, start + NS);
    }
    assert!(
        world
            .seen("OHLCV.M15")
            .contains_key(&(kst("2026-06-04", 9, 15, 0), 0)),
        "the new session's own bars are emitted"
    );
    for (capability, keys) in before {
        let after: Vec<(i64, u32)> = world.seen(capability).into_keys().collect();
        let closed = |key: &&(i64, u32)| key.0 <= closed_through;
        assert_eq!(
            after.iter().filter(closed).collect::<Vec<_>>(),
            keys.iter().filter(closed).collect::<Vec<_>>(),
            "{capability}: nothing up to 2026-06-02 re-emitted"
        );
        assert!(
            after.iter().all(|(_, revision)| *revision == 0),
            "{capability}: no revision of a closed bar"
        );
    }
}

// ── an hour cut at the session close ────────────────────────────────────────

/// New York: EDT (UTC-4) in June 2026, EST (UTC-5) after 2026-11-01.
const EDT: i64 = -4 * HOUR;
const EST: i64 = -5 * HOUR;
const US_INSTRUMENT: &str = "NASDAQ:AAPL";

/// Local `hh:mm:ss` on `day`, `offset_ns` from UTC, as a UTC instant.
fn at(day: &str, (hour, minute, second): (u32, u32, u32), offset_ns: i64) -> i64 {
    date(day)
        .and_hms_opt(hour, minute, second)
        .expect("fixture time")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("in range")
        - offset_ns
}

/// One `S1` bar per local second in `seconds`, the `k`-th opening at
/// `base` + 10·k with a range of ±5, closing one above its open, `10·(k + 1)`
/// shares — on the KR source, or the US one for a US `offset_ns`.
fn hour_tape(
    day: &str,
    seconds: &[(u32, u32, u32)],
    offset_ns: i64,
    base: i64,
) -> Vec<NormalizedFact> {
    seconds
        .iter()
        .enumerate()
        .map(|(k, second)| {
            let k = k as i64;
            let open = base + 10 * k;
            let mut fact = s1(
                at(day, *second, offset_ns),
                open,
                open + 5,
                open - 5,
                open + 1,
                10 * (k + 1),
            );
            if offset_ns != KST {
                fact.route = "us-bars".into();
                fact.instrument = US_INSTRUMENT.into();
                fact.market = MarketId::Us;
            }
            fact
        })
        .collect()
}

/// The KR day's prints for the `H1` lane (`kr_hours`).
const KR_HOURS: [(u32, u32, u32); 6] = [
    (9, 5, 0),
    (10, 5, 0),
    (11, 5, 0),
    (15, 5, 0),
    (15, 19, 59),
    (15, 25, 0),
];

/// A KR day for the `H1` lane: a print in [09:00, 10:00), [10:00, 11:00) and
/// [11:00, 12:00) — each after the first closing the hour before it — then
/// three in [15:00, 16:00): at
/// 15:05:00, at 15:19:59, the continuous session's last second, and at
/// 15:25:00 in the closing auction. `RegularOnly` keeps the auction print out
/// of every bar; as the tape it is, it witnesses time and cuts nothing.
fn kr_hours(day: &str, base: i64) -> Vec<NormalizedFact> {
    hour_tape(day, &KR_HOURS, KST, base)
}

impl World {
    /// Applies each fact at its own ingest instant, journaled.
    fn play(&mut self, facts: Vec<NormalizedFact>) {
        for fact in facts {
            let now = fact.ingested_at_ns;
            self.apply(RuntimeInput::Fact { fact }, now);
        }
    }
}

fn view_fingerprints(views: &[TruthView]) -> Vec<String> {
    views
        .iter()
        .map(|view| view.semantic_fingerprint().expect("fingerprint"))
        .collect()
}

fn cut_flag() -> BTreeMap<String, bool> {
    BTreeMap::from([("session_truncated".to_string(), true)])
}

/// 2026-06-02 on the KR `H1` lane: the day, its close, and a correction of
/// the day's last second received after the close.
fn cut_day() -> World {
    let day = "2026-06-02";
    let mut world = World::new(&[Timeframe::H1]);
    world.play(kr_hours(day, 80_000));
    world.apply(session_close(day), close_applied(day));
    let mut corrected = kr_hours(day, 80_000)
        .into_iter()
        .nth(4)
        .expect("15:19:59, the continuous session's last second");
    corrected.revision = 1;
    corrected.values.insert("high".into(), price(80_070));
    corrected.available_at_ns = close_applied(day) + 3 * NS;
    corrected.ingested_at_ns = corrected.available_at_ns;
    world.play(vec![corrected]);
    world
}

/// KR hours run on a grid anchored at 09:00, so the last one, `[15:00,
/// 16:00)`, runs past the 15:30 completion. The close cuts it there: the bar
/// is the hour's whole aggregate — `RegularOnly` admits nothing after the
/// close — labelled at 15:00, ending at the close and flagged, and the store
/// keeps it under the grid start. A correction re-derives it, still cut; the
/// next session opens its own hours and never this one again.
#[test]
fn a_kr_hour_running_past_the_close_is_cut_at_the_close() {
    let day = "2026-06-02";
    let close = kst(day, 15, 30, 0);
    let mut world = World::new(&[Timeframe::H1]);
    world.play(kr_hours(day, 80_000));
    assert!(
        world
            .seen("OHLCV.H1")
            .keys()
            .all(|(end, _)| *end <= kst(day, 12, 0, 0)),
        "the tape alone leaves the last hour open"
    );

    world.apply(session_close(day), close_applied(day));
    let hours = world.seen("OHLCV.H1");
    assert_eq!(
        hours.keys().copied().collect::<Vec<_>>(),
        vec![
            (kst(day, 10, 0, 0), 0),
            (kst(day, 11, 0, 0), 0),
            (kst(day, 12, 0, 0), 0),
            (close, 0)
        ],
        "three on the grid — [09:00, 10:00), the route's first, served — then the cut"
    );
    for key in [
        (kst(day, 10, 0, 0), 0),
        (kst(day, 11, 0, 0), 0),
        (kst(day, 12, 0, 0), 0),
    ] {
        assert!(hours[&key].flags.is_empty(), "{key:?} ends on its own grid");
    }
    let cut = &hours[&(close, 0)];
    // [15:00, 15:30): 15:05:00 opens 80 030 (low 80 025), 15:19:59 highs
    // 80 045 and closes 80 041; 40 + 50 shares.
    assert_eq!(ohlcv_of(cut), [80_030, 80_045, 80_025, 80_041, 90]);
    assert_eq!(cut.flags, cut_flag());
    assert_eq!(cut.available_at_ns, close);
    assert_eq!(cut.ingested_at_ns, close_applied(day));
    assert_eq!((cut.revision, cut.quality), (0, Quality::Healthy));
    let stored = world
        .bars
        .latest_completed(INSTRUMENT, Timeframe::H1)
        .expect("stored");
    assert_eq!(
        stored.bar.ts_ns(),
        kst(day, 15, 0, 0),
        "labelled at the grid start"
    );
    assert_eq!(stored.provenance.occurred_at_ns, close);
    assert!(stored.provenance.session_truncated);

    // The day's last second corrected after the close: the hour is
    // re-derived, still cut, and audited.
    let mut world = cut_day();
    let revised = &world.seen("OHLCV.H1")[&(close, 1)];
    assert_eq!(ohlcv_of(revised), [80_030, 80_070, 80_025, 80_041, 90]);
    assert_eq!(revised.flags, cut_flag());
    let audit = world.bars.revisions().back().expect("audited");
    assert_eq!(
        (audit.timeframe, audit.occurred_at_ns, audit.to_revision),
        (Timeframe::H1, close, 1)
    );

    // The next session (2026-06-03 is closed) opens its own hours: nothing of
    // 2026-06-02 is emitted again, and the cut hour never ends on its grid.
    let before: Vec<(i64, u32)> = world.seen("OHLCV.H1").into_keys().collect();
    world.play(kr_hours("2026-06-04", 81_000).into_iter().take(2).collect());
    let after: Vec<(i64, u32)> = world.seen("OHLCV.H1").into_keys().collect();
    assert_eq!(
        after
            .iter()
            .filter(|(end, _)| *end <= kst(day, 23, 59, 59))
            .collect::<Vec<_>>(),
        before.iter().collect::<Vec<_>>()
    );
    assert_eq!(
        after.last(),
        Some(&(kst("2026-06-04", 10, 0, 0), 0)),
        "2026-06-04's first hour"
    );
    assert_eq!(
        world
            .bars
            .latest_completed(INSTRUMENT, Timeframe::H1)
            .expect("stored")
            .bar
            .ts_ns(),
        kst("2026-06-04", 9, 0, 0)
    );
}

/// US hours anchor at 09:30 ET, so `[15:30, 16:30)` runs past the 16:00
/// completion — and on the day after Thanksgiving `[12:30, 13:30)` past the
/// 13:00 early close. Each is cut at its close and labelled at its grid
/// start, on either side of the change from EDT to EST.
#[test]
fn a_us_hour_running_past_the_close_is_cut_at_the_close() {
    let mut world = World::over(
        &document_with(&US_ROUTES, PROVIDER),
        &[Timeframe::H1],
        SessionPolicy::RegularOnly,
    );
    let june: &[(u32, u32, u32)] = &[
        (9, 35, 0),
        (10, 35, 0),
        (11, 35, 0),
        (15, 35, 0),
        (15, 59, 59),
    ];
    let early: &[(u32, u32, u32)] = &[(9, 35, 0), (10, 35, 0), (12, 35, 0), (12, 59, 59)];
    let days = [
        ("2026-06-02", EDT, june, (16, 0, 0), (15, 30, 0)),
        ("2026-11-27", EST, early, (13, 0, 0), (12, 30, 0)),
    ];
    let mut closes = Vec::new();
    for (index, (day, offset, seconds, completion, grid_start)) in days.into_iter().enumerate() {
        let base = 150_000 + 1_000 * index as i64;
        let last = seconds.len() as i64 - 1;
        world.play(hour_tape(day, seconds, offset, base));
        let close = at(day, completion, offset);
        assert!(
            world.seen("OHLCV.H1").keys().all(|(end, _)| *end < close),
            "{day}: the tape alone leaves the last hour open"
        );
        world.apply(
            RuntimeInput::SessionClose {
                market: MarketId::Us,
                session_close_ns: close,
            },
            close + 2 * NS,
        );
        let cut = &world.seen("OHLCV.H1")[&(close, 0)];
        // The day's last two prints: the first one's open and low, the last
        // one's high and close, their shares.
        assert_eq!(
            ohlcv_of(cut),
            [
                base + 10 * (last - 1),
                base + 10 * last + 5,
                base + 10 * (last - 1) - 5,
                base + 10 * last + 1,
                10 * last + 10 * (last + 1),
            ],
            "{day}"
        );
        assert_eq!(cut.flags, cut_flag(), "{day}");
        assert_eq!(cut.available_at_ns, close, "{day}");
        let stored = world
            .bars
            .latest_completed(US_INSTRUMENT, Timeframe::H1)
            .expect("stored");
        assert_eq!(stored.bar.ts_ns(), at(day, grid_start, offset), "{day}");
        assert_eq!(stored.provenance.occurred_at_ns, close, "{day}");
        assert!(stored.provenance.session_truncated, "{day}");
        closes.push(close);
    }
    // Every other hour of both days ends on its own grid, unflagged — three
    // on 06-02 (the route's first, [09:30, 10:30), served), two on 11-27.
    let hours = world.seen("OHLCV.H1");
    assert_eq!(
        hours.len(),
        7,
        "three and two on the grid, one cut each day"
    );
    for ((end, _), fact) in hours {
        assert_eq!(fact.flags.is_empty(), !closes.contains(&end), "{end}");
    }
}

/// The failure boundary of the cut: under a policy that admits what follows
/// the close — `Extended` takes the KR closing auction and the after-hours
/// market — the hour past the close can still take members. The close cuts
/// nothing; the hour takes the 15:25:00 auction print and the 15:45:00
/// after-hours one, and closes at its own end, on the tape, unflagged.
#[test]
fn an_hour_the_policy_can_still_fill_is_not_cut() {
    let day = "2026-06-02";
    let mut world = World::over(
        &document_with(&ROUTES, PROVIDER),
        &[Timeframe::H1],
        SessionPolicy::Extended,
    );
    world.play(kr_hours(day, 80_000));
    world.apply(session_close(day), close_applied(day));
    assert!(
        world
            .seen("OHLCV.H1")
            .keys()
            .all(|(end, _)| *end <= kst(day, 12, 0, 0)),
        "the close cuts nothing the policy can still fill"
    );
    world.play(hour_tape(day, &[(15, 45, 0), (16, 5, 0)], KST, 80_060));
    let hours = world.seen("OHLCV.H1");
    assert_eq!(
        hours.keys().copied().collect::<Vec<_>>(),
        vec![
            (kst(day, 10, 0, 0), 0),
            (kst(day, 11, 0, 0), 0),
            (kst(day, 12, 0, 0), 0),
            (kst(day, 16, 0, 0), 0)
        ]
    );
    let hour = &hours[&(kst(day, 16, 0, 0), 0)];
    // 15:05:00 opens 80 030 (low 80 025); 15:19:59, the 15:25:00 auction
    // print and the 15:45:00 after-hours print, which highs 80 065 and closes
    // 80 061; 40 + 50 + 60 + 10 shares.
    assert_eq!(ohlcv_of(hour), [80_030, 80_065, 80_025, 80_061, 160]);
    assert!(hour.flags.is_empty(), "never cut");
    assert_eq!(
        world
            .bars
            .latest_completed(INSTRUMENT, Timeframe::H1)
            .expect("stored")
            .bar
            .ts_ns(),
        kst(day, 15, 0, 0)
    );
}

/// The journal of a day whose last hour was cut — and then corrected —
/// replays to the same views, the same `H1` facts and the same stored bar,
/// through JSON as well.
#[test]
fn a_cut_hour_replays_identically() {
    let world = cut_day();
    assert!(
        world
            .seen("OHLCV.H1")
            .contains_key(&(kst("2026-06-02", 15, 30, 0), 1)),
        "the run being replayed cut and corrected an hour"
    );
    let held = |world: &World| {
        let completed = world
            .bars
            .latest_completed(INSTRUMENT, Timeframe::H1)
            .expect("stored");
        (*completed.bar, completed.provenance)
    };
    let bytes = serde_json::to_vec(&world.journal).expect("serializes");
    let restored: Vec<RecordedInput> = serde_json::from_slice(&bytes).expect("round-trips");
    for journal in [world.journal.clone(), restored] {
        let mut again = World::new(&[Timeframe::H1]);
        for record in journal {
            again.apply(record.input, record.now.unix_ns);
        }
        assert_eq!(
            view_fingerprints(&again.views),
            view_fingerprints(&world.views)
        );
        assert_eq!(again.seen("OHLCV.H1"), world.seen("OHLCV.H1"));
        assert_eq!(held(&again), held(&world));
    }
}

// ── the minute intake (the collector's REST minute tape) ────────────────────

/// One completed `M1` bar of the minute tape starting at `start_ns`, on the
/// `kr-m1` route, received `lag_ns` after its minute ended.
fn m1(start_ns: i64, ohlc: [i64; 4], volume: i64, lag_ns: i64) -> NormalizedFact {
    let end = start_ns + MINUTE;
    NormalizedFact {
        route: "kr-m1".into(),
        occurred_at_ns: end,
        available_at_ns: end + lag_ns,
        ingested_at_ns: end + lag_ns,
        values: BTreeMap::from([
            ("open".into(), price(ohlc[0])),
            ("high".into(), price(ohlc[1])),
            ("low".into(), price(ohlc[2])),
            ("close".into(), price(ohlc[3])),
            ("volume".into(), price(volume)),
        ]),
        ..s1(start_ns, 1, 1, 1, 1, 1)
    }
}

/// A world whose lanes take the minute tape (`kr-m1`).
fn minute_world() -> World {
    let doc = document_with(&ROUTES, PROVIDER);
    let mut world = World::over(&doc, &[Timeframe::M15], SessionPolicy::RegularOnly);
    // `World::over` declared S1 lanes; the truth is rebuilt on the minute tape.
    world.truth = composition(&doc)
        .with_bar_lanes_from(&[Timeframe::M15], SessionPolicy::RegularOnly, Timeframe::M1)
        .expect("minute lanes");
    world
}

/// Lanes that take the minute tape: its `M1` bars roll straight into `M15`
/// — the same bar the offline resample of those minutes makes — and each
/// quarter closes on its **last** minute (the minute's end is the witness),
/// not a minute later; the socket's `S1` prints on `kr-bars` feed no lane.
#[test]
fn the_minute_tape_rolls_into_m15_closing_on_its_last_minute() {
    let mut world = minute_world();
    assert_eq!(world.truth.lane_source(MarketId::Kr), Some(Timeframe::M1));
    let open = kst("2026-06-02", 9, 0, 0);
    let lag = 3 * NS;
    let mut minutes = Vec::new();
    for k in 0..45_i64 {
        let first = 1_000 + k;
        minutes.push(m1(
            open + k * MINUTE,
            [first, first + 4, first - 3, first + 1],
            10 + k,
            lag,
        ));
    }
    // A print of the socket inside the first quarter: no lane takes it.
    world.feed(s1(open + 30 * NS, 5, 9, 1, 7, 1));
    for (index, fact) in minutes.iter().cloned().enumerate() {
        world.feed(fact);
        let fed_end = open + (index as i64 + 1) * MINUTE;
        for ((occurred, _), _) in world.seen("OHLCV.M15") {
            assert!(
                occurred <= fed_end,
                "an M15 bar ends after the newest minute"
            );
        }
    }
    let quarters = world.seen("OHLCV.M15");
    assert_eq!(
        quarters
            .keys()
            .map(|(occurred, _)| *occurred)
            .collect::<Vec<_>>(),
        [open + 15 * MINUTE, open + 30 * MINUTE, open + 45 * MINUTE],
        "the third quarter closed on its own last minute (a derived route is served from its \
         first fact)"
    );
    let last = world.views.last().expect("views").clone();
    assert_eq!(observations(&last, "OHLCV.M15"), 3);
    // A quarter is known the moment its last minute was.
    let second = &quarters[&(open + 30 * MINUTE, 0)];
    assert_eq!(second.available_at_ns, open + 30 * MINUTE + lag);
    assert_eq!(second.provider.as_str(), PROVIDER);
    assert_eq!(second.route, "kr-m15");

    // Bar for bar the offline resample of the same minutes. The offline
    // kernel closes an interval on a later bar only, so it is handed the
    // 09:45 minute as its witness; the lanes closed the third quarter on its
    // own last minute without one.
    let mut bars: Vec<Bar> = minutes
        .iter()
        .map(|fact| bar_of(fact, fact.occurred_at_ns - MINUTE))
        .collect();
    let witness = m1(open + 45 * MINUTE, [900, 900, 900, 900], 1, lag);
    bars.push(bar_of(&witness, open + 45 * MINUTE));
    let spec = ResampleSpec {
        source_tf: Timeframe::M1,
        target_tf: Timeframe::M15,
        session_policy: SessionPolicy::RegularOnly,
        session: SessionContext {
            hours: None,
            market: MarketId::Kr,
            is_trading_day: true,
            early_close: false,
        },
        session_anchor_offset_ns: i64::from(KR_CONTINUOUS_OPEN.minutes_since_midnight()) * MINUTE,
        tz_offset_ns: KST,
        interval_closed: IntervalClosed::Left,
        label: BarLabel::Start,
        late_tick_grace_ns: 0,
    };
    let offline: Vec<Bar> = resample(&bars, &spec)
        .expect("resamples")
        .into_bars()
        .into_iter()
        .map(|bar| bar.bar())
        .collect();
    assert_eq!(offline.len(), 3);
    for (index, quarter) in quarters.values().enumerate() {
        assert_eq!(
            bar_of(quarter, quarter.occurred_at_ns - 15 * MINUTE),
            offline[index]
        );
    }
}

/// A later revision of a minute re-derives its quarter as the next revision;
/// the lanes take one tape — never the source as a derived timeframe — and
/// only an `S1` or an `M1` one.
#[test]
fn a_revised_minute_revises_its_quarter_and_the_declaration_is_checked() {
    let mut world = minute_world();
    let open = kst("2026-06-02", 9, 0, 0);
    for k in 0..15_i64 {
        world.feed(m1(
            open + k * MINUTE,
            [1_000, 1_002, 999, 1_001],
            10,
            3 * NS,
        ));
    }
    let mut revised = m1(open + 14 * MINUTE, [1_000, 1_010, 999, 1_008], 12, 70 * NS);
    revised.revision = 1;
    world.feed(revised);
    let quarters = world.seen("OHLCV.M15");
    let corrected = &quarters[&(open + 15 * MINUTE, 1)];
    assert_eq!(corrected.values["high"], price(1_010));
    assert_eq!(corrected.values["close"], price(1_008));

    let doc = document_with(&ROUTES, PROVIDER);
    for (timeframes, source) in [
        (vec![Timeframe::M1, Timeframe::M15], Timeframe::M1),
        (vec![Timeframe::M15], Timeframe::M5),
    ] {
        assert!(
            composition(&doc)
                .with_bar_lanes_from(&timeframes, SessionPolicy::RegularOnly, source)
                .is_err(),
            "{timeframes:?} from {source:?}"
        );
    }
}

fn restore_rollups_and_truth(
    original: &RuntimeComposition,
    mut fresh: RuntimeComposition,
) -> RuntimeComposition {
    let rollups = original.rollup_checkpoint().expect("drained roll-ups");
    let bytes = serde_json::to_vec(&rollups).expect("serialized roll-ups");
    let rollups: RollupCheckpoint = serde_json::from_slice(&bytes).expect("typed roll-ups");
    let truth = original.truth_checkpoint_delta().expect("truth projection");
    fresh
        .tick(time(rollups.captured_at_ns()))
        .expect("capture clock");
    fresh
        .restore_rollup_checkpoint(&rollups)
        .expect("validated roll-ups");
    fresh
        .restore_lane_checkpoints(truth.lanes(), truth.delivery_watermark())
        .expect("validated truth");
    fresh
}

#[test]
fn actual_frame_pipeline_rollup_and_truth_resume_together_after_every_representative_cut() {
    let doc = document_with(&ROUTES, PROVIDER);
    let frame = |second: u32, price: i64, size: i64| RuntimeInput::Frame {
        route: "kr-bars".into(),
        provider: ProviderId::new(PROVIDER).unwrap(),
        line: trade_frame((9, second / 60, second % 60), price, size, size),
    };
    let at = |second| kst("2026-06-02", 9, 0, 0) + i64::from(second) * NS + DELIVERY;
    let correction = |original: &mut World, resumed: &mut World| {
        let late = frame(59, 70_100, 3);
        let now = at(61) + NS / 2;
        assert_eq!(
            view_hashes(&resumed.apply(late.clone(), now)),
            view_hashes(&original.apply(late, now))
        );
        let state = serde_json::to_value(original.truth.stream_checkpoint().unwrap()).unwrap();
        assert!(
            state["pipelines"][0]["state"]["aggregators"][0]["state"]["closed"]
                .as_array()
                .unwrap()
                .iter()
                .any(|bar| bar["revision"] == json!(1)),
            "real in-grace S1 revision"
        );
    };
    for cut in [1, 2, 3, 31, 60, 62] {
        let mut original = World::over(&doc, &[Timeframe::M1], SessionPolicy::RegularOnly);
        for second in 0..cut {
            original.apply(frame(second, 70_000 + i64::from(second), 5), at(second));
        }
        let stream = original.truth.stream_checkpoint().unwrap();
        let stream: StreamCheckpoint =
            serde_json::from_slice(&serde_json::to_vec(&stream).unwrap()).unwrap();
        let mut resumed = World::over(&doc, &[Timeframe::M1], SessionPolicy::RegularOnly);
        resumed.truth = restore_rollups_and_truth(&original.truth, resumed.truth);
        resumed.truth.restore_stream_checkpoint(&stream).unwrap();
        // Retransmission must remain a stream duplicate after restoration.
        let duplicate = frame(cut - 1, 70_000 + i64::from(cut - 1), 5);
        assert_eq!(
            view_hashes(&resumed.apply(duplicate.clone(), at(cut - 1) + NS / 10)),
            view_hashes(&original.apply(duplicate, at(cut - 1) + NS / 10))
        );
        if cut == 62 {
            correction(&mut original, &mut resumed);
        }
        for second in cut..65 {
            let next = frame(second, 70_000 + i64::from(second), 5);
            assert_eq!(
                view_hashes(&resumed.apply(next.clone(), at(second))),
                view_hashes(&original.apply(next, at(second))),
                "cut {cut}, second {second}"
            );
            if second == 61 {
                correction(&mut original, &mut resumed);
            }
        }
        assert_eq!(
            resumed.truth.stream_checkpoint().unwrap(),
            original.truth.stream_checkpoint().unwrap()
        );
        assert_eq!(
            resumed.truth.rollup_checkpoint().unwrap(),
            original.truth.rollup_checkpoint().unwrap()
        );
    }
}

#[test]
fn composition_stream_restore_rejects_corrupt_routes_dates_and_partial_batches() {
    let doc = document_with(&ROUTES, PROVIDER);
    let mut original = World::over(&doc, &[Timeframe::M1], SessionPolicy::RegularOnly);
    let now = kst("2026-06-02", 9, 0, 0) + DELIVERY;
    original.apply(
        RuntimeInput::Frame {
            route: "kr-bars".into(),
            provider: ProviderId::new(PROVIDER).unwrap(),
            line: trade_frame((9, 0, 0), 70_000, 5, 5),
        },
        now,
    );
    let saved = original.truth.stream_checkpoint().unwrap();
    let value = serde_json::to_value(&saved).unwrap();
    let mut cases = Vec::new();
    let mut bad = value.clone();
    bad["pipelines"][0]["route"] = json!("kr-d1");
    cases.push(bad);
    let mut bad = value.clone();
    bad["pipelines"][0]["provider"] = json!("foreign");
    cases.push(bad);
    let mut bad = value.clone();
    bad["pipelines"][0]["date"] = json!("2026-06-03");
    cases.push(bad);
    let mut bad = value.clone();
    let row = bad["pipelines"][0].clone();
    bad["pipelines"].as_array_mut().unwrap().push(row);
    cases.push(bad);
    let mut bad = value.clone();
    bad["pipelines"][0]["state"]["captured_at_ns"] = json!(now + 1);
    cases.push(bad);
    for value in cases {
        let bad: StreamCheckpoint = serde_json::from_value(value).unwrap();
        let mut fresh = World::over(&doc, &[Timeframe::M1], SessionPolicy::RegularOnly).truth;
        fresh.tick(time(now)).unwrap();
        let before = fresh.stream_checkpoint().unwrap();
        assert!(fresh.restore_stream_checkpoint(&bad).is_err());
        assert_eq!(
            fresh.stream_checkpoint().unwrap(),
            before,
            "invalid later row installs no partial pipeline"
        );
        fresh.restore_stream_checkpoint(&saved).unwrap();
        assert_eq!(fresh.stream_checkpoint().unwrap(), saved);
        assert!(
            fresh.restore_stream_checkpoint(&saved).is_err(),
            "active streams are never overwritten"
        );
        assert!(
            fresh
                .with_bar_lanes(&[Timeframe::M1], SessionPolicy::RegularOnly)
                .is_err(),
            "restored streams freeze declarations"
        );
    }
    let mut future = World::over(&doc, &[Timeframe::M1], SessionPolicy::RegularOnly).truth;
    assert!(future.restore_stream_checkpoint(&saved).is_err());
}

fn view_hashes(views: &[TruthView]) -> Vec<String> {
    views
        .iter()
        .map(|view| view.semantic_fingerprint().expect("truth hash"))
        .collect()
}

/// Every cut of a real tape includes forming and (eventually) finalized
/// members. The next facts and a late correction must emit the same revisions.
#[test]
fn checkpointed_rollups_keep_forming_members_and_correction_revisions() {
    let tfs = [Timeframe::M1, Timeframe::M15, Timeframe::H1];
    let facts = tape(3);
    for cut in 1..facts.len() {
        let mut world = World::new(&tfs);
        for fact in &facts[..cut] {
            world.feed(fact.clone());
        }
        let fresh = declared(&tfs);
        let restored = restore_rollups_and_truth(&world.truth, fresh);
        let mut restarted = World::new(&tfs);
        restarted.truth = restored;
        let mut tail = facts[cut..].to_vec();
        let mut corrected = facts[facts.len() - 2].clone();
        corrected.revision = 1;
        corrected.values.insert("high".into(), price(2_000));
        corrected.available_at_ns = facts.last().expect("witness").ingested_at_ns + NS;
        corrected.ingested_at_ns = corrected.available_at_ns;
        tail.push(corrected);
        for fact in tail {
            let expected = world.feed(fact.clone());
            let actual = restarted.feed(fact);
            assert_eq!(view_hashes(&actual), view_hashes(&expected), "cut {cut}");
        }
        assert_eq!(
            restarted.truth.rollup_checkpoint().expect("snapshot"),
            world.truth.rollup_checkpoint().expect("snapshot"),
            "cut {cut}"
        );
        assert!(
            world
                .seen("OHLCV.M15")
                .keys()
                .any(|(_, revision)| *revision == 1)
        );
    }
}

#[test]
fn checkpointed_minute_tape_preserves_a_completed_quarters_revision() {
    let mut world = minute_world();
    let open = kst("2026-06-02", 9, 0, 0);
    for k in 0..15_i64 {
        world.feed(m1(
            open + k * MINUTE,
            [1_000, 1_002, 999, 1_001],
            10,
            3 * NS,
        ));
    }
    let mut restarted = minute_world();
    restarted.truth = restore_rollups_and_truth(&world.truth, restarted.truth);
    let mut correction = m1(open + 14 * MINUTE, [1_000, 1_010, 999, 1_008], 12, 70 * NS);
    correction.revision = 1;
    let expected = world.feed(correction.clone());
    let actual = restarted.feed(correction);
    assert_eq!(view_hashes(&actual), view_hashes(&expected));
    assert!(
        restarted
            .seen("OHLCV.M15")
            .contains_key(&(open + 15 * MINUTE, 1))
    );
}

/// A bad later row must not leave the earlier row installed. Geometry,
/// duplicates, capture clocks, declarations and source identity are checked.
#[test]
fn malformed_rollup_checkpoint_is_rejected_atomically() {
    let tfs = [Timeframe::M1, Timeframe::M15];
    let mut world = World::new(&tfs);
    for fact in tape(2) {
        let mut second = fact.clone();
        second.instrument = "KRX:000660".into();
        world.feed_at(vec![fact, second.clone()], second.ingested_at_ns);
    }
    let saved = world.truth.rollup_checkpoint().expect("saved");
    let value = serde_json::to_value(&saved).expect("value");
    let mut bad_cases = Vec::new();
    let mut bad = value.clone();
    bad["bars"][1]["state"]["minute"]["forming"]["end_ns"] = json!(1);
    bad_cases.push(bad);
    let mut bad = value.clone();
    bad["bars"][1]["provider"] = json!("SEC");
    bad_cases.push(bad);
    let mut bad = value.clone();
    let member = bad["bars"][1]["state"]["minute"]["forming"]["members"][0].clone();
    bad["bars"][1]["state"]["minute"]["forming"]["members"]
        .as_array_mut()
        .expect("members")
        .push(member);
    bad_cases.push(bad);
    let mut bad = value.clone();
    bad["bars"][1] = bad["bars"][0].clone();
    bad_cases.push(bad);
    let mut bad = value.clone();
    bad["bars"][1]["state"]["minute"]["forming"]["members"][0]["provenance"]["ingested_at_ns"] =
        json!(saved.captured_at_ns() + NS);
    bad_cases.push(bad);
    let mut bad = value.clone();
    bad["layout_hash"] = json!("0".repeat(64));
    bad_cases.push(bad);
    let mut bad = value.clone();
    bad["bars"][1]["state"]["minute"]["horizon"] = serde_json::Value::Null;
    bad_cases.push(bad);
    let mut bad = value.clone();
    assert!(
        bad["bars"][1]["state"]["minute"]["finalized"][0]["emitted"]["bar"]["volume"].is_number()
    );
    bad["bars"][1]["state"]["minute"]["finalized"][0]["emitted"]["bar"]["volume"] = json!(999);
    bad_cases.push(bad);
    for bad in bad_cases {
        let bad: RollupCheckpoint = serde_json::from_value(bad).expect("typed corruption");
        let mut fresh = declared(&tfs);
        fresh.tick(time(saved.captured_at_ns())).expect("clock");
        let before = fresh.rollup_checkpoint().expect("before");
        assert!(fresh.restore_rollup_checkpoint(&bad).is_err());
        assert_eq!(fresh.rollup_checkpoint().expect("after"), before);
        fresh
            .restore_rollup_checkpoint(&saved)
            .expect("valid batch still restores");
        assert!(
            fresh.restore_rollup_checkpoint(&saved).is_err(),
            "cannot replace live roll-ups"
        );
    }
    let mut wrong = declared(&[Timeframe::M15]);
    wrong.tick(time(saved.captured_at_ns())).expect("clock");
    assert!(wrong.restore_rollup_checkpoint(&saved).is_err());
    let mut future = declared(&tfs);
    assert!(future.restore_rollup_checkpoint(&saved).is_err());
}

#[test]
fn checkpointed_cut_hour_keeps_close_idempotency_and_late_revision() {
    let mut world = cut_day();
    let mut restarted = World::new(&[Timeframe::H1]);
    restarted.truth = restore_rollups_and_truth(&world.truth, restarted.truth);
    let again = close_applied("2026-06-02") + 5 * NS;
    let expected = world.apply(session_close("2026-06-02"), again);
    let actual = restarted.apply(session_close("2026-06-02"), again);
    assert!(expected.is_empty());
    assert_eq!(view_hashes(&actual), view_hashes(&expected));
    let mut correction = kr_hours("2026-06-02", 80_000)
        .into_iter()
        .nth(4)
        .expect("last second");
    correction.revision = 2;
    correction.values.insert("high".into(), price(80_080));
    correction.available_at_ns = again + NS;
    correction.ingested_at_ns = correction.available_at_ns;
    let expected = world.feed(correction.clone());
    let actual = restarted.feed(correction);
    assert_eq!(view_hashes(&actual), view_hashes(&expected));
    let hour = &restarted.seen("OHLCV.H1")[&(kst("2026-06-02", 15, 30, 0), 2)];
    assert_eq!(hour.flags, cut_flag());
    assert_eq!(
        restarted.truth.rollup_checkpoint().expect("snapshot"),
        world.truth.rollup_checkpoint().expect("snapshot")
    );
}

#[test]
fn checkpointed_daily_weekly_chain_keeps_a_partial_week_across_a_holiday() {
    let tfs = [Timeframe::D1, Timeframe::W1];
    let mut world = World::new(&tfs);
    for day in ["2026-06-01", "2026-06-02"] {
        world.feed(s1(kst(day, 9, 0, 5), 100, 102, 99, 101, 10));
        world.feed(s1(kst(day, 15, 19, 59), 101, 104, 100, 103, 20));
        world.apply(session_close(day), close_applied(day));
    }
    let mut restarted = World::new(&tfs);
    restarted.truth = restore_rollups_and_truth(&world.truth, restarted.truth);
    for day in ["2026-06-04", "2026-06-05", "2026-06-08"] {
        for fact in [
            s1(kst(day, 9, 0, 5), 104, 106, 103, 105, 10),
            s1(kst(day, 15, 19, 59), 105, 107, 104, 106, 20),
        ] {
            let expected = world.feed(fact.clone());
            let actual = restarted.feed(fact);
            assert_eq!(view_hashes(&actual), view_hashes(&expected));
        }
        let expected = world.apply(session_close(day), close_applied(day));
        let actual = restarted.apply(session_close(day), close_applied(day));
        assert_eq!(view_hashes(&actual), view_hashes(&expected));
    }
    let weeks = restarted.seen("OHLCV.W1");
    let week = &weeks[&(kst("2026-06-05", 15, 30, 0), 0)];
    assert_eq!(
        week.values["volume"],
        price(120),
        "four trading days, not five"
    );
    assert_eq!(
        restarted.truth.rollup_checkpoint().expect("snapshot"),
        world.truth.rollup_checkpoint().expect("snapshot")
    );
}

#[test]
fn checkpointed_provider_daily_week_preserves_its_members_and_revisions() {
    let fresh = || {
        composition(&document_with(&ROUTES, PROVIDER))
            .with_weekly_from_daily()
            .expect("weekly")
    };
    let send = |runtime: &mut RuntimeComposition, fact: NormalizedFact| {
        let now = time(fact.ingested_at_ns);
        assert!(matches!(
            runtime.enqueue(fact, now).expect("queued"),
            Admission::Queued
        ));
        runtime.drain(now).expect("drained")
    };
    let daily = |day: &str| {
        let mut fact = s1(kst(day, 9, 0, 0), 100, 104, 99, 103, 30);
        fact.route = "kr-d1".into();
        fact.occurred_at_ns = kst(day, 15, 30, 0);
        fact.available_at_ns = fact.occurred_at_ns + NS;
        fact.ingested_at_ns = fact.available_at_ns;
        fact
    };
    let mut original = fresh();
    for day in ["2026-06-01", "2026-06-02", "2026-06-04"] {
        send(&mut original, daily(day));
    }
    let mut restarted = restore_rollups_and_truth(&original, fresh());
    let friday = daily("2026-06-05");
    assert_eq!(
        view_hashes(&send(&mut restarted, friday.clone())),
        view_hashes(&send(&mut original, friday.clone()))
    );
    // Restore again with a finalized week, then revise a member whose own
    // event is older than common truth's latest daily sample.
    restarted = restore_rollups_and_truth(&original, fresh());
    let mut correction = daily("2026-06-04");
    correction.revision = 1;
    correction.values.insert("high".into(), price(110));
    correction.available_at_ns = friday.ingested_at_ns + NS;
    correction.ingested_at_ns = correction.available_at_ns;
    let expected = send(&mut original, correction.clone());
    let actual = send(&mut restarted, correction);
    assert_eq!(view_hashes(&actual), view_hashes(&expected));
    assert!(
        actual
            .iter()
            .any(|view| view.facts.values().any(|fact| fact.route == "kr-w1"
                && fact.revision == 1
                && fact.values["high"] == price(110)))
    );
    assert_eq!(
        restarted.rollup_checkpoint().expect("snapshot"),
        original.rollup_checkpoint().expect("snapshot")
    );
}

/// Overflow leaves a real finalized interval without an emission. Restoring
/// that fault memory must retain the members so a corrected volume can recover.
#[test]
fn checkpointed_failed_aggregate_keeps_members_for_a_real_correction() {
    let tfs = [Timeframe::M1, Timeframe::M15];
    let mut world = World::new(&tfs);
    let open = kst("2026-06-02", 9, 0, 0);
    world.feed(s1(open, 100, 102, 99, 101, i64::MAX / 2 + 1));
    world.feed(s1(open + NS, 101, 104, 100, 103, i64::MAX / 2 + 1));
    world.feed(s1(open + MINUTE, 103, 105, 102, 104, 1));
    assert!(
        world.seen("OHLCV.M1").is_empty(),
        "overflow has no made-up bar"
    );
    let mut restarted = World::new(&tfs);
    restarted.truth = restore_rollups_and_truth(&world.truth, restarted.truth);
    let mut corrected = s1(open + NS, 101, 104, 100, 103, 0);
    corrected.revision = 1;
    corrected.available_at_ns = open + MINUTE + 2 * NS;
    corrected.ingested_at_ns = corrected.available_at_ns;
    let expected = world.feed(corrected.clone());
    let actual = restarted.feed(corrected);
    assert_eq!(view_hashes(&actual), view_hashes(&expected));
    assert_eq!(
        restarted.truth.rollup_checkpoint().expect("snapshot"),
        world.truth.rollup_checkpoint().expect("snapshot")
    );
    let saved = serde_json::to_value(restarted.truth.rollup_checkpoint().expect("snapshot"))
        .expect("value");
    assert!(
        saved["bars"][0]["state"]["minute"]["finalized"][0]["emitted"].is_object(),
        "the corrected members now produce a real aggregate"
    );
}

#[test]
fn checkpointed_us_cut_hour_uses_the_calendar_in_both_dst_and_early_close() {
    let doc = document_with(&US_ROUTES, PROVIDER);
    for (day, offset, last, completion) in [
        ("2026-06-02", EDT, (15, 59, 59), (16, 0, 0)),
        ("2026-11-27", EST, (12, 59, 59), (13, 0, 0)),
    ] {
        let fresh = || World::over(&doc, &[Timeframe::H1], SessionPolicy::RegularOnly);
        let mut original = fresh();
        let tape = hour_tape(day, &[(9, 35, 0), last], offset, 150_000);
        original.play(tape.clone());
        let close = at(day, completion, offset);
        let input = RuntimeInput::SessionClose {
            market: MarketId::Us,
            session_close_ns: close,
        };
        original.apply(input.clone(), close + 2 * NS);
        let mut restarted = fresh();
        restarted.truth = restore_rollups_and_truth(&original.truth, restarted.truth);
        assert!(restarted.apply(input, close + 3 * NS).is_empty());
        // Keep both clocks identical before comparing the next receipt.
        original.apply(
            RuntimeInput::SessionClose {
                market: MarketId::Us,
                session_close_ns: close,
            },
            close + 3 * NS,
        );
        let mut revised = tape.last().expect("last second").clone();
        revised.revision = 1;
        revised.values.insert("high".into(), price(160_000));
        revised.available_at_ns = close + 4 * NS;
        revised.ingested_at_ns = revised.available_at_ns;
        let expected = original.feed(revised.clone());
        let actual = restarted.feed(revised);
        assert_eq!(view_hashes(&actual), view_hashes(&expected), "{day}");
        let fact = &restarted.seen("OHLCV.H1")[&(close, 1)];
        assert_eq!(fact.flags, cut_flag());
        assert_eq!(
            restarted.truth.rollup_checkpoint().expect("snapshot"),
            original.truth.rollup_checkpoint().expect("snapshot"),
            "{day}"
        );
    }
}

#[test]
fn frame_pipeline_uses_the_boot_calendars_dated_open_and_completion() {
    use stock_data::calendar::{LocalMinute, SessionHours};
    let day = "2026-06-02";
    let mut doc = document_with(&ROUTES, PROVIDER);
    let mut hours = SessionHours::standard(MarketId::Kr, false);
    hours.open_auction = LocalMinute::new(9, 30).unwrap();
    hours.regular_open = LocalMinute::new(10, 0).unwrap();
    hours.close_auction = LocalMinute::new(16, 20).unwrap();
    hours.after_hours = LocalMinute::new(16, 30).unwrap();
    hours.session_complete = LocalMinute::new(16, 30).unwrap();
    doc.calendar.kr.session_hours.insert(date(day), hours);
    doc.runtime.calendar_hash = digest(&serde_json::to_vec(&doc.calendar).unwrap());
    let frame = |hms, size| RuntimeInput::Frame {
        route: "kr-bars".into(),
        provider: ProviderId::new(PROVIDER).unwrap(),
        line: trade_frame(hms, 70_000, size, size),
    };
    let mut opening = World::over(
        &doc,
        &[Timeframe::H1, Timeframe::D1],
        SessionPolicy::RegularOnly,
    );
    for second in 0..3 {
        opening.apply(
            frame((9, 30, second), 5),
            kst(day, 9, 30, second) + DELIVERY,
        );
    }
    assert!(
        opening.seen("OHLCV.S1").is_empty(),
        "opening auction is not regular trading"
    );
    for second in 0..3 {
        opening.apply(
            frame((10, 0, second), 5),
            kst(day, 10, 0, second) + DELIVERY,
        );
    }
    assert!(
        !opening.seen("OHLCV.S1").is_empty(),
        "actual open admits prints"
    );
    let mut closing = World::over(
        &doc,
        &[Timeframe::H1, Timeframe::D1],
        SessionPolicy::RegularOnly,
    );
    for second in [58, 59] {
        closing.apply(
            frame((16, 19, second), 6),
            kst(day, 16, 19, second) + DELIVERY,
        );
    }
    let end = kst(day, 16, 30, 0);
    closing.apply(
        RuntimeInput::SessionClose {
            market: MarketId::Kr,
            session_close_ns: end,
        },
        end + 2 * NS,
    );
    let days = closing.seen("OHLCV.D1");
    let daily = &days[&(end, 0)];
    assert_eq!(daily.values["volume"], price(12));
    let bar = closing
        .bars
        .latest_completed(STREAMED, Timeframe::D1)
        .unwrap();
    assert_eq!(bar.bar.ts_ns(), kst(day, 10, 0, 0));
    let hour = &closing.seen("OHLCV.H1")[&(end, 0)];
    assert_eq!(hour.flags, cut_flag());
}
