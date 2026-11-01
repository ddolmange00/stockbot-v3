//! Golden: the intraday bar lanes seeded from the lake's committed minute
//! history (`composition/lake_intraday.rs`, `RuntimeComposition::
//! seed_bar_lanes`).
//!
//! The fixture partitions are lake generations written by the platform's own
//! writer (`stock_stream::pipeline::LakeWriter`), their manifests sealed again
//! with the commit instant a post-close ingest would have stamped.
//!
//! What this file proves:
//!
//! * the seeded `M15`/`M30`/`H1` bars are, bar for bar and clock for clock,
//!   the bars the live minute-tape lanes derive from the same minutes and the
//!   same session closes (the KR `H1` cut at 15:30, the 15:30 auction row
//!   outside `REGULAR_ONLY`), and a seed fills the derived route's sample in
//!   common truth so a view reads the capability `HEALTHY` instead of
//!   `MISSING`;
//! * only a generation knowable at the seed's instant is read: one committed
//!   after it, or before its session completed, is skipped and reported, and
//!   a session of the boot's own local date is never read;
//! * a `DEGRADED` minute makes every bar holding it `DEGRADED`, and the
//!   derived route reads `DEGRADED` (the US minute history: never `HEALTHY`);
//! * a minute gap is no bar: a quarter with no minute has no `M15` bar, and the
//!   hour holding it aggregates the minutes that exist;
//! * the live tape's first bars after a seed are appended, never a conflict,
//!   and a seed after the live lanes hold bars leaves them and common truth's
//!   sample as they are.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{Datelike, NaiveDate};
use serde_json::json;
use stock_data::resample::SessionPolicy;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_domain::time::Clock;
use stock_host::composition::lake_intraday::{
    IntradayHistory, IntradaySeedReport, SessionSkip, seed_intraday_lanes,
};
use stock_host::composition::{
    Admission, BarProvenance, BarStore, BootDocument, BootInputs, CalendarInput, KrCalendarInput,
    RuntimeComposition, RuntimeInput, TruthView, session_revision,
};
use stock_host::service::Time;
use stock_lake::layout;
use stock_lake::{GenerationManifest, ManifestDraft};
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{BARS_DATASET, BarRow, CommitUnit, LakeWriter};

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const KST: i64 = 9 * HOUR;
/// New York in June: EDT, UTC-4.
const EDT: i64 = -4 * HOUR;
const KR_TAPE: &str = "KIS_REST";
const US_TAPE: &str = "KIS_WS";
const SAMSUNG: &str = "KRX:005930";
const HYNIX: &str = "KRX:000660";
const APPLE: &str = "XNAS:AAPL";

/// Route, capability, provider and freshness (event clock) of every binding:
/// the S04 intraday budgets (`max_staleness_ms`), the KR lanes on the minute
/// tape, the US lanes on the prints.
const ROUTES: [(&str, &str, &str, i64); 8] = [
    ("kr-m1", "OHLCV.M1", KR_TAPE, 10 * MINUTE),
    ("kr-m15", "OHLCV.M15", KR_TAPE, 22 * MINUTE + 30 * NS),
    ("kr-m30", "OHLCV.M30", KR_TAPE, 45 * MINUTE),
    ("kr-h1", "OHLCV.H1", KR_TAPE, 90 * MINUTE),
    ("us-bars", "OHLCV.S1", US_TAPE, 10 * MINUTE),
    ("us-m15", "OHLCV.M15", US_TAPE, 22 * MINUTE + 30 * NS),
    ("us-m30", "OHLCV.M30", US_TAPE, 45 * MINUTE),
    ("us-h1", "OHLCV.H1", US_TAPE, 90 * MINUTE),
];

const TIMEFRAMES: [Timeframe; 3] = [Timeframe::M15, Timeframe::M30, Timeframe::H1];

// ── time and calendar ───────────────────────────────────────────────────────

fn date(text: &str) -> NaiveDate {
    text.parse().expect("fixture date")
}

fn local(day: &str, hour: u32, minute: u32, offset_ns: i64) -> i64 {
    date(day)
        .and_hms_opt(hour, minute, 0)
        .expect("fixture time")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("in range")
        - offset_ns
}

fn kst(day: &str, hour: u32, minute: u32) -> i64 {
    local(day, hour, minute, KST)
}

fn et(day: &str, hour: u32, minute: u32) -> i64 {
    local(day, hour, minute, EDT)
}

fn base() -> i64 {
    kst("2026-05-04", 0, 0)
}

fn time(unix_ns: i64) -> Time {
    Time {
        unix_ns,
        monotonic_ns: unix_ns - base(),
    }
}

/// The fixture KR table's last day: past the real lake's minute history, for
/// the measurement below.
const CALENDAR_END: &str = "2026-12-31";
/// KR closures of the table beside the weekends (Chuseok 2026, Hangul Day).
const KR_HOLIDAYS: [&str; 3] = ["2026-09-24", "2026-09-25", "2026-10-09"];

fn open_days() -> BTreeSet<NaiveDate> {
    let mut open = BTreeSet::new();
    let mut day = date("2026-05-04");
    while day <= date(CALENDAR_END) {
        if day.weekday().num_days_from_monday() < 5
            && !KR_HOLIDAYS.contains(&day.to_string().as_str())
        {
            open.insert(day);
        }
        day = day.succ_opt().expect("next day");
    }
    open
}

fn market_of(route: &str) -> MarketId {
    if route.starts_with("us-") {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

fn document(lenient: bool) -> BootDocument {
    document_routes(lenient, &ROUTES)
}

/// [`document`] over `routes`.
fn document_routes(lenient: bool, routes: &[(&str, &str, &str, i64)]) -> BootDocument {
    let registry_routes: Vec<serde_json::Value> = routes
        .iter()
        .map(|(id, _, provider, _)| {
            let unit = match market_of(id) {
                MarketId::Kr => "KRW",
                MarketId::Us => "USD",
            };
            json!({
                "capability": id, "primary": provider, "fallback": [],
                "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
                "revision_policy": "append_revision", "unit": unit,
                "class": "NEW_ENTRY", "budget_priority": "REQUIRED_LIVE_TRUTH"
            })
        })
        .collect();
    let budget = json!({"req_per_sec": 100, "concurrent": 10, "daily_quota": 100000,
        "monthly_quota": 1000000, "monthly_cost_cap": {"raw": 0, "scale": 0},
        "cost_per_request": {"raw": 0, "scale": 0}});
    let row = json!({"auth": "KEYED", "hysteresis_n": 2, "requires_resync": true});
    let mut budgets = serde_json::Map::new();
    let mut rows = serde_json::Map::new();
    // Only the providers the routes use: a budget without a route is an orphan the registry
    // refuses (a KR-only boot has no `KIS_WS` route).
    let providers: BTreeSet<&str> = routes.iter().map(|(_, _, provider, _)| *provider).collect();
    for provider in providers {
        budgets.insert(provider.to_string(), budget.clone());
        rows.insert(provider.to_string(), row.clone());
    }
    let registry = json!({"route": registry_routes, "budget": budgets});
    let profile = json!({"provider": rows});
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-intraday-seed-fixture-v1".into(),
            start: date("2026-05-04"),
            end: date(CALENDAR_END),
            open_days: open_days(),
        },
        us_revision: "nyse-intraday-seed-fixture-v1".into(),
        us: None,
    };
    let bindings = routes
        .iter()
        .map(|(route, capability, _, freshness_ns)| CapabilityBinding {
            route: (*route).into(),
            capability: (*capability).into(),
            market: market_of(route),
            freshness_ns: if lenient {
                30 * 24 * HOUR
            } else {
                *freshness_ns
            },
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

/// Common truth with the S04 intraday lanes — KR on the minute tape, US on
/// the prints — and a store holding `capacity` bars of each, on both boot
/// calendars.
struct World {
    truth: RuntimeComposition,
    bars: BarStore,
}

impl World {
    fn new(capacity: [usize; 3]) -> World {
        World::over(capacity, false)
    }

    /// [`World::new`] whose bindings keep a month of freshness: a world
    /// fed a day's minutes at its post-close commit, as the lake has them,
    /// still serves every derived bar to the store.
    fn lenient(capacity: [usize; 3]) -> World {
        World::over(capacity, true)
    }

    fn over(capacity: [usize; 3], lenient: bool) -> World {
        let doc = document(lenient);
        let bytes = serde_json::to_vec(&doc).expect("boot bytes");
        let boot = BootInputs::load(&bytes, &digest(&bytes)).expect("boot inputs");
        let truth = RuntimeComposition::new(boot, time(base()))
            .expect("composition")
            .with_bar_lanes_by_market(
                &TIMEFRAMES,
                SessionPolicy::RegularOnly,
                &[(MarketId::Kr, Timeframe::M1)],
            )
            .expect("declared lanes");
        let mut bars = BarStore::from_capabilities(&builtin())
            .with_calendar(truth.calendar_handle(MarketId::Kr))
            .and_then(|store| store.with_calendar(truth.calendar_handle(MarketId::Us)))
            .expect("the boot calendars")
            .with_capacity(Timeframe::M1, 2_048)
            .and_then(|store| store.with_capacity(Timeframe::S1, 64))
            .expect("tape capacities");
        for (timeframe, bars_held) in TIMEFRAMES.into_iter().zip(capacity) {
            bars = bars
                .with_capacity(timeframe, bars_held)
                .expect("lane capacity");
        }
        World { truth, bars }
    }

    /// Drains at `now` and feeds the store every view; every store verdict
    /// must be a take, a duplicate or a superseded revision.
    fn drain(&mut self, now: i64) -> Vec<TruthView> {
        let views = self.truth.drain(time(now)).expect("drained");
        for view in &views {
            for (capability, outcome) in self.bars.observe(view) {
                if let Err(error) = outcome {
                    panic!("{capability}: {error}");
                }
            }
        }
        views
    }

    /// Admits live minute facts at `now`, a queue's worth at a time.
    fn feed(&mut self, facts: &[NormalizedFact], now: i64) {
        for chunk in facts.chunks(32) {
            for fact in chunk {
                assert!(matches!(
                    self.truth
                        .enqueue(fact.clone(), time(now))
                        .expect("admitted"),
                    Admission::Queued
                ));
            }
            self.drain(now);
        }
    }

    fn close(&mut self, market: MarketId, close_ns: i64, now: i64) {
        let refused = self
            .truth
            .apply(
                RuntimeInput::SessionClose {
                    market,
                    session_close_ns: close_ns,
                },
                time(now),
            )
            .expect("closed");
        assert!(refused.is_empty());
        self.drain(now);
    }

    fn seed(
        &mut self,
        lake: &Path,
        market: MarketId,
        instruments: &[&str],
        now: i64,
    ) -> IntradaySeedReport {
        let report = seed_intraday_lanes(
            &mut self.truth,
            &mut self.bars,
            &IntradayHistory {
                root: lake.to_path_buf(),
                market,
                instruments: instruments.iter().map(|id| id.to_string()).collect(),
            },
            time(now),
        )
        .expect("seeded");
        self.drain(now);
        report
    }

    /// Every completed bar of a lane with its provenance.
    fn lane(&self, instrument: &str, timeframe: Timeframe) -> Vec<(i64, [i64; 5], BarProvenance)> {
        self.bars
            .completed(instrument, timeframe)
            .map(|held| {
                let bar = held.bar;
                (
                    bar.ts_ns(),
                    [
                        bar.open().raw(),
                        bar.high().raw(),
                        bar.low().raw(),
                        bar.close().raw(),
                        bar.volume(),
                    ],
                    held.provenance,
                )
            })
            .collect()
    }

    fn capability(&self, market: MarketId, instrument: &str, id: &str, now: i64) -> (Quality, i64) {
        let view = self.truth.view(market, instrument, 0, now).expect("view");
        let state = &view.capabilities[&CapabilityId(id.into())];
        (state.quality, state.observed_at_ns)
    }
}

// ── lake ────────────────────────────────────────────────────────────────────

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-lake-intraday-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("scratch directory");
        Self(path)
    }

    fn root(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One minute row: `start_ns` labels it, prices from `level`, received at
/// `received_ns` (the page).
fn minute_row(
    instrument: &str,
    market: &str,
    start_ns: i64,
    level: i64,
    volume: i64,
    received_ns: i64,
    scale: u8,
) -> BarRow {
    BarRow {
        instrument_id: instrument.to_string(),
        market: market.to_string(),
        ts_ns: start_ns,
        open: level,
        high: level + 7,
        low: level - 5,
        close: level + 2,
        price_scale: scale,
        volume,
        turnover: None,
        pit_available_at_ns: received_ns,
        quality: "HEALTHY".to_string(),
        source_id: "kis_minute_fixture".to_string(),
        revision: 0,
        ingested_at_ns: Some(received_ns),
    }
}

/// A KR day of `instrument`: every continuous-session minute 09:00 … 15:19
/// but those in `gap` (start minutes from 09:00), and the 15:30
/// closing-auction row — the provider's ~382 rows — received at 16:10.
fn kr_day(instrument: &str, day: &str, seed: i64, gap: std::ops::Range<i64>) -> Vec<BarRow> {
    let open = kst(day, 9, 0);
    let received = kst(day, 16, 10);
    let mut rows = Vec::new();
    for k in 0..380_i64 {
        if gap.contains(&k) {
            continue;
        }
        rows.push(minute_row(
            instrument,
            "KR",
            open + k * MINUTE,
            50_000 + seed + (k * 37) % 400,
            100 + (k * 13) % 50,
            received,
            0,
        ));
    }
    rows.push(minute_row(
        instrument,
        "KR",
        kst(day, 15, 30),
        50_000 + seed,
        5_000,
        received,
        0,
    ));
    rows
}

/// Commits `rows` as the partition's one generation, its manifest sealed
/// again at `committed_at_ns` (`bars.v1` when `v1`, as the minute ingest
/// writes).
fn commit(lake: &Path, partition: &str, rows: Vec<BarRow>, committed_at_ns: i64, v1: bool) {
    let mut writer = if v1 {
        LakeWriter::without_row_ingest_clock(lake.to_path_buf(), "fixture-minutes")
    } else {
        LakeWriter::for_dataset(
            lake.to_path_buf(),
            "fixture-minutes",
            BARS_DATASET,
            Timeframe::M1,
        )
    };
    let manifest = writer
        .commit(&CommitUnit {
            partition: partition.to_string(),
            rows,
            source_revisions: Vec::new(),
        })
        .expect("a minute generation");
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
    fs::write(
        layout::manifest_path(&dir, manifest.generation()),
        sealed.to_json_bytes().expect("manifest bytes"),
    )
    .expect("manifest dated");
}

fn kr_partition(day: &str) -> String {
    format!("market=KR/tf=M1/date={day}")
}

/// The commit instant of a KR day: 16:28, after the close.
fn kr_commit(day: &str) -> i64 {
    kst(day, 16, 28)
}

/// The live tape's minute fact of a lake row, with the row's clocks (v1:
/// received at the generation's commit).
fn live(row: &BarRow, ingested_at_ns: i64) -> NormalizedFact {
    let price = |raw: i64| Fixed::new(raw, row.price_scale).expect("price");
    NormalizedFact {
        provider: ProviderId::new(KR_TAPE).expect("provider"),
        route: "kr-m1".into(),
        instrument: row.instrument_id.clone(),
        market: MarketId::Kr,
        occurred_at_ns: row.ts_ns + MINUTE,
        available_at_ns: row.pit_available_at_ns,
        ingested_at_ns,
        revision: row.revision,
        quality: Quality::from_code(&row.quality).expect("quality"),
        values: BTreeMap::from([
            ("open".into(), price(row.open)),
            ("high".into(), price(row.high)),
            ("low".into(), price(row.low)),
            ("close".into(), price(row.close)),
            ("volume".into(), Fixed::new(row.volume, 0).expect("volume")),
        ]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// Runs a lake day through the live minute-tape lanes as the runner applies
/// it: the minutes up to the close, the calendar's close, the auction row.
fn live_day(world: &mut World, rows: &[BarRow], day: &str) {
    let at = kr_commit(day);
    let close = kst(day, 15, 30);
    let facts: Vec<NormalizedFact> = rows.iter().map(|row| live(row, at)).collect();
    let (before, after): (Vec<NormalizedFact>, Vec<NormalizedFact>) = facts
        .into_iter()
        .partition(|fact| fact.occurred_at_ns <= close);
    world.feed(&before, at);
    world.close(MarketId::Kr, close, at);
    world.feed(&after, at);
}

/// Two KR sessions, Monday and Tuesday; Hynix has a quiet quarter Tuesday
/// (10:15–10:29) and one `DEGRADED` minute (14:10).
fn two_kr_days(lake: &Path) -> BTreeMap<&'static str, Vec<BarRow>> {
    let monday = [
        kr_day(SAMSUNG, "2026-06-08", 0, 0..0),
        kr_day(HYNIX, "2026-06-08", 900, 0..0),
    ]
    .concat();
    let mut hynix = kr_day(HYNIX, "2026-06-09", 1_300, 75..90);
    for row in &mut hynix {
        if row.ts_ns == kst("2026-06-09", 14, 10) {
            row.quality = "DEGRADED".into();
        }
    }
    let tuesday = [kr_day(SAMSUNG, "2026-06-09", 300, 0..0), hynix].concat();
    commit(
        lake,
        &kr_partition("2026-06-08"),
        monday.clone(),
        kr_commit("2026-06-08"),
        true,
    );
    commit(
        lake,
        &kr_partition("2026-06-09"),
        tuesday.clone(),
        kr_commit("2026-06-09"),
        true,
    );
    BTreeMap::from([("2026-06-08", monday), ("2026-06-09", tuesday)])
}

/// Bars one KR session holds of each lane: `M15` 26, `M30` 13, `H1` 7 (the
/// last cut at 15:30) — two sessions' worth of capacity.
const TWO_SESSIONS: [usize; 3] = [52, 26, 14];

// ── parity and common truth ─────────────────────────────────────────────────

/// The seeded lanes are the live lanes of the same minutes, bar for bar and
/// clock for clock, and common truth's derived routes read `HEALTHY` where
/// they read `MISSING` before the seed.
#[test]
fn a_seed_is_the_live_roll_up_of_the_same_minutes_and_fills_common_truth() {
    let lake = Temp::new();
    let days = two_kr_days(lake.root());
    let boot = kst("2026-06-10", 8, 30);

    let mut live_world = World::lenient(TWO_SESSIONS);
    for (day, rows) in &days {
        live_day(&mut live_world, rows, day);
    }

    let mut seeded = World::new(TWO_SESSIONS);
    seeded.truth.tick(time(boot)).expect("boot clock");
    assert_eq!(
        seeded.capability(MarketId::Kr, SAMSUNG, "OHLCV.H1", boot).0,
        Quality::Missing,
        "an empty lane is MISSING before the seed"
    );
    let report = seeded.seed(lake.root(), MarketId::Kr, &[SAMSUNG, HYNIX], boot);
    assert!(report.lanes);
    assert_eq!(report.timeframes, TIMEFRAMES);
    assert!(!report.short, "{report:?}");
    let read: Vec<NaiveDate> = report
        .sessions
        .iter()
        .filter(|session| session.skipped.is_none())
        .map(|session| session.date)
        .collect();
    assert_eq!(read, [date("2026-06-09"), date("2026-06-08")]);
    assert_eq!(
        report.admitted["M15"],
        2 * 26 * 2 - 1,
        "Hynix's quiet quarter is no bar"
    );
    assert_eq!(report.admitted["M30"], 2 * 13 * 2);
    assert_eq!(report.admitted["H1"], 2 * 7 * 2);
    assert_eq!(
        (report.dropped, report.lane_refused, report.store_refused),
        (0, 0, 0)
    );
    assert_eq!((report.truth_offered, report.truth_queued), (6, 6));

    for instrument in [SAMSUNG, HYNIX] {
        for timeframe in TIMEFRAMES {
            let expected = live_world.lane(instrument, timeframe);
            assert!(!expected.is_empty());
            assert_eq!(
                seeded.lane(instrument, timeframe),
                expected,
                "{instrument} {timeframe:?}"
            );
        }
    }
    // The KR hour running past the close is the live one: cut at 15:30.
    let (start, _, last) = *seeded.lane(SAMSUNG, Timeframe::H1).last().expect("an hour");
    assert_eq!(start, kst("2026-06-09", 15, 0));
    assert_eq!(last.occurred_at_ns, kst("2026-06-09", 15, 30));
    assert!(last.session_truncated);
    assert_eq!(last.available_at_ns, kst("2026-06-09", 16, 10));
    assert_eq!(last.ingested_at_ns, kr_commit("2026-06-09"));

    // Common truth now serves the last completed bar of each lane, aged in
    // session time: nothing has elapsed since Tuesday's close.
    for (id, end) in [
        ("OHLCV.H1", kst("2026-06-09", 15, 30)),
        ("OHLCV.M30", kst("2026-06-09", 15, 30)),
        ("OHLCV.M15", kst("2026-06-09", 15, 30)),
    ] {
        assert_eq!(
            seeded.capability(MarketId::Kr, SAMSUNG, id, boot),
            (Quality::Healthy, end),
            "{id}"
        );
    }
    // Past the package's budget in regular-session time it is STALE, never
    // fresh by fiat: 09:00 + 91 minutes of Wednesday's session.
    assert_eq!(
        seeded
            .capability(MarketId::Kr, SAMSUNG, "OHLCV.H1", kst("2026-06-10", 10, 31))
            .0,
        Quality::Stale
    );
}

/// A `DEGRADED` minute makes every bar holding it `DEGRADED`, and the
/// derived route reads it so; a minute gap is no bar and never a filled one.
#[test]
fn degraded_stays_degraded_and_a_gap_is_no_bar() {
    let lake = Temp::new();
    two_kr_days(lake.root());
    let boot = kst("2026-06-10", 8, 30);
    let mut world = World::new(TWO_SESSIONS);
    world.truth.tick(time(boot)).expect("boot clock");
    let report = world.seed(lake.root(), MarketId::Kr, &[HYNIX], boot);
    assert_eq!(report.degraded["M15"], 1);
    assert_eq!(report.degraded["M30"], 1);
    assert_eq!(report.degraded["H1"], 1);
    let quality_of = |timeframe: Timeframe, start: i64| {
        world
            .lane(HYNIX, timeframe)
            .into_iter()
            .find(|(label, ..)| *label == start)
            .map(|(_, _, provenance)| provenance.quality)
    };
    assert_eq!(
        quality_of(Timeframe::H1, kst("2026-06-09", 14, 0)),
        Some(Quality::Degraded)
    );
    assert_eq!(
        quality_of(Timeframe::M30, kst("2026-06-09", 14, 0)),
        Some(Quality::Degraded)
    );
    assert_eq!(
        quality_of(Timeframe::M15, kst("2026-06-09", 14, 0)),
        Some(Quality::Degraded)
    );
    assert_eq!(
        quality_of(Timeframe::H1, kst("2026-06-09", 13, 0)),
        Some(Quality::Healthy)
    );

    // The quiet quarter 10:15–10:30: no M15 bar, and the hour holds only the
    // minutes that exist (45 of 60).
    assert_eq!(quality_of(Timeframe::M15, kst("2026-06-09", 10, 15)), None);
    let rows = kr_day(HYNIX, "2026-06-09", 1_300, 75..90);
    let hour_start = kst("2026-06-09", 10, 0);
    let present: i64 = rows
        .iter()
        .filter(|row| (hour_start..hour_start + HOUR).contains(&row.ts_ns))
        .map(|row| row.volume)
        .sum();
    let hour = world
        .lane(HYNIX, Timeframe::H1)
        .into_iter()
        .find(|(label, ..)| *label == hour_start)
        .expect("the 10:00 hour");
    assert_eq!(hour.1[4], present);
}

/// A `DEGRADED` minute history (a fixture source, whose label a reader takes
/// as it is): seeded `DEGRADED`, read `DEGRADED`, never `HEALTHY` — the gate
/// still blocks it. Only sessions before the boot's US local date are read.
#[test]
fn the_us_minute_history_seeds_degraded_and_only_before_the_local_date() {
    let lake = Temp::new();
    let mut rows = Vec::new();
    for day in ["2026-06-08", "2026-06-09"] {
        let open = et(day, 9, 30);
        for k in 0..390_i64 {
            let mut row = minute_row(
                APPLE,
                "US",
                open + k * MINUTE,
                2_000_000 + k * 100,
                1_000,
                et(day, 18, 40),
                4,
            );
            row.quality = "DEGRADED".into();
            rows.push((day, row));
        }
    }
    for day in ["2026-06-08", "2026-06-09"] {
        let of_day: Vec<BarRow> = rows
            .iter()
            .filter(|(d, _)| *d == day)
            .map(|(_, row)| row.clone())
            .collect();
        commit(
            lake.root(),
            &format!("market=US/tf=M1/date={day}"),
            of_day,
            et(day, 18, 45),
            false,
        );
    }
    // 08:30 KST Wednesday = 19:30 ET Tuesday: Tuesday is the tails' date.
    let boot = kst("2026-06-10", 8, 30);
    let mut world = World::new([26, 13, 7]);
    world.truth.tick(time(boot)).expect("boot clock");
    let report = world.seed(lake.root(), MarketId::Us, &[APPLE], boot);
    let read: Vec<NaiveDate> = report
        .sessions
        .iter()
        .filter(|session| session.skipped.is_none())
        .map(|session| session.date)
        .collect();
    assert_eq!(read, [date("2026-06-08")]);
    assert_eq!(report.admitted["H1"], 7);
    assert_eq!(report.degraded["H1"], 7);
    // Common truth holds the seeded hour as it is — DEGRADED — and the view
    // never reads it HEALTHY (here also STALE: Tuesday's whole session
    // elapsed since Monday's close, the tails' day the seed may not read).
    let view = world
        .truth
        .view(MarketId::Us, APPLE, 0, boot)
        .expect("view");
    let id = CapabilityId("OHLCV.H1".into());
    assert_eq!(view.facts[&id].quality, Quality::Degraded);
    assert_eq!(view.facts[&id].occurred_at_ns, et("2026-06-08", 16, 0));
    assert_ne!(view.capabilities[&id].quality, Quality::Healthy);
    // At Tuesday's open the same hour is fresh in session time and still
    // only DEGRADED.
    let (quality, observed) =
        world.capability(MarketId::Us, APPLE, "OHLCV.H1", et("2026-06-09", 9, 45));
    assert_eq!(
        (quality, observed),
        (Quality::Degraded, et("2026-06-08", 16, 0))
    );
}

/// A US day of the KIS minute history (`kis_overseas_minute`): 09:30 … 15:59
/// and the 16:00:00 close-minute row (the closing cross, written since
/// 2026-10-05), each with a turnover inside its bar, labelled `quality`;
/// `close_turnover = false` leaves the close row without one.
fn us_history_day(day: &str, quality: &str, close_turnover: bool) -> Vec<BarRow> {
    let open = et(day, 9, 30);
    let received = et(day, 18, 40);
    let mut rows = Vec::new();
    for k in 0..=390_i64 {
        let mut row = minute_row(
            APPLE,
            "US",
            open + k * MINUTE,
            2_000_000 + (k * 37) % 400 * 100,
            if k == 390 { 80_000 } else { 1_000 + k },
            received,
            4,
        );
        row.source_id = "kis_overseas_minute".into();
        row.quality = quality.into();
        if k < 390 || close_turnover {
            row.turnover = Some(row.volume * row.open);
        }
        rows.push(row);
    }
    rows
}

/// The transition of 2026-10-05: a US minute-history row published under the
/// old blanket `DEGRADED` and one published `HEALTHY` under the new rule are
/// read alike — by their values — so Monday (old label) and Tuesday (new
/// label) of the same values seed the same `HEALTHY` hours. The 16:00:00 close
/// minute is read without a refusal, is outside `REGULAR_ONLY` like KR's 15:30
/// row (its volume is in no hour), and the hour running past the close is
/// still cut at 16:00, once.
#[test]
fn old_and_new_us_minute_history_labels_read_alike_and_the_close_minute_is_excluded() {
    let lake = Temp::new();
    let monday = us_history_day("2026-06-08", "DEGRADED", true);
    let tuesday = us_history_day("2026-06-09", "HEALTHY", true);
    for (day, rows) in [("2026-06-08", &monday), ("2026-06-09", &tuesday)] {
        commit(
            lake.root(),
            &format!("market=US/tf=M1/date={day}"),
            rows.clone(),
            et(day, 18, 45),
            false,
        );
    }
    // 08:30 KST Thursday = 19:30 ET Wednesday: Monday and Tuesday are read.
    let boot = kst("2026-06-11", 8, 30);
    let mut world = World::new([52, 26, 14]);
    world.truth.tick(time(boot)).expect("boot clock");
    let report = world.seed(lake.root(), MarketId::Us, &[APPLE], boot);
    assert_eq!(
        (report.dropped, report.lane_refused, report.store_refused),
        (0, 0, 0),
        "{report:?}"
    );
    assert_eq!(report.admitted["H1"], 14);
    assert!(
        report.degraded.values().all(|count| *count == 0),
        "{report:?}"
    );
    let hours = world.lane(APPLE, Timeframe::H1);
    let by_day = |day: &str| -> Vec<([i64; 5], Quality)> {
        hours
            .iter()
            .filter(|(start, ..)| *start >= et(day, 0, 0) && *start < et(day, 23, 59))
            .map(|(_, values, provenance)| (*values, provenance.quality))
            .collect()
    };
    assert_eq!(by_day("2026-06-08"), by_day("2026-06-09"));
    assert!(
        by_day("2026-06-08")
            .iter()
            .all(|(_, quality)| *quality == Quality::Healthy)
    );
    // The last hour, [15:30, 16:30), is cut at the close and holds 15:30 …
    // 15:59 — not the 80,000-share close minute.
    let (start, values, last) = *hours.last().expect("an hour");
    assert_eq!(start, et("2026-06-09", 15, 30));
    assert_eq!(last.occurred_at_ns, et("2026-06-09", 16, 0));
    assert!(last.session_truncated);
    assert_eq!(last.revision, 0);
    let expected: i64 = (360..390).map(|k| 1_000 + k).sum();
    assert_eq!(values[4], expected);
}

/// A `DEGRADED` close minute lends the hour it is excluded from nothing: the
/// derived lane takes the worst quality of the members the session policy
/// admitted (`bars.rs` `DerivedLane::derive`), so the cut hour — whose values
/// the close minute does not change — stays `HEALTHY`, emitted once. Found
/// 2026-10-05 as a re-emission `DEGRADED` at revision 1; the lead's decision:
/// quality comes only from the admitted members.
#[test]
fn a_degraded_close_minute_lends_the_cut_hour_it_is_not_in_nothing() {
    let lake = Temp::new();
    commit(
        lake.root(),
        "market=US/tf=M1/date=2026-06-08",
        us_history_day("2026-06-08", "HEALTHY", false),
        et("2026-06-08", 18, 45),
        false,
    );
    let boot = kst("2026-06-10", 8, 30);
    let mut world = World::new([26, 13, 7]);
    world.truth.tick(time(boot)).expect("boot clock");
    let report = world.seed(lake.root(), MarketId::Us, &[APPLE], boot);
    assert_eq!(
        (report.dropped, report.lane_refused, report.store_refused),
        (0, 0, 0)
    );
    let hours = world.lane(APPLE, Timeframe::H1);
    let (start, values, last) = *hours.last().expect("an hour");
    assert_eq!(start, et("2026-06-08", 15, 30));
    let expected: i64 = (360..390).map(|k| 1_000 + k).sum();
    assert_eq!(values[4], expected, "the close minute is not in the hour");
    assert_eq!(
        (last.quality, last.revision),
        (Quality::Healthy, 0),
        "the excluded close minute's quality does not reach the hour"
    );
    assert!(last.session_truncated);
    assert!(
        hours
            .iter()
            .all(|(_, _, provenance)| provenance.quality == Quality::Healthy)
    );
}

/// The same on KR: a `DEGRADED` 15:30 closing-auction row is outside
/// `REGULAR_ONLY`, so the hour it would fall in — `[15:00, 16:00)`, cut at
/// the 15:30 completion — holds 15:00–15:19 only and stays `HEALTHY`, emitted
/// once.
#[test]
fn a_degraded_kr_closing_auction_row_lends_the_cut_hour_nothing() {
    let lake = Temp::new();
    let day = "2026-06-08";
    let mut rows = kr_day(SAMSUNG, day, 0, 0..0);
    let close = rows.last_mut().expect("the closing-auction row");
    assert_eq!(close.ts_ns, kst(day, 15, 30));
    close.quality = "DEGRADED".to_string();
    commit(
        lake.root(),
        &kr_partition(day),
        rows.clone(),
        kr_commit(day),
        true,
    );
    let boot = kst("2026-06-09", 8, 30);
    let mut world = World::new([26, 13, 7]);
    world.truth.tick(time(boot)).expect("boot clock");
    let report = world.seed(lake.root(), MarketId::Kr, &[SAMSUNG], boot);
    assert_eq!(
        (report.dropped, report.lane_refused, report.store_refused),
        (0, 0, 0)
    );
    let hours = world.lane(SAMSUNG, Timeframe::H1);
    let (start, values, last) = *hours.last().expect("an hour");
    assert_eq!(start, kst(day, 15, 0));
    let hour = kst(day, 15, 0)..kst(day, 15, 30);
    let expected: i64 = rows
        .iter()
        .filter(|row| hour.contains(&row.ts_ns))
        .map(|row| row.volume)
        .sum();
    assert_eq!(
        values[4], expected,
        "the closing-auction row is not in the hour"
    );
    assert_eq!(
        (last.quality, last.revision),
        (Quality::Healthy, 0),
        "the excluded closing-auction row's quality does not reach the hour"
    );
    assert!(last.session_truncated);
    assert!(
        hours
            .iter()
            .all(|(_, _, provenance)| provenance.quality == Quality::Healthy)
    );
}

// ── what is knowable ────────────────────────────────────────────────────────

/// A generation committed after the seed's instant is not read, nor one
/// committed before its session completed; the newest knowable session is.
#[test]
fn only_a_generation_knowable_whole_at_the_instant_is_read() {
    let lake = Temp::new();
    commit(
        lake.root(),
        &kr_partition("2026-06-08"),
        kr_day(SAMSUNG, "2026-06-08", 0, 0..0),
        kr_commit("2026-06-08"),
        true,
    );
    // Tuesday's ingest runs after the seed's instant.
    let boot = kst("2026-06-09", 16, 20);
    commit(
        lake.root(),
        &kr_partition("2026-06-09"),
        kr_day(SAMSUNG, "2026-06-09", 300, 0..0),
        kr_commit("2026-06-09"),
        true,
    );
    let mut world = World::new([26, 13, 7]);
    world
        .truth
        .tick(time(kst("2026-06-10", 0, 30)))
        .expect("clock");
    // Seeding at Wednesday 00:30 reads Tuesday; at Tuesday 16:20 (the boot
    // date itself is never read) it would read Monday — shown on a second
    // world below.
    let report = world.seed(
        lake.root(),
        MarketId::Kr,
        &[SAMSUNG],
        kst("2026-06-10", 0, 30),
    );
    assert_eq!(report.sessions[0].date, date("2026-06-09"));
    assert_eq!(report.sessions[0].skipped, None);
    assert_eq!(
        world
            .lane(SAMSUNG, Timeframe::H1)
            .last()
            .expect("an hour")
            .2
            .occurred_at_ns,
        kst("2026-06-09", 15, 30)
    );

    let mut early = World::new([26, 13, 7]);
    early.truth.tick(time(boot)).expect("clock");
    let report = early.seed(lake.root(), MarketId::Kr, &[SAMSUNG], boot);
    assert_eq!(
        report.sessions[0].date,
        date("2026-06-08"),
        "the boot's own date is never read"
    );
    assert_eq!(
        early
            .lane(SAMSUNG, Timeframe::H1)
            .last()
            .expect("an hour")
            .2
            .occurred_at_ns,
        kst("2026-06-08", 15, 30)
    );

    // Seeding at Wednesday 08:30 while Tuesday's generation was committed
    // only at 09:00 Wednesday: Tuesday is not knowable, Monday is read.
    let later = Temp::new();
    commit(
        later.root(),
        &kr_partition("2026-06-08"),
        kr_day(SAMSUNG, "2026-06-08", 0, 0..0),
        kr_commit("2026-06-08"),
        true,
    );
    commit(
        later.root(),
        &kr_partition("2026-06-09"),
        kr_day(SAMSUNG, "2026-06-09", 300, 0..0),
        kst("2026-06-10", 9, 0),
        true,
    );
    // And a partial day: Friday's generation committed at 15:00, before its
    // close.
    commit(
        later.root(),
        &kr_partition("2026-06-05"),
        kr_day(SAMSUNG, "2026-06-05", 0, 0..0),
        kst("2026-06-05", 15, 0),
        true,
    );
    let boot = kst("2026-06-10", 8, 30);
    let mut world = World::new([52, 26, 14]);
    world.truth.tick(time(boot)).expect("clock");
    let report = world.seed(later.root(), MarketId::Kr, &[SAMSUNG], boot);
    let judged: Vec<(NaiveDate, Option<&'static str>)> = report
        .sessions
        .iter()
        .take(3)
        .map(|session| {
            (
                session.date,
                session.skipped.as_ref().map(SessionSkip::code),
            )
        })
        .collect();
    assert_eq!(
        judged,
        [
            (date("2026-06-09"), Some("NOT_YET_KNOWABLE")),
            (date("2026-06-08"), None),
            (date("2026-06-05"), Some("COMMITTED_BEFORE_CLOSE")),
        ]
    );
    assert!(
        report.short,
        "one usable session of the two the capacity wants"
    );
    for (_, _, provenance) in world.lane(SAMSUNG, Timeframe::M15) {
        assert!(provenance.ingested_at_ns <= boot);
        assert!(provenance.occurred_at_ns <= kst("2026-06-08", 15, 30));
    }
}

/// A day with a minute received after the seed's instant (`bars.v2` row
/// clock) is dropped whole, never read in part.
#[test]
fn a_day_with_a_row_received_after_the_instant_is_dropped_whole() {
    let lake = Temp::new();
    let boot = kst("2026-06-10", 8, 30);
    let mut rows = kr_day(SAMSUNG, "2026-06-09", 0, 0..0);
    rows.extend(kr_day(HYNIX, "2026-06-09", 900, 0..0));
    for row in &mut rows {
        if row.instrument_id == SAMSUNG && row.ts_ns == kst("2026-06-09", 11, 0) {
            row.pit_available_at_ns = boot + MINUTE;
            row.ingested_at_ns = Some(boot + MINUTE);
        }
    }
    commit(
        lake.root(),
        &kr_partition("2026-06-09"),
        rows,
        kr_commit("2026-06-09"),
        false,
    );
    let mut world = World::new([26, 13, 7]);
    world.truth.tick(time(boot)).expect("clock");
    let report = world.seed(lake.root(), MarketId::Kr, &[SAMSUNG, HYNIX], boot);
    assert_eq!(report.dropped, 1);
    assert!(world.lane(SAMSUNG, Timeframe::H1).is_empty());
    assert_eq!(world.lane(HYNIX, Timeframe::H1).len(), 7);
    assert_eq!(
        world.capability(MarketId::Kr, SAMSUNG, "OHLCV.H1", boot).0,
        Quality::Missing,
        "a dropped day leaves the lane as it was"
    );
}

// ── the live tape after a seed ──────────────────────────────────────────────

/// The live tape's first bars after a seed are appended — no revision
/// conflict, no refusal — and become common truth's sample; a seed after the
/// live lanes hold bars leaves them, and common truth's sample, alone.
#[test]
fn the_live_tape_after_a_seed_appends_and_a_later_seed_changes_no_live_bar() {
    let lake = Temp::new();
    two_kr_days(lake.root());
    let boot = kst("2026-06-10", 8, 30);
    let mut world = World::new(TWO_SESSIONS);
    world.truth.tick(time(boot)).expect("clock");
    world.seed(lake.root(), MarketId::Kr, &[SAMSUNG], boot);
    let seeded = world.lane(SAMSUNG, Timeframe::H1);

    // Wednesday's first hour on the live tape.
    let wednesday = kr_day(SAMSUNG, "2026-06-10", 700, 0..0);
    for row in wednesday
        .iter()
        .filter(|row| row.ts_ns < kst("2026-06-10", 10, 0))
    {
        let at = row.ts_ns + MINUTE + NS;
        let mut fact = live(row, at);
        fact.available_at_ns = at;
        world.feed(&[fact], at);
    }
    let after = world.lane(SAMSUNG, Timeframe::H1);
    assert_eq!(
        after.len(),
        seeded.len(),
        "at capacity: the oldest hour went out"
    );
    assert_eq!(after[..after.len() - 1], seeded[1..]);
    let (start, _, first_live) = *after.last().expect("the live hour");
    assert_eq!(start, kst("2026-06-10", 9, 0));
    assert_eq!(first_live.revision, 0);
    assert!(world.bars.revisions().is_empty(), "nothing was revised");
    let now = kst("2026-06-10", 10, 0) + NS;
    assert_eq!(
        world.capability(MarketId::Kr, SAMSUNG, "OHLCV.H1", now),
        (Quality::Healthy, kst("2026-06-10", 10, 0))
    );

    // A second seed now: every seeded hour is older than what the lane holds
    // or already held; nothing changes, and common truth keeps the live hour.
    let lanes_before: Vec<_> = TIMEFRAMES
        .iter()
        .map(|tf| world.lane(SAMSUNG, *tf))
        .collect();
    let report = world.seed(lake.root(), MarketId::Kr, &[SAMSUNG], now);
    assert_eq!(report.admitted_total(), 0);
    assert_eq!(report.truth_queued, 0);
    let lanes_after: Vec<_> = TIMEFRAMES
        .iter()
        .map(|tf| world.lane(SAMSUNG, *tf))
        .collect();
    assert_eq!(lanes_after, lanes_before);
    assert_eq!(
        world.capability(MarketId::Kr, SAMSUNG, "OHLCV.H1", now),
        (Quality::Healthy, kst("2026-06-10", 10, 0))
    );
}

/// A seed behind a lane the journal replay already began fills the older
/// intervals only, and common truth's newer sample is not offered.
#[test]
fn a_seed_behind_live_bars_fills_only_older_intervals() {
    let lake = Temp::new();
    let days = two_kr_days(lake.root());
    // The replay held Tuesday from 13:00 on (the journal's window).
    let mut world = World::lenient(TWO_SESSIONS);
    let tuesday: Vec<BarRow> = days["2026-06-09"]
        .iter()
        .filter(|row| row.instrument_id == SAMSUNG && row.ts_ns >= kst("2026-06-09", 13, 0))
        .cloned()
        .collect();
    live_day(&mut world, &tuesday, "2026-06-09");
    let live_hours = world.lane(SAMSUNG, Timeframe::H1);
    assert_eq!(
        live_hours.len(),
        3,
        "13:00, 14:00 and the 15:00 hour cut at the close"
    );

    let boot = kst("2026-06-10", 8, 30);
    let report = world.seed(lake.root(), MarketId::Kr, &[SAMSUNG], boot);
    assert_eq!(
        report.truth_offered, 0,
        "the lane held bars: common truth is not offered a seed"
    );
    let hours = world.lane(SAMSUNG, Timeframe::H1);
    assert_eq!(hours.len(), 14);
    assert_eq!(
        hours[hours.len() - 3..],
        live_hours[..],
        "the live hours are kept"
    );
    assert_eq!(hours[hours.len() - 4].0, kst("2026-06-09", 12, 0));
    assert!(world.bars.revisions().is_empty());
}

/// DESK-1101 P3-4: a seed on many threads (`seed_intraday_lanes_on`) leaves the store, common
/// truth and the report exactly as on one — over sessions the walk-back skips and reads past (a
/// generation not knowable at the instant: a sixth session is read; the 2026-06-03 ad-hoc closure
/// of the KR calendar is no session at all), a day dropped whole, a quiet quarter, a `DEGRADED`
/// minute and a lane the live tape already began.
#[test]
fn a_seed_on_many_threads_is_the_seed_on_one() {
    let lake = Temp::new();
    let boot = kst("2026-06-10", 8, 30);
    let instruments: Vec<String> = (0..24).map(|n| format!("KRX:{:06}", 100_000 + n)).collect();
    let days = [
        "2026-06-01",
        "2026-06-02",
        "2026-06-04",
        "2026-06-05",
        "2026-06-08",
        "2026-06-09",
    ];
    let mut rows_of: BTreeMap<&str, Vec<BarRow>> = BTreeMap::new();
    for (d, day) in days.iter().enumerate() {
        let mut rows = Vec::new();
        for (n, instrument) in instruments.iter().enumerate() {
            let gap = if n == 5 && *day == "2026-06-05" {
                75..90
            } else {
                0..0
            };
            let mut day_rows = kr_day(instrument, day, (n * 97 + d * 31) as i64, gap);
            for row in &mut day_rows {
                if n == 7 && *day == "2026-06-04" && row.ts_ns == kst(day, 14, 10) {
                    row.quality = "DEGRADED".into();
                }
                if n == 3 && *day == "2026-06-09" && row.ts_ns == kst(day, 11, 0) {
                    row.pit_available_at_ns = boot + MINUTE;
                    row.ingested_at_ns = Some(boot + MINUTE);
                }
            }
            rows.extend(day_rows);
        }
        // Monday's generation is committed only after the seed's instant; Tuesday's carries
        // each row's own receipt (`bars.v2`).
        let committed_at = if *day == "2026-06-08" {
            kst("2026-06-10", 9, 0)
        } else {
            kr_commit(day)
        };
        commit(
            lake.root(),
            &kr_partition(day),
            rows.clone(),
            committed_at,
            *day != "2026-06-09",
        );
        rows_of.insert(*day, rows);
    }
    // Five sessions' worth: M15 26, M30 13, H1 7 a session.
    let capacity = [130, 65, 35];
    let history = IntradayHistory {
        root: lake.root().to_path_buf(),
        market: MarketId::Kr,
        instruments: instruments.iter().cloned().collect(),
    };
    let seeded = |threads: usize| {
        let mut world = World::lenient(capacity);
        // The live tape began the first instrument's Tuesday at 13:00.
        let tuesday: Vec<BarRow> = rows_of["2026-06-09"]
            .iter()
            .filter(|row| {
                row.instrument_id == instruments[0] && row.ts_ns >= kst("2026-06-09", 13, 0)
            })
            .cloned()
            .collect();
        live_day(&mut world, &tuesday, "2026-06-09");
        world.truth.tick(time(boot)).expect("boot clock");
        let report = stock_host::composition::lake_intraday::seed_intraday_lanes_on(
            &mut world.truth,
            &mut world.bars,
            &history,
            time(boot),
            threads,
        )
        .expect("seeded");
        world.drain(boot);
        (world, report)
    };
    let (one, one_report) = seeded(1);
    let sessions: Vec<(NaiveDate, Option<&'static str>)> = one_report
        .sessions
        .iter()
        .map(|session| {
            (
                session.date,
                session.skipped.as_ref().map(SessionSkip::code),
            )
        })
        .collect();
    assert_eq!(
        sessions,
        [
            (date("2026-06-09"), None),
            (date("2026-06-08"), Some("NOT_YET_KNOWABLE")),
            (date("2026-06-05"), None),
            (date("2026-06-04"), None),
            (date("2026-06-02"), None),
            (date("2026-06-01"), None),
        ],
        "the walk-back reads past the session it skips"
    );
    assert!(!one_report.short, "{one_report:?}");
    assert_eq!(one_report.dropped, 1, "{one_report:?}");
    assert!(one_report.behind_held > 0, "{one_report:?}");
    assert!(
        one_report.degraded.values().sum::<usize>() > 0,
        "{one_report:?}"
    );
    for threads in [2, 3, 4, 8] {
        let (many, many_report) = seeded(threads);
        assert_eq!(many_report, one_report, "{threads} threads");
        for instrument in &instruments {
            for timeframe in TIMEFRAMES {
                assert_eq!(
                    many.lane(instrument, timeframe),
                    one.lane(instrument, timeframe),
                    "{threads} threads: {instrument} {timeframe:?}"
                );
            }
            for id in ["OHLCV.H1", "OHLCV.M30", "OHLCV.M15"] {
                assert_eq!(
                    many.capability(MarketId::Kr, instrument, id, boot),
                    one.capability(MarketId::Kr, instrument, id, boot),
                    "{threads} threads: {instrument} {id}"
                );
            }
        }
        assert_eq!(
            many.bars.revisions(),
            one.bars.revisions(),
            "{threads} threads"
        );
    }
}

/// DESK-1101 P3-4 measurement: the seed's seconds on 1 thread and on 8 over a synthetic KR lake
/// of `MEASURE_SEED_INSTRUMENTS` instruments (default 600) × 5 sessions × 381 minutes, the
/// store and the report compared. Never in the ordinary suite.
///
/// ```text
/// cargo test -p stock-host --test lake_intraday -- --ignored measure_seed_threads --nocapture
/// ```
#[test]
#[ignore = "a measurement; see the doc"]
fn measure_seed_threads_over_a_synthetic_lake() {
    let lake = Temp::new();
    let boot = kst("2026-06-10", 8, 30);
    let count: usize = std::env::var("MEASURE_SEED_INSTRUMENTS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(600);
    let instruments: Vec<String> = (0..count)
        .map(|n| format!("KRX:{:06}", 200_000 + n))
        .collect();
    let written = std::time::Instant::now();
    // Five sessions (2026-06-03 is the KR calendar's ad-hoc closure).
    for (d, day) in [
        "2026-06-02",
        "2026-06-04",
        "2026-06-05",
        "2026-06-08",
        "2026-06-09",
    ]
    .iter()
    .enumerate()
    {
        let rows: Vec<BarRow> = instruments
            .iter()
            .enumerate()
            .flat_map(|(n, instrument)| kr_day(instrument, day, (n * 89 + d * 13) as i64, 0..0))
            .collect();
        commit(lake.root(), &kr_partition(day), rows, kr_commit(day), true);
    }
    let written_s = written.elapsed().as_secs_f64();
    let history = IntradayHistory {
        root: lake.root().to_path_buf(),
        market: MarketId::Kr,
        instruments: instruments.iter().cloned().collect(),
    };
    type Lanes = Vec<Vec<(i64, [i64; 5], BarProvenance)>>;
    let mut first: Option<(IntradaySeedReport, Lanes)> = None;
    for threads in [1, 8] {
        let mut world = World::new([130, 65, 35]);
        world.truth.tick(time(boot)).expect("boot clock");
        let started = std::time::Instant::now();
        let report = stock_host::composition::lake_intraday::seed_intraday_lanes_on(
            &mut world.truth,
            &mut world.bars,
            &history,
            time(boot),
            threads,
        )
        .expect("seeded");
        let seeded_s = started.elapsed().as_secs_f64();
        let lanes: Vec<_> = instruments
            .iter()
            .flat_map(|instrument| TIMEFRAMES.map(|timeframe| world.lane(instrument, timeframe)))
            .collect();
        println!(
            "{}",
            json!({
                "threads": threads, "instruments": count, "seed_seconds": seeded_s,
                "lake_write_seconds": written_s, "admitted": report.admitted,
            })
        );
        match &first {
            None => first = Some((report, lanes)),
            Some((one, one_lanes)) => {
                assert_eq!(&report, one);
                assert!(&lanes == one_lanes, "the same store");
            }
        }
    }
}

/// Nothing to seed without declared lanes in the market, and a blank or
/// empty instrument set is refused.
#[test]
fn the_seed_is_checked() {
    let lake = Temp::new();
    let mut world = World::new([26, 13, 7]);
    let refused = seed_intraday_lanes(
        &mut world.truth,
        &mut world.bars,
        &IntradayHistory {
            root: lake.root().to_path_buf(),
            market: MarketId::Kr,
            instruments: BTreeSet::from([" ".to_string()]),
        },
        time(kst("2026-06-10", 8, 30)),
    );
    assert!(refused.is_err());
    // An empty lake: every session looked at is reported, nothing is taken.
    let boot = kst("2026-06-10", 8, 30);
    world.truth.tick(time(boot)).expect("clock");
    let report = world.seed(lake.root(), MarketId::Kr, &[SAMSUNG], boot);
    assert!(report.short);
    assert_eq!(report.admitted_total(), 0);
    assert_eq!(report.without_rows, 1);
    assert!(
        report
            .sessions
            .iter()
            .all(|session| session.skipped == Some(SessionSkip::NotCommitted))
    );
}

// ── measurement over a real lake (read only) ────────────────────────────────

/// Seeds the KR lanes, at production capacities (`M15`/`M30`/`H1` = 1, the S04
/// warmup) and at one session's, for every instrument of the newest KR minute
/// partition before `MEASURE_SEED_AT` (KST `YYYY-MM-DDTHH:MM`, default
/// 2026-10-05T08:30) of a real lake, on this file's weekday calendar (Chuseok
/// 2026 and Hangul Day closed), and prints the report, the seconds the seed
/// and its drain took and how many instruments' `OHLCV.H1` then reads
/// `HEALTHY`. Never in the ordinary suite; it only reads.
///
/// ```text
/// MEASURE_INTRADAY_LAKE=C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical \
/// cargo test -p stock-host --test lake_intraday -- --ignored --nocapture
/// ```
#[test]
#[ignore = "reads a real lake; see the doc"]
fn measure_kr_seed_over_a_real_lake() {
    let root =
        PathBuf::from(std::env::var("MEASURE_INTRADAY_LAKE").expect("MEASURE_INTRADAY_LAKE"));
    let at = std::env::var("MEASURE_SEED_AT").unwrap_or_else(|_| "2026-10-05T08:30".into());
    let (day, clock) = at.split_once('T').expect("YYYY-MM-DDTHH:MM");
    let (hour, minute) = clock.split_once(':').expect("HH:MM");
    let now = kst(
        day,
        hour.parse().expect("hour"),
        minute.parse().expect("minute"),
    );
    let before = format!("date={day}");
    let newest = fs::read_dir(root.join("bars/market=KR/tf=M1"))
        .expect("KR minute partitions")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("date=") && *name < before)
        .max()
        .expect("a partition");
    let committed =
        stock_stream::pipeline::read_committed_bars(&root, &format!("market=KR/tf=M1/{newest}"))
            .expect("read")
            .expect("committed");
    let universe: BTreeSet<String> = committed
        .rows
        .iter()
        .map(|row| row.instrument_id.clone())
        .collect();
    drop(committed);
    for capacity in [[1, 1, 1], [26, 13, 7]] {
        let mut world = World::new(capacity);
        world.truth.tick(time(now)).expect("clock");
        let started = std::time::Instant::now();
        let report = seed_intraday_lanes(
            &mut world.truth,
            &mut world.bars,
            &IntradayHistory {
                root: root.clone(),
                market: MarketId::Kr,
                instruments: universe.clone(),
            },
            time(now),
        )
        .expect("seeded");
        let seeded_s = started.elapsed().as_secs_f64();
        world.drain(now);
        let drained_s = started.elapsed().as_secs_f64() - seeded_s;
        // Each capability's view quality across the universe, by code.
        let mut qualities: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
        for instrument in &universe {
            for id in ["OHLCV.H1", "OHLCV.M30", "OHLCV.M15"] {
                let (quality, _) = world.capability(MarketId::Kr, instrument, id, now);
                *qualities
                    .entry(id)
                    .or_default()
                    .entry(quality.code())
                    .or_default() += 1;
            }
        }
        let mut line = report.to_json(MarketId::Kr);
        line["capacity"] = json!(capacity);
        line["instruments"] = json!(universe.len());
        line["seed_seconds"] = json!(seeded_s);
        line["drain_seconds"] = json!(drained_s);
        line["view_quality"] = json!(qualities);
        println!("{line}");
    }
}

/// SB-47: `M1` declared is a lane where a market's tape is the prints (the US `M1` rolled from
/// `S1` onto `us-m1`) and is the tape itself where the lanes take the minute tape (KR) — the
/// declaration the earlier build refused ("the tape the lanes take"). A declaration no bound
/// market derives is still refused.
#[test]
fn m1_is_a_lane_where_the_prints_are_the_tape() {
    let mut routes = ROUTES.to_vec();
    routes.push(("us-m1", "OHLCV.M1", US_TAPE, 10 * MINUTE));
    let boot = |routes: &[(&str, &str, &str, i64)]| {
        let bytes = serde_json::to_vec(&document_routes(false, routes)).expect("boot bytes");
        BootInputs::load(&bytes, &digest(&bytes)).expect("boot inputs")
    };
    let mut declared = vec![Timeframe::M1];
    declared.extend(TIMEFRAMES);
    let truth = RuntimeComposition::new(boot(&routes), time(base()))
        .expect("composition")
        .with_bar_lanes_by_market(
            &declared,
            SessionPolicy::RegularOnly,
            &[(MarketId::Kr, Timeframe::M1)],
        )
        .expect("M1 derived in the US, the tape in KR");
    assert_eq!(truth.lane_source(MarketId::Kr), Some(Timeframe::M1));
    assert_eq!(truth.lane_source(MarketId::Us), Some(Timeframe::S1));

    let kr_only: Vec<_> = routes
        .iter()
        .copied()
        .filter(|(route, ..)| route.starts_with("kr-"))
        .collect();
    assert!(
        RuntimeComposition::new(boot(&kr_only), time(base()))
            .expect("composition")
            .with_bar_lanes_by_market(
                &declared,
                SessionPolicy::RegularOnly,
                &[(MarketId::Kr, Timeframe::M1)],
            )
            .is_err(),
        "M1 is KR's tape and no bound market derives it"
    );
}
