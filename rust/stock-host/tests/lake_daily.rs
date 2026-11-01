//! Golden: the provider's daily bars from the lake, and the weeks rolled up
//! from them (S-4b WP-C — `composition/lake_daily.rs`,
//! `RuntimeComposition::with_weekly_from_daily`).
//!
//! The fixture partitions are real lake generations, written by the writer
//! the platform commits bars with (`stock_stream::pipeline::LakeWriter`), so
//! what these tests read is committed bytes.
//!
//! What this file proves:
//!
//! * a daily row is a fact of its whole session: it occurred at the session's
//!   completion on the boot calendar (an early close is the early instant),
//!   became knowable when it was received, and was ingested on the clock its
//!   generation recorded — the row's own (`bars.v2`) or the commit's; a
//!   `bars.v1` generation cannot answer for a row clock;
//! * a row the calendar cannot place — a closed day, a day it does not know, a
//!   bar received before its session completed — is refused, never guessed;
//! * a row is the bar of the session its date names: a label off the
//!   calendar's regular open (the KRX board's 10:00 on a delayed-open day) is
//!   read and counted, never a reason to refuse the month;
//! * a week is rolled up from the provider's daily bars and emitted once a
//!   daily bar witnesses it over — the bar of its last trading day, or a later
//!   week's first when the last day printed nothing — never before; a daily
//!   correction revises its week; one older than the lane corrects faults the
//!   weekly route; the week has one source;
//! * a backfill warms the bar store with exactly the knowable days of its
//!   range, the highest knowable revision of each, and the weeks the same lane
//!   rolls up; it refuses a hole in the history rather than read it as quiet.
//!
//! The two production-path runs leave JSON-lines records for review under the
//! cargo target's tmp directory: `wpc/weekly_lane.jsonl` (every week the views
//! carried) and `wpc/daily_backfill.jsonl` (counts and the provenance of every
//! generation read).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{Datelike, NaiveDate};
use serde_json::json;
use stock_data::bar::Bar;
use stock_data::calendar::MarketCalendar;
use stock_data::resample::{SessionPolicy, SessionResampleSpec, resample_sessions};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_domain::time::Clock;
use stock_host::composition::forecast_inputs::{WindowRefusal, benchmark_basis, benchmark_regime};
use stock_host::composition::lake_daily::{
    DailyHistory, DailyLabel, DayStatus, LakeDailyBackfill, LakeDailySource, daily_fact,
    daily_fact_labelled,
};
use stock_host::composition::{
    Admission, BarStore, BarsUnavailable, BootDocument, BootInputs, CalendarInput, CoveredSession,
    IngestClock, KrCalendarInput, MarketSource, RuntimeComposition, RuntimeInput, SourceError,
    TruthView, session_revision,
};
use stock_host::service::Time;
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter};

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const KST: i64 = 9 * HOUR;
/// New York in November 2025: EST, UTC-5.
const EST: i64 = -5 * HOUR;
const KRX: &str = "KRX_DAILY";
const NYSE: &str = "US_DAILY";
const SAMSUNG: &str = "KRX:005930";
const HYNIX: &str = "KRX:000660";
const LG: &str = "KRX:066570";
const APPLE: &str = "XNAS:AAPL";

/// Route, capability and provider of every binding. Daily and weekly bars
/// are published after the close and read days later, so their freshness
/// budget spans a long weekend and more.
const ROUTES: [(&str, &str, &str); 5] = [
    ("kr-bars", "OHLCV.S1", "KIS_WS"),
    ("kr-d1", "OHLCV.D1", KRX),
    ("kr-w1", "OHLCV.W1", KRX),
    ("us-d1", "OHLCV.D1", NYSE),
    ("us-w1", "OHLCV.W1", NYSE),
];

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
    local(day, hour, minute, EST)
}

fn time(unix_ns: i64) -> Time {
    Time {
        unix_ns,
        monotonic_ns: unix_ns - kst("2025-01-02", 0, 0),
    }
}

/// Fixture KR holidays inside the calendar range: 2025-06-03 and 2025-06-06
/// make the week of 2025-06-02 end on a Thursday.
const KR_HOLIDAYS: [&str; 6] = [
    "2025-05-05",
    "2025-05-06",
    "2025-06-03",
    "2025-06-06",
    "2025-08-15",
    "2025-12-25",
];
/// The KR table's range: nothing after its end is known.
const KR_FIRST: &str = "2025-01-02";
const KR_LAST: &str = "2026-06-30";

fn kr_open_days() -> BTreeSet<NaiveDate> {
    let holidays = KR_HOLIDAYS.map(date);
    let mut open = BTreeSet::new();
    let mut day = date(KR_FIRST);
    while day <= date(KR_LAST) {
        if day.weekday().num_days_from_monday() < 5 && !holidays.contains(&day) {
            open.insert(day);
        }
        day = day.succ_opt().expect("next day");
    }
    open
}

// ── boot ────────────────────────────────────────────────────────────────────

fn market_of(route: &str) -> MarketId {
    if route.starts_with("us-") {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

/// The boot document binding `routes`, each served by its own provider.
fn document(routes: &[(&str, &str, &str)]) -> BootDocument {
    document_on(
        routes,
        KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-lake-daily-fixture-v1".into(),
            start: date(KR_FIRST),
            end: date(KR_LAST),
            open_days: kr_open_days(),
        },
    )
}

/// [`document`] on another KR table.
fn document_on(routes: &[(&str, &str, &str)], kr: KrCalendarInput) -> BootDocument {
    let registry_routes: Vec<serde_json::Value> = routes
        .iter()
        .map(|(id, _, provider)| {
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
    for (_, _, provider) in routes {
        budgets.insert((*provider).to_string(), budget.clone());
        rows.insert((*provider).to_string(), row.clone());
    }
    let registry = json!({"route": registry_routes, "budget": budgets});
    let profile = json!({"provider": rows});
    let calendar = CalendarInput {
        kr,
        us_revision: "nyse-lake-daily-fixture-v1".into(),
        us: None,
    };
    let bindings = routes
        .iter()
        .map(|(route, capability, _)| CapabilityBinding {
            route: (*route).into(),
            capability: (*capability).into(),
            market: market_of(route),
            freshness_ns: 30 * DAY,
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

fn boot(doc: &BootDocument) -> BootInputs {
    let bytes = serde_json::to_vec(doc).expect("boot bytes");
    BootInputs::load(&bytes, &digest(&bytes)).expect("boot inputs")
}

fn composition(doc: &BootDocument) -> RuntimeComposition {
    RuntimeComposition::new(boot(doc), time(kst(KR_FIRST, 0, 0))).expect("composition")
}

fn provider(id: &str) -> ProviderId {
    ProviderId::new(id).expect("provider")
}

// ── lake ────────────────────────────────────────────────────────────────────

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-lake-daily-{}-{}",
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

/// The KRX daily row of `instrument` on `day`: labelled at the regular open,
/// received at 16:05 KST, ingested a second later.
fn kr_row(instrument: &str, day: &str, close: i64, volume: i64) -> BarRow {
    let received = kst(day, 16, 5);
    BarRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns: kst(day, 9, 0),
        open: close - 100,
        high: close + 200,
        low: close - 300,
        close,
        price_scale: 0,
        volume,
        turnover: Some(close * volume),
        pit_available_at_ns: received,
        quality: "HEALTHY".to_string(),
        source_id: "krx_openapi".to_string(),
        revision: 0,
        ingested_at_ns: Some(received + NS),
    }
}

/// The US daily row of `instrument` on `day`: labelled at 09:30 ET, received
/// at 16:30 ET.
fn us_row(instrument: &str, day: &str, close: i64, volume: i64) -> BarRow {
    let received = et(day, 16, 30);
    BarRow {
        instrument_id: instrument.to_string(),
        market: "US".to_string(),
        ts_ns: et(day, 9, 30),
        open: close - 10,
        high: close + 20,
        low: close - 30,
        close,
        price_scale: 2,
        volume,
        turnover: None,
        pit_available_at_ns: received,
        quality: "HEALTHY".to_string(),
        source_id: "us_daily".to_string(),
        revision: 0,
        ingested_at_ns: Some(received + NS),
    }
}

fn commit(writer: &mut LakeWriter, partition: &str, rows: Vec<BarRow>) {
    writer
        .commit(&CommitUnit {
            partition: partition.to_string(),
            rows,
            source_revisions: Vec::new(),
        })
        .expect("committed generation");
}

const KR_JUNE: &str = "market=KR/tf=D1/period=2025-06";

/// Every instrument the fixtures write: the universe a source reads the
/// whole generation for.
fn board() -> BTreeSet<String> {
    [SAMSUNG, HYNIX, LG, APPLE, "IDX:KOSPI", "XNAS:SNDL"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// Every fact a source emits up to `upto_ns`.
fn drained(source: &mut LakeDailySource, upto_ns: i64) -> Vec<NormalizedFact> {
    let mut out = Vec::new();
    while let Some(input) = source.next(time(upto_ns)).expect("emitted") {
        match input {
            RuntimeInput::Fact { fact } => out.push(fact),
            other => panic!("a daily source emits facts only, got {other:?}"),
        }
    }
    out
}

fn fixed(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).expect("in contract")
}

// ── a row as a fact ─────────────────────────────────────────────────────────

/// A daily row is a fact of its whole session: completion, receipt, the
/// row's own ingest clock, the row's values — and the replay order is
/// availability, gated on each row's ingest instant.
#[test]
fn a_daily_row_is_a_fact_of_its_whole_session() {
    let lake = Temp::new();
    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let calendar = truth.calendar_handle(MarketId::Kr);
    let mut writer = LakeWriter::new(lake.root(), "fixture-krx");
    let rows = vec![
        kr_row(SAMSUNG, "2025-06-02", 55_000, 1_000),
        kr_row(SAMSUNG, "2025-06-04", 56_000, 2_000),
        kr_row(SAMSUNG, "2025-06-05", 57_000, 3_000),
        kr_row(HYNIX, "2025-06-02", 200_000, 4_000),
    ];
    commit(&mut writer, KR_JUNE, rows.clone());

    let mut source = LakeDailySource::open(
        lake.root(),
        KR_JUNE,
        "kr-d1",
        provider(KRX),
        IngestClock::Row,
        calendar.as_ref(),
        &board(),
    )
    .expect("a v2 daily generation");
    let provenance = source.provenance();
    assert_eq!(provenance.kind, "LAKE_REPLAY");
    assert_eq!(provenance.dataset, "bars");
    assert_eq!(provenance.partition, KR_JUNE);
    assert_eq!(provenance.schema_version, "bars.v2");
    assert_eq!(provenance.ingest_clock, IngestClock::Row);
    assert_eq!(provenance.route, "kr-d1");
    assert_eq!(provenance.rows, 4);
    assert!(provenance.quarantined.is_empty());
    assert_eq!(source.remaining(), 4);

    // Nothing is due before the first row's own ingest instant.
    let first_ingest = kst("2025-06-02", 16, 5) + NS;
    assert!(drained(&mut source, first_ingest - 1).is_empty());
    // At it, both rows of the day are due, in manifest order (HYNIX sorts
    // first); the later days wait for theirs.
    let first_day = drained(&mut source, first_ingest);
    assert_eq!(
        first_day
            .iter()
            .map(|fact| fact.instrument.as_str())
            .collect::<Vec<_>>(),
        [HYNIX, SAMSUNG]
    );
    let rest = drained(&mut source, kst("2025-06-30", 0, 0));
    assert_eq!(rest.len(), 2);
    assert_eq!(source.remaining(), 0);

    let samsung = &first_day[1];
    assert_eq!(samsung.route, "kr-d1");
    assert_eq!(samsung.provider.as_str(), KRX);
    assert_eq!(samsung.market, MarketId::Kr);
    assert_eq!(samsung.occurred_at_ns, kst("2025-06-02", 15, 30));
    assert_eq!(samsung.available_at_ns, kst("2025-06-02", 16, 5));
    assert_eq!(samsung.ingested_at_ns, first_ingest);
    assert_eq!(samsung.revision, 0);
    assert_eq!(samsung.quality, Quality::Healthy);
    assert_eq!(
        samsung.values,
        BTreeMap::from([
            ("open".to_string(), fixed(54_900, 0)),
            ("high".to_string(), fixed(55_200, 0)),
            ("low".to_string(), fixed(54_700, 0)),
            ("close".to_string(), fixed(55_000, 0)),
            ("volume".to_string(), fixed(1_000, 0)),
            ("turnover".to_string(), fixed(55_000_000, 0)),
        ])
    );
    assert!(samsung.codes.is_empty() && samsung.flags.is_empty());
    // The one conversion both readers share.
    assert_eq!(
        &daily_fact(
            &rows[0],
            calendar.as_ref(),
            "kr-d1",
            provider(KRX),
            first_ingest
        )
        .expect("a fact"),
        samsung
    );
    // A later day: Thursday after the Tuesday holiday.
    assert_eq!(rest[1].occurred_at_ns, kst("2025-06-05", 15, 30));
}

/// An early close is the early instant; a holiday holds no daily bar.
#[test]
fn an_early_close_ends_the_day_early_and_a_holiday_holds_no_bar() {
    let lake = Temp::new();
    let truth = composition(&document(&ROUTES));
    let us = truth.calendar_handle(MarketId::Us);
    let mut writer = LakeWriter::new(lake.root(), "fixture-us");
    let partition = "market=US/tf=D1/period=2025-11";
    commit(
        &mut writer,
        partition,
        vec![
            us_row(APPLE, "2025-11-26", 23_000, 100),
            us_row(APPLE, "2025-11-28", 23_500, 50),
        ],
    );
    let mut source = LakeDailySource::open(
        lake.root(),
        partition,
        "us-d1",
        provider(NYSE),
        IngestClock::Row,
        us.as_ref(),
        &board(),
    )
    .expect("a US daily generation");
    let facts = drained(&mut source, et("2025-12-31", 0, 0));
    assert_eq!(facts.len(), 2);
    assert_eq!(facts[0].occurred_at_ns, et("2025-11-26", 16, 0));
    // The day after Thanksgiving closes at 13:00 ET.
    assert_eq!(facts[1].occurred_at_ns, et("2025-11-28", 13, 0));
    // 235.00 USD, at the US price scale.
    assert_eq!(facts[1].values["close"], fixed(2_350_000, 4));
    assert!(
        !facts[1].values.contains_key("turnover"),
        "absent stays absent"
    );

    // Thanksgiving itself, and a KR fixture holiday: no session, no bar.
    for (partition, row, market) in [
        (
            "market=US/tf=D1/period=2025-11",
            us_row(APPLE, "2025-11-27", 23_100, 1),
            MarketId::Us,
        ),
        (
            KR_JUNE,
            kr_row(SAMSUNG, "2025-06-03", 55_500, 1),
            MarketId::Kr,
        ),
    ] {
        let lake = Temp::new();
        let mut writer = LakeWriter::new(lake.root(), "fixture-closed");
        commit(&mut writer, partition, vec![row]);
        let calendar = truth.calendar_handle(market);
        let opened = LakeDailySource::open(
            lake.root(),
            partition,
            "kr-d1",
            provider(KRX),
            IngestClock::Row,
            calendar.as_ref(),
            &board(),
        );
        refused_alone(opened, "not a trading day");
    }
}

/// A generation of one row the conversion refuses (`lake_daily.rs`, "A
/// refused row"): the instrument's session, not the generation's — it opens,
/// emits no fact of the row, names it with why, and states the session
/// `REFUSED`.
fn refused_alone(opened: Result<LakeDailySource, SourceError>, expect: &str) {
    let mut source =
        opened.unwrap_or_else(|error| panic!("{expect}: the generation opens: {error}"));
    let refused = source.refused().to_vec();
    assert_eq!(refused.len(), 1, "{expect}: {refused:?}");
    assert!(refused[0].reason.contains(expect), "{expect}: {refused:?}");
    assert_eq!(
        source
            .coverage()
            .status(&refused[0].instrument, refused[0].session),
        DayStatus::Refused,
        "{expect}"
    );
    assert!(
        drained(&mut source, i64::MAX).is_empty(),
        "{expect}: no fact of it"
    );
}

/// The lake keeps each row at its own smallest exact scale, so one US month
/// holds rows at 2 and at 4; every fact comes out at the US price scale, 4,
/// prices and turnover alike, exactly — and a row finer than it is refused,
/// never rounded. KR rows are whole won, scale 0.
#[test]
fn every_daily_fact_is_at_its_markets_one_price_scale() {
    let truth = composition(&document(&ROUTES));
    let us = truth.calendar_handle(MarketId::Us);
    let partition = "market=US/tf=D1/period=2025-11";
    let open = |root: &Path| {
        LakeDailySource::open(
            root,
            partition,
            "us-d1",
            provider(NYSE),
            IngestClock::Row,
            us.as_ref(),
            &board(),
        )
    };
    // A sub-dollar name at four decimals, with turnover at the same scale.
    let mut penny = us_row("XNAS:SNDL", "2025-11-26", 0, 1_000);
    (penny.open, penny.high, penny.low, penny.close) = (8_100, 8_250, 8_000, 8_125);
    penny.price_scale = 4;
    penny.turnover = Some(8_125_000);
    let mut cents = us_row(APPLE, "2025-11-26", 23_000, 100);
    cents.turnover = Some(2_300_000);

    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.root(), "fixture-us");
    commit(&mut writer, partition, vec![cents, penny]);
    let facts = drained(
        &mut open(lake.root()).expect("mixed scales read"),
        et("2025-12-31", 0, 0),
    );
    let by: BTreeMap<&str, &NormalizedFact> = facts
        .iter()
        .map(|fact| (fact.instrument.as_str(), fact))
        .collect();
    assert!(
        facts.iter().all(|fact| fact
            .values
            .iter()
            .filter(|(name, _)| name.as_str() != "volume")
            .all(|(_, value)| value.scale() == 4)),
        "one scale: {facts:?}"
    );
    // 230.00 → 230.0000, and its turnover 23,000.00 → 23,000.0000.
    assert_eq!(by[APPLE].values["close"], fixed(2_300_000, 4));
    assert_eq!(by[APPLE].values["turnover"], fixed(230_000_000, 4));
    assert_eq!(by[APPLE].values["volume"], fixed(100, 0));
    // Already at four decimals: unchanged.
    assert_eq!(by["XNAS:SNDL"].values["close"], fixed(8_125, 4));
    assert_eq!(by["XNAS:SNDL"].values["turnover"], fixed(8_125_000, 4));

    // Five decimals is finer than the US scale: refused, not rounded.
    let mut finer = us_row(APPLE, "2025-11-28", 0, 10);
    (finer.open, finer.high, finer.low, finer.close) = (812_345, 812_345, 812_345, 812_345);
    finer.price_scale = 5;
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.root(), "fixture-us");
    commit(&mut writer, partition, vec![finer]);
    refused_alone(open(lake.root()), "finer than the US price scale 4");

    // KR: whole won.
    let kr = truth.calendar_handle(MarketId::Kr);
    let fact = daily_fact(
        &kr_row(SAMSUNG, "2025-06-02", 55_000, 1_000),
        kr.as_ref(),
        "kr-d1",
        provider(KRX),
        kst("2025-06-02", 16, 6),
    )
    .expect("a KR fact");
    assert_eq!(fact.values["close"], fixed(55_000, 0));
    // A KR index in points at 2 — a context lane, finer than money and
    // within the lake's finest scale — keeps its own scale.
    let mut index = kr_row("IDX:KOSPI", "2025-06-02", 256_512, 1_000);
    index.price_scale = 2;
    let fact = daily_fact(
        &index,
        kr.as_ref(),
        "kr-d1",
        provider(KRX),
        kst("2025-06-02", 16, 6),
    )
    .expect("an index fact");
    assert_eq!(fact.values["close"], fixed(256_512, 2));
}

/// SB-9 (C0's row quality — `docs/research/2026-10-11-us-yf-extreme-rows.md`
/// §4-4): a daily row `DEGRADED` only for its absent traded value reads
/// `HEALTHY` for its prices and volume
/// (`stock_data::volume_basis::daily_price_quality`). Tiingo's first statement
/// (revision 0) is such a row. A later `tiingo_eod` revision may be a
/// `restate_tiingo_float32 --round-row` restatement, whose `DEGRADED` says its
/// prices are rounded, and keeps it. C0's revision over a migrated provider
/// row — the raw print that corrected the yfinance history on 2026-10-12 — is
/// a first statement of the print, told apart by the source of the bar's
/// previous revision.
///
/// Golden first (a trading-input meaning): before SB-9 the C0 revision read
/// `DEGRADED` like a rounded restatement; it now reads `HEALTHY`, and nothing
/// else moves.
#[test]
fn a_tiingo_revision_reads_by_the_source_of_the_revision_it_follows() {
    let truth = composition(&document(&ROUTES));
    let us = truth.calendar_handle(MarketId::Us);
    let partition = "market=US/tf=D1/period=2025-11";
    let (c0, round, first) = ("XNAS:NUWE", "XNAS:SNDL", APPLE);
    // C0 corrected both migrated sources (2026-10-12: 61,458 rows over yfinance, 1,014 over
    // the stock-migrate chart series).
    let c0_chart = "XNAS:BDRX";
    let universe: BTreeSet<String> = [c0, c0_chart, round, first]
        .into_iter()
        .map(str::to_string)
        .collect();
    let stated = et("2025-11-26", 16, 30);
    let restated = et("2025-12-01", 9, 0);
    let daily = |instrument: &str, source: &str, revision: u32, close: i64, received: i64| {
        let mut row = us_row(instrument, "2025-11-26", close, 1_000);
        row.source_id = source.to_string();
        row.quality = "DEGRADED".to_string();
        row.revision = revision;
        row.pit_available_at_ns = received;
        row.ingested_at_ns = Some(received + NS);
        row
    };
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.root(), "fixture-us");
    commit(
        &mut writer,
        partition,
        vec![
            daily(c0, "yfinance_adjusted_history", 0, 1_050_197, stated),
            daily(c0, "tiingo_eod", 1, 714, restated),
            daily(c0_chart, "kis_us_daily_history", 0, 4_200, stated),
            daily(c0_chart, "tiingo_eod", 1, 4_210, restated),
            daily(round, "tiingo_eod", 0, 8_126, stated),
            daily(round, "tiingo_eod", 1, 8_125, restated),
            daily(first, "tiingo_eod", 0, 23_000, stated),
        ],
    );
    let mut source = LakeDailySource::open(
        lake.root(),
        partition,
        "us-d1",
        provider(NYSE),
        IngestClock::Row,
        us.as_ref(),
        &universe,
    )
    .expect("a daily generation");
    let quality: BTreeMap<(String, u32), Quality> = drained(&mut source, et("2025-12-31", 0, 0))
        .into_iter()
        .map(|fact| ((fact.instrument.clone(), fact.revision), fact.quality))
        .collect();
    let of = |instrument: &str, revision: u32| quality[&(instrument.to_string(), revision)];
    // The migrated row and each first statement: healthy prices and volume.
    assert_eq!(of(c0, 0), Quality::Healthy);
    assert_eq!(of(round, 0), Quality::Healthy);
    assert_eq!(of(first, 0), Quality::Healthy);
    // A rounded restatement keeps its DEGRADED.
    assert_eq!(of(round, 1), Quality::Degraded);
    // The C0 revision over the migrated row is the print's first statement — over either
    // migrated source; the chart series row's DEGRADED is its gap label and absent traded
    // value (SB-32) — healthy prices too.
    assert_eq!(of(c0, 1), Quality::Healthy);
    assert_eq!(of(c0_chart, 0), Quality::Healthy);
    assert_eq!(of(c0_chart, 1), Quality::Healthy);
}

/// A row the calendar cannot place is refused — never guessed — and so is a
/// partition that is not the calendar market's daily partition.
#[test]
fn rows_the_calendar_cannot_place_are_refused_not_guessed() {
    let truth = composition(&document(&ROUTES));
    let kr = truth.calendar_handle(MarketId::Kr);
    let refuse = |partition: &str, row: BarRow, expect: &str| {
        let lake = Temp::new();
        let mut writer = LakeWriter::new(lake.root(), "fixture-refused");
        commit(&mut writer, partition, vec![row]);
        let opened = LakeDailySource::open(
            lake.root(),
            partition,
            "kr-d1",
            provider(KRX),
            IngestClock::Row,
            kr.as_ref(),
            &board(),
        );
        refused_alone(opened, expect);
    };
    // A day past the table's end: the calendar has no verdict.
    refuse(
        "market=KR/tf=D1/period=2026-07",
        kr_row(SAMSUNG, "2026-07-06", 60_000, 1),
        "no verdict",
    );
    // A closed day stays closed whatever the row's label: a 10:00 label on a
    // fixture holiday.
    let mut closed = kr_row(SAMSUNG, "2025-06-03", 55_000, 1);
    closed.ts_ns += HOUR;
    refuse(KR_JUNE, closed, "not a trading day");
    // Received before its session completed.
    let mut early = kr_row(SAMSUNG, "2025-06-02", 55_000, 1);
    early.pit_available_at_ns = kst("2025-06-02", 15, 0);
    early.ingested_at_ns = Some(kst("2025-06-02", 15, 0));
    refuse(KR_JUNE, early, "PIT");
    // A US row filed in a KR partition.
    let mut foreign = us_row(APPLE, "2025-11-26", 23_000, 1);
    foreign.market = "US".to_string();
    refuse(KR_JUNE, foreign, "is a US row");

    // Not a daily partition, another market's, or nothing committed.
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.root(), "fixture-partition");
    commit(
        &mut writer,
        "market=KR/tf=S1/date=2025-06-02/bucket=00",
        vec![kr_row(SAMSUNG, "2025-06-02", 55_000, 1)],
    );
    let open = |partition: &str, calendar: &dyn MarketCalendar| {
        LakeDailySource::open(
            lake.root(),
            partition,
            "kr-d1",
            provider(KRX),
            IngestClock::Row,
            calendar,
            &board(),
        )
    };
    assert!(matches!(
        open("market=KR/tf=S1/date=2025-06-02/bucket=00", kr.as_ref()),
        Err(SourceError::Contract(_))
    ));
    assert!(matches!(
        open(
            "market=US/tf=D1/period=2025-11",
            truth.calendar_handle(MarketId::Kr).as_ref()
        ),
        Err(SourceError::Contract(_))
    ));
    assert!(matches!(
        open("market=KR/tf=D1/period=2025-01", kr.as_ref()),
        Err(SourceError::ProvenanceMissing(_))
    ));
}

/// The ingest clock is the row's own (`bars.v2`) or the generation's commit;
/// a `bars.v1` generation has no row clock to give.
#[test]
fn the_ingest_clock_is_the_rows_own_or_the_generation_commit() {
    let truth = composition(&document(&ROUTES));
    let kr = truth.calendar_handle(MarketId::Kr);
    let rows = vec![
        kr_row(SAMSUNG, "2025-06-02", 55_000, 1_000),
        kr_row(SAMSUNG, "2025-06-04", 56_000, 2_000),
    ];
    let open = |root: &Path, ingest: IngestClock| {
        LakeDailySource::open(
            root,
            KR_JUNE,
            "kr-d1",
            provider(KRX),
            ingest,
            kr.as_ref(),
            &board(),
        )
    };

    let v1 = Temp::new();
    let mut writer = LakeWriter::without_row_ingest_clock(v1.root(), "fixture-v1");
    commit(&mut writer, KR_JUNE, rows.clone());
    // Refused for the generation's version, before any row is read.
    assert!(matches!(
        open(v1.root(), IngestClock::Row),
        Err(SourceError::ProvenanceMissing(reason)) if reason.contains("bars.v1")
    ));
    let mut by_commit = open(v1.root(), IngestClock::GenerationCommit).expect("v1 by commit");
    let provenance = by_commit.provenance();
    assert_eq!(provenance.schema_version, "bars.v1");
    assert_eq!(provenance.ingest_clock, IngestClock::GenerationCommit);
    let committed_at = provenance.committed_at_ns;
    assert!(committed_at > kst("2025-06-04", 16, 5));
    assert!(drained(&mut by_commit, committed_at - 1).is_empty());
    let facts = drained(&mut by_commit, committed_at);
    assert_eq!(facts.len(), 2);
    assert!(facts.iter().all(|fact| fact.ingested_at_ns == committed_at));
    assert_eq!(facts[0].available_at_ns, kst("2025-06-02", 16, 5));

    // A v2 generation answers either question.
    let v2 = Temp::new();
    let mut writer = LakeWriter::new(v2.root(), "fixture-v2");
    commit(&mut writer, KR_JUNE, rows);
    let mut by_row = open(v2.root(), IngestClock::Row).expect("v2 by row");
    let by_row = drained(&mut by_row, i64::MAX);
    assert_eq!(by_row[1].ingested_at_ns, kst("2025-06-04", 16, 5) + NS);
    let mut by_commit = open(v2.root(), IngestClock::GenerationCommit).expect("v2 by commit");
    let committed_at = by_commit.provenance().committed_at_ns;
    assert!(
        drained(&mut by_commit, i64::MAX)
            .iter()
            .all(|fact| fact.ingested_at_ns == committed_at)
    );
}

// ── the weekly lane ─────────────────────────────────────────────────────────

/// Common truth with the weekly lane, and a store on the boot calendars fed
/// every drained view.
struct Weekly {
    truth: RuntimeComposition,
    bars: BarStore,
    views: Vec<TruthView>,
}

impl Weekly {
    fn new() -> Weekly {
        let truth = composition(&document(&ROUTES))
            .with_weekly_from_daily()
            .expect("the weekly lane");
        let bars = store(&truth, true);
        Weekly {
            truth,
            bars,
            views: Vec::new(),
        }
    }

    /// Admits the daily fact of `row` at its ingest instant and drains.
    fn day(&mut self, row: &BarRow) {
        let calendar = self.truth.calendar_handle(MarketId::Kr);
        let ingested = row.ingested_at_ns.expect("a v2 row");
        let fact = daily_fact(row, calendar.as_ref(), "kr-d1", provider(KRX), ingested)
            .expect("a daily fact");
        assert!(matches!(
            self.truth.enqueue(fact, time(ingested)).expect("admitted"),
            Admission::Queued
        ));
        let views = self.truth.drain(time(ingested)).expect("drained");
        for view in &views {
            let _ = self.bars.observe(view);
        }
        self.views.extend(views);
    }

    /// Every distinct weekly fact the views carried, by `(occurred, revision)`.
    fn weeks(&self) -> BTreeMap<(i64, u32), NormalizedFact> {
        let id = CapabilityId("OHLCV.W1".into());
        self.views
            .iter()
            .filter_map(|view| view.facts.get(&id))
            .map(|fact| ((fact.occurred_at_ns, fact.revision), (**fact).clone()))
            .collect()
    }
}

/// A store on both boot calendars; `weeks` = whether it keeps a `W1` lane.
fn store(truth: &RuntimeComposition, weeks: bool) -> BarStore {
    let store = BarStore::from_capabilities(&builtin())
        .with_calendar(truth.calendar_handle(MarketId::Kr))
        .and_then(|store| store.with_calendar(truth.calendar_handle(MarketId::Us)))
        .expect("the boot calendars");
    if weeks {
        store.with_capacity(Timeframe::W1, 64).expect("W1 lane")
    } else {
        store
    }
}

fn bar_of(row: &BarRow) -> Bar {
    let price = |raw: i64| fixed(raw, row.price_scale);
    Bar::with_turnover(
        row.ts_ns,
        price(row.open),
        price(row.high),
        price(row.low),
        price(row.close),
        row.volume,
        row.turnover,
    )
    .expect("a valid bar")
}

/// The weeks `resample_sessions(D1 → W1)` builds offline from `rows`,
/// witnessed at `witness_ns`.
fn offline_weeks(truth: &RuntimeComposition, rows: &[BarRow], witness_ns: i64) -> Vec<Bar> {
    let bars: Vec<Bar> = rows.iter().map(bar_of).collect();
    resample_sessions(
        &bars,
        &SessionResampleSpec {
            source_tf: Timeframe::D1,
            target_tf: Timeframe::W1,
            session_policy: SessionPolicy::RegularOnly,
        },
        truth.calendar_handle(MarketId::Kr).as_ref(),
        witness_ns,
    )
    .expect("resamples")
    .into_bars()
    .into_iter()
    .map(|bar| bar.bar())
    .collect()
}

/// A daily row of `day` corrected: revision 1 at `close`, received at
/// `received_ns`.
fn corrected(day: &str, close: i64, received_ns: i64) -> BarRow {
    let mut row = kr_row(SAMSUNG, day, close, 999);
    row.revision = 1;
    row.pit_available_at_ns = received_ns;
    row.ingested_at_ns = Some(received_ns + NS);
    row
}

/// A week is emitted once a daily bar witnesses it over — its last trading
/// day's, or a later week's first when the last day printed nothing — with
/// the offline aggregate's values and its members' latest clocks, never
/// before; a daily correction revises its week; one older than the lane
/// corrects faults the weekly route and emits nothing.
///
/// The weekly route's first fact is not served (fault-profile hysteresis 2),
/// so the fixture opens with a week whose roll-up only warms the route.
#[test]
fn a_week_is_rolled_up_from_the_provider_daily_bars_once_witnessed() {
    let mut world = Weekly::new();
    let days = [
        // Week of 2025-05-19, Monday to Friday: warms the weekly route.
        ("2025-05-19", 49_000),
        ("2025-05-20", 49_100),
        ("2025-05-21", 49_200),
        ("2025-05-22", 49_300),
        ("2025-05-23", 49_400),
        // Week of 2025-05-26, Monday to Friday.
        ("2025-05-26", 50_000),
        ("2025-05-27", 50_500),
        ("2025-05-28", 51_000),
        ("2025-05-29", 50_800),
        ("2025-05-30", 51_200),
        // Week of 2025-06-02: Tuesday and Friday are holidays — it ends
        // Thursday.
        ("2025-06-02", 51_500),
        ("2025-06-04", 52_000),
        ("2025-06-05", 52_300),
        // Week of 2025-06-09: the instrument prints Monday and Tuesday only.
        ("2025-06-09", 52_100),
        ("2025-06-10", 52_600),
        // The next week's Monday.
        ("2025-06-16", 53_000),
    ];
    let rows: Vec<BarRow> = days
        .iter()
        .enumerate()
        .map(|(k, (day, close))| kr_row(SAMSUNG, day, *close, 1_000 + k as i64))
        .collect();

    let served = |world: &Weekly| {
        world
            .weeks()
            .keys()
            .filter(|(_, revision)| *revision == 0)
            .count()
    };
    for (k, row) in rows[..13].iter().enumerate() {
        world.day(row);
        let expected = match k {
            0..=8 => 0,
            9..=11 => 1,
            _ => 2,
        };
        assert_eq!(served(&world), expected, "after {}", days[k].0);
    }

    // Wednesday 2025-06-04 corrected after its week closed: the week is
    // derived again, as its next revision, with the correction's clocks.
    let correction = corrected("2025-06-04", 60_000, kst("2025-06-07", 10, 0));
    world.day(&correction);
    let revised = world.weeks()[&(kst("2025-06-05", 15, 30), 1)].clone();
    assert_eq!(revised.values["high"], fixed(60_200, 0));
    assert_eq!(revised.available_at_ns, correction.pit_available_at_ns);
    assert_eq!(
        revised.ingested_at_ns,
        correction.ingested_at_ns.expect("v2")
    );

    for (k, row) in rows.iter().enumerate().skip(13) {
        world.day(row);
        let expected = if k < 15 { 2 } else { 3 };
        assert_eq!(served(&world), expected, "after {}", days[k].0);
    }

    let weeks: Vec<NormalizedFact> = world
        .weeks()
        .into_iter()
        .filter(|((_, revision), _)| *revision == 0)
        .map(|(_, fact)| fact)
        .collect();
    let offline = offline_weeks(&world.truth, &rows[5..15], kst("2025-06-13", 15, 30));
    assert_eq!(offline.len(), 3);
    for (fact, (bar, end, witness)) in weeks.iter().zip([
        (offline[0], kst("2025-05-30", 15, 30), &rows[9]),
        (offline[1], kst("2025-06-05", 15, 30), &rows[12]),
        // The week ends at its calendar end, witnessed by the next Monday.
        (offline[2], kst("2025-06-13", 15, 30), &rows[15]),
    ]) {
        assert_eq!(fact.route, "kr-w1");
        assert_eq!(fact.provider.as_str(), KRX);
        assert_eq!(fact.occurred_at_ns, end);
        assert_eq!(fact.available_at_ns, witness.pit_available_at_ns);
        assert_eq!(fact.ingested_at_ns, witness.ingested_at_ns.expect("v2"));
        assert_eq!(fact.values["open"], bar.open());
        assert_eq!(fact.values["high"], bar.high());
        assert_eq!(fact.values["low"], bar.low());
        assert_eq!(fact.values["close"], bar.close());
        assert_eq!(fact.values["volume"], fixed(bar.volume(), 0));
        assert_eq!(
            fact.values["turnover"],
            fixed(bar.turnover().expect("sum"), 0)
        );
    }
    // Every week the views carried — revisions included — left for review.
    let recorded: Vec<serde_json::Value> = world
        .weeks()
        .values()
        .map(|fact| serde_json::to_value(fact).expect("a fact serializes"))
        .collect();
    artifact("weekly_lane", &recorded);
    // The store holds the served weeks, each at its first trading day's open.
    let held = world
        .bars
        .bars(SAMSUNG, Timeframe::W1, 3)
        .expect("three served weeks");
    assert_eq!(
        held.iter().map(Bar::ts_ns).collect::<Vec<_>>(),
        [
            kst("2025-05-26", 9, 0),
            kst("2025-06-02", 9, 0),
            kst("2025-06-09", 9, 0),
        ]
    );

    // A correction of a week the lane no longer corrects: a fault on the
    // weekly route, and no week.
    let before = world.weeks().len();
    world.day(&corrected("2025-05-27", 49_000, kst("2025-06-18", 16, 5)));
    assert_eq!(world.weeks().len(), before);
    let view = world
        .truth
        .view(MarketId::Kr, SAMSUNG, 0, kst("2025-06-18", 16, 6))
        .expect("view");
    assert_ne!(
        view.capabilities[&CapabilityId("OHLCV.W1".into())].quality,
        Quality::Healthy
    );
}

/// A daily bar the weekly lane already took, delivered again older than its
/// correction window — a restated daily feed taken again from its first fact
/// after a restart re-delivers its two pinned months — is a duplicate: no
/// week, no fault, the weekly route stays served (2026-10-03: each such day
/// faulted `PARTIAL_BATCH` and `W1` read `DEGRADED` until the next week). A
/// bar of that age that is not one the lane took — the same revision with
/// other values — is still refused and faults the route.
#[test]
fn a_redelivered_day_older_than_the_correction_window_is_a_duplicate() {
    let mut world = Weekly::new();
    let days = [
        ("2025-05-19", 49_000),
        ("2025-05-20", 49_100),
        ("2025-05-21", 49_200),
        ("2025-05-22", 49_300),
        ("2025-05-23", 49_400),
        ("2025-05-26", 50_000),
        ("2025-05-27", 50_500),
        ("2025-05-28", 51_000),
        ("2025-05-29", 50_800),
        ("2025-05-30", 51_200),
        ("2025-06-02", 51_500),
        ("2025-06-04", 52_000),
        ("2025-06-05", 52_300),
        ("2025-06-09", 52_100),
        ("2025-06-10", 52_600),
        ("2025-06-16", 53_000),
    ];
    let rows: Vec<BarRow> = days
        .iter()
        .enumerate()
        .map(|(k, (day, close))| kr_row(SAMSUNG, day, *close, 1_000 + k as i64))
        .collect();
    for row in &rows {
        world.day(row);
    }
    let w1 = CapabilityId("OHLCV.W1".into());
    let quality_at = |world: &Weekly, at: i64| {
        world
            .truth
            .view(MarketId::Kr, SAMSUNG, 0, at)
            .expect("view")
            .capabilities[&w1]
            .quality
    };
    let served = quality_at(&world, kst("2025-06-16", 17, 0));
    assert_eq!(served, Quality::Healthy);
    let weeks = world.weeks().len();

    // 2025-05-27 (two weeks behind the forming one, outside the correction
    // window) delivered again: the same datum, received again later.
    let mut again = rows[6].clone();
    again.ingested_at_ns = Some(kst("2025-06-16", 17, 0));
    world.day(&again);
    assert_eq!(world.weeks().len(), weeks, "no week");
    assert_eq!(
        quality_at(&world, kst("2025-06-16", 17, 1)),
        Quality::Healthy,
        "a duplicate faults nothing"
    );
    // An older revision of a day the lane took is no correction either.
    let mut corrected_day = rows[14].clone();
    corrected_day.revision = 1;
    corrected_day.close += 100;
    corrected_day.high += 100;
    corrected_day.ingested_at_ns = Some(kst("2025-06-16", 17, 2));
    world.day(&corrected_day);
    let mut stale = rows[14].clone();
    stale.ingested_at_ns = Some(kst("2025-06-16", 17, 3));
    let revised = world.weeks().len();
    world.day(&stale);
    assert_eq!(world.weeks().len(), revised);
    assert_eq!(
        quality_at(&world, kst("2025-06-16", 17, 4)),
        Quality::Healthy
    );

    // Same session, same revision, other values, that old: not a duplicate.
    let mut other = rows[6].clone();
    other.close += 1_000;
    other.high += 1_000;
    other.ingested_at_ns = Some(kst("2025-06-16", 17, 5));
    world.day(&other);
    assert_eq!(world.weeks().len(), revised, "no week");
    assert_ne!(
        quality_at(&world, kst("2025-06-16", 17, 6)),
        Quality::Healthy
    );
}

/// The week has one source: the weekly lane never sits next to a bar lane
/// deriving `D1` or `W1` from `S1`, its route admits the daily provider, and
/// the route takes nothing from outside while the daily route keeps taking
/// the provider's bar.
#[test]
fn the_week_has_one_source() {
    let doc = document(&ROUTES);
    let kr = composition(&doc).calendar_handle(MarketId::Kr);
    let row = kr_row(SAMSUNG, "2025-06-02", 55_000, 1);
    let ingested = row.ingested_at_ns.expect("v2");
    let fact = daily_fact(&row, kr.as_ref(), "kr-d1", provider(KRX), ingested).expect("fact");
    // A daily or weekly bar lane is a second source of the week. One feed
    // serves every bar here, so each declaration alone is sound and only the
    // other one can refuse it.
    let one_feed = document(&[
        ("kr-bars", "OHLCV.S1", "KIS_WS"),
        ("kr-d1", "OHLCV.D1", "KIS_WS"),
        ("kr-w1", "OHLCV.W1", "KIS_WS"),
    ]);
    assert!(composition(&one_feed).with_weekly_from_daily().is_ok());
    for timeframes in [[Timeframe::D1], [Timeframe::W1]] {
        assert!(
            composition(&one_feed)
                .with_bar_lanes(&timeframes, SessionPolicy::RegularOnly)
                .is_ok(),
            "{timeframes:?} alone"
        );
        assert!(
            composition(&one_feed)
                .with_bar_lanes(&timeframes, SessionPolicy::RegularOnly)
                .and_then(RuntimeComposition::with_weekly_from_daily)
                .is_err()
        );
        assert!(
            composition(&one_feed)
                .with_weekly_from_daily()
                .and_then(|rt| rt.with_bar_lanes(&timeframes, SessionPolicy::RegularOnly))
                .is_err()
        );
    }
    // Intraday lanes and the weekly lane are two different sources.
    let intraday = [
        ("kr-m15", "OHLCV.M15", "KIS_WS"),
        ROUTES[0],
        ROUTES[1],
        ROUTES[2],
    ];
    assert!(
        composition(&document(&intraday))
            .with_bar_lanes(&[Timeframe::M15], SessionPolicy::RegularOnly)
            .and_then(RuntimeComposition::with_weekly_from_daily)
            .is_ok()
    );
    // A weekly route of another provider would attribute the week to a feed
    // that never printed it.
    assert!(
        composition(&document(&[ROUTES[1], ("kr-w1", "OHLCV.W1", "OTHER_FEED")]))
            .with_weekly_from_daily()
            .is_err()
    );

    // The weekly route takes weeks derived here only; the daily route still
    // takes the provider's bar.
    let mut lanes = composition(&doc)
        .with_weekly_from_daily()
        .expect("declared");
    let mut outside = fact.clone();
    outside.route = "kr-w1".into();
    assert!(lanes.enqueue(outside, time(ingested)).is_err());
    assert!(matches!(
        lanes
            .enqueue(fact, time(ingested))
            .expect("the provider's daily bar"),
        Admission::Queued
    ));
}

// ── the boot backfill ───────────────────────────────────────────────────────

/// Three months of daily rows for three instruments, one day corrected twice.
fn history_lake() -> (Temp, Vec<BarRow>) {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.root(), "fixture-history");
    let open = kr_open_days();
    let mut all = Vec::new();
    for (month, first, last) in [
        ("2025-04", "2025-04-01", "2025-04-30"),
        ("2025-05", "2025-05-01", "2025-05-31"),
        ("2025-06", "2025-06-01", "2025-06-30"),
    ] {
        let mut rows = Vec::new();
        for (k, day) in open
            .range(date(first)..=date(last))
            .map(|day| day.to_string())
            .enumerate()
        {
            for (instrument, base) in [(SAMSUNG, 50_000), (HYNIX, 200_000), (LG, 80_000)] {
                rows.push(kr_row(
                    instrument,
                    &day,
                    base + 10 * k as i64,
                    1_000 + k as i64,
                ));
            }
        }
        if month == "2025-06" {
            // 2025-06-02 corrected: revision 1 known that evening, revision 2
            // only after the backfill's instant.
            let mut first = kr_row(SAMSUNG, "2025-06-02", 51_111, 7_777);
            first.revision = 1;
            first.pit_available_at_ns = kst("2025-06-02", 18, 0);
            first.ingested_at_ns = Some(kst("2025-06-02", 18, 0) + NS);
            let mut second = kr_row(SAMSUNG, "2025-06-02", 52_222, 8_888);
            second.revision = 2;
            second.pit_available_at_ns = kst("2025-06-20", 18, 0);
            second.ingested_at_ns = Some(kst("2025-06-20", 18, 0) + NS);
            rows.push(first);
            rows.push(second);
        }
        all.extend(rows.iter().cloned());
        commit(
            &mut writer,
            &format!("market=KR/tf=D1/period={month}"),
            rows,
        );
    }
    (lake, all)
}

fn history(root: &Path, from: &str, to: &str) -> DailyHistory {
    DailyHistory {
        root: root.to_path_buf(),
        market: MarketId::Kr,
        route: "kr-d1".to_string(),
        provider: provider(KRX),
        ingest: IngestClock::Row,
        instruments: BTreeSet::from([SAMSUNG.to_string(), HYNIX.to_string()]),
        from: date(from),
        to: date(to),
    }
}

/// A backfill admits exactly the knowable days of its range for its
/// instruments — the highest knowable revision of each — and the weeks the
/// weekly lane rolls up from them; a second one admits nothing new.
#[test]
fn a_backfill_warms_the_store_with_the_knowable_days_and_their_weeks() {
    let (lake, rows) = history_lake();
    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let backfill = LakeDailyBackfill::new(
        &boot(&doc),
        history(lake.root(), "2025-04-15", "2025-06-10"),
    )
    .expect("a backfill");
    let mut bars = store(&truth, true);
    let until = kst("2025-06-09", 20, 0);
    let report = backfill.backfill(&mut bars, until).expect("backfilled");

    let open = kr_open_days();
    let knowable: Vec<NaiveDate> = open
        .range(date("2025-04-15")..=date("2025-06-09"))
        .copied()
        .collect();
    assert_eq!(report.daily, 2 * knowable.len());
    // 2025-06-10 of both instruments, and the revision known only later.
    assert_eq!(report.deferred, 3);
    assert_eq!(
        report
            .partitions
            .iter()
            .map(|provenance| provenance.partition.as_str())
            .collect::<Vec<_>>(),
        [
            "market=KR/tf=D1/period=2025-04",
            "market=KR/tf=D1/period=2025-05",
            "market=KR/tf=D1/period=2025-06",
        ]
    );
    assert!(
        report
            .partitions
            .iter()
            .all(|provenance| provenance.kind == "LAKE_REPLAY" && provenance.generation == 1)
    );

    // The daily lane: every knowable day, 2025-06-02 at its revision 1.
    let mut samsung: Vec<BarRow> = rows
        .iter()
        .filter(|row| row.instrument_id == SAMSUNG)
        .filter(|row| {
            let day = chrono::DateTime::from_timestamp_nanos(row.ts_ns + KST).date_naive();
            knowable.contains(&day)
        })
        .filter(|row| row.revision == 0 || row.revision == 1)
        .filter(|row| !(row.ts_ns == kst("2025-06-02", 9, 0) && row.revision == 0))
        .cloned()
        .collect();
    samsung.sort_by_key(|row| row.ts_ns);
    assert_eq!(samsung.len(), knowable.len());
    let expected: Vec<Bar> = samsung.iter().map(bar_of).collect();
    assert_eq!(
        bars.bars(SAMSUNG, Timeframe::D1, knowable.len()),
        Ok(expected.as_slice())
    );
    assert_eq!(bars.completed_len(SAMSUNG, Timeframe::D1), knowable.len());
    assert_eq!(bars.completed_len(LG, Timeframe::D1), 0, "not requested");

    // The weekly lane: the weeks the daily bars witnessed over — not the one
    // 2025-06-09 opens — exactly as the offline aggregate builds them.
    let weeks = offline_weeks(&truth, &samsung, kst("2025-06-09", 15, 30));
    assert_eq!(report.weekly, 2 * weeks.len());
    assert_eq!(
        bars.bars(SAMSUNG, Timeframe::W1, weeks.len()),
        Ok(weeks.as_slice())
    );
    let latest = bars
        .latest_completed(SAMSUNG, Timeframe::W1)
        .expect("a week");
    assert_eq!(latest.provenance.occurred_at_ns, kst("2025-06-05", 15, 30));
    // What was read and admitted, left for review: the counts, then the
    // provenance of every generation read.
    let mut recorded = vec![json!({
        "until_ns": until,
        "daily": report.daily,
        "weekly": report.weekly,
        "deferred": report.deferred,
    })];
    recorded.extend(
        report
            .partitions
            .iter()
            .map(|provenance| serde_json::to_value(provenance).expect("provenance serializes")),
    );
    artifact("daily_backfill", &recorded);

    // Again at the same instant: nothing new.
    let again = backfill.backfill(&mut bars, until).expect("idempotent");
    assert_eq!((again.daily, again.weekly), (0, 0));
    assert_eq!(again.admitted(), 0);

    // A store that keeps no weekly lane takes the days only.
    let mut days_only = store(&truth, false);
    let report = backfill.backfill(&mut days_only, until).expect("days only");
    assert_eq!((report.daily, report.weekly), (2 * knowable.len(), 0));
}

/// A backfill that decodes only its instruments' rows of each month (the desk's
/// per-symbol reader) admits the same bars as one that decodes every row: the
/// `D1` rule is per instrument and session, so cutting the other instruments
/// out first changes nothing for the kept ones.
#[test]
fn a_backfill_of_its_instruments_rows_only_admits_the_same_bars() {
    let (lake, _) = history_lake();
    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let until = kst("2025-06-09", 20, 0);
    let whole = LakeDailyBackfill::new(
        &boot(&doc),
        history(lake.root(), "2025-04-15", "2025-06-10"),
    )
    .expect("a backfill");
    let mut all_rows = store(&truth, true);
    let whole_report = whole.backfill(&mut all_rows, until).expect("backfilled");
    let only = LakeDailyBackfill::new(
        &boot(&doc),
        history(lake.root(), "2025-04-15", "2025-06-10"),
    )
    .expect("a backfill")
    .reading_only_its_instruments();
    let mut kept_rows = store(&truth, true);
    let only_report = only.backfill(&mut kept_rows, until).expect("backfilled");

    assert_eq!(
        (only_report.daily, only_report.weekly, only_report.deferred),
        (
            whole_report.daily,
            whole_report.weekly,
            whole_report.deferred
        )
    );
    for instrument in [SAMSUNG, HYNIX] {
        for timeframe in [Timeframe::D1, Timeframe::W1] {
            let len = all_rows.completed_len(instrument, timeframe);
            assert!(len > 0, "{instrument} {timeframe:?} warmed");
            assert_eq!(kept_rows.completed_len(instrument, timeframe), len);
            assert_eq!(
                kept_rows.bars(instrument, timeframe, len),
                all_rows.bars(instrument, timeframe, len),
                "{instrument} {timeframe:?}"
            );
        }
    }
    assert_eq!(
        kept_rows.completed_len(LG, Timeframe::D1),
        0,
        "not requested"
    );
}

/// DESK-1101 P3-4: the boot's warmup of KR and US at once (`warm_markets` into an empty store)
/// leaves every lane, its readable window, the corrections and the counts the warmups one after
/// another leave — a corrected revision, a deferred one and a US row the calendar cannot place
/// among them — and refuses with the same refusal when a market's history has a hole.
#[test]
fn the_markets_warmed_at_once_are_the_markets_warmed_one_after_another() {
    use stock_host::composition::lake_daily::warm_markets;
    use stock_host::composition::runner::{DailyBackfill, DailyWarmup};

    const MSFT: &str = "XNAS:MSFT";
    let (lake, _) = history_lake();
    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let us_calendar = truth.calendar_handle(MarketId::Us);
    let mut writer = LakeWriter::new(lake.root(), "fixture-us-history");
    for (month, first, last) in [
        ("2025-04", "2025-04-01", "2025-04-30"),
        ("2025-05", "2025-05-01", "2025-05-31"),
        ("2025-06", "2025-06-01", "2025-06-30"),
    ] {
        let mut rows = Vec::new();
        let mut day = date(first);
        let mut k = 0_i64;
        while day <= date(last) {
            let open =
                stock_data::resample::session_interval(Timeframe::D1, us_calendar.as_ref(), day)
                    .expect("a known day")
                    .is_some();
            // Good Friday: a row the calendar cannot place.
            if open || day == date("2025-04-18") {
                for (instrument, base) in [(APPLE, 19_000), (MSFT, 41_000)] {
                    rows.push(us_row(instrument, &day.to_string(), base + 7 * k, 500 + k));
                }
                k += 1;
            }
            day = day.succ_opt().expect("next day");
        }
        if month == "2025-05" {
            let mut corrected = us_row(APPLE, "2025-05-06", 19_999, 9_999);
            corrected.revision = 1;
            corrected.pit_available_at_ns = et("2025-05-06", 19, 0);
            corrected.ingested_at_ns = Some(et("2025-05-06", 19, 0) + NS);
            rows.push(corrected);
        }
        commit(
            &mut writer,
            &format!("market=US/tf=D1/period={month}"),
            rows,
        );
    }
    let us_history = |from: &str| DailyHistory {
        root: lake.root().to_path_buf(),
        market: MarketId::Us,
        route: "us-d1".to_string(),
        provider: provider(NYSE),
        ingest: IngestClock::Row,
        instruments: BTreeSet::from([APPLE.to_string(), MSFT.to_string()]),
        from: date(from),
        to: date("2025-06-10"),
    };
    let backfills = |us_from: &str| {
        vec![
            LakeDailyBackfill::new(
                &boot(&doc),
                history(lake.root(), "2025-04-15", "2025-06-10"),
            )
            .expect("a KR backfill"),
            LakeDailyBackfill::new(&boot(&doc), us_history(us_from)).expect("a US backfill"),
        ]
    };
    let until = kst("2025-06-10", 20, 0);
    let one_after_another = |us_from: &str| {
        let mut bars = store(&truth, true);
        let mut warmed = DailyWarmup::default();
        for mut backfill in backfills(us_from) {
            let one = backfill.warm(&mut bars, until, until)?;
            warmed.admitted += one.admitted;
            warmed.restated.extend(one.restated);
        }
        Ok::<_, stock_host::service::HostError>((bars, warmed))
    };
    let at_once = |us_from: &str| {
        let mut bars = store(&truth, true);
        let warmed = warm_markets(&mut backfills(us_from), &mut bars, until, until)?;
        Ok::<_, stock_host::service::HostError>((bars, warmed))
    };

    let (one, one_warmed) = one_after_another("2025-04-15").expect("warmed");
    let (both, both_warmed) = at_once("2025-04-15").expect("warmed");
    assert!(one_warmed.admitted > 0);
    assert_eq!(both_warmed, one_warmed);
    for instrument in [SAMSUNG, HYNIX, LG, APPLE, MSFT] {
        for timeframe in [Timeframe::D1, Timeframe::W1] {
            let held = |bars: &BarStore| {
                bars.completed(instrument, timeframe)
                    .map(|held| (*held.bar, held.provenance))
                    .collect::<Vec<_>>()
            };
            assert_eq!(held(&both), held(&one), "{instrument} {timeframe:?}");
            let len = one.completed_len(instrument, timeframe);
            assert_eq!(
                both.bars(instrument, timeframe, len.max(1)),
                one.bars(instrument, timeframe, len.max(1)),
                "{instrument} {timeframe:?} readable"
            );
        }
    }
    assert_eq!(both.revisions(), one.revisions());

    // A US month with no generation: the same refusal either way.
    let one_refused = one_after_another("2025-03-20").expect_err("a hole");
    let both_refused = at_once("2025-03-20").expect_err("a hole");
    assert_eq!(both_refused.to_string(), one_refused.to_string());
}

/// DESK-1101 P3-4: a month's rows walked in stretches, each on a thread of its own
/// (`LakeDailyBackfill::walking_rows_on`), leave the store and the report the walk of the whole
/// month on one thread leaves — a corrected revision and one received after the instant, an
/// instrument outside the history, a row the calendar cannot place, a month cut into more
/// stretches than it has rows — and a row outside its month refuses with the same refusal.
#[test]
fn a_month_walked_in_stretches_is_the_month_walked_at_once() {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.root(), "fixture-stretches");
    let open = kr_open_days();
    for (month, first, last) in [
        ("2025-04", "2025-04-01", "2025-04-30"),
        ("2025-05", "2025-05-01", "2025-05-31"),
        ("2025-06", "2025-06-01", "2025-06-30"),
        ("2025-07", "2025-07-01", "2025-07-31"),
    ] {
        let mut rows = Vec::new();
        for (k, day) in open
            .range(date(first)..=date(last))
            .map(|day| day.to_string())
            .enumerate()
        {
            for (instrument, base) in [(SAMSUNG, 50_000), (HYNIX, 200_000), (LG, 80_000)] {
                rows.push(kr_row(
                    instrument,
                    &day,
                    base + 10 * k as i64,
                    1_000 + k as i64,
                ));
            }
        }
        if month == "2025-06" {
            // 2025-06-02 corrected: revision 1 known that evening, revision 2 only after the
            // backfill's instant.
            let mut known = kr_row(SAMSUNG, "2025-06-02", 51_111, 7_777);
            known.revision = 1;
            known.pit_available_at_ns = kst("2025-06-02", 18, 0);
            known.ingested_at_ns = Some(kst("2025-06-02", 18, 0) + NS);
            let mut later = kr_row(HYNIX, "2025-06-02", 202_222, 8_888);
            later.revision = 1;
            later.pit_available_at_ns = kst("2025-07-30", 18, 0);
            later.ingested_at_ns = Some(kst("2025-07-30", 18, 0) + NS);
            rows.push(known);
            rows.push(later);
        }
        if month == "2025-07" {
            // A Saturday: the calendar closes it, so the row is refused, not read.
            rows.push(kr_row(HYNIX, "2025-07-05", 201_000, 1));
        }
        commit(
            &mut writer,
            &format!("market=KR/tf=D1/period={month}"),
            rows,
        );
    }
    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let until = kst("2025-07-10", 20, 0);
    let warmed = |threads: usize| {
        let backfill = LakeDailyBackfill::new(
            &boot(&doc),
            history(lake.root(), "2025-04-15", "2025-07-31"),
        )
        .expect("a backfill")
        .walking_rows_on(threads);
        let mut bars = store(&truth, true);
        let report = backfill.backfill(&mut bars, until).expect("backfilled");
        (bars, report)
    };
    let (one, one_report) = warmed(1);
    assert!(one_report.daily > 0 && one_report.weekly > 0);
    assert!(one_report.deferred > 0, "the revision received later");
    assert_eq!(one_report.refused.len(), 1, "{:?}", one_report.refused);
    assert!(
        one_report.partitions.iter().all(|provenance| provenance
            .universe
            .as_ref()
            .is_some_and(|scope| scope.outside_rows > 0)),
        "LG's rows are left out"
    );
    for threads in [2, 3, 4, 8, 64] {
        let (many, many_report) = warmed(threads);
        assert_eq!(many_report, one_report, "{threads} threads: the report");
        for instrument in [SAMSUNG, HYNIX, LG] {
            for timeframe in [Timeframe::D1, Timeframe::W1] {
                let held = |bars: &BarStore| {
                    bars.completed(instrument, timeframe)
                        .map(|held| (*held.bar, held.provenance))
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    held(&many),
                    held(&one),
                    "{threads} threads: {instrument} {timeframe:?}"
                );
                let len = one.completed_len(instrument, timeframe);
                assert_eq!(
                    many.bars(instrument, timeframe, len.max(1)),
                    one.bars(instrument, timeframe, len.max(1)),
                    "{threads} threads: {instrument} {timeframe:?} readable"
                );
            }
        }
        assert_eq!(many.revisions(), one.revisions(), "{threads} threads");
    }

    // Rows filed outside their month: the first in the rows' order refuses either way.
    let mut writer = LakeWriter::new(lake.root(), "fixture-stretches-misfiled");
    let mut misfiled: Vec<BarRow> = open
        .range(date("2025-08-01")..=date("2025-08-29"))
        .map(|day| kr_row(SAMSUNG, &day.to_string(), 50_000, 1_000))
        .collect();
    misfiled.insert(7, kr_row(HYNIX, "2025-07-31", 200_000, 1_000));
    misfiled.push(kr_row(SAMSUNG, "2025-09-01", 50_000, 1_000));
    commit(&mut writer, "market=KR/tf=D1/period=2025-08", misfiled);
    let refused = |threads: usize| {
        LakeDailyBackfill::new(
            &boot(&doc),
            history(lake.root(), "2025-07-01", "2025-08-29"),
        )
        .expect("a backfill")
        .walking_rows_on(threads)
        .backfill(&mut store(&truth, true), kst("2025-08-29", 20, 0))
        .expect_err("a row outside its month")
        .to_string()
    };
    let one_refused = refused(1);
    assert!(one_refused.contains("outside its month"), "{one_refused}");
    for threads in [2, 3, 8, 64] {
        assert_eq!(refused(threads), one_refused, "{threads} threads");
    }
}

/// A backfill refuses a hole in its history — a month with no committed
/// generation, or one whose files did not verify — and a malformed request.
#[test]
fn a_backfill_refuses_a_hole_rather_than_read_it_as_quiet() {
    let (lake, _) = history_lake();
    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let inputs = boot(&doc);
    let mut bars = store(&truth, true);
    let missing = LakeDailyBackfill::new(&inputs, history(lake.root(), "2025-03-20", "2025-04-10"))
        .expect("a backfill");
    assert!(matches!(
        missing.backfill(&mut bars, kst("2025-06-30", 0, 0)),
        Err(SourceError::ProvenanceMissing(_))
    ));

    // Damage one data file of the June generation: the replay source and the
    // backfill both refuse it — neither hands common truth or the bar store
    // the rows of a generation that is not whole.
    let june = lake.root().join("bars").join(KR_JUNE);
    let data = files(&june)
        .into_iter()
        .find(|path| path.extension().is_some_and(|ext| ext == "parquet"))
        .expect("a data file");
    let mut bytes = fs::read(&data).expect("data bytes");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xFF;
    fs::write(&data, bytes).expect("damaged");
    let refused = LakeDailySource::open(
        lake.root(),
        KR_JUNE,
        "kr-d1",
        provider(KRX),
        IngestClock::Row,
        truth.calendar_handle(MarketId::Kr).as_ref(),
        &board(),
    );
    assert!(
        matches!(&refused, Err(SourceError::ProvenanceMissing(reason)) if reason.contains("did not verify")),
        "{refused:?}"
    );
    let damaged = LakeDailyBackfill::new(&inputs, history(lake.root(), "2025-06-02", "2025-06-10"))
        .expect("a backfill");
    assert!(matches!(
        damaged.backfill(&mut bars, kst("2025-06-30", 0, 0)),
        Err(SourceError::ProvenanceMissing(_))
    ));
}

// ── the session, not the label ──────────────────────────────────────────────

/// KRX holidays of 2023-10-30..=2024-02-29: Christmas, the year-end closing
/// day, New Year's Day, Seollal (2024-02-09, the substitute 2024-02-12).
const KRX_HOLIDAYS_2324: [&str; 5] = [
    "2023-12-25",
    "2023-12-29",
    "2024-01-01",
    "2024-02-09",
    "2024-02-12",
];
/// The CSAT day of 2023 — the KRX opened at 10:00.
const CSAT_2023: &str = "2023-11-16";
/// The first session of 2024 — the KRX opened at 10:00.
const FIRST_2024: &str = "2024-01-02";
/// The table's first day: the Monday of the window's first week (the weekly
/// lane reads from it).
const TABLE_2324: &str = "2023-10-30";

fn krx_open_days_2324() -> BTreeSet<NaiveDate> {
    let holidays = KRX_HOLIDAYS_2324.map(date);
    let mut open = BTreeSet::new();
    let mut day = date(TABLE_2324);
    while day <= date("2024-02-29") {
        if day.weekday().num_days_from_monday() < 5 && !holidays.contains(&day) {
            open.insert(day);
        }
        day = day.succ_opt().expect("next day");
    }
    open
}

/// The boot document on a KR table of 2023-11..2024-02 that keeps every
/// special session on the standard grid (`export_calendar
/// --kr-standard-grid-through`): 09:00 open, 15:30 completion.
fn document_2324() -> BootDocument {
    document_on(
        &ROUTES,
        KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-standard-grid-2324-fixture".into(),
            start: date(TABLE_2324),
            end: date("2024-02-29"),
            open_days: krx_open_days_2324(),
        },
    )
}

/// A store on `inputs`' calendars (its `D1` lane holds the declared warmup,
/// deeper than the window).
fn store_2324(inputs: &BootInputs) -> BarStore {
    BarStore::from_capabilities(&builtin())
        .with_calendar(inputs.calendar_handle(MarketId::Kr))
        .and_then(|store| store.with_calendar(inputs.calendar_handle(MarketId::Us)))
        .expect("the boot calendars")
}

/// A row of a delayed-open session as the KRX board backfill labels it:
/// 10:00 KST, received at 17:00.
fn board_10(instrument: &str, day: &str, close: i64, volume: i64) -> BarRow {
    let mut row = kr_row(instrument, day, close, volume);
    row.ts_ns = kst(day, 10, 0);
    row.pit_available_at_ns = kst(day, 17, 0);
    row.ingested_at_ns = Some(kst(day, 17, 0) + NS);
    row
}

/// 2023-11..2024-01 of SAMSUNG and HYNIX: the CSAT day labelled 10:00 for
/// both; 2024-01-02 = SAMSUNG's 10:00 board row only, HYNIX's held twice —
/// a 09:00 row known first and a 10:00 row of the same values.
fn delayed_open_lake() -> Temp {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.root(), "fixture-delayed-open");
    let open = krx_open_days_2324();
    for (month, first, last) in [
        ("2023-11", "2023-11-01", "2023-11-30"),
        ("2023-12", "2023-12-01", "2023-12-31"),
        ("2024-01", "2024-01-01", "2024-01-31"),
    ] {
        let mut rows = Vec::new();
        for (k, day) in open
            .range(date(first)..=date(last))
            .map(|day| day.to_string())
            .enumerate()
        {
            for (instrument, base) in [(SAMSUNG, 70_000), (HYNIX, 130_000)] {
                let close = base + 10 * k as i64;
                let volume = 1_000 + k as i64;
                if day == CSAT_2023 || (day == FIRST_2024 && instrument == SAMSUNG) {
                    rows.push(board_10(instrument, &day, close, volume));
                } else if day == FIRST_2024 {
                    let mut migrated = kr_row(instrument, &day, close, volume);
                    migrated.source_id = "kis_daily_history".to_string();
                    rows.push(migrated);
                    rows.push(board_10(instrument, &day, close, volume));
                } else {
                    rows.push(kr_row(instrument, &day, close, volume));
                }
            }
        }
        commit(
            &mut writer,
            &format!("market=KR/tf=D1/period={month}"),
            rows,
        );
    }
    lake
}

/// DAT-6 (lead decision 2026-10-04): a daily row is the bar of the session
/// its date names. A history window spanning a CSAT day and 2024-01-02 —
/// whose board rows are labelled at the exchange's 10:00 open while the boot
/// calendar keeps them on the 09:00 grid — loads whole: every session one
/// bar, completed at the calendar's session end and stored at its regular
/// open, the off-open labels counted and the second label of a session
/// dropped by the one-bar-per-session rule and counted.
#[test]
fn a_window_over_delayed_opens_loads_by_session_date() {
    let lake = delayed_open_lake();
    let doc = document_2324();
    let inputs = boot(&doc);
    let mut bars = store_2324(&inputs)
        .with_capacity(Timeframe::W1, 64)
        .expect("W1 lane");
    let backfill =
        LakeDailyBackfill::new(&inputs, history(lake.root(), "2023-11-01", "2024-01-31"))
            .expect("a backfill");
    let report = backfill
        .backfill(&mut bars, kst("2024-02-01", 0, 0))
        .expect("the 10:00 rows do not refuse their months");

    let sessions = krx_open_days_2324()
        .range(date("2023-11-01")..=date("2024-01-31"))
        .count();
    assert_eq!(report.daily, 2 * sessions, "every session, one bar each");
    assert_eq!(report.deferred, 0);
    assert!(report.weekly > 0);
    // Off the open: both CSAT rows and SAMSUNG's 2024-01-02; HYNIX's 10:00
    // row of 2024-01-02 is not read — the rule kept its 09:00 row.
    assert_eq!(report.off_open.rows, 3);
    assert_eq!(
        report.off_open.by_day,
        BTreeMap::from([(date(CSAT_2023), 2), (date(FIRST_2024), 1)])
    );
    assert!(report.off_open.summary().contains("2023-11-16=2"));
    assert_eq!(report.sessions.split_sessions, 1);
    assert_eq!(report.sessions.agreeing_dropped, 1);
    assert_eq!(report.sessions.rows_dropped, 1);
    assert!(report.sessions.unknown.is_empty());

    // The bar of each delayed-open session: the calendar's session, the
    // row's values.
    let daily: Vec<Bar> = bars
        .completed(SAMSUNG, Timeframe::D1)
        .map(|held| *held.bar)
        .collect();
    assert_eq!(daily.len(), sessions);
    for day in [CSAT_2023, FIRST_2024] {
        let bar = daily
            .iter()
            .find(|bar| bar.ts_ns() == kst(day, 9, 0))
            .unwrap_or_else(|| panic!("{day} held at the calendar's open"));
        let k = krx_open_days_2324()
            .range(date("2023-11-01")..date(day))
            .filter(|d| d.month() == date(day).month())
            .count() as i64;
        assert_eq!(bar.close(), fixed(70_000 + 10 * k, 0), "{day}");
    }
    let first = bars
        .completed(SAMSUNG, Timeframe::D1)
        .into_iter()
        .find(|held| held.bar.ts_ns() == kst(FIRST_2024, 9, 0))
        .expect("2024-01-02");
    assert_eq!(first.provenance.occurred_at_ns, kst(FIRST_2024, 15, 30));
    assert_eq!(first.provenance.available_at_ns, kst(FIRST_2024, 17, 0));

    // The source reads the month the same way, and says so.
    let calendar = inputs.calendar_handle(MarketId::Kr);
    let mut source = LakeDailySource::open(
        lake.root(),
        "market=KR/tf=D1/period=2024-01",
        "kr-d1",
        provider(KRX),
        IngestClock::Row,
        calendar.as_ref(),
        &board(),
    )
    .expect("a month with a 10:00 session");
    assert_eq!(source.off_open_labels().rows, 1);
    assert_eq!(source.sessions().agreeing_dropped, 1);
    let facts = drained(&mut source, kst("2024-02-01", 0, 0));
    let on_first: Vec<&NormalizedFact> = facts
        .iter()
        .filter(|fact| fact.occurred_at_ns == kst(FIRST_2024, 15, 30))
        .collect();
    assert_eq!(on_first.len(), 2, "one fact per instrument and session");

    // The one conversion: the label is reported, not judged.
    let (fact, label) = daily_fact_labelled(
        &board_10(SAMSUNG, FIRST_2024, 70_000, 1),
        calendar.as_ref(),
        "kr-d1",
        provider(KRX),
        kst(FIRST_2024, 17, 1),
    )
    .expect("a fact");
    assert_eq!(
        label,
        DailyLabel::OffOpen {
            open_ns: kst(FIRST_2024, 9, 0)
        }
    );
    assert_eq!(fact.occurred_at_ns, kst(FIRST_2024, 15, 30));
    let (_, label) = daily_fact_labelled(
        &kr_row(SAMSUNG, "2024-01-03", 70_000, 1),
        calendar.as_ref(),
        "kr-d1",
        provider(KRX),
        kst("2024-01-03", 16, 6),
    )
    .expect("a fact");
    assert_eq!(label, DailyLabel::AtOpen);
}

/// The session date decides — so a date that is no session is still
/// refused whatever its label, and the PIT boundary is the row's: a
/// delayed-open row not yet received at the backfill's instant is deferred,
/// and one received before its session completed on the calendar is refused.
#[test]
fn a_label_off_the_open_does_not_move_the_session_or_its_pit_boundary() {
    let doc = document_2324();
    let inputs = boot(&doc);
    let calendar = inputs.calendar_handle(MarketId::Kr);
    let january = "market=KR/tf=D1/period=2024-01";
    let refuse = |row: BarRow, expect: &str| {
        let lake = Temp::new();
        let mut writer = LakeWriter::new(lake.root(), "fixture-off-open-refused");
        commit(&mut writer, january, vec![row]);
        let opened = LakeDailySource::open(
            lake.root(),
            january,
            "kr-d1",
            provider(KRX),
            IngestClock::Row,
            calendar.as_ref(),
            &board(),
        );
        refused_alone(opened, expect);
    };
    // New Year's Day at 10:00, and a Saturday at 10:00: no session.
    refuse(
        board_10(SAMSUNG, "2024-01-01", 70_000, 1),
        "not a trading day",
    );
    refuse(
        board_10(SAMSUNG, "2024-01-06", 70_000, 1),
        "not a trading day",
    );
    // A 10:00 row received at 14:00 — before the calendar's 15:30 completion.
    let mut early = board_10(SAMSUNG, FIRST_2024, 70_000, 1);
    early.pit_available_at_ns = kst(FIRST_2024, 14, 0);
    early.ingested_at_ns = Some(kst(FIRST_2024, 14, 0));
    refuse(early, "PIT");

    // The backfill at 16:00 on 2024-01-02: the 10:00 rows (received 17:00)
    // are not yet knowable — deferred, not admitted, still counted as read.
    let lake = delayed_open_lake();
    let mut bars = store_2324(&inputs);
    let backfill =
        LakeDailyBackfill::new(&inputs, history(lake.root(), "2023-11-01", "2024-01-31"))
            .expect("a backfill");
    let until = kst(FIRST_2024, 16, 0);
    let report = backfill.backfill(&mut bars, until).expect("backfilled");
    // Every row of 2024-01-02 and after: the rows of the later sessions, and
    // SAMSUNG's 10:00 row and HYNIX's kept 09:00 row of 2024-01-02 — HYNIX's
    // 09:00 row (received 16:05) is knowable only after 16:00 too.
    let later = krx_open_days_2324()
        .range(date(FIRST_2024)..=date("2024-01-31"))
        .count();
    assert_eq!(report.deferred, 2 * later);
    let latest = bars
        .latest_completed(SAMSUNG, Timeframe::D1)
        .expect("a held day");
    assert_eq!(latest.provenance.occurred_at_ns, kst("2023-12-28", 15, 30));
    assert_eq!(report.off_open.by_day.get(&date(FIRST_2024)), Some(&1));
    // At 17:00:01 the 10:00 row is due; HYNIX's 09:00 row (16:05:01) too.
    let mut bars = store_2324(&inputs);
    let report = backfill
        .backfill(&mut bars, kst(FIRST_2024, 17, 0) + NS)
        .expect("backfilled");
    assert_eq!(report.deferred, 2 * (later - 1));
    let latest = bars
        .latest_completed(SAMSUNG, Timeframe::D1)
        .expect("a held day");
    assert_eq!(latest.provenance.occurred_at_ns, kst(FIRST_2024, 15, 30));
}

// ── coverage: traded, no trade, missing, uncovered ──────────────────────────

/// Commits `rows` with `lineage` as the generation's own statements.
fn commit_stating(writer: &mut LakeWriter, partition: &str, rows: Vec<BarRow>, lineage: &[&str]) {
    writer
        .commit(&CommitUnit {
            partition: partition.to_string(),
            rows,
            source_revisions: lineage.iter().map(|entry| (*entry).to_string()).collect(),
        })
        .expect("committed generation");
}

/// A daily generation says what became of every session it collected — a
/// row, no trade, not received — and a session it did not collect is
/// uncovered; the precedence is row, then `NO_TRADE`, then `MISSING`. The
/// sessions stated `NO_TRADE` without a row are what the source hands common
/// truth, at the generation's commit instant; a backfill reports the same
/// statuses for its range. A migrated generation states nothing: rows are
/// rows.
#[test]
fn a_daily_generation_states_what_became_of_each_session() {
    let lake = Temp::new();
    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let kr = truth.calendar_handle(MarketId::Kr);
    let mut writer = LakeWriter::new(lake.root(), "fixture-krx");
    commit_stating(
        &mut writer,
        KR_JUNE,
        vec![
            kr_row(SAMSUNG, "2025-06-02", 55_000, 1_000),
            kr_row(SAMSUNG, "2025-06-04", 56_000, 2_000),
            kr_row(HYNIX, "2025-06-02", 200_000, 4_000),
        ],
        &[
            "coverage:D1:2025-06-02:krx_openapi:ALL",
            "coverage:D1:2025-06-04:krx_openapi:ALL",
            "coverage:D1:2025-06-05:kis_kr:LISTED:3:0123456789abcdef",
            // A row wins over a statement.
            "bar-status:D1:2025-06-02:NO_TRADE:KRX:005930",
            "bar-status:D1:2025-06-04:NO_TRADE:KRX:000660",
            // NO_TRADE wins over MISSING.
            "bar-status:D1:2025-06-05:MISSING:KRX:005930",
            "bar-status:D1:2025-06-05:NO_TRADE:KRX:005930",
            "bar-status:D1:2025-06-05:MISSING:KRX:066570",
            "id-scheme:raw",
        ],
    );
    let source = LakeDailySource::open(
        lake.root(),
        KR_JUNE,
        "kr-d1",
        provider(KRX),
        IngestClock::Row,
        kr.as_ref(),
        &board(),
    )
    .expect("a stated generation");
    let coverage = source.coverage();
    for (instrument, day, status) in [
        (SAMSUNG, "2025-06-02", DayStatus::Traded),
        (SAMSUNG, "2025-06-04", DayStatus::Traded),
        (SAMSUNG, "2025-06-05", DayStatus::NoTrade),
        (HYNIX, "2025-06-04", DayStatus::NoTrade),
        // Collected, and neither a row nor a statement for it.
        (HYNIX, "2025-06-05", DayStatus::Missing),
        (LG, "2025-06-04", DayStatus::Missing),
        (LG, "2025-06-05", DayStatus::Missing),
        // Nobody collected the session.
        (SAMSUNG, "2025-06-09", DayStatus::Uncovered),
    ] {
        assert_eq!(
            coverage.status(instrument, date(day)),
            status,
            "{instrument} {day}"
        );
    }
    assert_eq!(
        coverage.sources(date("2025-06-05")),
        [("kis_kr", "LISTED:3:0123456789abcdef")]
    );
    assert_eq!(coverage.latest_covered(SAMSUNG), Some(date("2025-06-05")));
    assert_eq!(coverage.latest_covered(HYNIX), Some(date("2025-06-04")));
    assert_eq!(coverage.latest_covered(LG), None, "MISSING is not covered");

    let committed_at = source.provenance().committed_at_ns;
    assert_eq!(
        source.covered_sessions(),
        [
            CoveredSession {
                instrument: HYNIX.to_string(),
                occurred_at_ns: kst("2025-06-04", 15, 30),
                available_at_ns: committed_at,
                ingested_at_ns: committed_at,
            },
            CoveredSession {
                instrument: SAMSUNG.to_string(),
                occurred_at_ns: kst("2025-06-05", 15, 30),
                available_at_ns: committed_at,
                ingested_at_ns: committed_at,
            },
        ],
        "NO_TRADE without a row only"
    );

    // The backfill reports the same statuses for its range, once they are
    // knowable (the lineage's instant is the commit).
    let inputs = boot(&doc);
    let backfill =
        LakeDailyBackfill::new(&inputs, history(lake.root(), "2025-06-02", "2025-06-05"))
            .expect("a backfill");
    let mut bars = store(&truth, false);
    let report = backfill
        .backfill(&mut bars, committed_at)
        .expect("backfilled");
    assert_eq!(
        report.coverage.status(HYNIX, date("2025-06-04")),
        DayStatus::NoTrade
    );
    assert_eq!(
        report.coverage.status(SAMSUNG, date("2025-06-04")),
        DayStatus::Traded
    );
    assert_eq!(
        report.coverage.status(LG, date("2025-06-05")),
        DayStatus::Missing
    );
    let mut earlier = store(&truth, false);
    let before = backfill
        .backfill(&mut earlier, committed_at - 1)
        .expect("backfilled");
    assert_eq!(
        before.coverage.status(HYNIX, date("2025-06-04")),
        DayStatus::Uncovered,
        "a statement is not knowable before its commit"
    );

    // A migrated generation: rows are rows, every other session uncovered.
    let migrated = Temp::new();
    let mut writer = LakeWriter::without_row_ingest_clock(migrated.root(), "fixture-v1");
    commit(
        &mut writer,
        KR_JUNE,
        vec![kr_row(SAMSUNG, "2025-06-02", 55_000, 1_000)],
    );
    let source = LakeDailySource::open(
        migrated.root(),
        KR_JUNE,
        "kr-d1",
        provider(KRX),
        IngestClock::GenerationCommit,
        kr.as_ref(),
        &board(),
    )
    .expect("a migrated generation");
    assert_eq!(
        source.coverage().status(SAMSUNG, date("2025-06-02")),
        DayStatus::Traded
    );
    assert_eq!(
        source.coverage().status(SAMSUNG, date("2025-06-04")),
        DayStatus::Uncovered
    );
    assert!(source.covered_sessions().is_empty());
}

/// A generation is read for a universe (`lake_daily.rs`, "The universe"): the
/// month's partition also holds instruments the deployment does not trade —
/// rows of one, statements of another. The source and the backfill read of it
/// exactly what they read of the same generation without them — the facts,
/// the coverage, the sessions handed to common truth, the bars and weeks
/// admitted — and the provenance counts what was left out, zero as zero.
#[test]
fn a_generation_is_read_for_its_universe_and_what_it_left_out_is_counted() {
    const LEFT: &str = "KRX:035420";
    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let kr = truth.calendar_handle(MarketId::Kr);
    let universe: BTreeSet<String> = [SAMSUNG, HYNIX].into_iter().map(str::to_string).collect();
    let rows = vec![
        kr_row(SAMSUNG, "2025-06-02", 55_000, 1_000),
        kr_row(SAMSUNG, "2025-06-04", 56_000, 2_000),
        kr_row(HYNIX, "2025-06-02", 200_000, 4_000),
    ];
    let lineage = [
        "coverage:D1:2025-06-02:krx_openapi:ALL",
        "coverage:D1:2025-06-04:krx_openapi:ALL",
        "coverage:D1:2025-06-05:kis_kr:LISTED:3:0123456789abcdef",
        "bar-status:D1:2025-06-04:NO_TRADE:KRX:000660",
        "bar-status:D1:2025-06-05:NO_TRADE:KRX:005930",
    ];
    // LG traded every session; LEFT did not trade on 06-02 and was not
    // received on 06-05 — had they been read, LG's rows would be facts and
    // LEFT's NO_TRADE a covered session.
    let outside_rows = vec![
        kr_row(LG, "2025-06-02", 80_000, 500),
        kr_row(LG, "2025-06-04", 81_000, 600),
        kr_row(LG, "2025-06-05", 82_000, 700),
    ];
    let outside_statements = [
        "bar-status:D1:2025-06-02:NO_TRADE:KRX:035420",
        "bar-status:D1:2025-06-05:MISSING:KRX:035420",
    ];
    let clean = Temp::new();
    commit_stating(
        &mut LakeWriter::new(clean.root(), "fixture-krx"),
        KR_JUNE,
        rows.clone(),
        &lineage,
    );
    let mixed = Temp::new();
    let mut mixed_rows = outside_rows.clone();
    mixed_rows.extend(rows);
    let mut mixed_lineage = outside_statements.to_vec();
    mixed_lineage.extend(lineage);
    commit_stating(
        &mut LakeWriter::new(mixed.root(), "fixture-krx"),
        KR_JUNE,
        mixed_rows,
        &mixed_lineage,
    );
    let open = |root: &Path| {
        LakeDailySource::open(
            root,
            KR_JUNE,
            "kr-d1",
            provider(KRX),
            IngestClock::Row,
            kr.as_ref(),
            &universe,
        )
        .expect("a stated generation")
    };
    let mut read_clean = open(clean.root());
    let mut read_mixed = open(mixed.root());

    assert_eq!(read_mixed.coverage(), read_clean.coverage());
    assert_eq!(
        read_mixed.coverage().status(LEFT, date("2025-06-02")),
        DayStatus::Missing,
        "a statement about an instrument outside the universe is not read"
    );
    // Each generation states its sessions at its own commit instant.
    let sessions = |source: &LakeDailySource| -> Vec<(String, i64)> {
        let committed_at = source.provenance().committed_at_ns;
        source
            .covered_sessions()
            .iter()
            .map(|session| {
                assert_eq!(session.available_at_ns, committed_at);
                (session.instrument.clone(), session.occurred_at_ns)
            })
            .collect()
    };
    assert_eq!(sessions(&read_mixed), sessions(&read_clean));
    assert_eq!(
        sessions(&read_mixed),
        [
            (HYNIX.to_string(), kst("2025-06-04", 15, 30)),
            (SAMSUNG.to_string(), kst("2025-06-05", 15, 30)),
        ]
    );

    let (clean_provenance, mixed_provenance) = (read_clean.provenance(), read_mixed.provenance());
    assert_eq!((clean_provenance.rows, mixed_provenance.rows), (3, 3));
    let clean_scope = clean_provenance.universe.expect("a universe");
    let mixed_scope = mixed_provenance.universe.expect("a universe");
    assert_eq!(clean_scope.universe_sha256, mixed_scope.universe_sha256);
    assert_eq!(
        (
            clean_scope.instruments,
            clean_scope.outside_rows,
            clean_scope.outside_statements,
            clean_scope.outside_instruments
        ),
        (2, 0, 0, 0)
    );
    assert_eq!(
        (
            mixed_scope.instruments,
            mixed_scope.outside_rows,
            mixed_scope.outside_statements,
            mixed_scope.outside_instruments
        ),
        (2, outside_rows.len(), outside_statements.len(), 2)
    );
    let far = kst("2030-01-01", 0, 0);
    assert_eq!(drained(&mut read_mixed, far), drained(&mut read_clean, far));

    // The backfill of the same universe, knowable once both were committed.
    let inputs = boot(&doc);
    let until = clean_provenance
        .committed_at_ns
        .max(mixed_provenance.committed_at_ns);
    let backfill = |root: &Path| {
        let backfill = LakeDailyBackfill::new(&inputs, history(root, "2025-06-02", "2025-06-30"))
            .expect("a backfill");
        let mut bars = store(&truth, true);
        let report = backfill.backfill(&mut bars, until).expect("backfilled");
        let mut held = Vec::new();
        for instrument in [SAMSUNG, HYNIX, LG] {
            for timeframe in [Timeframe::D1, Timeframe::W1] {
                let len = bars.completed_len(instrument, timeframe);
                held.push((
                    instrument,
                    timeframe,
                    len,
                    bars.bars(instrument, timeframe, len.max(1))
                        .map(<[Bar]>::to_vec)
                        .ok(),
                ));
            }
        }
        (report, held)
    };
    let (clean_report, clean_bars) = backfill(clean.root());
    let (mixed_report, mixed_bars) = backfill(mixed.root());
    assert_eq!(mixed_bars, clean_bars);
    assert_eq!(
        (
            mixed_report.daily,
            mixed_report.weekly,
            mixed_report.deferred
        ),
        (
            clean_report.daily,
            clean_report.weekly,
            clean_report.deferred
        )
    );
    assert_eq!(mixed_report.coverage, clean_report.coverage);
    let [partition] = mixed_report.partitions.as_slice() else {
        panic!("one month read")
    };
    let scope = partition.universe.as_ref().expect("a universe");
    assert_eq!(
        (
            partition.rows,
            scope.outside_rows,
            scope.outside_statements,
            scope.outside_instruments
        ),
        (3, 3, 2, 2)
    );

    // A universe is stated: none, or a blank id, is refused.
    for refused in [BTreeSet::new(), BTreeSet::from([" ".to_string()])] {
        assert!(matches!(
            LakeDailySource::open(
                clean.root(),
                KR_JUNE,
                "kr-d1",
                provider(KRX),
                IngestClock::Row,
                kr.as_ref(),
                &refused,
            ),
            Err(SourceError::Contract(_))
        ));
    }
}

/// A coverage or bar-status entry that does not parse is an error, never
/// skipped: a statement the reader cannot read is not a statement of nothing.
#[test]
fn a_malformed_statement_refuses_the_generation() {
    let truth = composition(&document(&ROUTES));
    let kr = truth.calendar_handle(MarketId::Kr);
    for entry in [
        "coverage:D1:2025-06-02:krx_openapi",
        "coverage:D1:2025-06-02::ALL",
        "coverage:D1:2025-06-02:krx_openapi:SOME",
        "coverage:D1:2025-06-02:krx_openapi:LISTED:3:0123456789ABCDEF",
        "coverage:D1:2025-6-02:krx_openapi:ALL",
        "coverage:M1:2025-06-02:krx_openapi:ALL",
        // Another month than the partition's.
        "coverage:D1:2025-07-01:krx_openapi:ALL",
        // A holiday on the boot calendar.
        "coverage:D1:2025-06-03:krx_openapi:ALL",
        "bar-status:D1:2025-06-04:HALTED:KRX:000660",
        "bar-status:D1:2025-06-04:NO_TRADE:",
    ] {
        let lake = Temp::new();
        let mut writer = LakeWriter::new(lake.root(), "fixture-krx");
        commit_stating(
            &mut writer,
            KR_JUNE,
            vec![kr_row(SAMSUNG, "2025-06-02", 55_000, 1_000)],
            &[entry],
        );
        let refused = LakeDailySource::open(
            lake.root(),
            KR_JUNE,
            "kr-d1",
            provider(KRX),
            IngestClock::Row,
            kr.as_ref(),
            &board(),
        );
        assert!(
            matches!(&refused, Err(SourceError::Contract(reason)) if reason.contains(entry)),
            "{entry}: {refused:?}"
        );
    }
}

/// A session a source covered without a trade ages the daily capability as a
/// bar of it would have — from the decision instant the statement was
/// received on; a session not covered (never collected, or collected and not
/// received) leaves the capability to age from its last bar, and it goes
/// `STALE` on its own budget.
#[test]
fn a_session_without_a_trade_keeps_the_daily_capability_current_and_a_missing_one_does_not() {
    const HOUR_NS: i64 = 3_600 * NS;
    let mut doc = document(&ROUTES);
    // Seven hours of regular-session time: one full session and a half hour.
    for binding in &mut doc.runtime.bindings {
        if binding.route == "kr-d1" {
            binding.freshness_ns = 7 * HOUR_NS;
        }
    }
    let calendar = composition(&doc).calendar_handle(MarketId::Kr);
    // Two sessions of bars, so the route has the successes it needs to serve.
    let facts: Vec<NormalizedFact> = ["2025-05-30", "2025-06-02"]
        .into_iter()
        .map(|day| {
            daily_fact(
                &kr_row(SAMSUNG, day, 55_000, 1_000),
                calendar.as_ref(),
                "kr-d1",
                provider(KRX),
                kst(day, 16, 6),
            )
            .expect("a daily fact")
        })
        .collect();
    let capability = CapabilityId("OHLCV.D1".to_string());
    let judged = |cover: &[CoveredSession], at: i64| {
        let mut truth = composition(&doc);
        for fact in &facts {
            let at = time(fact.ingested_at_ns + NS);
            truth
                .apply(RuntimeInput::Fact { fact: fact.clone() }, at)
                .expect("applied");
            truth.drain(at).expect("drained");
        }
        truth.cover("kr-d1", cover).expect("covered");
        let view = truth.view(MarketId::Kr, SAMSUNG, 1, at).expect("a view");
        let state = view.capabilities[&capability].clone();
        (state.quality, state.observed_at_ns)
    };
    let no_trade = |ingested: i64| CoveredSession {
        instrument: SAMSUNG.to_string(),
        occurred_at_ns: kst("2025-06-04", 15, 30),
        available_at_ns: ingested,
        ingested_at_ns: ingested,
    };
    let noon = kst("2025-06-05", 12, 0);

    // The last bar is of 06-02: by noon of 06-05 a full session (06-04) and
    // three hours have passed.
    assert_eq!(
        judged(&[], noon),
        (Quality::Stale, kst("2025-06-02", 15, 30)),
        "missing or uncovered: the last bar ages"
    );
    // 06-04 was collected and SAMSUNG did not trade: three hours old.
    assert_eq!(
        judged(&[no_trade(kst("2025-06-04", 17, 0))], noon),
        (Quality::Healthy, kst("2025-06-04", 15, 30))
    );
    // A statement received after the decision instant is not there yet.
    assert_eq!(
        judged(&[no_trade(noon + NS)], noon).0,
        Quality::Stale,
        "not before it was received"
    );

    // Refused: a route the boot binds nothing to, and a statement out of PIT
    // order.
    let mut truth = composition(&doc);
    assert!(truth.cover("kr-nothing", &[]).is_err());
    let mut early = no_trade(kst("2025-06-04", 17, 0));
    early.available_at_ns = kst("2025-06-04", 15, 0);
    assert!(truth.cover("kr-d1", &[early]).is_err());
}

/// Writes `lines` as JSON lines to `<CARGO_TARGET_TMPDIR>/wpc/<name>.jsonl` —
/// the re-checkable record of a production-path run — and returns the path.
fn artifact(name: &str, lines: &[serde_json::Value]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("wpc");
    fs::create_dir_all(&dir).expect("artifact directory");
    let path = dir.join(format!("{name}.jsonl"));
    let text: Vec<String> = lines.iter().map(serde_json::Value::to_string).collect();
    fs::write(&path, text.join("\n") + "\n").expect("artifact written");
    path
}

/// Every file below `dir`, recursively.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).expect("readable") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            out.extend(files(&path));
        } else {
            out.push(path);
        }
    }
    out
}

// ── a refused row ───────────────────────────────────────────────────────────

/// A row the conversion refuses is its instrument's session, not the
/// partition's (`lake_daily.rs`, "A refused row"), for the backfill and the
/// source alike. Here HYNIX's row of 2025-05-14 is at price scale 5 — finer
/// than the KR scale and the lake's finest, so refused (`source.rs`, "One
/// price scale per market") — in partitions SAMSUNG shares: SAMSUNG reads
/// every day; HYNIX reads normally in a window after the session, is
/// `NOT_READY` with the session and why in one that reaches it, and is never
/// read with the session missing from its series — days or weeks.
#[test]
fn a_refused_row_is_contained_to_its_instruments_session() {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.root(), "fixture-refused-row");
    let refused_day = date("2025-05-14");
    let open = kr_open_days();
    let days: Vec<NaiveDate> = open
        .range(date("2025-04-01")..=date("2025-06-30"))
        .copied()
        .collect();
    for (month, first, last) in [
        ("2025-04", "2025-04-01", "2025-04-30"),
        ("2025-05", "2025-05-01", "2025-05-31"),
        ("2025-06", "2025-06-01", "2025-06-30"),
    ] {
        let mut rows = Vec::new();
        for (k, day) in open.range(date(first)..=date(last)).enumerate() {
            let k = k as i64;
            rows.push(kr_row(SAMSUNG, &day.to_string(), 50_000 + 10 * k, 1_000));
            let mut hynix = kr_row(HYNIX, &day.to_string(), 200_000 + 10 * k, 1_000);
            if *day == refused_day {
                hynix.price_scale = 5;
            }
            rows.push(hynix);
        }
        commit(
            &mut writer,
            &format!("market=KR/tf=D1/period={month}"),
            rows,
        );
    }
    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let backfill = LakeDailyBackfill::new(
        &boot(&doc),
        history(lake.root(), "2025-04-01", "2025-06-30"),
    )
    .expect("a backfill");
    let mut bars = store(&truth, true);
    let report = backfill
        .backfill(&mut bars, kst("2025-07-01", 0, 0))
        .expect("one refused row does not refuse the history");

    // Named: the instrument, the session, why — and the coverage says so.
    assert_eq!(report.refused.len(), 1, "{:?}", report.refused);
    assert_eq!(report.refused[0].instrument, HYNIX);
    assert_eq!(report.refused[0].session, refused_day);
    assert!(
        report.refused[0]
            .reason
            .contains("finer than the KR price scale 0"),
        "{:?}",
        report.refused
    );
    assert_eq!(
        report.coverage.status(HYNIX, refused_day),
        DayStatus::Refused
    );
    assert_eq!(
        report.coverage.status(SAMSUNG, refused_day),
        DayStatus::Traded
    );
    assert_eq!(report.daily, 2 * days.len() - 1);

    // The other instrument of the same partitions reads every day.
    assert_eq!(bars.completed_len(SAMSUNG, Timeframe::D1), days.len());
    assert!(bars.bars(SAMSUNG, Timeframe::D1, days.len()).is_ok());
    assert!(bars.refused_sessions(SAMSUNG).next().is_none());

    // HYNIX reads the sessions after the refused one, contiguous, and a
    // window of them reads normally.
    let after: Vec<NaiveDate> = days
        .iter()
        .copied()
        .filter(|day| *day > refused_day)
        .collect();
    let session_of = |ts_ns: i64| chrono::DateTime::from_timestamp_nanos(ts_ns + KST).date_naive();
    let read: Vec<NaiveDate> = bars
        .completed(HYNIX, Timeframe::D1)
        .map(|bar| session_of(bar.bar.ts_ns()))
        .collect();
    assert_eq!(read, after, "the series after the refused session, whole");
    assert_eq!(bars.completed_len(HYNIX, Timeframe::D1), after.len());
    let window = bars
        .bars(HYNIX, Timeframe::D1, 20)
        .expect("a window after the refused session reads");
    assert_eq!(session_of(window[0].ts_ns()), after[after.len() - 20]);
    // A window that reaches it is NOT_READY, with the session and why —
    // never the slice with the session missing from it.
    match bars.bars(HYNIX, Timeframe::D1, after.len() + 1) {
        Err(BarsUnavailable::Refused {
            instrument,
            timeframe,
            session,
            reason,
            have,
            need,
        }) => {
            assert_eq!(
                (instrument.as_str(), timeframe, session, have, need),
                (
                    HYNIX,
                    Timeframe::D1,
                    refused_day,
                    after.len(),
                    after.len() + 1
                )
            );
            assert!(
                reason.contains("finer than the KR price scale 0"),
                "{reason}"
            );
        }
        other => panic!("{other:?}"),
    }
    // Its weeks: only those after the refused session's ISO week (it ends
    // Sunday 2025-05-18) — never the week rolled up without that day.
    let weeks: Vec<NaiveDate> = bars
        .completed(HYNIX, Timeframe::W1)
        .map(|bar| session_of(bar.provenance.occurred_at_ns))
        .collect();
    assert!(!weeks.is_empty());
    assert!(
        weeks.iter().all(|end| *end > date("2025-05-18")),
        "{weeks:?}"
    );
    let samsung_weeks: Vec<NaiveDate> = bars
        .completed(SAMSUNG, Timeframe::W1)
        .map(|bar| session_of(bar.provenance.occurred_at_ns))
        .filter(|end| *end > date("2025-05-18"))
        .collect();
    assert_eq!(samsung_weeks, weeks);
    assert!(bars.completed_len(SAMSUNG, Timeframe::W1) > weeks.len());

    // Read as a market's benchmark — the KR regime and its regime basis
    // (`forecast_inputs.rs`): a window reaching the refused session is no
    // regime, `Refused` with the session; the other instrument's is read.
    let kr = truth.calendar_handle(MarketId::Kr);
    let decision = kst("2025-07-01", 0, 0);
    assert_eq!(
        benchmark_basis(&bars, HYNIX, kr.as_ref(), decision),
        Err(WindowRefusal::Refused {
            bars: after.len(),
            session: refused_day
        })
    );
    assert!(benchmark_regime(&bars, HYNIX, kr.as_ref(), decision).is_none());
    let samsung = benchmark_basis(&bars, SAMSUNG, kr.as_ref(), decision)
        .expect("the other instrument's window reads");
    assert_eq!(samsung.bars, days.len());
    assert!(benchmark_regime(&bars, SAMSUNG, kr.as_ref(), decision).is_some());

    // The daily source reads the partition the same way: every other row a
    // fact, the refused one named and no fact.
    let mut source = LakeDailySource::open(
        lake.root(),
        "market=KR/tf=D1/period=2025-05",
        "kr-d1",
        provider(KRX),
        IngestClock::Row,
        kr.as_ref(),
        &board(),
    )
    .expect("one refused row does not refuse the generation");
    assert_eq!(source.refused(), report.refused.as_slice());
    let may = open.range(date("2025-05-01")..=date("2025-05-31")).count();
    let facts = drained(&mut source, kst("2025-07-01", 0, 0));
    assert_eq!(facts.len(), 2 * may - 1);
    assert!(
        !facts.iter().any(
            |fact| fact.instrument == HYNIX && fact.occurred_at_ns == kst("2025-05-14", 15, 30)
        )
    );

    // A rewritten generation whose row of the session converts: once its
    // bar is admitted the refusal is lifted and the days read whole again —
    // the weeks stay as they were until a boot rebuilds the store.
    let corrected = daily_fact(
        &kr_row(HYNIX, "2025-05-14", 200_000, 1_000),
        kr.as_ref(),
        "kr-d1",
        provider(KRX),
        kst("2025-05-14", 16, 5) + NS,
    )
    .expect("a converting row");
    bars.admit(
        &CapabilityId("OHLCV.D1".to_string()),
        &corrected,
        kst("2025-07-01", 0, 0),
    )
    .expect("the day admitted");
    assert!(bars.refused_sessions(HYNIX).next().is_none(), "lifted");
    assert_eq!(bars.completed_len(HYNIX, Timeframe::D1), days.len());
    assert!(bars.bars(HYNIX, Timeframe::D1, days.len()).is_ok());
    assert_eq!(bars.completed_len(HYNIX, Timeframe::W1), weeks.len());
}

/// The newest revision is the session's (`lake_daily.rs`, "A refused row"): a
/// refused row that a converting row of a later revision supersedes — a
/// restated session, the original kept beside it — is no refusal, and the
/// session reads at that revision; a converting row of an older revision
/// does not lift the refusal of a newer one.
#[test]
fn a_newer_converting_revision_supersedes_a_refused_row_and_an_older_one_does_not() {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.root(), "fixture-restated-row");
    let open = kr_open_days();
    let june: Vec<NaiveDate> = open
        .range(date("2025-06-01")..=date("2025-06-30"))
        .copied()
        .collect();
    let (restated, newer_refused) = (date("2025-06-04"), date("2025-06-05"));
    let mut rows = Vec::new();
    for day in &june {
        let mut samsung = kr_row(SAMSUNG, &day.to_string(), 50_000, 1_000);
        let hynix = kr_row(HYNIX, &day.to_string(), 200_000, 1_000);
        if *day == restated {
            // Revision 0 unreadable, revision 1 its readable restatement.
            let mut readable = samsung.clone();
            readable.revision = 1;
            readable.close = 50_100;
            readable.high = 50_300;
            samsung.price_scale = 5;
            rows.push(readable);
        }
        if *day == newer_refused {
            // Revision 0 readable, its correction (revision 1) not.
            let mut unreadable = hynix.clone();
            unreadable.revision = 1;
            unreadable.price_scale = 5;
            rows.push(unreadable);
        }
        rows.push(samsung);
        rows.push(hynix);
    }
    commit(&mut writer, KR_JUNE, rows);
    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let backfill = LakeDailyBackfill::new(
        &boot(&doc),
        history(lake.root(), "2025-06-01", "2025-06-30"),
    )
    .expect("a backfill");
    let mut bars = store(&truth, false);
    let report = backfill
        .backfill(&mut bars, kst("2025-07-01", 0, 0))
        .expect("backfilled");
    assert_eq!(report.refused.len(), 1, "{:?}", report.refused);
    assert_eq!(
        (
            report.refused[0].instrument.as_str(),
            report.refused[0].session,
            report.refused[0].revision
        ),
        (HYNIX, newer_refused, 1)
    );
    assert_eq!(report.coverage.status(SAMSUNG, restated), DayStatus::Traded);
    assert_eq!(
        report.coverage.status(HYNIX, newer_refused),
        DayStatus::Refused
    );
    // SAMSUNG reads every session, the restated one at its revision 1.
    assert_eq!(bars.completed_len(SAMSUNG, Timeframe::D1), june.len());
    let session_of = |ts_ns: i64| chrono::DateTime::from_timestamp_nanos(ts_ns + KST).date_naive();
    let read = bars
        .completed(SAMSUNG, Timeframe::D1)
        .find(|bar| session_of(bar.bar.ts_ns()) == restated)
        .expect("the restated session");
    assert_eq!(read.provenance.revision, 1);
    // HYNIX's revision 0 of the session converts, and is not read in place
    // of the newer revision that does not.
    let after: Vec<NaiveDate> = june
        .iter()
        .copied()
        .filter(|day| *day > newer_refused)
        .collect();
    let hynix: Vec<NaiveDate> = bars
        .completed(HYNIX, Timeframe::D1)
        .map(|bar| session_of(bar.bar.ts_ns()))
        .collect();
    assert_eq!(hynix, after);

    // The daily source reads the generation the same way.
    let kr = truth.calendar_handle(MarketId::Kr);
    let source = LakeDailySource::open(
        lake.root(),
        KR_JUNE,
        "kr-d1",
        provider(KRX),
        IngestClock::Row,
        kr.as_ref(),
        &board(),
    )
    .expect("opened");
    assert_eq!(source.refused(), report.refused.as_slice());
    assert_eq!(
        source.coverage().status(SAMSUNG, restated),
        DayStatus::Traded
    );
    assert_eq!(
        source.coverage().status(HYNIX, newer_refused),
        DayStatus::Refused
    );
}

/// DAT-30 lane cuts: a lane whose bars before `valid_from` are another security's
/// (`data/state/symbol_master/<market>_lane_cuts.csv`, `stock_lake::lane_cuts`) keeps
/// only the holder's bars in the runner's history — never mixed; the uncut lane is
/// untouched; a malformed cut file refuses the backfill.
#[test]
fn a_cut_lane_backfills_only_the_holders_bars() {
    let scratch = Temp::new();
    let root = scratch.root().join("data").join("lake").join("canonical");
    fs::create_dir_all(&root).expect("lake root");
    let mut writer = LakeWriter::new(&root, "fixture-cut");
    let open = kr_open_days();
    for (month, first, last) in [
        ("2025-04", "2025-04-01", "2025-04-30"),
        ("2025-05", "2025-05-01", "2025-05-31"),
        ("2025-06", "2025-06-01", "2025-06-30"),
    ] {
        let mut rows = Vec::new();
        for (k, day) in open
            .range(date(first)..=date(last))
            .map(|d| d.to_string())
            .enumerate()
        {
            rows.push(kr_row(SAMSUNG, &day, 50_000 + 10 * k as i64, 1_000));
            rows.push(kr_row(HYNIX, &day, 200_000 + 10 * k as i64, 1_000));
        }
        commit(
            &mut writer,
            &format!("market=KR/tf=D1/period={month}"),
            rows,
        );
    }
    let cut_file = scratch
        .root()
        .join("data/state/symbol_master/kr_lane_cuts.csv");
    fs::create_dir_all(cut_file.parent().unwrap()).expect("state dir");
    fs::write(
        &cut_file,
        format!("ticker,valid_from,reason\n{SAMSUNG},2025-05-15,fixture\n"),
    )
    .expect("cuts");

    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let backfill = LakeDailyBackfill::new(&boot(&doc), history(&root, "2025-04-15", "2025-06-10"))
        .expect("a backfill");
    let mut bars = store(&truth, false);
    let report = backfill
        .backfill(&mut bars, kst("2025-06-09", 20, 0))
        .expect("backfilled");

    let before: Vec<NaiveDate> = open
        .range(date("2025-04-15")..date("2025-05-15"))
        .copied()
        .collect();
    let after: Vec<NaiveDate> = open
        .range(date("2025-05-15")..=date("2025-06-09"))
        .copied()
        .collect();
    assert_eq!(
        report.lane_cut_rows,
        before.len(),
        "the cut rows are counted"
    );
    assert_eq!(
        bars.completed_len(SAMSUNG, Timeframe::D1),
        after.len(),
        "only the holder's sessions"
    );
    assert_eq!(
        bars.completed_len(HYNIX, Timeframe::D1),
        before.len() + after.len(),
        "an uncut lane keeps all"
    );
    let first = bars
        .bars(SAMSUNG, Timeframe::D1, after.len())
        .expect("bars")[0]
        .ts_ns();
    assert!(
        first >= kst("2025-05-15", 0, 0),
        "no bar of the earlier security"
    );

    fs::write(&cut_file, "ticker,valid_from\nX,not-a-date\n").expect("bad cuts");
    let mut fresh = store(&truth, false);
    assert!(
        backfill
            .backfill(&mut fresh, kst("2025-06-09", 20, 0))
            .is_err(),
        "a malformed cut is refused"
    );
}

/// The readiness probe reads a commit-clock history as of its instant
/// (`LakeDailyBackfill::read_as_of_generations`): a month the lake rewrote
/// after the instant — every row of a generation is received at its commit,
/// so `CURRENT` reads as nothing knowable there — is read at the newest
/// generation committed by the instant, the month as it stood; when that
/// generation is no longer on disk the month is not read and is recorded as
/// not measured, with the reason. Without the mode (a live boot) nothing
/// changes: the rewritten month is deferred as before.
#[test]
fn a_probe_reads_a_rewritten_month_as_of_its_instant_or_says_it_cannot() {
    let (lake, rows) = history_lake();
    let june_5 = rows
        .iter()
        .find(|row| {
            row.instrument_id == SAMSUNG
                && row.ts_ns == kst("2025-06-05", 9, 0)
                && row.revision == 0
        })
        .expect("2025-06-05 in the fixture")
        .close;
    let june = stock_lake::reader::read_manifest_at(lake.root(), "bars", KR_JUNE, 1)
        .expect("June generation 1");
    // The probe instant: June as first committed.
    let until = june.committed_at_ns();
    std::thread::sleep(std::time::Duration::from_millis(5));
    // The lake rewrites June after the instant: a correction of 2025-06-05.
    let mut corrected = kr_row(SAMSUNG, "2025-06-05", 99_999, 9_999);
    corrected.revision = 1;
    corrected.pit_available_at_ns = kst("2025-06-05", 18, 0);
    corrected.ingested_at_ns = Some(kst("2025-06-05", 18, 0) + NS);
    commit(
        &mut LakeWriter::new(lake.root(), "fixture-history"),
        KR_JUNE,
        vec![corrected],
    );
    let rewritten = stock_lake::reader::read_manifest_at(lake.root(), "bars", KR_JUNE, 2)
        .expect("June generation 2");
    assert!(rewritten.committed_at_ns() > until);

    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let by_commit = || DailyHistory {
        ingest: IngestClock::GenerationCommit,
        ..history(lake.root(), "2025-04-15", "2025-06-10")
    };
    let june_days = kr_open_days()
        .range(date("2025-06-01")..=date("2025-06-10"))
        .count();
    let samsung_june_5 = |bars: &BarStore| -> Option<i64> {
        let len = bars.completed_len(SAMSUNG, Timeframe::D1);
        bars.bars(SAMSUNG, Timeframe::D1, len)
            .ok()?
            .iter()
            .find(|bar| bar.ts_ns() == kst("2025-06-05", 9, 0))
            .map(|bar| bar.close().raw())
    };

    // A live boot at that instant: June reads as nothing knowable yet.
    let live = LakeDailyBackfill::new(&boot(&doc), by_commit()).expect("a backfill");
    let mut bars = store(&truth, true);
    let report = live.backfill(&mut bars, until).expect("backfilled");
    assert!(report.as_of.is_empty(), "no as-of read without the mode");
    assert!(
        report.deferred >= 2 * june_days,
        "June deferred whole: {}",
        report.deferred
    );
    assert_eq!(samsung_june_5(&bars), None);

    // The probe: June as it stood at the instant — generation 1, recorded.
    let reads = stock_host::composition::lake_daily::AsOfReads::default();
    let mut probe = LakeDailyBackfill::new(&boot(&doc), by_commit()).expect("a backfill");
    probe.read_as_of_generations(reads.clone());
    let mut bars = store(&truth, true);
    let report = probe.backfill(&mut bars, until).expect("backfilled as of");
    assert_eq!(report.deferred, 0);
    assert_eq!(
        samsung_june_5(&bars),
        Some(june_5),
        "2025-06-05 as generation 1 holds it, not the later correction"
    );
    let [read] = report.as_of.as_slice() else {
        panic!("one month read as of the instant: {:?}", report.as_of)
    };
    assert_eq!(
        (
            read.partition.as_str(),
            read.current_generation,
            read.read_generation,
            read.not_measured.as_deref()
        ),
        (KR_JUNE, 2, Some(1), None)
    );
    assert_eq!(
        *reads.lock().expect("reads"),
        report.as_of,
        "the caller sees it"
    );

    // Generation 1's files collected: not measured, with the reason.
    let partition =
        stock_lake::layout::partition_dir(lake.root(), "bars", KR_JUNE).expect("June's directory");
    fs::remove_dir_all(stock_lake::layout::generation_dir(&partition, 1)).expect("collect gen 1");
    let mut probe = LakeDailyBackfill::new(&boot(&doc), by_commit()).expect("a backfill");
    probe.read_as_of_generations(Default::default());
    let mut bars = store(&truth, true);
    let report = probe
        .backfill(&mut bars, until)
        .expect("not measured is no error");
    let [read] = report.as_of.as_slice() else {
        panic!("one month: {:?}", report.as_of)
    };
    assert_eq!(read.read_generation, None);
    assert!(
        read.not_measured
            .as_deref()
            .is_some_and(|why| why.contains("generation 1") && why.contains("did not verify")),
        "{read:?}"
    );
    assert_eq!(samsung_june_5(&bars), None, "nothing of June read");
    assert!(
        bars.completed_len(SAMSUNG, Timeframe::D1) > 0,
        "April and May still read"
    );

    // Its manifest collected too: no generation of the instant on disk.
    fs::remove_file(stock_lake::layout::manifest_path(&partition, 1)).expect("collect manifest 1");
    let mut probe = LakeDailyBackfill::new(&boot(&doc), by_commit()).expect("a backfill");
    probe.read_as_of_generations(Default::default());
    let mut bars = store(&truth, true);
    let report = probe
        .backfill(&mut bars, until)
        .expect("not measured is no error");
    let [read] = report.as_of.as_slice() else {
        panic!("one month: {:?}", report.as_of)
    };
    assert!(
        read.not_measured
            .as_deref()
            .is_some_and(|why| why.starts_with("no generation committed by the instant")),
        "{read:?}"
    );
}

// ── the month index (the desk's per-symbol history) ─────────────────────────

/// Four KR months for the desk's month index (`surface_http::analysis::chart::D1Index`):
/// March with its data file damaged (the generation's files do not verify), April with HYNIX's
/// 2025-04-15 printed again under the delayed-open label (a split session the `D1` rule resolves),
/// May with HYNIX's 2025-05-14 traded nothing (the rule drops the session), June a `bars.v1`
/// generation (no row clock) with SAMSUNG's 2025-06-02 corrected twice.
fn index_lake() -> Temp {
    let lake = Temp::new();
    let mut v2 = LakeWriter::new(lake.root(), "fixture-index");
    let mut v1 = LakeWriter::without_row_ingest_clock(lake.root(), "fixture-index-v1");
    let open = kr_open_days();
    for (month, first, last) in [
        ("2025-03", "2025-03-01", "2025-03-31"),
        ("2025-04", "2025-04-01", "2025-04-30"),
        ("2025-05", "2025-05-01", "2025-05-31"),
        ("2025-06", "2025-06-01", "2025-06-30"),
    ] {
        let mut rows = Vec::new();
        for (k, day) in open
            .range(date(first)..=date(last))
            .map(|day| day.to_string())
            .enumerate()
        {
            for (instrument, base) in [(SAMSUNG, 50_000), (HYNIX, 200_000), (LG, 80_000)] {
                rows.push(kr_row(
                    instrument,
                    &day,
                    base + 10 * k as i64,
                    1_000 + k as i64,
                ));
            }
        }
        match month {
            "2025-04" => {
                let mut late = rows
                    .iter()
                    .find(|row| row.instrument_id == HYNIX && row.ts_ns == kst("2025-04-15", 9, 0))
                    .cloned()
                    .expect("the session");
                late.ts_ns = kst("2025-04-15", 10, 0);
                rows.push(late);
            }
            "2025-05" => {
                let quiet = rows
                    .iter_mut()
                    .find(|row| row.instrument_id == HYNIX && row.ts_ns == kst("2025-05-14", 9, 0))
                    .expect("the session");
                quiet.volume = 0;
                quiet.turnover = Some(0);
            }
            "2025-06" => {
                let mut first = kr_row(SAMSUNG, "2025-06-02", 51_111, 7_777);
                first.revision = 1;
                first.pit_available_at_ns = kst("2025-06-02", 18, 0);
                let mut second = kr_row(SAMSUNG, "2025-06-02", 52_222, 8_888);
                second.revision = 2;
                second.pit_available_at_ns = kst("2025-06-20", 18, 0);
                rows.push(first);
                rows.push(second);
            }
            _ => {}
        }
        let writer = if month == "2025-06" { &mut v1 } else { &mut v2 };
        commit(writer, &format!("market=KR/tf=D1/period={month}"), rows);
    }
    let march = lake
        .root()
        .join("bars")
        .join("market=KR/tf=D1/period=2025-03");
    let data = files(&march)
        .into_iter()
        .find(|path| path.extension().is_some_and(|ext| ext == "parquet"))
        .expect("a data file");
    let mut bytes = fs::read(&data).expect("data bytes");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xFF;
    fs::write(&data, bytes).expect("damaged");
    lake
}

/// A month source that counts the months it answered.
struct Counted {
    months: std::sync::Arc<dyn stock_host::composition::lake_daily::CommittedMonths>,
    answered: AtomicU64,
}

impl stock_host::composition::lake_daily::CommittedMonths for Counted {
    fn committed_of(
        &self,
        root: &Path,
        partition: &str,
        instruments: &BTreeSet<String>,
    ) -> Option<stock_stream::pipeline::CommittedBars> {
        let held = self.months.committed_of(root, partition, instruments);
        if held.is_some() {
            self.answered.fetch_add(1, Ordering::Relaxed);
        }
        held
    }
}

/// The desk's per-symbol history from its month index (`chart::D1Index::committed_of`) is
/// exactly the read of a few instruments (`read_committed_bars_of`) — every revision in the
/// read's order, the `D1` rule's report, provenance and quarantined files, on both schemas — or
/// it does not answer: not for a month whose session the rule split, not for an instrument the
/// rule dropped a session of (others of the month still answer), not for a month whose `CURRENT`
/// moved since it was decoded. A backfill reading through it admits the same bars, weeks and
/// report as one reading the lake.
#[test]
fn the_month_index_answers_a_few_instruments_exactly_or_not_at_all() {
    use std::sync::Arc;
    use stock_host::surface_http::analysis::chart::{D1Index, months_of, share_months};
    use stock_stream::pipeline::read_committed_bars_of;

    let lake = index_lake();
    let root = lake.root();
    let index = Arc::new(D1Index::default());
    index.warm(root, "KR");
    assert_eq!(index.len(), 4, "every month held");

    let sets: [&[&str]; 5] = [
        &[SAMSUNG],
        &[HYNIX],
        &[HYNIX, SAMSUNG],
        &[LG, SAMSUNG],
        &["KRX:999999"],
    ];
    let mut answered = Vec::new();
    for month in ["2025-03", "2025-04", "2025-05", "2025-06"] {
        let partition = format!("market=KR/tf=D1/period={month}");
        for set in sets {
            let instruments: BTreeSet<String> = set.iter().map(|id| (*id).to_string()).collect();
            let read = read_committed_bars_of(root, &partition, &instruments)
                .expect("read")
                .expect("committed");
            if let Some(held) = index.committed_of(root, &partition, &instruments) {
                assert_eq!(held, read, "{partition} {set:?}");
                answered.push(format!("{month} {}", set.join("+")));
            }
        }
    }
    assert_eq!(
        answered,
        [
            "2025-03 KRX:005930",
            "2025-03 KRX:000660",
            "2025-03 KRX:000660+KRX:005930",
            "2025-03 KRX:066570+KRX:005930",
            "2025-03 KRX:999999",
            "2025-05 KRX:005930",
            "2025-05 KRX:066570+KRX:005930",
            "2025-05 KRX:999999",
            "2025-06 KRX:005930",
            "2025-06 KRX:000660",
            "2025-06 KRX:000660+KRX:005930",
            "2025-06 KRX:066570+KRX:005930",
            "2025-06 KRX:999999",
        ]
    );
    // What the answers carried: the damaged file, every revision, the row clock where written.
    let only = |id: &str| BTreeSet::from([id.to_string()]);
    let march = index
        .committed_of(root, "market=KR/tf=D1/period=2025-03", &only(SAMSUNG))
        .expect("March");
    assert!(
        march.rows.is_empty() && march.quarantined.len() == 1,
        "{march:?}"
    );
    let june = index
        .committed_of(root, "market=KR/tf=D1/period=2025-06", &only(SAMSUNG))
        .expect("June");
    let corrected: Vec<u32> = june
        .rows
        .iter()
        .filter(|row| row.ts_ns == kst("2025-06-02", 9, 0))
        .map(|row| row.revision)
        .collect();
    assert_eq!(corrected, [0, 1, 2]);
    assert!(june.rows.iter().all(|row| row.ingested_at_ns.is_none()));
    let may = index
        .committed_of(root, "market=KR/tf=D1/period=2025-05", &only(SAMSUNG))
        .expect("May");
    assert!(may.rows.iter().all(|row| row.ingested_at_ns.is_some()));

    // A backfill reading through the shared index admits what one reading the lake admits.
    share_months(root, &index);
    let months = months_of(root).expect("the index is shared");
    let doc = document(&ROUTES);
    let truth = composition(&doc);
    let until = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|now| i64::try_from(now.as_nanos()).ok())
        .expect("now");
    for (instruments, served) in [(&[SAMSUNG, HYNIX][..], 1), (&[SAMSUNG][..], 2)] {
        let history = DailyHistory {
            ingest: IngestClock::GenerationCommit,
            instruments: instruments.iter().map(|id| (*id).to_string()).collect(),
            ..history(root, "2025-04-01", "2025-06-30")
        };
        let backfill = || {
            LakeDailyBackfill::new(&boot(&doc), history.clone())
                .expect("a backfill")
                .reading_only_its_instruments()
        };
        let mut read_bars = store(&truth, true);
        let read_report = backfill()
            .backfill(&mut read_bars, until)
            .expect("read from the lake");
        let counted = Arc::new(Counted {
            months: Arc::clone(&months),
            answered: AtomicU64::new(0),
        });
        let mut held_bars = store(&truth, true);
        let held_report = backfill()
            .reading_months_from(counted.clone())
            .backfill(&mut held_bars, until)
            .expect("read from the index");
        assert_eq!(
            counted.answered.load(Ordering::Relaxed),
            served,
            "{instruments:?}: June (and May without HYNIX) from the index"
        );
        assert_eq!(held_report, read_report, "{instruments:?}");
        assert!(read_report.daily > 0, "{read_report:?}");
        for instrument in instruments {
            for timeframe in [Timeframe::D1, Timeframe::W1] {
                let len = read_bars.completed_len(instrument, timeframe);
                assert!(len > 0, "{instrument} {timeframe:?} warmed");
                assert_eq!(held_bars.completed_len(instrument, timeframe), len);
                assert_eq!(
                    held_bars.bars(instrument, timeframe, len),
                    read_bars.bars(instrument, timeframe, len),
                    "{instrument} {timeframe:?}"
                );
            }
        }
    }

    // A month whose CURRENT moved since it was decoded is read, never served from the older one:
    // June committed again, the same rows under the next generation.
    let instruments = only(SAMSUNG);
    let june_partition = "market=KR/tf=D1/period=2025-06";
    let outcome = stock_lake::reader::read_partition(
        root,
        "bars",
        june_partition,
        stock_lake::reader::Verify::Sha256,
    )
    .expect("June read");
    let manifest =
        stock_lake::reader::read_manifest_at(root, "bars", june_partition, outcome.generation)
            .expect("June manifest");
    stock_lake::commit::commit_partition(&stock_lake::commit::CommitRequest {
        root,
        dataset: "bars",
        partition: june_partition,
        batches: &outcome.batches,
        schema_version: manifest.schema_version(),
        key_columns: &["instrument_id", "ts_ns", "revision"],
        expected_prev: outcome.generation,
        writer_id: "fixture-index-move",
        source_revisions: manifest.source_revisions(),
        heartbeat_rows: None,
    })
    .expect("June again");
    assert!(
        index
            .committed_of(root, june_partition, &instruments)
            .is_none()
    );
    index.warm(root, "KR");
    let moved = index
        .committed_of(root, june_partition, &instruments)
        .expect("warm again");
    assert_eq!(
        moved,
        read_committed_bars_of(root, june_partition, &instruments)
            .expect("read")
            .expect("committed")
    );
}

// ── the desk's price-basis book over the month index ────────────────────────

/// The symbol master listing SAMSUNG, HYNIX and LG (each its venue ticker) in the canonical
/// lake `root`: their canonical ids by ticker.
fn list_board(root: &Path) -> BTreeMap<&'static str, String> {
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

    let listed_ns = kst("2024-01-02", 9, 0);
    let mut master = SymbolMaster::new();
    let mut ids = BTreeMap::new();
    let mut events = Vec::new();
    for (k, ticker) in [SAMSUNG, HYNIX, LG].into_iter().enumerate() {
        let id = master
            .mint(MarketId::Kr, "fixture-basis", "fixture-basis-rev")
            .expect("mint");
        events.push(
            ListingEvent::new(NewListingEvent {
                event_id: format!("krx-listing-{k}"),
                revision: 0,
                kind: EventKind::Listed,
                instrument: id.clone(),
                provider_id: "kis".into(),
                alias: Alias::Venue {
                    venue: Venue::Krx,
                    provider_symbol: ticker.to_string(),
                },
                valid_from_ns: listed_ns,
                valid_to_ns: None,
                source_id: "symbol-master-fixture".into(),
                source_revision: "universe-1".into(),
                occurred_at_ns: listed_ns,
                available_at_ns: listed_ns,
                ingested_at_ns: listed_ns,
                supersedes: None,
            })
            .expect("listing"),
        );
        ids.insert(ticker, id.as_str().to_string());
    }
    arrow_io::commit(&CommitLedger {
        root,
        market: MarketId::Kr,
        period: "2024",
        events: &events,
        writer_id: "fixture-basis",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("the symbol master");
    ids
}

/// The KR `corporate_actions` year 2025 in `root` as generation `expected_prev + 1`: a 2:1
/// split of each of `ids` (canonical ids), ex on 2025-05-20, received a week before.
fn commit_splits(root: &Path, ids: &[&str], expected_prev: u64) {
    use stock_domain::canonical::{CorporateActionRow, corporate_actions_batch};
    use stock_lake::commit::{CommitRequest, commit_partition};

    let known_ns = kst("2025-05-13", 18, 0);
    let keys: Vec<(String, String, String)> = ids
        .iter()
        .map(|id| {
            (
                format!("fixture:{id}:SPLIT:r0"),
                format!("fixture:{id}"),
                format!("fixture:{id}:0"),
            )
        })
        .collect();
    let rows: Vec<CorporateActionRow<'_>> = ids
        .iter()
        .zip(&keys)
        .map(|(id, (row_id, action_id, revision))| CorporateActionRow {
            action_row_id: row_id,
            action_id,
            record_kind: "RAW_EVENT",
            instrument_id: id,
            action_kind: "SPLIT",
            ex_date: Some(stock_analysis::time::date32(date("2025-05-20"))),
            record_date: None,
            pay_date: None,
            ratio_num: Some(2),
            ratio_den: Some(1),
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
            source_id: "fixture",
            source_revision: revision,
            revision: 0,
            supersedes: None,
            quality: "HEALTHY",
        })
        .collect();
    commit_partition(&CommitRequest {
        root,
        dataset: "corporate_actions",
        partition: "market=KR/period=2025",
        batches: &[corporate_actions_batch(&rows).expect("batch")],
        schema_version: stock_lake::schema::CORPORATE_ACTIONS_V1,
        key_columns: &["action_row_id"],
        expected_prev,
        writer_id: "fixture-basis",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("the corporate actions");
}

/// The months of the basis book test: April with HYNIX's 04-15 printed again under the
/// delayed-open label (a split session: the month index answers nothing of April), May with
/// HYNIX's 05-14 traded nothing (the index answers May for SAMSUNG and LG, not HYNIX), June with
/// SAMSUNG's 06-02 corrected twice by another source; `lg_corrected` = LG's 06-04 too.
fn basis_months(writer: &mut LakeWriter, months: &[&str], lg_corrected: bool) {
    let open = kr_open_days();
    for month in months {
        let first = date(&format!("{month}-01"));
        let last = (first + chrono::Months::new(1))
            .pred_opt()
            .expect("month end");
        let mut rows = Vec::new();
        for (k, day) in open
            .range(first..=last)
            .map(|day| day.to_string())
            .enumerate()
        {
            for (instrument, base) in [(SAMSUNG, 50_000), (HYNIX, 200_000), (LG, 80_000)] {
                rows.push(kr_row(
                    instrument,
                    &day,
                    base + 10 * k as i64,
                    1_000 + k as i64,
                ));
            }
        }
        let corrected = |instrument: &str, day: &str, revision: u32, close: i64| {
            let mut row = kr_row(instrument, day, close, 7_000 + i64::from(revision));
            row.revision = revision;
            row.source_id = format!("kis_rest_{revision}");
            row.pit_available_at_ns = kst(day, 18, 0) + i64::from(revision) * 86_400 * NS;
            row.ingested_at_ns = Some(row.pit_available_at_ns + NS);
            row
        };
        match *month {
            "2025-04" => {
                let mut late = rows
                    .iter()
                    .find(|row| row.instrument_id == HYNIX && row.ts_ns == kst("2025-04-15", 9, 0))
                    .cloned()
                    .expect("the session");
                late.ts_ns = kst("2025-04-15", 10, 0);
                rows.push(late);
            }
            "2025-05" => {
                let quiet = rows
                    .iter_mut()
                    .find(|row| row.instrument_id == HYNIX && row.ts_ns == kst("2025-05-14", 9, 0))
                    .expect("the session");
                quiet.volume = 0;
                quiet.turnover = Some(0);
            }
            "2025-06" => {
                rows.push(corrected(SAMSUNG, "2025-06-02", 1, 51_111));
                rows.push(corrected(SAMSUNG, "2025-06-02", 2, 52_222));
                if lg_corrected {
                    rows.push(corrected(LG, "2025-06-04", 1, 81_111));
                }
            }
            _ => {}
        }
        commit(writer, &format!("market=KR/tf=D1/period={month}"), rows);
    }
}

/// The desk's price-basis book (`PriceBasisBook::sharing_lineage` + `reading_months_from` the
/// month index) holds what a book of the lake holds — each reached ticker's bar source and
/// receipt day on every session, the months read and their generations — whichever way each
/// month was read: from the index (June; May for SAMSUNG and LG), from the lake for the ticker
/// the index does not answer for (May's no-trade HYNIX), from the lake for all (April's split
/// session). Then the ledger reaches two more tickers: each month that stood is read for those
/// two only (one read per month, the index answering where it can) and the book is what a book
/// read anew holds, and current. Then June is committed again with LG's 06-04 corrected: only
/// June is read again, and the book is again a new book's. The runner's book (the lake only)
/// reads the same each time.
#[test]
fn the_desks_price_basis_book_holds_what_a_book_of_the_lake_holds() {
    use std::sync::Arc;
    use stock_host::composition::derive_basis::PriceBasisBook;
    use stock_host::surface_http::analysis::chart::{D1Index, months_of, share_months};

    const KR: MarketId = MarketId::Kr;
    let lake = Temp::new();
    let root = lake.root();
    let mut writer = LakeWriter::new(root, "fixture-basis");
    basis_months(&mut writer, &["2025-04", "2025-05", "2025-06"], false);
    let ids = list_board(root);
    commit_splits(root, &[ids[SAMSUNG].as_str()], 0);

    let index = Arc::new(D1Index::default());
    share_months(root, &index);
    index.warm(root, "KR");
    let counted = Arc::new(Counted {
        months: months_of(root).expect("the index is shared"),
        answered: AtomicU64::new(0),
    });
    let now = kst("2025-07-01", 12, 0);
    let day = |text: &str| stock_analysis::time::date32(date(text));
    let sessions: Vec<i32> = kr_open_days()
        .range(date("2025-04-01")..=date("2025-06-30"))
        .map(|day| stock_analysis::time::date32(*day))
        .collect();
    let lake_book = || {
        let mut book = PriceBasisBook::from_lake(root.to_path_buf());
        book.refresh(&[KR], now).expect("a book of the lake");
        book
    };
    let same = |held: &PriceBasisBook, read: &PriceBasisBook, step: &str| {
        assert_eq!(held.bars_read(KR), read.bars_read(KR), "{step}");
        assert_eq!(held.rows(KR), read.rows(KR), "{step}");
        for ticker in [SAMSUNG, HYNIX, LG] {
            assert_eq!(
                held.bar_sources(KR, ticker, &sessions),
                read.bar_sources(KR, ticker, &sessions),
                "{step} {ticker}"
            );
        }
    };

    let mut desk = PriceBasisBook::from_lake(root.to_path_buf())
        .sharing_lineage()
        .reading_months_from(counted.clone());
    let mut runner = PriceBasisBook::from_lake(root.to_path_buf());
    desk.refresh(&[KR], now).expect("the desk's book");
    runner.refresh(&[KR], now).expect("the runner's book");
    let first = lake_book();
    assert_eq!(first.bars_read(KR).len(), 3, "{:?}", first.bars_read(KR));
    same(&desk, &first, "first read");
    same(&runner, &first, "first read, the runner's way");
    assert!(
        counted.answered.load(Ordering::Relaxed) > 0,
        "June and May (SAMSUNG) from the index"
    );
    // SAMSUNG's corrected 06-02 is the correction's source, received on its own day.
    let (names, received) = desk.bar_sources(KR, SAMSUNG, &[day("2025-06-02")]);
    assert_eq!(names, ["kis_rest_2"]);
    assert_eq!(received, [day("2025-06-04")]);

    // The ledger reaches HYNIX and LG as well: the months that stood are topped up.
    commit_splits(
        root,
        &[ids[SAMSUNG].as_str(), ids[HYNIX].as_str(), ids[LG].as_str()],
        1,
    );
    index.warm(root, "KR");
    assert!(
        !desk.is_current(KR, now).expect("a stamp"),
        "the ledger moved"
    );
    let (desk_reads, runner_reads) = (desk.partition_reads(), runner.partition_reads());
    desk.refresh(&[KR], now).expect("the desk's book again");
    runner.refresh(&[KR], now).expect("the runner's book again");
    assert_eq!(
        desk.partition_reads(),
        desk_reads + 3,
        "each month topped up"
    );
    assert_eq!(
        runner.partition_reads(),
        runner_reads + 3,
        "each month topped up"
    );
    let second = lake_book();
    assert_eq!(second.rows(KR), 3);
    same(&desk, &second, "the ledger reaches three");
    same(
        &runner,
        &second,
        "the ledger reaches three, the runner's way",
    );
    assert!(desk.is_current(KR, now).expect("a stamp"));
    let (hynix, _) = desk.bar_sources(KR, HYNIX, &[day("2025-05-13"), day("2025-05-14")]);
    assert_eq!(hynix, ["krx_openapi", ""], "the no-trade session is no bar");

    // June again, LG's 06-04 corrected: only June is read again.
    basis_months(&mut writer, &["2025-06"], true);
    index.warm(root, "KR");
    let (desk_reads, runner_reads) = (desk.partition_reads(), runner.partition_reads());
    desk.refresh(&[KR], now)
        .expect("the desk's book on a moved month");
    runner
        .refresh(&[KR], now)
        .expect("the runner's book on a moved month");
    assert_eq!(desk.partition_reads(), desk_reads + 1);
    assert_eq!(runner.partition_reads(), runner_reads + 1);
    let third = lake_book();
    same(&desk, &third, "June moved");
    same(&runner, &third, "June moved, the runner's way");
    let (lg, _) = desk.bar_sources(KR, LG, &[day("2025-06-04")]);
    assert_eq!(lg, ["kis_rest_1"]);
}

/// DESK-1101 P3-4: the runner's price-basis and regime-basis books read a `D1` month for the
/// instruments they keep only (`read_committed_bars_of`) where they read it whole before. On
/// months with a split session (April), a no-trade session (May) and corrected revisions (June),
/// the kept instruments' rows — every revision, in the read's order — and the generation, its
/// commit instant, schema and files' verdicts are the whole read's, whichever instruments are
/// kept, none among them.
#[test]
fn a_month_read_for_its_kept_instruments_is_the_whole_month_cut_to_them() {
    use stock_stream::pipeline::{read_committed_bars, read_committed_bars_of};

    let lake = Temp::new();
    let root = lake.root();
    let mut writer = LakeWriter::new(root, "fixture-basis");
    basis_months(&mut writer, &["2025-04", "2025-05", "2025-06"], true);
    let kept_sets: [&[&str]; 6] = [
        &[SAMSUNG],
        &[HYNIX],
        &[LG],
        &[SAMSUNG, LG],
        &[SAMSUNG, HYNIX, LG],
        &[],
    ];
    for month in ["2025-04", "2025-05", "2025-06"] {
        let partition = format!("market=KR/tf=D1/period={month}");
        let whole = read_committed_bars(root, &partition)
            .expect("the whole month")
            .expect("committed");
        assert!(!whole.rows.is_empty(), "{month}");
        for kept in kept_sets {
            let kept: BTreeSet<String> = kept.iter().map(|id| (*id).to_owned()).collect();
            let cut = read_committed_bars_of(root, &partition, &kept)
                .expect("the kept instruments")
                .expect("committed");
            let expected: Vec<_> = whole
                .rows
                .iter()
                .filter(|row| kept.contains(&row.instrument_id))
                .cloned()
                .collect();
            assert_eq!(cut.rows, expected, "{month} {kept:?}");
            assert_eq!(
                (
                    cut.generation,
                    cut.committed_at_ns,
                    &cut.schema_version,
                    &cut.quarantined
                ),
                (
                    whole.generation,
                    whole.committed_at_ns,
                    &whole.schema_version,
                    &whole.quarantined
                ),
                "{month} {kept:?}"
            );
        }
    }
}

/// The plan's price-basis book at a market's scale, timed (2026-10-30: the first KR plan after the
/// 20:40 corporate-actions commit spent `on_basis` 4.3 s — five new tickers read every month again
/// whole — and each US `D1` commit 1.6 s): 2,000 instruments over three months, the ledger
/// reaching 600 of them; then the ledger reaching five more, then one month committed again. The
/// desk's book (over the month index) against the runner's (the lake), and a book read anew — the
/// read every month whole that both did before. Timing only: `cargo test -p stock-host --test
/// lake_daily price_basis_book_at_scale -- --ignored --nocapture`.
#[test]
#[ignore = "timing at a market's scale (--ignored --nocapture)"]
fn price_basis_book_at_scale() {
    use std::sync::Arc;
    use std::time::Instant;
    use stock_host::composition::derive_basis::PriceBasisBook;
    use stock_host::surface_http::analysis::chart::{D1Index, months_of, share_months};
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

    const KR: MarketId = MarketId::Kr;
    const NAMES: usize = 2_000;
    let lake = Temp::new();
    let root = lake.root();
    let tickers: Vec<String> = (0..NAMES)
        .map(|n| format!("KRX:{:06}", 100_000 + n))
        .collect();
    let open = kr_open_days();
    let month_rows = |month: &str, revised: bool| {
        let first = date(&format!("{month}-01"));
        let last = (first + chrono::Months::new(1))
            .pred_opt()
            .expect("month end");
        let mut rows = Vec::new();
        for (k, day) in open
            .range(first..=last)
            .map(|day| day.to_string())
            .enumerate()
        {
            for (n, ticker) in tickers.iter().enumerate() {
                let base = 10_000 + 10 * n as i64;
                rows.push(kr_row(ticker, &day, base + k as i64, 1_000 + k as i64));
                if revised && k == 3 && n % 10 == 0 {
                    let mut row = kr_row(ticker, &day, base + 7, 2_000);
                    row.revision = 1;
                    row.source_id = "kis_rest".to_string();
                    rows.push(row);
                }
            }
        }
        rows
    };
    let mut writer = LakeWriter::new(root, "fixture-basis-scale");
    for month in ["2025-04", "2025-05", "2025-06"] {
        commit(
            &mut writer,
            &format!("market=KR/tf=D1/period={month}"),
            month_rows(month, false),
        );
    }
    let listed_ns = kst("2024-01-02", 9, 0);
    let mut master = SymbolMaster::new();
    let mut events = Vec::new();
    let mut ids = Vec::new();
    for (k, ticker) in tickers.iter().enumerate() {
        let id = master
            .mint(MarketId::Kr, "fixture-basis", "fixture-basis-rev")
            .expect("mint");
        events.push(
            ListingEvent::new(NewListingEvent {
                event_id: format!("krx-listing-{k}"),
                revision: 0,
                kind: EventKind::Listed,
                instrument: id.clone(),
                provider_id: "kis".into(),
                alias: Alias::Venue {
                    venue: Venue::Krx,
                    provider_symbol: ticker.clone(),
                },
                valid_from_ns: listed_ns,
                valid_to_ns: None,
                source_id: "symbol-master-fixture".into(),
                source_revision: "universe-1".into(),
                occurred_at_ns: listed_ns,
                available_at_ns: listed_ns,
                ingested_at_ns: listed_ns,
                supersedes: None,
            })
            .expect("listing"),
        );
        ids.push(id.as_str().to_string());
    }
    arrow_io::commit(&CommitLedger {
        root,
        market: MarketId::Kr,
        period: "2024",
        events: &events,
        writer_id: "fixture-basis",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("the symbol master");
    let reached = |count: usize| -> Vec<&str> {
        ids.iter()
            .step_by(3)
            .take(count)
            .map(String::as_str)
            .collect()
    };
    commit_splits(root, &reached(600), 0);

    let index = Arc::new(D1Index::default());
    share_months(root, &index);
    let started = Instant::now();
    index.warm(root, "KR");
    eprintln!("month index warmed: {} ms", started.elapsed().as_millis());
    let months = months_of(root).expect("the index is shared");
    let now = kst("2025-07-01", 12, 0);
    let mut desk = PriceBasisBook::from_lake(root.to_path_buf())
        .sharing_lineage()
        .reading_months_from(months);
    let mut runner = PriceBasisBook::from_lake(root.to_path_buf());
    let timed = |label: &str, book: &mut PriceBasisBook| {
        let reads = book.partition_reads();
        let started = Instant::now();
        book.refresh(&[KR], now).expect("a refresh");
        eprintln!(
            "{label}: {} ms, {} D1 partitions read",
            started.elapsed().as_millis(),
            book.partition_reads() - reads
        );
    };
    let anew = |label: &str| {
        let mut book = PriceBasisBook::from_lake(root.to_path_buf());
        let started = Instant::now();
        book.refresh(&[KR], now).expect("a book of the lake");
        eprintln!(
            "{label}, a book read anew (every month whole): {} ms",
            started.elapsed().as_millis()
        );
    };
    timed("first read, the desk's book", &mut desk);
    timed("first read, the runner's book", &mut runner);
    timed("nothing moved, the desk's book", &mut desk);

    commit_splits(root, &reached(605), 1);
    index.warm(root, "KR");
    timed("the ledger reaches 5 more, the desk's book", &mut desk);
    timed("the ledger reaches 5 more, the runner's book", &mut runner);
    anew("the ledger reaches 5 more");

    commit(
        &mut writer,
        "market=KR/tf=D1/period=2025-06",
        month_rows("2025-06", true),
    );
    let started = Instant::now();
    index.warm(root, "KR");
    eprintln!(
        "June committed again: month index warmed in {} ms",
        started.elapsed().as_millis()
    );
    timed("June committed again, the desk's book", &mut desk);
    timed("June committed again, the runner's book", &mut runner);
    anew("June committed again");
}
