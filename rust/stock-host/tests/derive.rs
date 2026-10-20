//! Golden: the facts the host derives per instrument (S-4b WP-C —
//! `composition/derive.rs`, `RuntimeComposition::with_derived_facts` and
//! `RuntimeComposition::publish_derived`).
//!
//! The bar store is warmed the way a boot warms it — daily rows committed to a
//! lake, read back by `LakeDailyBackfill`, weeks rolled up by the weekly lane —
//! and the derivation is fed views. Most goldens build their views directly,
//! with exactly the facts a drained view would carry, so each fact is judged
//! against the `stock-data` kernel it must equal; the last ones run the whole
//! loop — drain, observe, derive, publish, drain — through common truth.
//!
//! What this file proves:
//!
//! * daily features, breakout and zones are the kernels over the store's lanes
//!   at the latest completed day, clocked at that day, carry input-window quality,
//!   are corrected as the next revision and never repeated;
//! * a breakout stays live through the daily closes of the five trading days
//!   after its own (holidays skipped) and then reads `false`; the 52-week
//!   detector waits for its 252 bars; two detections of one bar merge like the
//!   legacy ranker;
//! * zones follow each completed hour against the day's levels, and say so
//!   when no support lies below;
//! * the confluence bands (STR-32 §1-1) are the level engine over the same
//!   lanes at the day's close and, on each completed hour, over them and the
//!   store's hour bars through that hour, nearest band first, a missing band
//!   no key;
//! * the setups fact (STR-31) is the kernel's candidate-shaped pairs over the
//!   last 310 bars of the lane on its price basis, from the lane's 260th bar,
//!   on the windows the lake judges only: a KR close outside the limit on a
//!   lane read as stored, or a halt over 20 calendar days, publishes it
//!   unjudged, with no pair;
//! * session activity is the regular-session pace at each print and at each
//!   `M15` boundary a view passes, never pairs one session's totals with
//!   another's clock, marks what its sums miss, waits for its baseline, and
//!   runs on each market's own session and floor — US in New York time at
//!   its 10,000,000 USD floor;
//! * the market regime and breadth are the kernels over the benchmark's lane
//!   and the universe's lanes, published to each instrument of the market;
//! * a refused view changes nothing;
//! * a derived datum has one source, and derived facts are drained and served
//!   like any other; the same inputs give the same facts through common truth,
//!   whose run is left for review in `wpc/derive_e2e.jsonl` under the cargo
//!   target's tmp directory.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{Datelike, NaiveDate};
use serde_json::json;
use stock_analysis::price_basis::{self, BasisLineage, Ledger};
use stock_data::adjust::{BarBasis, CutReason, Knowable, Ratio, RawAction};
use stock_data::bar::Bar;
use stock_data::breadth::{
    BreadthField, BreadthInternalsParams, CaJump, compute_breadth_internals, kr_limit_jump,
};
use stock_data::indicators::{avg_volume, wilder_atr};
use stock_data::intraday::{RVOL_BANDS_COLD_START, rvol_band, rvol_pace, session_elapsed_fraction};
use stock_data::regime::{
    Board, compute_composite_regime, compute_market_posture, compute_trend_state,
    compute_volatility_state,
};
use stock_data::resample::{SessionPolicy, session_interval};
use stock_data::screen::setups::{self, Bucket};
use stock_data::structure::breakout::{Detector, momentum_52w, rectangle};
use stock_data::structure::intraday_bands::{IntradayInput, intraday_evidence};
use stock_data::structure::key_levels::{KeyLevelInputs, build_key_levels};
use stock_data::structure::level_engine::{self, Band, BandSet, BandWidth};
use stock_data::structure::volume_profile::VpSource;
use stock_data::structure::{LevelZone, PivotTimeframe, nearest_support_zone};
use stock_data::tick::tick_size;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::canonical::CorporateActionKind;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_domain::time::Clock;
use stock_host::composition::derive as derived;
use stock_host::composition::derive::{
    BaselineTerms, DERIVED_CAPABILITIES, Derivation, FloorTerms, SessionInputs, fixed_from_stat,
};
use stock_host::composition::derive_basis::PriceBasisBook;
use stock_host::composition::derive_regime;
use stock_host::composition::lake_daily::{DailyHistory, LakeDailyBackfill, MISSING_SESSION};
use stock_host::composition::{
    Admission, BarStore, BootDocument, BootInputs, CalendarInput, IngestClock, KrCalendarInput,
    RuntimeComposition, TruthView, session_revision,
};
use stock_host::service::Time;
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_strategy::candidate_tags::SetupFired;
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter};

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const KST: i64 = 9 * HOUR;
/// New York in September 2025: EDT, UTC-4.
const EDT: i64 = -4 * HOUR;
const KIS: &str = "KIS_WS";
const KRX: &str = "KRX_DAILY";
const NYSE: &str = "US_DAILY";

/// Every binding: the feeds, the provider daily and weekly bars, and the
/// routes the host derives onto — each derived route under the provider of
/// the data it is derived from.
const ROUTES: [(&str, &str, &str); 14] = [
    ("kr-bars", "OHLCV.S1", KIS),
    ("kr-h1", "OHLCV.H1", KIS),
    ("kr-d1", "OHLCV.D1", KRX),
    ("kr-w1", "OHLCV.W1", KRX),
    ("kr-atr", "FEATURE.atr_14", KRX),
    ("kr-avgvol", "FEATURE.avg_volume_20", KRX),
    ("kr-breakout", "STRUCTURE.BREAKOUT", KRX),
    ("kr-zones", "STRUCTURE.ZONES", KRX),
    ("kr-setups", "STRUCTURE.SETUPS", KRX),
    ("kr-session", "SESSION.ACTIVITY", KIS),
    ("us-bars", "OHLCV.S1", KIS),
    ("us-h1", "OHLCV.H1", KIS),
    ("us-d1", "OHLCV.D1", NYSE),
    ("us-session", "SESSION.ACTIVITY", KIS),
];

/// The derived capabilities the goldens here declare: every one but
/// `STRUCTURE.CONFLUENCE`, which its own golden binds ([`CONF_ROUTE`]) — the
/// older goldens' fact streams stay what they were.
const DECLARED: [&str; 6] = [
    derived::ATR_14,
    derived::AVG_VOLUME_20,
    derived::BREAKOUT,
    derived::ZONES,
    derived::SESSION_ACTIVITY,
    derived::SETUPS,
];
/// The confluence route, under the daily provider like the zones.
const CONF_ROUTE: (&str, &str, &str) = ("kr-conf", derived::CONFLUENCE, KRX);

/// The rectangle breakout instrument (legacy `rectangle_base` fixture).
const RECT: &str = "KRX:000010";
/// The 52-week breakout, on exactly 252 bars and on one fewer.
const MOM: &str = "KRX:000020";
const MOM_SHORT: &str = "KRX:000021";
/// Both detectors on one bar.
const BOTH: &str = "KRX:000030";
/// Session-activity instruments: a flat history of 25 days.
const FLOW: &str = "KRX:000040";
const OTHER: &str = "KRX:000041";
/// Fewer daily bars than the RVOL baseline, and exactly enough.
const THIN: &str = "KRX:000050";
const ENOUGH: &str = "KRX:000051";
/// A history whose last day reached the lake late.
const LATE: &str = "KRX:000060";
/// A weekly wave whose only support below the last close is a weekly swing.
const WAVE: &str = "KRX:000070";
const APPLE: &str = "XNAS:AAPL";

/// The rectangle's breakout day: a Monday; the five trading days after it
/// span the fixture's Chuseok closures (2025-10-03, 2025-10-06..09).
const BREAKOUT_DAY: &str = "2025-09-29";
const AFTER_DAYS: [&str; 6] = [
    "2025-09-30",
    "2025-10-01",
    "2025-10-02",
    "2025-10-10",
    "2025-10-13",
    "2025-10-14",
];
/// The session-activity days: the history ends the Friday before.
const HISTORY_END: &str = "2025-08-29";
const SESSION: &str = "2025-09-01";
const NEXT_SESSION: &str = "2025-09-02";

#[test]
fn intraday_checkpoint_preserves_correction_publication_and_quiet_remeasurement_at_all_cuts() {
    use derived::IntradayDerivationCheckpoint;
    let mut world = session_world();
    us_history(&mut world.bars);
    let first = print(FLOW, kst(SESSION, 9, 0), 50_000, 10_000);
    let mut corrected = first.clone();
    corrected.revision = 1;
    corrected.values.insert("volume".into(), fixed(10_001, 0));
    corrected
        .values
        .insert("turnover".into(), fixed(500_050_000, 0));
    corrected.ingested_at_ns = first.occurred_at_ns + 700_000_000;
    let mut unchanged = corrected.clone();
    unchanged.revision = 2;
    unchanged.ingested_at_ns = first.occurred_at_ns + 900_000_000;
    let mut unreadable = print(FLOW, kst(SESSION, 9, 16), 50_000, 900);
    unreadable.values.remove("close");
    let mut missing_turnover = print(FLOW, kst(SESSION, 9, 17), 50_000, 2_000);
    missing_turnover.values.remove("turnover");
    let timeline = vec![
        printed(&print(FLOW, kst(SESSION, 8, 50), 50_000, 900)),
        printed(&first),
        view(
            MarketId::Kr,
            FLOW,
            first.occurred_at_ns + 400_000_000,
            vec![first.clone()],
        ),
        view(
            MarketId::Kr,
            FLOW,
            first.occurred_at_ns + 800_000_000,
            vec![corrected],
        ),
        view(
            MarketId::Kr,
            FLOW,
            first.occurred_at_ns + NS,
            vec![unchanged],
        ),
        printed(&print(OTHER, kst(SESSION, 9, 2), 50_000, 25_000)),
        view(MarketId::Kr, OTHER, kst(SESSION, 9, 15), vec![]),
        printed(&unreadable),
        printed(&missing_turnover),
        view(MarketId::Kr, OTHER, kst(SESSION, 9, 30), vec![]),
        printed(&print(FLOW, kst(NEXT_SESSION, 8, 50), 50_000, 800)),
        printed(&print(FLOW, kst(NEXT_SESSION, 9, 0), 50_000, 30_000)),
        printed(&print(APPLE, edt(NEXT_SESSION, 9, 30), 23_000, 100)),
        printed(&print(APPLE, edt(NEXT_SESSION, 9, 31), 23_000, 200)),
        view(MarketId::Us, APPLE, edt(NEXT_SESSION, 9, 45), vec![]),
    ];
    let activity = |facts: Vec<NormalizedFact>| {
        facts
            .into_iter()
            .filter(|fact| fact.route == "kr-session" || fact.route == "us-session")
            .collect::<Vec<_>>()
    };
    for cut in 0..=timeline.len() {
        let mut original = world.derivation(0);
        for input in &timeline[..cut] {
            original.on_view(input, &world.bars).unwrap();
        }
        let capture = timeline[..cut]
            .last()
            .map_or(kst(SESSION, 8, 49), |input| input.decision_at_ns);
        let saved = original.intraday_checkpoint(capture).unwrap();
        let decoded: IntradayDerivationCheckpoint =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(decoded, saved);
        let mut restored = world.derivation(decoded.tape_from_ns());
        restored
            .restore_intraday_checkpoint(&decoded, capture + NS)
            .unwrap();
        assert_eq!(restored.intraday_checkpoint(capture).unwrap(), saved);
        for input in &timeline[cut..] {
            let expected = activity(original.on_view(input, &world.bars).unwrap());
            let actual = activity(restored.on_view(input, &world.bars).unwrap());
            assert_eq!(actual, expected, "session publication after cut {cut}");
            assert_eq!(
                restored.intraday_checkpoint(input.decision_at_ns).unwrap(),
                original.intraday_checkpoint(input.decision_at_ns).unwrap(),
                "session state after cut {cut}"
            );
        }
    }
    let mut original = world.derivation(0);
    let mut seen = Vec::new();
    for input in &timeline[..5] {
        seen.push(activity(original.on_view(input, &world.bars).unwrap()));
    }
    assert_eq!(seen[1][0].revision, 0);
    assert!(seen[2].is_empty(), "retransmission published again");
    assert_eq!(seen[3][0].revision, 1);
}

#[test]
fn intraday_checkpoint_preserves_minute_tail_corrections_and_source_selection() {
    let world = session_world();
    let mut routes = ROUTES.to_vec();
    routes.push(("kr-m1", "OHLCV.M1", KIS));
    let truth = composition(&document(&routes))
        .with_bar_lanes_from(&[Timeframe::H1], SessionPolicy::RegularOnly, Timeframe::M1)
        .and_then(|truth| truth.with_weekly_from_daily())
        .and_then(|truth| truth.with_derived_facts(&DECLARED))
        .unwrap();
    let minute = |start: i64, revision: u32, volume: i64| {
        let mut fact = print(FLOW, start, 50_000, volume);
        fact.route = "kr-m1".into();
        fact.revision = revision;
        fact.occurred_at_ns = start + MINUTE;
        fact.available_at_ns = fact.occurred_at_ns + 2 * NS + i64::from(revision) * NS;
        fact.ingested_at_ns = fact.available_at_ns;
        TruthView {
            facts: BTreeMap::from([(CapabilityId("OHLCV.M1".into()), Arc::new(fact.clone()))]),
            ..view(MarketId::Kr, FLOW, fact.ingested_at_ns, vec![])
        }
    };
    let timeline = [
        minute(kst(SESSION, 9, 0), 0, 10_000),
        minute(kst(SESSION, 9, 0), 1, 11_000),
        minute(kst(SESSION, 9, 1), 0, 20_000),
        // The minute was received two seconds after 09:02. This socket
        // witness must follow that receipt rather than move capture backwards.
        printed(&print(FLOW, kst(SESSION, 9, 2) + 3 * NS, 50_000, 999_999)),
        view(MarketId::Kr, FLOW, kst(SESSION, 9, 15), vec![]),
    ];
    assert!(
        timeline
            .windows(2)
            .all(|pair| pair[0].decision_at_ns <= pair[1].decision_at_ns)
    );
    for cut in 0..=timeline.len() {
        let mut original = Derivation::new(&truth, &world.bars, 0).unwrap();
        for input in &timeline[..cut] {
            original.on_view(input, &world.bars).unwrap();
        }
        let capture = timeline[..cut]
            .last()
            .map_or(kst(SESSION, 9, 0), |input| input.decision_at_ns);
        let saved = original.intraday_checkpoint(capture).unwrap();
        let mut restored = Derivation::new(&truth, &world.bars, 0).unwrap();
        restored
            .restore_intraday_checkpoint(&saved, capture)
            .unwrap();
        for input in &timeline[cut..] {
            let own = original.on_view(input, &world.bars).unwrap();
            let recovered = restored.on_view(input, &world.bars).unwrap();
            let session = |facts: Vec<NormalizedFact>| {
                facts
                    .into_iter()
                    .filter(|fact| fact.route == "kr-session")
                    .collect::<Vec<_>>()
            };
            assert_eq!(session(own), session(recovered), "minute cut {cut}");
            assert_eq!(
                original.intraday_checkpoint(input.decision_at_ns).unwrap(),
                restored.intraday_checkpoint(input.decision_at_ns).unwrap()
            );
        }
        let final_state = original
            .intraday_checkpoint(timeline.last().unwrap().decision_at_ns)
            .unwrap();
        let wire = serde_json::to_value(final_state).unwrap();
        assert_eq!(
            wire["instruments"][0]["published"]["values"]["session_volume"]["raw"],
            json!(31_000)
        );
    }
}

#[test]
fn intraday_checkpoint_stages_whole_batch_and_refuses_corrupt_or_overwriting_restore() {
    use derived::IntradayDerivationCheckpoint;
    let world = session_world();
    let mut original = world.derivation(0);
    for id in [FLOW, OTHER] {
        original
            .set_session_inputs(id, MarketId::Kr, date(SESSION), kr_inputs())
            .unwrap();
    }
    for id in [FLOW, OTHER] {
        original
            .on_view(
                &printed(&print(id, kst(SESSION, 9, 0), 50_000, 10_000)),
                &world.bars,
            )
            .unwrap();
        original
            .on_view(
                &printed(&print(id, kst(SESSION, 9, 1), 50_000, 20_000)),
                &world.bars,
            )
            .unwrap();
    }
    let capture = kst(SESSION, 9, 15);
    original
        .on_view(&view(MarketId::Kr, OTHER, capture, vec![]), &world.bars)
        .unwrap();
    let saved = original.intraday_checkpoint(capture).unwrap();
    let wire = serde_json::to_value(&saved).unwrap();
    let mut recipient = world.derivation(0);
    let empty = recipient.intraday_checkpoint(capture).unwrap();
    for (path, replacement) in [
        ("/schema", json!("intraday_derivation.v9")),
        ("/configuration_hash", json!("not-the-config")),
        ("/tape_from_ns", json!(1)),
        ("/captured_at_ns", json!(capture + NS)),
        ("/instruments/1/last_print/0", json!(0)),
        ("/instruments/1/track/base_worst", json!("STALE")),
        ("/instruments/1/track/base_available", json!(null)),
        (
            "/instruments/1/track/tail/provenance/ingested_at_ns",
            json!(capture + NS),
        ),
        (
            "/instruments/1/track/tail/provenance/session_truncated",
            json!(true),
        ),
        ("/instruments/1/track/tail_hours/regular_open", json!(541)),
        ("/instruments/1/published_hours/regular_open", json!(541)),
        ("/instruments/1/track/tail", json!(null)),
        ("/instruments/1/published/route", json!("wrong-route")),
        (
            "/instruments/1/published/values/session_volume/raw",
            json!(-1),
        ),
        (
            "/instruments/1/published/values/turnover_floor/raw",
            json!(1),
        ),
        (
            "/instruments/1/published/codes/rvol_band",
            json!("CONFIRMED"),
        ),
        ("/boundaries/0/boundary_ns", json!(capture + NS)),
        // Inputs that are not the ones the publications state, of a basis
        // that is not an X-1 one, or no volume.
        ("/inputs/0/floor/0", json!(KR_FLOOR + 1)),
        ("/inputs/0/floor/1", json!("quantile_recalibrated")),
        ("/inputs/0/baseline/raw", json!(0)),
    ] {
        let mut changed = wire.clone();
        *changed.pointer_mut(path).unwrap() = replacement;
        let decoded: IntradayDerivationCheckpoint = serde_json::from_value(changed).unwrap();
        assert!(
            recipient
                .restore_intraday_checkpoint(&decoded, capture)
                .is_err(),
            "accepted {path}"
        );
        assert_eq!(
            recipient.intraday_checkpoint(capture).unwrap(),
            empty,
            "partial mutation on {path}"
        );
    }
    for key in ["instruments", "boundaries", "inputs"] {
        let mut changed = wire.clone();
        let rows = changed[key].as_array_mut().unwrap();
        rows.push(rows[0].clone());
        let decoded: IntradayDerivationCheckpoint = serde_json::from_value(changed).unwrap();
        assert!(
            recipient
                .restore_intraday_checkpoint(&decoded, capture)
                .is_err()
        );
        assert_eq!(recipient.intraday_checkpoint(capture).unwrap(), empty);
    }
    let mut wrong_config = world.derivation(1);
    assert!(
        wrong_config
            .restore_intraday_checkpoint(&saved, capture)
            .is_err()
    );
    recipient
        .restore_intraday_checkpoint(&saved, capture)
        .unwrap();
    assert_eq!(recipient.intraday_checkpoint(capture).unwrap(), saved);
    assert!(
        recipient
            .restore_intraday_checkpoint(&saved, capture)
            .is_err()
    );
    assert_eq!(recipient.intraday_checkpoint(capture).unwrap(), saved);
}

// ── time and calendar ───────────────────────────────────────────────────────

fn date(text: &str) -> NaiveDate {
    text.parse().expect("fixture date")
}

fn at(day: NaiveDate, hour: u32, minute: u32, offset_ns: i64) -> i64 {
    day.and_hms_opt(hour, minute, 0)
        .expect("fixture time")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("in range")
        - offset_ns
}

fn kst(day: &str, hour: u32, minute: u32) -> i64 {
    at(date(day), hour, minute, KST)
}

fn edt(day: &str, hour: u32, minute: u32) -> i64 {
    at(date(day), hour, minute, EDT)
}

fn time(unix_ns: i64) -> Time {
    Time {
        unix_ns,
        monotonic_ns: unix_ns - kst(KR_FIRST, 0, 0),
    }
}

const KR_FIRST: &str = "2024-01-02";
const KR_LAST: &str = "2026-06-30";
const KR_HOLIDAYS: [&str; 6] = [
    "2025-10-03",
    "2025-10-06",
    "2025-10-07",
    "2025-10-08",
    "2025-10-09",
    "2025-12-25",
];

fn open_days() -> BTreeSet<NaiveDate> {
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

/// The last `n` open days up to `last`, oldest first.
fn days_ending(last: &str, n: usize) -> Vec<NaiveDate> {
    let open = open_days();
    let mut days: Vec<NaiveDate> = open.range(..=date(last)).rev().take(n).copied().collect();
    assert_eq!(days.len(), n, "the calendar covers the fixture");
    days.reverse();
    days
}

// ── boot ────────────────────────────────────────────────────────────────────

fn market_of(route: &str) -> MarketId {
    if route.starts_with("us-") {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

fn document(routes: &[(&str, &str, &str)]) -> BootDocument {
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
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-derive-fixture-v1".into(),
            start: date(KR_FIRST),
            end: date(KR_LAST),
            open_days: open_days(),
        },
        us_revision: "nyse-derive-fixture-v1".into(),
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

/// Common truth with the weekly lane and every derived route.
fn declared(doc: &BootDocument) -> RuntimeComposition {
    composition(doc)
        .with_weekly_from_daily()
        .and_then(|truth| truth.with_derived_facts(&DECLARED))
        .expect("declared")
}

fn provider(id: &str) -> ProviderId {
    ProviderId::new(id).expect("provider")
}

fn fixed(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).expect("in contract")
}

// ── the daily history ───────────────────────────────────────────────────────

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-derive-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("scratch directory");
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `[open, high, low, close, volume]`.
type Row = [i64; 5];

/// The daily rows of `instrument` for `days`, each received at 16:05 KST.
fn rows(instrument: &str, days: &[NaiveDate], series: &[Row]) -> Vec<BarRow> {
    assert_eq!(days.len(), series.len());
    days.iter()
        .zip(series)
        .map(|(day, [open, high, low, close, volume])| {
            let received = at(*day, 16, 5, KST);
            BarRow {
                instrument_id: instrument.to_string(),
                market: "KR".to_string(),
                ts_ns: at(*day, 9, 0, KST),
                open: *open,
                high: *high,
                low: *low,
                close: *close,
                price_scale: 0,
                volume: *volume,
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

/// `gen_breakout_parity.py` `rectangle_base`: a 9,000/10,000 box whose judged
/// bar closes 10,100 on three times the volume (129 bars).
fn rectangle_base() -> Vec<Row> {
    let (lead_from, low, high, wick, volume) =
        (7_000_i64, 9_000_i64, 10_000_i64, 5_i64, 150_000_i64);
    let mut rows = Vec::new();
    let mut prev = lead_from;
    let target = low + 50;
    for i in 0..49 {
        let close = lead_from + (i * (target - lead_from)).div_euclid(48);
        rows.push(bar_row(prev, close, wick, volume));
        prev = close;
    }
    let close = low + 2 * wick;
    rows.push([prev, prev.max(close) + wick, low, close, volume]);
    prev = close;
    let mut pivots = Vec::new();
    for k in 0..8 {
        pivots.push((high, true));
        if k < 7 {
            pivots.push((low, false));
        }
    }
    let mut start = low;
    for (value, is_high) in pivots {
        for j in 1..6 {
            let close = if j < 5 {
                let close = start + ((value - start) * j).div_euclid(5);
                rows.push(bar_row(prev, close, wick, volume));
                close
            } else if is_high {
                let close = value - 2 * wick;
                rows.push([prev, value, prev.min(close) - wick, close, volume]);
                close
            } else {
                let close = value + 2 * wick;
                rows.push([prev, prev.max(close) + wick, value, close, volume]);
                close
            };
            prev = close;
        }
        start = value;
    }
    for close in [9_800, 9_600, 9_400] {
        rows.push(bar_row(prev, close, wick, volume));
        prev = close;
    }
    rows.push([9_400, 10_110, 9_390, 10_100, 450_000]);
    assert_eq!(rows.len(), 129);
    rows
}

/// `gen_breakout_parity.py` `momentum_base`: a rise with one 10,000 spike, a
/// tight 30-bar base and a bullish three-times-volume close of 9,950 (260
/// bars).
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

/// Days after the rectangle's breakout: under the box top, no new detection.
fn after_breakout() -> Vec<Row> {
    let mut prev = 10_100;
    [9_950, 9_960, 9_940, 9_955, 9_945, 9_950]
        .into_iter()
        .map(|close| {
            let row = bar_row(prev, close, 5, 150_000);
            prev = close;
            row
        })
        .collect()
}

/// A flat daily history: volume 1,000,000 every day.
fn flat(n: usize) -> Vec<Row> {
    vec![[50_000, 50_100, 49_900, 50_000, 1_000_000]; n]
}

fn bars_of(series: &[Row]) -> Vec<Bar> {
    series
        .iter()
        .enumerate()
        .map(|(k, [open, high, low, close, volume])| {
            Bar::new(
                k as i64,
                fixed(*open, 0),
                fixed(*high, 0),
                fixed(*low, 0),
                fixed(*close, 0),
                *volume,
            )
            .expect("a valid bar")
        })
        .collect()
}

/// A lake of daily rows, the composition that derives from them, and a store
/// the backfill warms.
struct World {
    doc: BootDocument,
    truth: RuntimeComposition,
    bars: BarStore,
    backfill: LakeDailyBackfill,
    _lake: Temp,
}

impl World {
    /// The lake of `rows` and a store keeping the setups scan's window of
    /// daily bars — what `STRUCTURE.SETUPS`, declared here, reads.
    fn new(rows: &[BarRow]) -> World {
        World::holding(rows, derived::SETUPS_WINDOW)
    }

    /// [`World::new`] with a store keeping `daily` `D1` bars.
    fn holding(rows: &[BarRow], daily: usize) -> World {
        World::holding_on(rows, daily, &ROUTES, &DECLARED)
    }

    /// [`World::holding`] on `routes`, deriving `facts`.
    fn holding_on(
        rows: &[BarRow],
        daily: usize,
        routes: &[(&str, &str, &str)],
        facts: &[&str],
    ) -> World {
        World::holding_with(rows, daily, routes, facts, &[])
    }

    /// [`World::holding_on`] whose generations state `lineage` too (each
    /// entry in the partition of its date's month).
    fn holding_with(
        rows: &[BarRow],
        daily: usize,
        routes: &[(&str, &str, &str)],
        facts: &[&str],
        lineage: &[String],
    ) -> World {
        let lake = Temp::new();
        let mut partitions: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
        for row in rows {
            let day = chrono::DateTime::from_timestamp_nanos(row.ts_ns + KST).date_naive();
            partitions
                .entry(format!("market=KR/tf=D1/period={}", &day.to_string()[..7]))
                .or_default()
                .push(row.clone());
        }
        let mut writer = LakeWriter::new(&lake.0, "fixture-derive");
        for (partition, rows) in partitions {
            let month = partition.rsplit('=').next().unwrap_or_default().to_string();
            let source_revisions = lineage
                .iter()
                .filter(|entry| {
                    entry
                        .split(':')
                        .nth(2)
                        .is_some_and(|day| day.starts_with(&month))
                })
                .cloned()
                .collect();
            writer
                .commit(&CommitUnit {
                    partition,
                    rows,
                    source_revisions,
                })
                .expect("committed");
        }
        let day_of =
            |row: &BarRow| chrono::DateTime::from_timestamp_nanos(row.ts_ns + KST).date_naive();
        let history = DailyHistory {
            root: lake.0.clone(),
            market: MarketId::Kr,
            route: "kr-d1".to_string(),
            provider: provider(KRX),
            ingest: IngestClock::Row,
            instruments: rows.iter().map(|row| row.instrument_id.clone()).collect(),
            from: rows.iter().map(day_of).min().expect("rows"),
            to: rows.iter().map(day_of).max().expect("rows"),
        };
        let doc = document(routes);
        let truth = composition(&doc)
            .with_weekly_from_daily()
            .and_then(|truth| truth.with_derived_facts(facts))
            .expect("declared");
        let bars = BarStore::from_capabilities(&builtin())
            .with_calendar(truth.calendar_handle(MarketId::Kr))
            .and_then(|store| store.with_calendar(truth.calendar_handle(MarketId::Us)))
            .and_then(|store| store.with_capacity(Timeframe::D1, daily))
            .and_then(|store| store.with_capacity(Timeframe::W1, 64))
            .and_then(|store| store.with_capacity(Timeframe::S1, 4_096))
            .and_then(|store| store.with_capacity(Timeframe::H1, 64))
            .expect("the store");
        let backfill = LakeDailyBackfill::new(&boot(&doc), history).expect("a backfill");
        World {
            doc,
            truth,
            bars,
            backfill,
            _lake: lake,
        }
    }

    /// Warms the store with every row knowable at `at_ns`.
    fn until(&mut self, at_ns: i64) {
        self.backfill
            .backfill(&mut self.bars, at_ns)
            .expect("backfilled");
    }

    fn derivation(&self, tape_from_ns: i64) -> Derivation {
        Derivation::new(&self.truth, &self.bars, tape_from_ns).expect("a derivation")
    }
}

/// A view of `instrument` at `at_ns` carrying `facts` — what a drained view
/// holds; the derivation reads nothing else of it.
fn view(market: MarketId, instrument: &str, at_ns: i64, facts: Vec<NormalizedFact>) -> TruthView {
    TruthView {
        market,
        instrument: instrument.to_string(),
        delivery_seq: 0,
        decision_at_ns: at_ns,
        session: None,
        calendar_revision: String::new(),
        session_revision: String::new(),
        semantic_config_hash: String::new(),
        clock_healthy: true,
        tape: None,
        capabilities: BTreeMap::new(),
        facts: facts
            .into_iter()
            .map(|fact| {
                let capability = ROUTES
                    .iter()
                    .find(|(route, _, _)| *route == fact.route)
                    .map(|(_, capability, _)| *capability)
                    .expect("a fixture route");
                (CapabilityId(capability.to_string()), Arc::new(fact))
            })
            .collect(),
    }
}

/// An `S1` print of `instrument` starting at `start_ns`: all four prices at
/// `close`, traded value `close × volume`, received 100 ms after its end.
fn print(instrument: &str, start_ns: i64, close: i64, volume: i64) -> NormalizedFact {
    let end = start_ns + NS;
    let us = instrument == APPLE;
    NormalizedFact {
        provider: provider(KIS),
        route: if us { "us-bars" } else { "kr-bars" }.to_string(),
        instrument: instrument.to_string(),
        market: if us { MarketId::Us } else { MarketId::Kr },
        occurred_at_ns: end,
        available_at_ns: end,
        ingested_at_ns: end + 100_000_000,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([
            ("open".to_string(), fixed(close, 0)),
            ("high".to_string(), fixed(close, 0)),
            ("low".to_string(), fixed(close, 0)),
            ("close".to_string(), fixed(close, 0)),
            ("volume".to_string(), fixed(volume, 0)),
            ("turnover".to_string(), fixed(close * volume, 0)),
        ]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// The view that drains `print`, 200 ms after its end.
fn printed(print: &NormalizedFact) -> TruthView {
    view(
        print.market,
        &print.instrument,
        print.occurred_at_ns + 200_000_000,
        vec![print.clone()],
    )
}

/// A completed `H1` bar of `instrument` ending at `end_ns`, closing at `close`.
fn hour_bar(instrument: &str, end_ns: i64, close: i64) -> NormalizedFact {
    NormalizedFact {
        provider: provider(KIS),
        route: "kr-h1".to_string(),
        instrument: instrument.to_string(),
        market: MarketId::Kr,
        occurred_at_ns: end_ns,
        available_at_ns: end_ns,
        ingested_at_ns: end_ns + NS,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([
            ("open".to_string(), fixed(close, 0)),
            ("high".to_string(), fixed(close, 0)),
            ("low".to_string(), fixed(close, 0)),
            ("close".to_string(), fixed(close, 0)),
            ("volume".to_string(), fixed(100, 0)),
        ]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// The facts on `route` among `facts`.
fn on<'f>(facts: &'f [NormalizedFact], route: &str) -> Vec<&'f NormalizedFact> {
    facts.iter().filter(|fact| fact.route == route).collect()
}

/// The single fact on `route` among `facts`.
fn one<'f>(facts: &'f [NormalizedFact], route: &str) -> &'f NormalizedFact {
    match on(facts, route).as_slice() {
        [fact] => fact,
        other => panic!("{route}: {} facts, one expected", other.len()),
    }
}

fn keys(fact: &NormalizedFact) -> BTreeSet<&str> {
    fact.values
        .keys()
        .chain(fact.codes.keys())
        .chain(fact.flags.keys())
        .map(String::as_str)
        .collect()
}

// ── daily facts ─────────────────────────────────────────────────────────────

/// The rectangle instrument's history through its breakout day, and the six
/// days after it.
fn rectangle_world() -> (World, Vec<Row>) {
    let (rows, series) = rectangle_rows();
    (World::new(&rows), series)
}

/// The lake rows of [`rectangle_world`] and its series.
fn rectangle_rows() -> (Vec<BarRow>, Vec<Row>) {
    let mut series = rectangle_base();
    let before = series.len();
    series.extend(after_breakout());
    let mut days = days_ending(BREAKOUT_DAY, before);
    days.extend(AFTER_DAYS.map(date));
    let mut rows = rows(RECT, &days, &series);
    // The breakout day, corrected that night: more volume, same prices.
    let mut correction = rows[before - 1].clone();
    correction.revision = 1;
    correction.volume = 460_000;
    correction.pit_available_at_ns = kst(BREAKOUT_DAY, 21, 0);
    correction.ingested_at_ns = Some(kst(BREAKOUT_DAY, 21, 0) + NS);
    rows.push(correction);
    (rows, series)
}

/// The daily features are the kernels over the store's `D1` lane at the
/// latest completed day, clocked at that day and ingested at the view; a
/// correction of the day also republishes changed input lineage, as its next
/// revision; the same day again publishes nothing; a view earlier than the
/// day's ingest derives nothing daily.
#[test]
fn daily_features_are_the_kernels_over_the_store_lane() {
    let (mut world, series) = rectangle_world();
    let evening = kst(BREAKOUT_DAY, 20, 0);
    world.until(evening);
    let lane = bars_of(&series[..129]);
    assert_eq!(world.bars.completed_len(RECT, Timeframe::D1), 129);

    // A view before the day's ingest: the store is ahead of it.
    let mut early = world.derivation(0);
    let out = early
        .on_view(
            &view(MarketId::Kr, RECT, kst(BREAKOUT_DAY, 16, 0), vec![]),
            &world.bars,
        )
        .expect("derived");
    assert!(out.is_empty(), "{out:?}");

    let mut derivation = world.derivation(0);
    let out = derivation
        .on_view(&view(MarketId::Kr, RECT, evening, vec![]), &world.bars)
        .expect("derived");
    let atr = wilder_atr(&lane, 14).expect("kernel").expect("warm");
    let fact = one(&out, "kr-atr");
    assert_eq!(fact.provider.as_str(), KRX);
    assert_eq!(fact.instrument, RECT);
    assert_eq!(fact.occurred_at_ns, kst(BREAKOUT_DAY, 15, 30));
    assert_eq!(fact.available_at_ns, kst(BREAKOUT_DAY, 16, 5));
    assert_eq!(fact.ingested_at_ns, evening);
    assert_eq!(fact.revision, 0);
    assert_eq!(fact.quality, Quality::Healthy);
    assert_eq!(
        fact.values,
        BTreeMap::from([(
            derived::ATR_14_KEY.to_string(),
            fixed_from_stat(atr.stat()).expect("finite")
        )])
    );
    // (19 × 150,000 + 450,000) / 20, exactly.
    let average = one(&out, "kr-avgvol");
    assert_eq!(
        average.values,
        BTreeMap::from([(derived::AVG_VOLUME_20_KEY.to_string(), fixed(165_000, 0))])
    );
    assert_eq!(
        avg_volume(&lane, 20).expect("kernel"),
        Some(165_000.0),
        "the kernel agrees"
    );

    // The same day again: nothing new.
    let again = derivation
        .on_view(
            &view(MarketId::Kr, RECT, evening + MINUTE, vec![]),
            &world.bars,
        )
        .expect("derived");
    assert!(again.is_empty(), "{again:?}");

    // Only the volume number moved, but the whole daily fact has a new
    // revision. Every consumer of that fact retains the corrected input id.
    let night = kst(BREAKOUT_DAY, 22, 0);
    world.until(night);
    let corrected = derivation
        .on_view(&view(MarketId::Kr, RECT, night, vec![]), &world.bars)
        .expect("derived");
    assert_eq!(
        corrected
            .iter()
            .map(|fact| fact.route.as_str())
            .collect::<Vec<_>>(),
        [
            "kr-atr",
            "kr-avgvol",
            "kr-breakout",
            "kr-setups",
            "kr-zones"
        ]
    );
    for updated in &corrected {
        let first = one(&out, &updated.route);
        assert_eq!(updated.revision, 1);
        assert_eq!(updated.quality, first.quality);
        assert_eq!(updated.flags, first.flags);
        assert_ne!(
            updated.codes[derived::BAR_INPUT_DIGEST],
            first.codes[derived::BAR_INPUT_DIGEST]
        );
        let mut expected_codes = first.codes.clone();
        expected_codes.insert(
            derived::BAR_INPUT_DIGEST.into(),
            updated.codes[derived::BAR_INPUT_DIGEST].clone(),
        );
        assert_eq!(updated.codes, expected_codes);
        if updated.route != "kr-avgvol" {
            assert_eq!(
                updated.values, first.values,
                "input lineage changes independently of numbers"
            );
        }
    }
    let average = one(&corrected, "kr-avgvol");
    assert_eq!(
        average.values[derived::AVG_VOLUME_20_KEY],
        fixed(165_500, 0)
    );
    assert_eq!(average.available_at_ns, kst(BREAKOUT_DAY, 21, 0));
}

/// Correcting an older input must update the mean even when the latest D1
/// interval/revision did not change. Its availability is the correction's.
#[test]
fn an_older_daily_correction_invalidates_the_dependency_window() {
    let days = days_ending(HISTORY_END, 25);
    let mut world = World::new(&rows(FLOW, &days, &flat(25)));
    let evening = kst(HISTORY_END, 20, 0);
    world.until(evening);
    let mut derivation = world.derivation(0);
    let first = derivation
        .on_view(&view(MarketId::Kr, FLOW, evening, vec![]), &world.bars)
        .expect("derived");
    assert_eq!(
        one(&first, "kr-avgvol").values[derived::AVG_VOLUME_20_KEY],
        fixed(1_000_000, 0)
    );
    let tail = world
        .bars
        .latest_completed(FLOW, Timeframe::D1)
        .expect("tail")
        .provenance;
    let capability = CapabilityId("OHLCV.D1".into());
    let mut correction = stock_host::composition::lake_daily::daily_fact(
        &rows(FLOW, &days, &flat(25))[10],
        world.bars.calendar(MarketId::Kr).expect("calendar"),
        "kr-d1",
        provider(KRX),
        evening + MINUTE,
    )
    .expect("fact");
    correction
        .values
        .insert("volume".into(), fixed(3_000_000, 0));
    correction.revision = 1;
    correction.available_at_ns = evening + MINUTE;
    world
        .bars
        .admit(&capability, &correction, evening + MINUTE)
        .expect("admit");
    assert_eq!(
        world
            .bars
            .latest_completed(FLOW, Timeframe::D1)
            .expect("tail")
            .provenance,
        tail
    );
    let corrected = derivation
        .on_view(
            &view(MarketId::Kr, FLOW, evening + MINUTE, vec![]),
            &world.bars,
        )
        .expect("derived correction");
    let average = one(&corrected, "kr-avgvol");
    assert_eq!(
        average.values[derived::AVG_VOLUME_20_KEY],
        fixed(1_100_000, 0)
    );
    assert_eq!(average.revision, 1);
    assert_eq!(average.available_at_ns, evening + MINUTE);
    let no_change = derivation
        .on_view(
            &view(MarketId::Kr, FLOW, evening + 2 * MINUTE, vec![]),
            &world.bars,
        )
        .expect("same inputs");
    assert!(no_change.is_empty());
}

/// A healthy tail cannot restore an input still used by the calculation.
/// A verified higher-revision correction of that input can restore quality.
#[test]
fn a_degraded_day_degrades_what_is_derived_from_it() {
    let days = days_ending(HISTORY_END, 21);
    let mut rows = rows(FLOW, &days, &flat(21));
    rows[19].quality = "DEGRADED".to_string();
    let mut world = World::new(&rows);
    let mut derivation = world.derivation(0);
    let qualities = |out: &[NormalizedFact]| -> BTreeMap<String, Quality> {
        out.iter()
            .map(|fact| (fact.route.clone(), fact.quality))
            .collect()
    };
    let degraded_day = at(days[19], 20, 0, KST);
    world.until(degraded_day);
    let out = derivation
        .on_view(&view(MarketId::Kr, FLOW, degraded_day, vec![]), &world.bars)
        .expect("derived");
    assert_eq!(
        qualities(&out),
        BTreeMap::from([
            ("kr-atr".to_string(), Quality::Degraded),
            ("kr-avgvol".to_string(), Quality::Degraded),
            // 20 bars: not judged, the shortfall stated (lead 46 #2-5), on the same window.
            ("kr-setups".to_string(), Quality::Degraded),
            ("kr-zones".to_string(), Quality::Degraded),
        ])
    );
    let hour_end = at(days[20], 10, 0, KST);
    let out = derivation
        .on_view(
            &view(
                MarketId::Kr,
                FLOW,
                hour_end + NS,
                vec![hour_bar(FLOW, hour_end, 50_000)],
            ),
            &world.bars,
        )
        .expect("derived");
    assert_eq!(one(&out, "kr-zones").quality, Quality::Degraded);
    let healthy_day = at(days[20], 20, 0, KST);
    world.until(healthy_day);
    let out = derivation
        .on_view(&view(MarketId::Kr, FLOW, healthy_day, vec![]), &world.bars)
        .expect("derived");
    assert_eq!(qualities(&out).len(), 4);
    assert!(
        out.iter().all(|fact| fact.quality == Quality::Degraded),
        "{out:?}"
    );

    let corrected_at = healthy_day + MINUTE;
    rows[19].quality = "HEALTHY".to_string();
    let mut corrected = stock_host::composition::lake_daily::daily_fact(
        &rows[19],
        world.bars.calendar(MarketId::Kr).expect("calendar"),
        "kr-d1",
        provider(KRX),
        corrected_at,
    )
    .expect("fact");
    corrected.revision = 1;
    corrected.available_at_ns = corrected_at;
    world
        .bars
        .admit(&CapabilityId("OHLCV.D1".into()), &corrected, corrected_at)
        .expect("quality correction");
    let restored = derivation
        .on_view(&view(MarketId::Kr, FLOW, corrected_at, vec![]), &world.bars)
        .expect("corrected inputs");
    assert_eq!(restored.len(), 4);
    assert!(
        restored.iter().all(|fact| fact.quality == Quality::Healthy),
        "{restored:?}"
    );
    assert!(restored.iter().all(|fact| fact.revision == 1));
}

/// The daily facts of `rows` (MOM's lane) at [`BASIS_END`]'s evening, route →
/// quality, from a fresh derivation over the lake of `rows`.
fn mom_daily_qualities(rows: &[BarRow]) -> BTreeMap<String, Quality> {
    let mut world = World::new(rows);
    let mut derivation = world.derivation(0);
    let evening = kst(BASIS_END, 20, 0);
    world.until(evening);
    derivation
        .on_view(&view(MarketId::Kr, MOM, evening, vec![]), &world.bars)
        .expect("derived")
        .into_iter()
        .filter(|fact| fact.instrument == MOM)
        .map(|fact| (fact.route, fact.quality))
        .collect()
}

/// SB-32 (lead 46, 2026-10-12): a migrated KR history row is `DEGRADED` for
/// its series' gap label and absent traded value only (`stock-migrate`
/// `bars.rs` — `gap_count != 0` or unknown, `turnover` none), not for its
/// prices. One such row inside MOM's 260-bar lane decided the quality of every
/// daily fact discovery reads (`healthy_fact`: `STRUCTURE.BREAKOUT`,
/// `STRUCTURE.SETUPS`, `FEATURE.atr_14`) and of the others derived from it.
///
/// Golden first: before SB-32 they all read `DEGRADED`. Now the row's prices
/// read `HEALTHY` (`stock_data::volume_basis::TURNOVER_ABSENT_DAILY`), so the
/// lane's facts do; a `DEGRADED` exchange print in the same place still
/// degrades them.
#[test]
fn a_migrated_history_rows_gap_label_no_longer_decides_the_lanes_daily_facts() {
    let base = rows(MOM, &days_ending(BASIS_END, 260), &momentum_base());
    let healthy = mom_daily_qualities(&base);
    let routes = [
        "kr-atr",
        "kr-avgvol",
        "kr-breakout",
        "kr-setups",
        "kr-zones",
    ];
    for route in routes {
        assert_eq!(
            healthy.get(route),
            Some(&Quality::Healthy),
            "{route}: {healthy:?}"
        );
    }
    let mut migrated = base.clone();
    migrated[250].source_id = "krx_daily_history".to_string();
    migrated[250].quality = "DEGRADED".to_string();
    migrated[250].turnover = None;
    let read = mom_daily_qualities(&migrated);
    for route in routes {
        assert_eq!(
            read.get(route),
            Some(&Quality::Healthy),
            "{route}: {read:?}"
        );
    }
    let mut print = base.clone();
    print[250].quality = "DEGRADED".to_string();
    let read = mom_daily_qualities(&print);
    for route in routes {
        assert_eq!(
            read.get(route),
            Some(&Quality::Degraded),
            "{route}: {read:?}"
        );
    }
}

/// The mean drops a degraded input after twenty bars. The recursive Wilder
/// ATR retains the seed history, and the zones inherit that dependency.
#[test]
fn volume_quality_recovers_when_the_bad_input_leaves_its_window() {
    let days = days_ending(HISTORY_END, 41);
    let mut rows = rows(FLOW, &days, &flat(41));
    rows[19].quality = "DEGRADED".into();
    let mut world = World::new(&rows);
    let mut derivation = world.derivation(0);
    for (day, expected) in [(38, Quality::Degraded), (39, Quality::Healthy)] {
        let at_ns = at(days[day], 20, 0, KST);
        world.until(at_ns);
        let out = derivation
            .on_view(&view(MarketId::Kr, FLOW, at_ns, vec![]), &world.bars)
            .expect("derived");
        assert_eq!(one(&out, "kr-avgvol").quality, expected);
        assert_eq!(one(&out, "kr-atr").quality, Quality::Degraded);
        assert_eq!(one(&out, "kr-zones").quality, Quality::Degraded);
    }
}

/// A late correction outside the mean's twenty days must not become its
/// availability or quality. It remains an input to the recursive ATR.
#[test]
fn volume_metadata_excludes_an_old_correction_outside_its_window() {
    let days = days_ending(HISTORY_END, 25);
    let rows = rows(FLOW, &days, &flat(25));
    let mut world = World::new(&rows);
    let evening = kst(HISTORY_END, 20, 0);
    world.until(evening);
    let corrected_at = evening + MINUTE;
    let mut corrected = stock_host::composition::lake_daily::daily_fact(
        &rows[0],
        world.bars.calendar(MarketId::Kr).expect("calendar"),
        "kr-d1",
        provider(KRX),
        corrected_at,
    )
    .expect("fact");
    corrected.revision = 1;
    corrected.quality = Quality::Degraded;
    corrected.available_at_ns = corrected_at;
    world
        .bars
        .admit(&CapabilityId("OHLCV.D1".into()), &corrected, corrected_at)
        .expect("correction");
    let mut derivation = world.derivation(0);
    let out = derivation
        .on_view(&view(MarketId::Kr, FLOW, corrected_at, vec![]), &world.bars)
        .expect("derived");
    let mean = one(&out, "kr-avgvol");
    assert_eq!(mean.quality, Quality::Healthy);
    assert_eq!(mean.available_at_ns, kst(HISTORY_END, 16, 5));
    let atr = one(&out, "kr-atr");
    assert_eq!(atr.quality, Quality::Degraded);
    assert_eq!(atr.available_at_ns, corrected_at);
}

/// A used input revision is new knowledge even when its values and every
/// statistic are identical. Retransmissions and unused-window corrections
/// produce no additional mean revision; the recursive ATR retains its seed.
#[test]
fn an_unchanged_statistic_keeps_its_corrected_input_lineage() {
    let days = days_ending(HISTORY_END, 25);
    let rows = rows(FLOW, &days, &flat(25));
    let mut world = World::new(&rows);
    let evening = kst(HISTORY_END, 20, 0);
    world.until(evening);
    let mut derivation = world.derivation(0);
    let first = derivation
        .on_view(&view(MarketId::Kr, FLOW, evening, vec![]), &world.bars)
        .unwrap();
    let capability = CapabilityId("OHLCV.D1".into());
    let known = evening + MINUTE;
    let mut corrected = stock_host::composition::lake_daily::daily_fact(
        &rows[10],
        world.bars.calendar(MarketId::Kr).unwrap(),
        "kr-d1",
        provider(KRX),
        known,
    )
    .unwrap();
    corrected.revision = 1;
    corrected.available_at_ns = known;
    world.bars.admit(&capability, &corrected, known).unwrap();
    assert!(
        derivation
            .on_view(&view(MarketId::Kr, FLOW, known - NS, vec![]), &world.bars)
            .unwrap()
            .is_empty(),
        "future input identity is not published"
    );
    let revised = derivation
        .on_view(&view(MarketId::Kr, FLOW, known, vec![]), &world.bars)
        .unwrap();
    for route in ["kr-atr", "kr-avgvol"] {
        let before = one(&first, route);
        let after = one(&revised, route);
        assert_eq!(after.values, before.values);
        assert_eq!(after.quality, before.quality);
        assert_eq!(after.occurred_at_ns, before.occurred_at_ns);
        assert_eq!(after.available_at_ns, known);
        assert_eq!(after.revision, before.revision + 1);
        assert_ne!(
            after.codes[derived::BAR_INPUT_DIGEST],
            before.codes[derived::BAR_INPUT_DIGEST]
        );
        assert_eq!(
            after.codes[derived::BAR_INPUT_VERSION],
            derived::BAR_READ_SET_V1
        );
        assert_eq!(after.codes[derived::BAR_INPUT_DIGEST].len(), 64);
        assert!(
            after.codes[derived::BAR_INPUT_DIGEST]
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
    }
    corrected.ingested_at_ns = known + MINUTE;
    assert_eq!(
        world
            .bars
            .admit(&capability, &corrected, corrected.ingested_at_ns)
            .unwrap(),
        stock_host::composition::Admitted::Duplicate
    );
    assert!(
        derivation
            .on_view(
                &view(MarketId::Kr, FLOW, known + MINUTE, vec![]),
                &world.bars
            )
            .unwrap()
            .is_empty()
    );

    let later = known + 2 * MINUTE;
    let mut outside = stock_host::composition::lake_daily::daily_fact(
        &rows[0],
        world.bars.calendar(MarketId::Kr).unwrap(),
        "kr-d1",
        provider(KRX),
        later,
    )
    .unwrap();
    outside.revision = 1;
    outside.available_at_ns = later;
    world.bars.admit(&capability, &outside, later).unwrap();
    let out = derivation
        .on_view(&view(MarketId::Kr, FLOW, later, vec![]), &world.bars)
        .unwrap();
    assert!(
        on(&out, "kr-avgvol").is_empty(),
        "an unused row does not revise the mean's lineage"
    );
    let atr = one(&out, "kr-atr");
    assert_eq!(atr.values, one(&revised, "kr-atr").values);
    assert_eq!(atr.revision, 2);
    assert_ne!(
        atr.codes[derived::BAR_INPUT_DIGEST],
        one(&revised, "kr-atr").codes[derived::BAR_INPUT_DIGEST]
    );
}

/// A breakout is published on its day and republished — its level, base and
/// instant unchanged — at the daily closes of the five trading days after it,
/// holidays skipped; the sixth reads `false`, with nothing else.
#[test]
fn a_breakout_stays_live_for_five_trading_days_and_then_reads_false() {
    let (mut world, series) = rectangle_world();
    // The fixture: the box breaks out on its last bar, and nothing after it
    // fires again (the 52-week detector cannot evaluate 135 bars).
    let detection = rectangle(&bars_of(&series[..129]))
        .expect("kernel")
        .expect("the box breaks out");
    assert_eq!(detection.detector, Detector::Rectangle);
    for end in 130..=series.len() {
        let window = bars_of(&series[..end]);
        assert_eq!(rectangle(&window).expect("kernel"), None, "bar {end}");
        assert_eq!(momentum_52w(&window).expect("kernel"), None, "bar {end}");
    }

    let mut derivation = world.derivation(0);
    let detected_at = kst(BREAKOUT_DAY, 15, 30);
    for (k, day) in std::iter::once(BREAKOUT_DAY).chain(AFTER_DAYS).enumerate() {
        let evening = kst(day, 23, 0);
        world.until(evening);
        let out = derivation
            .on_view(&view(MarketId::Kr, RECT, evening, vec![]), &world.bars)
            .expect("derived");
        let breakout = one(&out, "kr-breakout");
        assert_eq!(breakout.occurred_at_ns, kst(day, 15, 30), "{day}");
        assert_eq!(breakout.revision, 0);
        if k <= 5 {
            assert_eq!(
                keys(breakout),
                BTreeSet::from([
                    derived::BREAKOUT_LEVEL,
                    derived::BASE_LOW,
                    derived::DETECTED_AT_NS,
                    derived::BREAKOUT_DETECTOR,
                    derived::BREAKOUT_DETECTED,
                    derived::BAR_INPUT_DIGEST,
                    derived::BAR_INPUT_VERSION,
                    derived::VOLUME_BASIS,
                ]),
                "{day}"
            );
            assert_eq!(breakout.values[derived::BREAKOUT_LEVEL], fixed(10_000, 0));
            assert_eq!(breakout.values[derived::BASE_LOW], fixed(9_000, 0));
            assert_eq!(
                breakout.values[derived::DETECTED_AT_NS],
                fixed(detected_at, 0)
            );
            assert_eq!(breakout.codes[derived::BREAKOUT_DETECTOR], "RECTANGLE");
            assert!(breakout.flags[derived::BREAKOUT_DETECTED]);
        } else {
            assert_eq!(
                keys(breakout),
                BTreeSet::from([
                    derived::BREAKOUT_DETECTED,
                    derived::BAR_INPUT_DIGEST,
                    derived::BAR_INPUT_VERSION,
                    derived::VOLUME_BASIS
                ]),
                "{day}"
            );
            assert!(!breakout.flags[derived::BREAKOUT_DETECTED]);
        }
    }

    // A restarted derivation finds the live detection in the history alone.
    let fresh_day = AFTER_DAYS[3];
    let (mut restarted, _) = rectangle_world();
    restarted.until(kst(fresh_day, 23, 0));
    let out = restarted
        .derivation(0)
        .on_view(
            &view(MarketId::Kr, RECT, kst(fresh_day, 23, 0), vec![]),
            &restarted.bars,
        )
        .expect("derived");
    let breakout = one(&out, "kr-breakout");
    assert_eq!(
        breakout.values[derived::DETECTED_AT_NS],
        fixed(detected_at, 0)
    );
}

/// The 52-week detector evaluates on 252 bars and not on 251: a breakout on
/// exactly 252 names it, and carries no base; one bar fewer reads `false`
/// (the rectangle, warm since 60 bars, does not fire on this series).
#[test]
fn the_52_week_detector_waits_for_its_252_bars() {
    let series = momentum_base();
    let full = &series[8..];
    let short = &series[9..];
    assert_eq!((full.len(), short.len()), (252, 251));
    assert!(momentum_52w(&bars_of(full)).expect("kernel").is_some());
    assert_eq!(rectangle(&bars_of(full)).expect("kernel"), None);
    // Nothing fires anywhere in the short series' live window.
    for end in short.len() - 5..=short.len() {
        let window = bars_of(&short[..end]);
        assert_eq!(momentum_52w(&window).expect("kernel"), None, "bar {end}");
        assert_eq!(rectangle(&window).expect("kernel"), None, "bar {end}");
    }

    let mut all = rows(MOM, &days_ending(BREAKOUT_DAY, 252), full);
    all.extend(rows(MOM_SHORT, &days_ending(BREAKOUT_DAY, 251), short));
    let mut world = World::new(&all);
    let evening = kst(BREAKOUT_DAY, 20, 0);
    world.until(evening);
    let mut derivation = world.derivation(0);

    let out = derivation
        .on_view(&view(MarketId::Kr, MOM, evening, vec![]), &world.bars)
        .expect("derived");
    let breakout = one(&out, "kr-breakout");
    assert_eq!(
        keys(breakout),
        BTreeSet::from([
            derived::BREAKOUT_LEVEL,
            derived::DETECTED_AT_NS,
            derived::BREAKOUT_DETECTOR,
            derived::BREAKOUT_DETECTED,
            derived::BAR_INPUT_DIGEST,
            derived::BAR_INPUT_VERSION,
            derived::VOLUME_BASIS,
        ]),
        "no base: the 52-week detector stamps none"
    );
    assert_eq!(breakout.codes[derived::BREAKOUT_DETECTOR], "MOMENTUM_52W");
    assert_eq!(breakout.values[derived::BREAKOUT_LEVEL], fixed(10_000, 0));
    // A KR lane before 2026-09-14 has no regular-session volume: the official daily one.
    assert_eq!(
        breakout.codes[derived::VOLUME_BASIS],
        derived::VOLUME_BASIS_DAILY
    );

    let out = derivation
        .on_view(&view(MarketId::Kr, MOM_SHORT, evening, vec![]), &world.bars)
        .expect("derived");
    let breakout = one(&out, "kr-breakout");
    assert_eq!(
        keys(breakout),
        BTreeSet::from([
            derived::BREAKOUT_DETECTED,
            derived::BAR_INPUT_DIGEST,
            derived::BAR_INPUT_VERSION,
            derived::VOLUME_BASIS
        ])
    );
    assert!(!breakout.flags[derived::BREAKOUT_DETECTED]);
}

/// Both detectors on one bar merge like the legacy ranker: the highest level
/// — here a tie, which keeps the first detector — and the lowest base.
#[test]
fn both_detectors_on_one_bar_merge_like_the_legacy_ranker() {
    let mut series: Vec<Row> = Vec::new();
    let mut prev = 6_000;
    for i in 0..130_i64 {
        let close = 6_000 + (i * 900) / 129;
        series.push(bar_row(prev, close, 5, 100_000));
        prev = close;
    }
    series.extend(rectangle_base());
    let bars = bars_of(&series);
    let momentum = momentum_52w(&bars)
        .expect("kernel")
        .expect("a 52-week breakout");
    let rectangle = rectangle(&bars).expect("kernel").expect("a box breakout");
    assert_eq!(momentum.breakout_level, fixed(10_000, 0));
    assert_eq!(momentum.base_low, None);
    assert_eq!(rectangle.breakout_level, fixed(10_000, 0));
    assert_eq!(rectangle.base_low, Some(fixed(9_000, 0)));

    let mut world = World::new(&rows(
        BOTH,
        &days_ending(BREAKOUT_DAY, series.len()),
        &series,
    ));
    let evening = kst(BREAKOUT_DAY, 20, 0);
    world.until(evening);
    let out = world
        .derivation(0)
        .on_view(&view(MarketId::Kr, BOTH, evening, vec![]), &world.bars)
        .expect("derived");
    let breakout = one(&out, "kr-breakout");
    assert_eq!(breakout.codes[derived::BREAKOUT_DETECTOR], "MOMENTUM_52W");
    assert_eq!(breakout.values[derived::BREAKOUT_LEVEL], fixed(10_000, 0));
    assert_eq!(breakout.values[derived::BASE_LOW], fixed(9_000, 0));
}

/// The zones are `nearest_support_zone` on the day's key levels — the weeks
/// before the day's own, the day's close, `ATR(14)` and the day's detections
/// — below the close, then below each completed hour's close; with nothing
/// below, only the anchor is published; an hour that ended before the day's
/// close is never judged on that close's levels.
#[test]
fn zones_are_the_nearest_support_below_the_close_and_follow_each_hour() {
    let (mut world, series) = rectangle_world();
    let evening = kst(BREAKOUT_DAY, 20, 0);
    world.until(evening);
    let calendar = world.truth.calendar_handle(MarketId::Kr);

    // The oracle: the same kernels over the same lanes.
    let lane = world
        .bars
        .bars(RECT, Timeframe::D1, 129)
        .expect("the lane")
        .to_vec();
    assert!(
        lane.iter()
            .zip(bars_of(&series[..129]))
            .all(|(held, fixture)| held.close() == fixture.close() && held.low() == fixture.low()),
        "the store holds the fixture"
    );
    let weeks_held = world.bars.completed_len(RECT, Timeframe::W1);
    let all_weeks = world
        .bars
        .bars(RECT, Timeframe::W1, weeks_held)
        .expect("weeks")
        .to_vec();
    let week_start = session_interval(Timeframe::W1, calendar.as_ref(), date(BREAKOUT_DAY))
        .expect("known")
        .expect("a week")
        .start_ns;
    let weeks: Vec<Bar> = all_weeks
        .into_iter()
        .filter(|bar| bar.ts_ns() < week_start)
        .collect();
    let atr = wilder_atr(&lane, 14).expect("kernel").expect("warm");
    let today: Vec<_> = [
        momentum_52w(&lane).expect("kernel"),
        rectangle(&lane).expect("kernel"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let close = fixed(10_100, 0);
    let levels = build_key_levels(
        &KeyLevelInputs {
            d1: &lane,
            w1: &weeks,
            price: close,
            atr: Some(atr),
            detections: &today,
        },
        None,
    )
    .expect("key levels");
    let zone_at = |anchor: Fixed| {
        nearest_support_zone(&levels, anchor, Some(atr), None, false).expect("kernel")
    };

    let mut derivation = world.derivation(0);
    // An hour of the day, delivered with the day: its close is older than the
    // day's levels, so it is not re-anchored on them.
    let out = derivation
        .on_view(
            &view(
                MarketId::Kr,
                RECT,
                evening,
                vec![hour_bar(RECT, kst(BREAKOUT_DAY, 14, 0), 10_000)],
            ),
            &world.bars,
        )
        .expect("derived");
    let zones = one(&out, "kr-zones");
    let zone = zone_at(close).expect("support below the breakout close");
    assert_eq!(zones.occurred_at_ns, kst(BREAKOUT_DAY, 15, 30));
    assert_eq!(zones.values[derived::ZONE_ANCHOR], close);
    assert_eq!(zones.values[derived::ZONE_LO], zone.lo);
    assert_eq!(zones.values[derived::ZONE_HI], zone.hi);
    assert_eq!(zones.codes[derived::ZONE_ROLE], zone.role.label());

    // The next morning's first hour.
    let hour_end = kst(AFTER_DAYS[0], 10, 0);
    let out = derivation
        .on_view(
            &view(
                MarketId::Kr,
                RECT,
                hour_end + 2 * NS,
                vec![hour_bar(RECT, hour_end, 9_950)],
            ),
            &world.bars,
        )
        .expect("derived");
    let zones = one(&out, "kr-zones");
    let zone = zone_at(fixed(9_950, 0)).expect("support below the hour");
    assert_eq!(zones.occurred_at_ns, hour_end);
    assert_eq!(zones.available_at_ns, hour_end);
    assert_eq!(zones.ingested_at_ns, hour_end + 2 * NS);
    assert_eq!(zones.values[derived::ZONE_LO], zone.lo);
    assert_eq!(zones.values[derived::ZONE_HI], zone.hi);

    // A corrected H1 revision with unchanged prices still changes the
    // re-anchor's actual input identity; it keeps the daily/prior-week seed.
    let mut corrected_hour = hour_bar(RECT, hour_end, 9_950);
    corrected_hour.revision = 1;
    corrected_hour.available_at_ns = hour_end + MINUTE;
    corrected_hour.ingested_at_ns = corrected_hour.available_at_ns;
    let updated = derivation
        .on_view(
            &view(
                MarketId::Kr,
                RECT,
                corrected_hour.ingested_at_ns,
                vec![corrected_hour.clone()],
            ),
            &world.bars,
        )
        .expect("H1 input correction");
    let corrected_zone = one(&updated, "kr-zones");
    assert_eq!(corrected_zone.values, zones.values);
    assert_eq!(corrected_zone.quality, zones.quality);
    assert_eq!(corrected_zone.revision, zones.revision + 1);
    assert_eq!(
        corrected_zone.available_at_ns,
        corrected_hour.available_at_ns
    );
    assert_ne!(
        corrected_zone.codes[derived::BAR_INPUT_DIGEST],
        zones.codes[derived::BAR_INPUT_DIGEST]
    );
    assert!(
        derivation
            .on_view(
                &view(
                    MarketId::Kr,
                    RECT,
                    corrected_hour.ingested_at_ns + NS,
                    vec![corrected_hour]
                ),
                &world.bars,
            )
            .unwrap()
            .is_empty()
    );

    // An hour closing under every level: the anchor alone.
    let low_end = kst(AFTER_DAYS[0], 11, 0);
    let out = derivation
        .on_view(
            &view(
                MarketId::Kr,
                RECT,
                low_end + 2 * NS,
                vec![hour_bar(RECT, low_end, 1_000)],
            ),
            &world.bars,
        )
        .expect("derived");
    assert_eq!(zone_at(fixed(1_000, 0)), None);
    let zones = one(&out, "kr-zones");
    assert_eq!(
        keys(zones),
        BTreeSet::from([
            derived::ZONE_ANCHOR,
            derived::BAR_INPUT_DIGEST,
            derived::BAR_INPUT_VERSION
        ])
    );
    assert_eq!(zones.values[derived::ZONE_ANCHOR], fixed(1_000, 0));
}

// ── confluence ──────────────────────────────────────────────────────────────

/// A completed `H1` bar of `instrument` ending at `end_ns`, closing at
/// `close`, `wick` above and below it.
fn ranged_hour(instrument: &str, end_ns: i64, close: i64, wick: i64) -> NormalizedFact {
    let mut fact = hour_bar(instrument, end_ns, close);
    fact.values.insert("high".into(), fixed(close + wick, 0));
    fact.values.insert("low".into(), fixed(close - wick, 0));
    fact
}

/// The values and codes a `STRUCTURE.CONFLUENCE` fact of `set` carries, but
/// `conf_sources` and the input lineage: the bands below nearest first
/// (`hi` descending), those above nearest first (`lo` ascending), five a
/// side, and the strongest band holding the anchor.
fn expected_confluence(
    set: &BandSet,
    hold: &level_engine::HoldInputs,
) -> (BTreeMap<String, Fixed>, BTreeMap<String, String>) {
    let mut values = BTreeMap::from([(derived::CONF_ANCHOR.to_string(), set.price)]);
    let mut codes = BTreeMap::from([
        (derived::CONF_WIDTH.to_string(), "PER_TF".to_string()),
        (
            derived::CONF_RULE.to_string(),
            level_engine::LEVEL_ENGINE_RULE.to_string(),
        ),
        (derived::VP_EVIDENCE.to_string(), "NOT_READY".to_string()),
        (
            derived::VP_EVIDENCE_CAUSE.to_string(),
            derived::VP_NO_LAKE_CAUSE.to_string(),
        ),
        (
            derived::HOLD_RULE_KEY.to_string(),
            level_engine::HOLD_RULE.to_string(),
        ),
        // Every term present in the fixture: only the market direction is out.
        (
            derived::HOLD_EXCLUDED.to_string(),
            derived::HOLD_MARKET_EXCLUDED.to_string(),
        ),
    ]);
    let scaled = |stat: f64| fixed((stat * 1000.0).round_ties_even() as i64, 3);
    let down = level_engine::side_pressure(hold, level_engine::BandSide::Below);
    let up = level_engine::side_pressure(hold, level_engine::BandSide::Above);
    for (key, stat) in [
        (derived::HOLD_APPROACH_RVOL, hold.approach_rvol),
        (derived::HOLD_MOMENTUM_ATR, hold.momentum_atr),
        (derived::HOLD_PRESSURE_DOWN, down),
        (derived::HOLD_PRESSURE_UP, up),
    ] {
        if let Some(stat) = stat {
            values.insert(key.to_string(), scaled(stat));
        }
    }
    let mut below: Vec<&Band> = set.below.iter().collect();
    below.sort_by_key(|band| std::cmp::Reverse((band.hi.raw(), band.lo.raw())));
    let mut above: Vec<&Band> = set.above.iter().collect();
    above.sort_by_key(|band| (band.lo.raw(), band.hi.raw()));
    let mut named: Vec<(String, &Band)> = Vec::new();
    for (k, band) in below.into_iter().take(5).enumerate() {
        named.push((format!("sup{}", k + 1), band));
    }
    for (k, band) in above.into_iter().take(5).enumerate() {
        named.push((format!("res{}", k + 1), band));
    }
    if let Some(band) = set.inside.first() {
        named.push(("in".to_string(), band));
    }
    for (name, band) in named {
        values.insert(format!("{name}_lo"), band.lo);
        values.insert(format!("{name}_hi"), band.hi);
        values.insert(
            format!("{name}_strength"),
            fixed((band.strength * 1000.0).round_ties_even() as i64, 3),
        );
        values.insert(
            format!("{name}_evidence_n"),
            fixed(band.evidence.len() as i64, 0),
        );
        codes.insert(format!("{name}_state"), band.state.code().to_string());
        let (id, intraday_only) = derived::band_id(band);
        codes.insert(format!("{name}_id"), id);
        if intraday_only {
            values.insert(format!("{name}_intraday_only"), fixed(1, 0));
        }
        let tfs: Vec<&str> = band.tfs.iter().map(|tf| tf.code()).collect();
        codes.insert(format!("{name}_tfs"), tfs.join("+"));
        let kinds: BTreeSet<_> = band.evidence.iter().map(|e| e.kind).collect();
        let kinds: Vec<&str> = kinds.into_iter().map(|kind| kind.code()).collect();
        codes.insert(format!("{name}_kinds"), kinds.join("+"));
        let pressure = if name.starts_with("sup") {
            down
        } else if name.starts_with("res") {
            up
        } else {
            None
        };
        if let Some(score) = level_engine::hold_score(band.strength, pressure) {
            values.insert(format!("{name}_hold"), scaled(score));
        }
    }
    (values, codes)
}

/// What every confluence fact of one day carries beside its bands: the
/// history it is short of and the day's trend keys.
struct DayKeys {
    history: Option<String>,
    values: BTreeMap<String, Fixed>,
    codes: BTreeMap<String, String>,
    /// The day's hold-score terms (every band's hold reads them).
    hold: level_engine::HoldInputs,
}

/// The keys of the kernel's `trend`, with `history`.
fn day_keys(
    history: Option<String>,
    trend: &level_engine::TrendQuality,
    hold: level_engine::HoldInputs,
) -> DayKeys {
    let mut values = BTreeMap::new();
    for (label, ppm) in &trend.slopes {
        let key = format!(
            "trend_slope_{}",
            label.to_ascii_lowercase().replace(':', "_")
        );
        values.insert(key, fixed(*ppm, 0));
    }
    if let Some(quality) = trend.quality {
        values.insert(
            derived::TREND_QUALITY.to_string(),
            fixed((quality * 1000.0).round_ties_even() as i64, 3),
        );
    }
    let code = |tf: &level_engine::TfStructure| match tf.structure {
        Some(known) => known.code().to_string(),
        None => format!("피벗 부족: 고점 {}/2 · 저점 {}/2", tf.highs, tf.lows),
    };
    let codes = BTreeMap::from([
        (derived::TREND_D1.to_string(), code(&trend.d1)),
        (derived::TREND_W1.to_string(), code(&trend.w1)),
    ]);
    DayKeys {
        history,
        values,
        codes,
        hold,
    }
}

/// `fact` is `set`'s datum with the day's keys and `more` codes, its
/// `conf_sources` naming `sources`, every input healthy (no `conf_degraded`).
fn assert_confluence(
    fact: &NormalizedFact,
    set: &BandSet,
    sources: &str,
    day: &DayKeys,
    more: &[(&str, String)],
) {
    let (mut values, mut codes) = expected_confluence(set, &day.hold);
    values.extend(day.values.clone());
    codes.extend(day.codes.clone());
    codes.extend(more.iter().map(|(k, v)| ((*k).to_string(), v.clone())));
    // No regular-session volume in this world: the hold terms read the stored
    // daily volume, on the daily fact and on each refold alike (46#2-1).
    codes.insert(
        derived::VOLUME_BASIS.to_string(),
        derived::VOLUME_BASIS_DAILY.to_string(),
    );
    values.insert(
        derived::CONF_AS_OF_NS.to_string(),
        fixed(fact.occurred_at_ns, 0),
    );
    let mut fact_values = fact.values.clone();
    let generation = fact_values
        .remove(derived::CONF_GENERATION)
        .expect("a generation");
    assert!(generation.raw() >= 1, "generation {generation:?}");
    assert_eq!(fact_values, values);
    let mut held = fact.codes.clone();
    assert_eq!(held.remove(derived::CONF_SOURCES).as_deref(), Some(sources));
    assert_eq!(
        held.remove(derived::CONF_HISTORY),
        day.history,
        "conf_history"
    );
    held.remove(derived::BAR_INPUT_DIGEST)
        .expect("input lineage");
    held.remove(derived::BAR_INPUT_VERSION)
        .expect("input lineage");
    assert_eq!(held, codes);
    assert!(fact.flags.is_empty());
}

/// `STRUCTURE.CONFLUENCE`'s support bands as the factory reads them
/// (`discovery.rs` `confluence_bands`): `sup1..5`, strength raw at scale 3.
fn fact_level_input(fact: &NormalizedFact) -> stock_strategy::lifecycle::LevelInput {
    use stock_strategy::lifecycle::{BandState, LevelBand, LevelInput};
    let mut bands = Vec::new();
    for k in 1_u8..=5 {
        let value = |field: &str| fact.values.get(&format!("sup{k}_{field}")).copied();
        let (Some(lo), Some(hi), Some(strength), Some(evidence_n)) = (
            value("lo"),
            value("hi"),
            value("strength"),
            value("evidence_n"),
        ) else {
            continue;
        };
        bands.push(LevelBand {
            k,
            lo,
            hi,
            strength: strength.normalize_to(3).expect("scale 3").raw(),
            evidence_n: u32::try_from(evidence_n.raw()).expect("count"),
            state: BandState::parse(&fact.codes[&format!("sup{k}_state")]).expect("state"),
            tfs: fact
                .codes
                .get(&format!("sup{k}_tfs"))
                .cloned()
                .unwrap_or_default(),
        });
    }
    LevelInput::Bands(bands)
}

/// The confluence bands are the level engine over the store's lanes: at the
/// day's close the W1 zones of the completed weeks before the day's own, the
/// D1 zones, the prior-period levels and the moving averages, folded around
/// the close with `ATR(14)` and the tick there; on each completed hour the
/// same evidence and the zones of the store's hour bars through it, folded
/// around the hour's close. A band that does not exist has no key; an hour
/// before the day's close is not taken; a derivation that binds no route
/// publishes none.
#[test]
fn confluence_is_the_level_engine_over_the_lanes_and_refolds_each_hour() {
    assert_eq!(
        DERIVED_CAPABILITIES.to_vec(),
        DECLARED
            .into_iter()
            .chain([derived::CONFLUENCE, derived::TIERS, derived::SETUPS_M15])
            .collect::<Vec<_>>(),
        "every derived capability is declared here or bound by a golden of its own"
    );
    let (rows, series) = rectangle_rows();
    let mut routes = ROUTES.to_vec();
    routes.push(CONF_ROUTE);
    let facts: Vec<&str> = DECLARED.into_iter().chain([derived::CONFLUENCE]).collect();
    let mut world = World::holding_on(&rows, derived::SETUPS_WINDOW, &routes, &facts);
    // The HOT names' quarter-hour lane.
    world.bars = std::mem::take(&mut world.bars)
        .with_capacity(Timeframe::M15, 64)
        .expect("an M15 lane");
    let evening = kst(BREAKOUT_DAY, 20, 0);
    world.until(evening);
    let calendar = world.truth.calendar_handle(MarketId::Kr);

    // The oracle's daily evidence: the kernels over the same lanes.
    let held = world.bars.completed_len(RECT, Timeframe::D1);
    let lane = world
        .bars
        .bars(RECT, Timeframe::D1, held)
        .expect("the lane")
        .to_vec();
    assert_eq!(lane.len(), 129);
    assert_eq!(
        lane.last().map(Bar::close),
        bars_of(&series[..129]).last().map(Bar::close)
    );
    let weeks_held = world.bars.completed_len(RECT, Timeframe::W1);
    let week_start = session_interval(Timeframe::W1, calendar.as_ref(), date(BREAKOUT_DAY))
        .expect("known")
        .expect("a week")
        .start_ns;
    let weeks: Vec<Bar> = world
        .bars
        .bars(RECT, Timeframe::W1, weeks_held)
        .expect("weeks")
        .iter()
        .filter(|bar| bar.ts_ns() < week_start)
        .cloned()
        .collect();
    let atr = wilder_atr(&lane, 14).expect("kernel").expect("warm");
    let daily = level_engine::daily_evidence(MarketId::Kr, &lane, &weeks, atr).expect("evidence");
    // The fixture is short of the 52-week high and the 30-week slope: says so.
    let mut short = Vec::new();
    if lane.len() < derived::CONF_D1_FULL {
        short.push(format!("일봉 {}/{}", lane.len(), derived::CONF_D1_FULL));
    }
    if weeks.len() < derived::CONF_W1_FULL {
        short.push(format!("주봉 {}/{}", weeks.len(), derived::CONF_W1_FULL));
    }
    assert!(!short.is_empty());
    let trend = level_engine::trend_quality(&lane, &weeks, &daily).expect("trend");
    assert!(
        trend.quality.is_some(),
        "the fixture's averages have slopes"
    );
    let hold = level_engine::hold_inputs(&lane, atr, trend.quality).expect("hold");
    assert!(
        hold.approach_rvol.is_some() && hold.momentum_atr.is_some(),
        "every hold term in the fixture"
    );
    let keys_of_day = day_keys(Some(short.join(" · ")), &trend, hold);
    // No lake in this world: no anchored VWAP, named (and no session profile).
    let no_avwap = (
        derived::AVWAP_MISSING,
        format!("AVWAP_NO_LAKE: {}", derived::VP_NO_LAKE_CAUSE),
    );
    // A refold whose session the store holds no intraday bar of.
    let no_intraday = |m15: usize| {
        vec![
            no_avwap.clone(),
            (derived::INTRA_RESOLUTION, "INTRA_FROM_M15".to_string()),
            (derived::INTRA_SOURCES, "NONE".to_string()),
            (
                derived::INTRA_MISSING,
                format!(
                    "NO_SESSION_BARS: no completed M15 bar of the session yet; \
                     M15_NO_LIVE_BREAK: {m15} M15 bars: no swing break whose level still holds"
                ),
            ),
        ]
    };
    let sources_of = |extra: &[level_engine::Evidence]| {
        let all: Vec<level_engine::Evidence> = daily.iter().chain(extra).cloned().collect();
        derived::conf_sources(&all)
    };
    let fold = |anchor: Fixed, extra: &[level_engine::Evidence]| -> BandSet {
        let evidence: Vec<level_engine::Evidence> = daily.iter().chain(extra).cloned().collect();
        let tick = tick_size(MarketId::Kr, anchor).expect("a tick");
        level_engine::build_bands(anchor, atr, tick, &evidence, BandWidth::PER_TF).expect("bands")
    };

    // The day's close.
    let mut derivation = world.derivation(0);
    let out = derivation
        .on_view(&view(MarketId::Kr, RECT, evening, vec![]), &world.bars)
        .expect("derived");
    let close = lane.last().expect("a day").close();
    let day = one(&out, "kr-conf");
    assert_eq!(day.occurred_at_ns, kst(BREAKOUT_DAY, 15, 30));
    assert_eq!(day.ingested_at_ns, evening);
    let set = fold(close, &[]);
    assert!(
        !set.below.is_empty(),
        "a support band below the breakout close"
    );
    assert!(
        set.below
            .iter()
            .all(|band| band.tfs.iter().all(|tf| *tf != PivotTimeframe::H1))
    );
    let daily_sources = sources_of(&[]);
    assert_confluence(
        day,
        &set,
        &daily_sources,
        &keys_of_day,
        std::slice::from_ref(&no_avwap),
    );
    // The desk draws on the bands the runner publishes (lead 46): the factory's
    // level input made from the set equals the one read back from the fact.
    assert_eq!(
        derived::level_input_of(&set).expect("level input"),
        fact_level_input(day),
        "desk and runner read the same support bands"
    );
    // The zones' own fact is unchanged beside it.
    assert_eq!(one(&out, "kr-zones").values[derived::ZONE_ANCHOR], close);

    // An hour of the day, delivered after it: older than the day's fact.
    let early = ranged_hour(RECT, kst(BREAKOUT_DAY, 14, 0), 10_000, 20);
    let out = derivation
        .on_view(
            &view(MarketId::Kr, RECT, evening + NS, vec![early]),
            &world.bars,
        )
        .expect("derived");
    assert!(on(&out, "kr-conf").is_empty());

    // Four sessions of hours, a 6 % zigzag: up six hours, down six, ...
    let sessions = &AFTER_DAYS[..4];
    let mut hours = Vec::new();
    let mut price = 9_700;
    for (i, session) in sessions.iter().enumerate() {
        for hour in 10..=15 {
            let step = (i * 6 + (hour as usize - 10)) / 6;
            price += if step.is_multiple_of(2) { 100 } else { -100 };
            hours.push(ranged_hour(RECT, kst(session, hour, 0), price, 20));
        }
    }
    let mut last = None;
    for (k, hour) in hours.iter().enumerate() {
        let at = hour.ingested_at_ns + NS;
        let hour_view = view(MarketId::Kr, RECT, at, vec![hour.clone()]);
        assert!(
            world
                .bars
                .observe(&hour_view)
                .iter()
                .all(|(_, admitted)| admitted.is_ok()),
            "the store takes hour {k}"
        );
        let out = derivation
            .on_view(&hour_view, &world.bars)
            .expect("derived");
        let fact = one(&out, "kr-conf").clone();
        assert_eq!(fact.occurred_at_ns, hour.occurred_at_ns);
        let taken = world.bars.completed_len(RECT, Timeframe::H1);
        assert_eq!(taken, k + 1);
        let lane_h1 = world
            .bars
            .bars(RECT, Timeframe::H1, taken)
            .expect("hours")
            .to_vec();
        let h1 = level_engine::tf_zone_evidence(PivotTimeframe::H1, &lane_h1).expect("H1 zones");
        let anchor = hour.values["close"];
        let set = fold(anchor, &h1);
        assert_confluence(&fact, &set, &sources_of(&h1), &keys_of_day, &no_intraday(0));
        last = Some((fact, h1));
    }
    let (fact, h1) = last.expect("hours");
    assert!(!h1.is_empty(), "the zigzag forms hour zones");
    assert!(
        fact.codes
            .iter()
            .any(|(key, code)| key.ends_with("_tfs") && code.split('+').any(|tf| tf == "H1")),
        "an hour zone is in a listed band: {:?}",
        fact.codes
    );

    // The quarter hours of the next session: each M15 bar folds the H1 and
    // M15 zones through its end, around its own close; the view that also
    // carries the 10:00 hour is judged on the quarter.
    fn zones_through(
        bars: &BarStore,
        timeframe: Timeframe,
        pivot: PivotTimeframe,
        at: i64,
    ) -> Vec<level_engine::Evidence> {
        let lane: Vec<Bar> = bars
            .completed(RECT, timeframe)
            .take_while(|done| done.provenance.occurred_at_ns <= at)
            .map(|done| *done.bar)
            .collect();
        level_engine::tf_zone_evidence(pivot, &lane).expect("zones")
    }
    let quarter_day = AFTER_DAYS[4];
    let mut price = 9_800;
    for k in 0..12_i64 {
        let end = kst(quarter_day, 9, 15) + k * 15 * MINUTE;
        price += if (k / 4) % 2 == 0 { 40 } else { -40 };
        let mut quarter = ranged_hour(RECT, end, price, 10);
        quarter.route = "kr-m15".into();
        let mut quarter_view = view(MarketId::Kr, RECT, end + 2 * NS, vec![]);
        quarter_view
            .facts
            .insert(CapabilityId("OHLCV.M15".into()), Arc::new(quarter));
        if end == kst(quarter_day, 10, 0) {
            quarter_view.facts.insert(
                CapabilityId("OHLCV.H1".into()),
                Arc::new(ranged_hour(RECT, end, 9_000, 10)),
            );
        }
        assert!(
            world
                .bars
                .observe(&quarter_view)
                .iter()
                .all(|(_, admitted)| admitted.is_ok()),
            "the store takes quarter {k}"
        );
        let out = derivation
            .on_view(&quarter_view, &world.bars)
            .expect("derived");
        let fact = one(&out, "kr-conf");
        assert_eq!(fact.occurred_at_ns, end);
        let anchor = fixed(price, 0);
        assert_eq!(
            fact.values[derived::CONF_ANCHOR],
            anchor,
            "the quarter's close"
        );
        let mut extra = zones_through(&world.bars, Timeframe::H1, PivotTimeframe::H1, end);
        extra.extend(zones_through(
            &world.bars,
            Timeframe::M15,
            PivotTimeframe::M15,
            end,
        ));
        // The intraday evidence: the store keeps no M1/M5 lane here, so the
        // session's quarters (from 09:00 through the bar) and the M15 lane
        // from the daily lane's first bar, through the same kernel.
        let quarters: Vec<Bar> = world
            .bars
            .completed(RECT, Timeframe::M15)
            .take_while(|done| done.provenance.occurred_at_ns <= end)
            .map(|done| *done.bar)
            .collect();
        let lane_from = lane.first().expect("a day").ts_ns();
        let m15: Vec<Bar> = quarters
            .iter()
            .filter(|bar| bar.ts_ns() >= lane_from)
            .copied()
            .collect();
        let open = kst(quarter_day, 9, 0);
        let session: Vec<Bar> = m15
            .iter()
            .filter(|bar| bar.ts_ns() >= open)
            .copied()
            .collect();
        let intraday = intraday_evidence(&IntradayInput {
            market: MarketId::Kr,
            src: VpSource::M15,
            bar_ns: 15 * MINUTE,
            session: &session,
            session_start_ns: open,
            through_ns: end,
            m15: &m15,
            premarket: None,
            premarket_expected: false,
            tf_atr: wilder_atr(&m15, 14).expect("kernel"),
        })
        .expect("intraday");
        extra.extend(intraday.evidence.iter().cloned());
        let kinds: BTreeSet<&str> = intraday.evidence.iter().map(|e| e.kind.code()).collect();
        let mut more = vec![
            no_avwap.clone(),
            (derived::INTRA_RESOLUTION, "INTRA_FROM_M15".to_string()),
            (
                derived::INTRA_SOURCES,
                if kinds.is_empty() {
                    "NONE".to_string()
                } else {
                    kinds.into_iter().collect::<Vec<_>>().join("+")
                },
            ),
        ];
        if !intraday.missing.is_empty() {
            let missing: Vec<String> = intraday
                .missing
                .iter()
                .map(|(code, detail)| format!("{code}: {detail}"))
                .collect();
            more.push((derived::INTRA_MISSING, missing.join("; ")));
        }
        assert!(
            intraday
                .evidence
                .iter()
                .any(|e| e.kind == level_engine::EvidenceKind::SessionVwap),
            "the session's quarters give a VWAP"
        );
        assert_confluence(
            fact,
            &fold(anchor, &extra),
            &sources_of(&extra),
            &keys_of_day,
            &more,
        );
    }
    assert_eq!(world.bars.completed_len(RECT, Timeframe::M15), 12);

    // No route, no fact: the older goldens' derivation declares none.
    let (mut plain, _) = rectangle_world();
    plain.until(evening);
    let out = plain
        .derivation(0)
        .on_view(&view(MarketId::Kr, RECT, evening, vec![]), &plain.bars)
        .expect("derived");
    assert!(on(&out, "kr-conf").is_empty());
    assert_eq!(on(&out, "kr-zones").len(), 1);
}

/// 100 daily bars from Monday 2025-01-06 to Friday 2025-05-23 — twenty ISO
/// weeks — on a rising 30-day wave whose troughs fall on Fridays; the last
/// day dips under the troughs' trend line (and its zone), so the only
/// support below its close is the weekly swing low of the last trough's week.
fn weekly_wave() -> Vec<Row> {
    let mut rows = Vec::new();
    let mut prev = 10_000;
    for i in 0..100_i64 {
        let phase = (i + 21) % 30;
        let wave = if phase < 15 { phase } else { 30 - phase } * 133;
        let mut close = 10_000 + 10 * i + wave;
        if i == 99 {
            close -= 200;
        }
        rows.push(bar_row(prev, close, 5, 100_000));
        prev = close;
    }
    rows
}

/// Zones read the completed weeks **before** the day's own (the legacy drops
/// the latest week, `weekly_bars.py:102-122`): a Friday whose week's bar is
/// already in the store — a backfill, a restart — reads the levels a
/// continuous run read before that week's bar existed. Here the difference
/// is the whole weekly source: 19 weeks are under its 20-week minimum.
#[test]
fn zones_read_the_weeks_before_the_days_own() {
    let series = weekly_wave();
    let days = days_ending("2025-05-23", series.len());
    assert_eq!(days[0], date("2025-01-06"));
    let mut world = World::new(&rows(WAVE, &days, &series));
    let evening = kst("2025-05-23", 20, 0);
    world.until(evening);
    let weeks = world
        .bars
        .bars(WAVE, Timeframe::W1, 20)
        .expect("twenty weeks")
        .to_vec();
    assert_eq!(
        weeks[19].ts_ns(),
        kst("2025-05-19", 9, 0),
        "the day's own week"
    );
    let lane = world
        .bars
        .bars(WAVE, Timeframe::D1, 100)
        .expect("the lane")
        .to_vec();
    let atr = wilder_atr(&lane, 14).expect("kernel").expect("warm");
    let close = fixed(10_790, 0);
    let levels = |weeks: &[Bar]| {
        build_key_levels(
            &KeyLevelInputs {
                d1: &lane,
                w1: weeks,
                price: close,
                atr: Some(atr),
                detections: &[],
            },
            None,
        )
        .expect("key levels")
    };
    let (before, with_own) = (levels(&weeks[..19]), levels(&weeks));
    let zone =
        |levels| nearest_support_zone(&levels, close, Some(atr), None, false).expect("kernel");
    let (sliced, unsliced) = (zone(before), zone(with_own));
    assert!(before.weekly_support.is_none() && with_own.weekly_support.is_some());
    assert_ne!(sliced, unsliced, "the fixture tells the two apart");

    let out = world
        .derivation(0)
        .on_view(&view(MarketId::Kr, WAVE, evening, vec![]), &world.bars)
        .expect("derived");
    let zones = one(&out, "kr-zones");
    assert_eq!(zones.values[derived::ZONE_ANCHOR], close);
    assert_eq!(
        zones.values.get(derived::ZONE_LO).copied(),
        sliced.as_ref().map(|zone| zone.lo)
    );
    assert_eq!(
        zones.values.get(derived::ZONE_HI).copied(),
        sliced.as_ref().map(|zone| zone.hi)
    );
}

// ── session activity ────────────────────────────────────────────────────────

/// Weekly input quality reaches both daily zones and the next H1 anchor.
/// A not-yet-delivered correction to an excluded current week is irrelevant;
/// a correction to a prior week delays only the weekly-dependent zones.
#[test]
fn zones_carry_prior_week_quality_without_reading_the_current_week() {
    let mut series = weekly_wave();
    series.extend(flat(5));
    let days = days_ending("2025-05-30", series.len());
    for (bad, expected) in [(0, Quality::Degraded), (20, Quality::Healthy)] {
        let mut world = World::new(&rows(WAVE, &days, &series));
        let evening = kst("2025-05-30", 20, 0);
        world.until(evening);
        assert_eq!(world.bars.completed_len(WAVE, Timeframe::W1), 21);
        let held = world
            .bars
            .completed(WAVE, Timeframe::W1)
            .nth(bad)
            .expect("week");
        let known = evening + MINUTE;
        let correction = NormalizedFact {
            provider: provider(KRX),
            route: "kr-w1".into(),
            instrument: WAVE.into(),
            market: MarketId::Kr,
            occurred_at_ns: held.provenance.occurred_at_ns,
            available_at_ns: known,
            ingested_at_ns: known,
            revision: held.provenance.revision + 1,
            quality: Quality::Degraded,
            values: BTreeMap::from([
                ("open".into(), held.bar.open()),
                ("high".into(), held.bar.high()),
                ("low".into(), held.bar.low()),
                ("close".into(), held.bar.close()),
                ("volume".into(), fixed(held.bar.volume(), 0)),
            ]),
            codes: BTreeMap::new(),
            flags: BTreeMap::new(),
        };
        world
            .bars
            .admit(&CapabilityId("OHLCV.W1".into()), &correction, known)
            .expect("weekly correction");
        let mut derivation = world.derivation(0);
        let first = derivation
            .on_view(&view(MarketId::Kr, WAVE, evening, vec![]), &world.bars)
            .expect("before correction delivery");
        assert_eq!(one(&first, "kr-atr").quality, Quality::Healthy);
        assert_eq!(one(&first, "kr-avgvol").quality, Quality::Healthy);
        if bad == 0 {
            assert!(first.iter().all(|fact| fact.route != "kr-zones"));
            let known_facts = derivation
                .on_view(&view(MarketId::Kr, WAVE, known, vec![]), &world.bars)
                .expect("prior week becomes knowable");
            assert_eq!(known_facts.len(), 1);
            assert_eq!(one(&known_facts, "kr-zones").quality, expected);
            assert_eq!(one(&known_facts, "kr-zones").available_at_ns, known);
        } else {
            let zones = one(&first, "kr-zones");
            assert_eq!(zones.quality, expected);
            assert_eq!(zones.available_at_ns, kst("2025-05-30", 16, 5));
        }
        let hour_end = kst("2025-06-02", 10, 0);
        let anchored = derivation
            .on_view(
                &view(
                    MarketId::Kr,
                    WAVE,
                    hour_end + NS,
                    vec![hour_bar(WAVE, hour_end, 50_000)],
                ),
                &world.bars,
            )
            .expect("hourly anchor");
        assert_eq!(one(&anchored, "kr-zones").quality, expected);
    }
}

/// The session-activity world: 25 flat days for two instruments, 19 and 20
/// for two more, warmed through the Friday before the session.
fn session_world() -> World {
    let mut all = rows(FLOW, &days_ending(HISTORY_END, 25), &flat(25));
    // FLOW's own session day, on three times the volume: knowable from
    // 16:05 that day, and never part of that session's baseline.
    all.extend(rows(
        FLOW,
        &[date(SESSION)],
        &[[50_000, 50_100, 49_900, 50_000, 3_000_000]],
    ));
    all.extend(rows(OTHER, &days_ending(HISTORY_END, 25), &flat(25)));
    all.extend(rows(THIN, &days_ending(HISTORY_END, 19), &flat(19)));
    all.extend(rows(ENOUGH, &days_ending(HISTORY_END, 20), &flat(20)));
    // LATE's last history day reached the lake only at 10:30 on the session.
    let mut late = rows(LATE, &days_ending(HISTORY_END, 25), &flat(25));
    let last = late.last_mut().expect("rows");
    last.pit_available_at_ns = kst(SESSION, 10, 30);
    last.ingested_at_ns = Some(kst(SESSION, 10, 30) + NS);
    all.extend(late);
    let mut world = World::new(&all);
    world.until(kst(HISTORY_END, 20, 0));
    world
}

/// The pace the kernel computes for `volume` measured at `at_ns`.
fn pace(world: &World, volume: i64, at_ns: i64) -> Fixed {
    let calendar = world.truth.calendar_handle(MarketId::Kr);
    rvol_pace(
        Some(fixed(volume, 0)),
        Some(fixed(1_000_000, 0)),
        session_elapsed_fraction(calendar.as_ref(), MarketId::Kr, at_ns),
    )
    .expect("kernel")
    .expect("a pace")
}

/// The X-1 floor the KR session-activity tests measure against: 2,807,000,000
/// won on the regular basis.
const KR_FLOOR: i64 = 2_807_000_000;

/// The inputs of a KR session-activity test: the flat history's
/// 1,000,000-share baseline and [`KR_FLOOR`].
fn kr_inputs() -> SessionInputs {
    SessionInputs {
        baseline: BaselineTerms::Ready(fixed(1_000_000, 0)),
        floor: FloorTerms::Ready {
            floor_raw: KR_FLOOR,
            basis: "regular_quantile_recalibrated",
        },
    }
}

/// `derivation` with [`kr_inputs`] for every KR instrument of the session
/// world on each of `days` — what the runner sets at a session's first
/// measurement (`runner.rs`, `regular_sessions.rs`).
fn measured(mut derivation: Derivation, days: &[&str]) -> Derivation {
    for day in days {
        for id in [FLOW, OTHER, THIN, ENOUGH, LATE] {
            derivation
                .set_session_inputs(id, MarketId::Kr, date(day), kr_inputs())
                .expect("inputs");
        }
    }
    derivation
}

/// Checks one session-activity fact against its volume, turnover and pace.
fn assert_activity(
    world: &World,
    fact: &NormalizedFact,
    measured_at_ns: i64,
    session_day: &str,
    volume: i64,
    turnover: Option<i64>,
) {
    let rvol = pace(world, volume, measured_at_ns);
    assert_eq!(fact.route, "kr-session");
    assert_eq!(fact.provider.as_str(), KIS);
    assert_eq!(fact.occurred_at_ns, measured_at_ns);
    assert_eq!(fact.values[derived::SESSION_VOLUME], fixed(volume, 0));
    assert_eq!(
        fact.values.get(derived::SESSION_TURNOVER).copied(),
        turnover.map(|raw| fixed(raw, 0))
    );
    assert_eq!(fact.values[derived::TURNOVER_FLOOR], fixed(KR_FLOOR, 0));
    assert_eq!(
        fact.codes[derived::TURNOVER_FLOOR_BASIS],
        "regular_quantile_recalibrated"
    );
    assert_eq!(fact.codes[derived::RVOL_BASELINE_BASIS], "regular_session");
    assert_eq!(
        fact.values[derived::SESSION_START_NS],
        fixed(kst(session_day, 9, 0), 0)
    );
    assert_eq!(fact.values[derived::TICK_RVOL], rvol);
    assert_eq!(
        fact.codes.get(derived::RVOL_BAND).map(String::as_str),
        rvol_band(rvol, &RVOL_BANDS_COLD_START).map(|band| band.code())
    );
}

/// Each admitted print publishes the regular-session pace at its end: the
/// session's summed volume and turnover over the session's baseline, its X-1
/// floor with its basis, the band; a correction of the latest print replaces
/// it as the next revision; a print outside continuous matching publishes
/// nothing and adds nothing.
#[test]
fn session_activity_is_the_regular_session_pace_at_each_print() {
    let world = session_world();
    let mut derivation = measured(world.derivation(0), &[SESSION]);

    let first = print(FLOW, kst(SESSION, 9, 0), 50_000, 10_000);
    let out = derivation
        .on_view(&printed(&first), &world.bars)
        .expect("derived");
    let fact = one(&out, "kr-session");
    assert_activity(
        &world,
        fact,
        first.occurred_at_ns,
        SESSION,
        10_000,
        Some(500_000_000),
    );
    // 10,000 / 1,000,000 / 0.05 (the elapsed floor) = 0.2: WEAK.
    assert_eq!(fact.values[derived::TICK_RVOL], fixed(2_000, 4));
    assert_eq!(fact.codes[derived::RVOL_BAND], "WEAK");
    assert_eq!(fact.available_at_ns, first.occurred_at_ns);
    assert_eq!(fact.ingested_at_ns, first.occurred_at_ns + 200_000_000);
    assert_eq!(fact.quality, Quality::Healthy);
    assert_eq!(fact.revision, 0);

    let second = print(FLOW, kst(SESSION, 10, 57), 50_100, 590_000);
    let out = derivation
        .on_view(&printed(&second), &world.bars)
        .expect("derived");
    let turnover = 500_000_000 + 50_100 * 590_000;
    assert_activity(
        &world,
        one(&out, "kr-session"),
        second.occurred_at_ns,
        SESSION,
        600_000,
        Some(turnover),
    );
    assert_eq!(
        one(&out, "kr-session").codes[derived::RVOL_BAND],
        "CONFIRMED"
    );

    // A late tick corrects the latest print.
    let mut correction = print(FLOW, kst(SESSION, 10, 57), 50_100, 600_000);
    correction.revision = 1;
    let out = derivation
        .on_view(&printed(&correction), &world.bars)
        .expect("derived");
    let fact = one(&out, "kr-session");
    assert_eq!(fact.revision, 1);
    assert_activity(
        &world,
        fact,
        correction.occurred_at_ns,
        SESSION,
        610_000,
        Some(500_000_000 + 50_100 * 600_000),
    );
    // The same view again: nothing.
    assert!(
        derivation
            .on_view(&printed(&correction), &world.bars)
            .expect("derived")
            .is_empty()
    );

    // The closing auction prints outside continuous matching.
    let auction = print(FLOW, kst(SESSION, 15, 25), 50_200, 7_777);
    let out = derivation
        .on_view(&printed(&auction), &world.bars)
        .expect("derived");
    assert!(on(&out, "kr-session").iter().all(|fact| {
        fact.occurred_at_ns != auction.occurred_at_ns
            && fact.values[derived::SESSION_VOLUME] == fixed(610_000, 0)
    }));
}

/// Session turnover is published at the market money scale — whole won —
/// floored when the prints carry a finer grid, so a floor comparison never
/// passes on a rounded-up sum.
#[test]
fn session_turnover_is_floored_onto_the_money_scale() {
    let world = session_world();
    let mut derivation = world.derivation(0);
    let mut fine = print(ENOUGH, kst(SESSION, 10, 0), 0, 3);
    for field in ["open", "high", "low", "close"] {
        fine.values.insert(field.to_string(), fixed(500_005, 1));
    }
    // 50,000.5 × 3 = 150,001.5 won.
    fine.values
        .insert("turnover".to_string(), fixed(1_500_015, 1));
    let out = derivation
        .on_view(&printed(&fine), &world.bars)
        .expect("derived");
    let fact = one(&out, "kr-session");
    assert_eq!(fact.values[derived::SESSION_TURNOVER], fixed(150_001, 0));
    assert_eq!(fact.values[derived::SESSION_VOLUME], fixed(3, 0));
}

/// A store warmed past the view — history ingested after the view's instant —
/// derives nothing from that history: no daily fact from a daily bar not yet
/// ingested (the session activity reads no daily bar: it is measured). From
/// the instant it was ingested on, the daily facts are derived.
#[test]
fn a_store_warmed_past_the_view_derives_nothing_from_it() {
    let mut world = session_world();
    world.until(kst(SESSION, 11, 0));
    assert_eq!(world.bars.completed_len(LATE, Timeframe::D1), 25);
    let mut derivation = world.derivation(0);
    let out = derivation
        .on_view(
            &printed(&print(LATE, kst(SESSION, 10, 0), 50_000, 4_000)),
            &world.bars,
        )
        .expect("derived");
    assert!(out.iter().all(|fact| fact.route == "kr-session"), "{out:?}");
    assert_eq!(on(&out, "kr-session").len(), 1);

    // The same view carries the session's first hour, which completed at
    // 10:00 — before its day's levels were knowable at 10:30.
    let out = derivation
        .on_view(
            &view(
                MarketId::Kr,
                LATE,
                kst(SESSION, 10, 31),
                vec![hour_bar(LATE, kst(SESSION, 10, 0), 50_000)],
            ),
            &world.bars,
        )
        .expect("derived");
    assert_eq!(one(&out, "kr-atr").occurred_at_ns, kst(HISTORY_END, 15, 30));
    assert_eq!(one(&out, "kr-atr").available_at_ns, kst(SESSION, 10, 30));
    let activity = one(&out, "kr-session");
    assert_eq!(activity.occurred_at_ns, kst(SESSION, 10, 30));
    assert_eq!(activity.values[derived::SESSION_VOLUME], fixed(4_000, 0));
    assert_eq!(activity.available_at_ns, kst(SESSION, 10, 30));
    let hour_zones = on(&out, "kr-zones")
        .into_iter()
        .find(|fact| fact.occurred_at_ns == kst(SESSION, 10, 0))
        .expect("the hour's zones");
    assert_eq!(hour_zones.available_at_ns, kst(SESSION, 10, 30));
}

/// A quiet instrument is re-measured at each `M15` boundary a view passes —
/// any instrument's view — from its accumulator, clocked at the boundary;
/// once per boundary. A print delivered after a later measurement is not
/// published at its own older instant, but it counts from then on; and the
/// session is measured against its own inputs to its completion.
#[test]
fn a_quiet_instrument_is_remeasured_at_each_m15_boundary() {
    let mut world = session_world();
    let mut derivation = measured(world.derivation(0), &[SESSION]);
    let last = print(FLOW, kst(SESSION, 10, 57), 50_000, 600_000);
    derivation
        .on_view(&printed(&last), &world.bars)
        .expect("derived");

    // Another instrument's view at 11:15:30.
    let passing = kst(SESSION, 11, 15) + 30 * NS;
    let out = derivation
        .on_view(&view(MarketId::Kr, OTHER, passing, vec![]), &world.bars)
        .expect("derived");
    let fact = one(&out, "kr-session");
    assert_eq!(fact.instrument, FLOW);
    assert_activity(
        &world,
        fact,
        kst(SESSION, 11, 15),
        SESSION,
        600_000,
        Some(50_000 * 600_000),
    );
    assert_eq!(fact.available_at_ns, kst(SESSION, 11, 15));
    assert_eq!(fact.ingested_at_ns, passing);

    // A print of 11:14:58 delivered only at 11:15:40: older than the 11:15
    // measurement, so not published at its own instant.
    let mut late = print(FLOW, kst(SESSION, 11, 14) + 58 * NS, 50_000, 1_000);
    late.available_at_ns = kst(SESSION, 11, 15) + 39 * NS;
    late.ingested_at_ns = late.available_at_ns;
    let out = derivation
        .on_view(
            &view(
                MarketId::Kr,
                FLOW,
                kst(SESSION, 11, 15) + 40 * NS,
                vec![late],
            ),
            &world.bars,
        )
        .expect("derived");
    assert!(on(&out, "kr-session").is_empty(), "{out:?}");

    // The same boundary again: nothing; the next one: once more, the late
    // print counted.
    let out = derivation
        .on_view(
            &view(MarketId::Kr, OTHER, kst(SESSION, 11, 20), vec![]),
            &world.bars,
        )
        .expect("derived");
    assert!(on(&out, "kr-session").is_empty());
    let out = derivation
        .on_view(
            &view(MarketId::Kr, OTHER, kst(SESSION, 11, 30) + NS, vec![]),
            &world.bars,
        )
        .expect("derived");
    let fact = one(&out, "kr-session");
    assert_activity(
        &world,
        fact,
        kst(SESSION, 11, 30),
        SESSION,
        601_000,
        Some(50_000 * 601_000),
    );
    assert_eq!(fact.available_at_ns, kst(SESSION, 11, 30));

    // After the session's completion — with the session's own daily bar in
    // the store — re-measured at the completion, once, against the session's
    // baseline.
    world.until(kst(SESSION, 17, 0));
    assert_eq!(world.bars.completed_len(FLOW, Timeframe::D1), 26);
    let out = derivation
        .on_view(
            &view(MarketId::Kr, OTHER, kst(SESSION, 18, 0), vec![]),
            &world.bars,
        )
        .expect("derived");
    let fact = one(&out, "kr-session");
    assert_eq!(fact.occurred_at_ns, kst(SESSION, 15, 30));
    // The whole session elapsed: the raw ratio 601,000 / 1,000,000.
    assert_eq!(fact.values[derived::TICK_RVOL], fixed(6_010, 4));
}

/// A new session never reads the previous one's totals: before the
/// instrument prints in it, a boundary measures the new session with nothing
/// admitted (the old accumulator is refused, not paired with the new clock);
/// a pre-market print opens it with nothing; the first admitted print counts
/// from zero.
#[test]
fn a_new_session_never_reuses_the_previous_sessions_totals() {
    let world = session_world();
    let mut derivation = measured(world.derivation(0), &[SESSION, NEXT_SESSION]);
    derivation
        .on_view(
            &printed(&print(FLOW, kst(SESSION, 10, 0), 50_000, 600_000)),
            &world.bars,
        )
        .expect("derived");

    let out = derivation
        .on_view(
            &view(
                MarketId::Kr,
                OTHER,
                kst(NEXT_SESSION, 9, 15) + 10 * NS,
                vec![],
            ),
            &world.bars,
        )
        .expect("derived");
    let fact = one(&out, "kr-session");
    assert_eq!(fact.occurred_at_ns, kst(NEXT_SESSION, 9, 15));
    assert_eq!(
        fact.values[derived::SESSION_START_NS],
        fixed(kst(NEXT_SESSION, 9, 0), 0)
    );
    assert_eq!(fact.values[derived::SESSION_VOLUME], fixed(0, 0));
    assert_eq!(fact.values[derived::SESSION_TURNOVER], fixed(0, 0));
    assert_eq!(fact.values[derived::TICK_RVOL], fixed(0, 4));
    assert!(
        !fact.codes.contains_key(derived::RVOL_BAND),
        "zero is unknown"
    );
    assert_eq!(fact.quality, Quality::Healthy);

    // A pre-market print opens the session and adds nothing.
    let mut fresh = measured(world.derivation(0), &[SESSION, NEXT_SESSION]);
    fresh
        .on_view(
            &printed(&print(FLOW, kst(SESSION, 10, 0), 50_000, 600_000)),
            &world.bars,
        )
        .expect("derived");
    let premarket = print(FLOW, kst(NEXT_SESSION, 8, 40), 50_000, 3_000);
    let out = fresh
        .on_view(&printed(&premarket), &world.bars)
        .expect("derived");
    assert!(on(&out, "kr-session").is_empty());
    let out = fresh
        .on_view(
            &view(
                MarketId::Kr,
                OTHER,
                kst(NEXT_SESSION, 9, 15) + 10 * NS,
                vec![],
            ),
            &world.bars,
        )
        .expect("derived");
    assert_eq!(
        one(&out, "kr-session").values[derived::SESSION_VOLUME],
        fixed(0, 0)
    );
    let first = print(FLOW, kst(NEXT_SESSION, 9, 20), 50_000, 5_000);
    let out = fresh
        .on_view(&printed(&first), &world.bars)
        .expect("derived");
    assert_activity(
        &world,
        one(&out, "kr-session"),
        first.occurred_at_ns,
        NEXT_SESSION,
        5_000,
        Some(250_000_000),
    );
}

/// What the sums miss is marked: a DEGRADED print degrades the rest of its
/// session, a served print that cannot be read marks its session, a session
/// that opened before the derivation's tape began is DEGRADED, and a print
/// without traded value leaves the turnover absent for the session — each
/// only for its own session.
#[test]
fn session_quality_marks_what_the_sums_miss() {
    let world = session_world();
    let healthy = |minute: u32, day: &str| print(FLOW, kst(day, 10, minute), 50_000, 1_000);
    // The activity measured at a print's own end (a view may also pass a
    // boundary and re-measure).
    let at_print = |derivation: &mut Derivation, fact: &NormalizedFact| {
        derivation
            .on_view(&printed(fact), &world.bars)
            .expect("derived")
            .into_iter()
            .find(|out| out.route == "kr-session" && out.occurred_at_ns == fact.occurred_at_ns)
    };

    // A DEGRADED print.
    let mut derivation = world.derivation(0);
    let mut degraded = healthy(0, SESSION);
    degraded.quality = Quality::Degraded;
    for (fact, expected) in [
        (degraded, Quality::Degraded),
        (healthy(1, SESSION), Quality::Degraded),
        (healthy(0, NEXT_SESSION), Quality::Healthy),
    ] {
        let activity = at_print(&mut derivation, &fact).expect("measured");
        assert_eq!(activity.quality, expected);
    }

    // A served print missing its volume: never measured, and its session's
    // later measurements are DEGRADED.
    let mut derivation = world.derivation(0);
    let mut unreadable = healthy(0, SESSION);
    unreadable.values.remove("volume");
    assert_eq!(at_print(&mut derivation, &unreadable), None);
    for (fact, expected) in [
        (healthy(1, SESSION), Quality::Degraded),
        (healthy(0, NEXT_SESSION), Quality::Healthy),
    ] {
        let activity = at_print(&mut derivation, &fact).expect("measured");
        assert_eq!(activity.quality, expected);
    }
    // One missing its volume before the open: continuous matching would
    // never have admitted it, so the session's sums miss nothing.
    let mut derivation = world.derivation(0);
    let mut premarket = print(FLOW, kst(SESSION, 8, 40), 50_000, 1_000);
    premarket.values.remove("volume");
    assert_eq!(at_print(&mut derivation, &premarket), None);
    let activity = at_print(&mut derivation, &healthy(0, SESSION)).expect("measured");
    assert_eq!(activity.quality, Quality::Healthy);

    // The tape began after the session opened.
    let mut late = world.derivation(kst(SESSION, 9, 30));
    for (fact, expected) in [
        (healthy(0, SESSION), Quality::Degraded),
        (healthy(0, NEXT_SESSION), Quality::Healthy),
    ] {
        let activity = at_print(&mut late, &fact).expect("measured");
        assert_eq!(activity.quality, expected);
    }

    // A print without traded value.
    let mut derivation = world.derivation(0);
    let mut valueless = healthy(0, SESSION);
    valueless.values.remove("turnover");
    for (fact, turnover) in [
        (valueless, None),
        (healthy(1, SESSION), None),
        (healthy(0, NEXT_SESSION), Some(fixed(50_000_000, 0))),
    ] {
        let activity = at_print(&mut derivation, &fact).expect("measured");
        assert_eq!(
            activity.values.get(derived::SESSION_TURNOVER).copied(),
            turnover
        );
    }
}

/// A session the runner set no inputs for is measured and published with both
/// denominators not ready: the session's volume and turnover, no `tick_rvol`
/// and no `turnover_floor` — a guard reading either is undecidable
/// (`scan.rs`), never false — each basis `regular_basis_not_ready`. Inputs
/// with one denominator ready publish that one alone.
#[test]
fn a_session_without_inputs_is_published_not_ready() {
    let world = session_world();
    let first = print(FLOW, kst(SESSION, 9, 0), 50_000, 10_000);
    let mut derivation = world.derivation(0);
    let out = derivation
        .on_view(&printed(&first), &world.bars)
        .expect("derived");
    let fact = one(&out, "kr-session");
    assert_eq!(fact.values[derived::SESSION_VOLUME], fixed(10_000, 0));
    assert_eq!(
        fact.values[derived::SESSION_TURNOVER],
        fixed(500_000_000, 0)
    );
    for absent in [derived::TICK_RVOL, derived::TURNOVER_FLOOR] {
        assert!(!fact.values.contains_key(absent), "{absent}");
    }
    assert!(!fact.codes.contains_key(derived::RVOL_BAND));
    assert_eq!(
        fact.codes[derived::RVOL_BASELINE_BASIS],
        "regular_basis_not_ready"
    );
    assert_eq!(
        fact.codes[derived::TURNOVER_FLOOR_BASIS],
        "regular_basis_not_ready"
    );
    assert_eq!(fact.quality, Quality::Healthy);

    // The baseline ready, the floor not.
    let mut half = world.derivation(0);
    half.set_session_inputs(
        FLOW,
        MarketId::Kr,
        date(SESSION),
        SessionInputs {
            baseline: BaselineTerms::Ready(fixed(1_000_000, 0)),
            floor: FloorTerms::NotReady,
        },
    )
    .expect("inputs");
    let out = half
        .on_view(&printed(&first), &world.bars)
        .expect("derived");
    let fact = one(&out, "kr-session");
    assert_eq!(fact.values[derived::TICK_RVOL], fixed(2_000, 4));
    assert!(!fact.values.contains_key(derived::TURNOVER_FLOOR));
    assert_eq!(fact.codes[derived::RVOL_BASELINE_BASIS], "regular_session");
    assert_eq!(
        fact.codes[derived::TURNOVER_FLOOR_BASIS],
        "regular_basis_not_ready"
    );
}

/// Admits flat US daily bars of `APPLE` — every weekday of 2025-07-28 ..=
/// 2025-08-29, a month without a NYSE holiday — straight into `bars`.
fn us_history(bars: &mut BarStore) {
    let mut day = date("2025-07-28");
    while day <= date("2025-08-29") {
        if day.weekday().num_days_from_monday() < 5 {
            let received = at(day, 16, 30, EDT);
            let fact = NormalizedFact {
                provider: provider(NYSE),
                route: "us-d1".to_string(),
                instrument: APPLE.to_string(),
                market: MarketId::Us,
                occurred_at_ns: at(day, 16, 0, EDT),
                available_at_ns: received,
                ingested_at_ns: received + NS,
                revision: 0,
                quality: Quality::Healthy,
                values: BTreeMap::from([
                    ("open".to_string(), fixed(23_000, 0)),
                    ("high".to_string(), fixed(23_100, 0)),
                    ("low".to_string(), fixed(22_900, 0)),
                    ("close".to_string(), fixed(23_000, 0)),
                    ("volume".to_string(), fixed(1_000, 0)),
                ]),
                codes: BTreeMap::new(),
                flags: BTreeMap::new(),
            };
            bars.admit(&CapabilityId("OHLCV.D1".into()), &fact, received + NS)
                .expect("a US daily bar");
        }
        day = day.succ_opt().expect("next day");
    }
}

/// A US instrument's session activity is its own market's: the regular
/// session in New York time (09:30 EDT open), the pace over its baseline, the
/// turnover at the USD money scale (cents) against its X-1 floor — 10,000,000
/// USD × its regular share, here 5,234,375 USD — under
/// `regular_volume_share_of_threshold`, and each `M15` boundary of the US session.
#[test]
fn session_activity_runs_on_each_markets_session_against_its_inputs() {
    let world = session_world();
    let calendar = world.truth.calendar_handle(MarketId::Us);
    let us_activity = |fact: &NormalizedFact, measured_at_ns: i64, volume: i64| {
        assert_eq!(fact.route, "us-session");
        assert_eq!(fact.market, MarketId::Us);
        assert_eq!(fact.occurred_at_ns, measured_at_ns);
        assert_eq!(fact.values[derived::SESSION_VOLUME], fixed(volume, 0));
        // 23,000 × volume dollars, at cents.
        assert_eq!(
            fact.values[derived::SESSION_TURNOVER],
            fixed(23_000 * volume * 100, 2)
        );
        assert_eq!(fact.values[derived::TURNOVER_FLOOR], fixed(523_437_500, 2));
        assert_eq!(
            fact.codes[derived::TURNOVER_FLOOR_BASIS],
            "regular_volume_share_of_threshold"
        );
        assert_eq!(fact.codes[derived::RVOL_BASELINE_BASIS], "regular_session");
        assert_eq!(
            fact.values[derived::SESSION_START_NS],
            fixed(edt(NEXT_SESSION, 9, 30), 0)
        );
        let rvol = rvol_pace(
            Some(fixed(volume, 0)),
            Some(fixed(1_000, 0)),
            session_elapsed_fraction(calendar.as_ref(), MarketId::Us, measured_at_ns),
        )
        .expect("kernel")
        .expect("a pace");
        assert_eq!(fact.values[derived::TICK_RVOL], rvol);
        assert_eq!(
            fact.codes.get(derived::RVOL_BAND).map(String::as_str),
            rvol_band(rvol, &RVOL_BANDS_COLD_START).map(|band| band.code())
        );
    };
    let us_inputs = SessionInputs {
        baseline: BaselineTerms::Ready(fixed(1_000, 0)),
        floor: FloorTerms::Ready {
            floor_raw: 523_437_500,
            basis: "regular_volume_share_of_threshold",
        },
    };
    let mut us = world.derivation(0);
    us.set_session_inputs(APPLE, MarketId::Us, date(NEXT_SESSION), us_inputs)
        .expect("inputs");
    for (count, minute) in [30, 44, 46].into_iter().enumerate() {
        let tick = print(APPLE, edt(NEXT_SESSION, 9, minute), 23_000, 100);
        let out = us.on_view(&printed(&tick), &world.bars).expect("derived");
        assert!(on(&out, "kr-session").is_empty());
        let volume = 100 * (i64::try_from(count).expect("small") + 1);
        us_activity(one(&out, "us-session"), tick.occurred_at_ns, volume);
    }
    let out = us
        .on_view(
            &view(MarketId::Us, APPLE, edt(NEXT_SESSION, 10, 0), vec![]),
            &world.bars,
        )
        .expect("derived");
    us_activity(one(&out, "us-session"), edt(NEXT_SESSION, 10, 0), 300);

    // A print before the US open is no session's: nothing.
    let mut early = world.derivation(0);
    let out = early
        .on_view(
            &printed(&print(APPLE, edt(NEXT_SESSION, 9, 29), 23_000, 100)),
            &world.bars,
        )
        .expect("derived");
    assert!(out.is_empty(), "{out:?}");
}

// ── refusals, determinism, and the loop through common truth ────────────────

/// A refused view changes nothing: the derivation continues exactly as if it
/// had never seen it.
#[test]
fn a_refused_view_changes_nothing() {
    let world = session_world();
    let first = print(FLOW, kst(SESSION, 9, 30), 50_000, 10_000);
    let later = print(FLOW, kst(SESSION, 10, 57), 50_000, 20_000);
    // A print on another price grid: the session cannot sum it.
    let mut off_grid = print(FLOW, kst(SESSION, 10, 0), 50_000, 1);
    for field in ["open", "high", "low", "close", "turnover"] {
        let value = off_grid.values[field];
        off_grid
            .values
            .insert(field.to_string(), fixed(value.raw() * 10, 1));
    }

    let mut refused = world.derivation(0);
    refused
        .on_view(&printed(&first), &world.bars)
        .expect("derived");
    assert!(refused.on_view(&printed(&off_grid), &world.bars).is_err());
    let after_refusal = refused
        .on_view(&printed(&later), &world.bars)
        .expect("derived");

    let mut clean = world.derivation(0);
    clean
        .on_view(&printed(&first), &world.bars)
        .expect("derived");
    let without = clean
        .on_view(&printed(&later), &world.bars)
        .expect("derived");
    assert_eq!(after_refusal, without);
    assert!(!after_refusal.is_empty());
}

/// Writes `facts` as JSON lines to `<CARGO_TARGET_TMPDIR>/wpc/<name>.jsonl`
/// — the re-checkable record of an end-to-end run — and returns the path.
fn artifact(name: &str, facts: &[NormalizedFact]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("wpc");
    fs::create_dir_all(&dir).expect("artifact directory");
    let path = dir.join(format!("{name}.jsonl"));
    let lines: Vec<String> = facts
        .iter()
        .map(|fact| serde_json::to_string(fact).expect("a fact serializes"))
        .collect();
    fs::write(&path, lines.join("\n") + "\n").expect("artifact written");
    path
}

/// The loop a runner drives — drain, observe, derive, publish, drain again —
/// over prints admitted to common truth: the derived facts are drained into
/// views like any other and served once their route has proven itself
/// (fault-profile hysteresis 2); every admitted print is summed, the first
/// too, which its `S1` route did not serve yet (`TruthView::tape`: the
/// lanes' bars hold it); the loop converges; and two runs over the
/// same inputs yield the same derived facts and the same views. The first
/// run's derived facts are left in `wpc/derive_e2e.jsonl` (target tmp) and the
/// second run is judged against that file.
#[test]
fn the_derived_facts_run_through_common_truth() {
    let run = || {
        let world = session_world();
        let mut truth = composition(&world.doc)
            .with_bar_lanes(&[Timeframe::H1], SessionPolicy::RegularOnly)
            .and_then(RuntimeComposition::with_weekly_from_daily)
            .and_then(|truth| truth.with_derived_facts(&DECLARED))
            .expect("declared");
        let mut bars = world.bars;
        let mut derivation =
            Derivation::new(&truth, &bars, kst(SESSION, 8, 0)).expect("a derivation");
        let mut published = Vec::new();
        let mut fingerprints = Vec::new();
        for (minute, volume) in [(0, 10_000), (1, 20_000), (2, 30_000), (16, 40_000)] {
            let fact = print(FLOW, kst(SESSION, 9, minute), 50_000, volume);
            let now = fact.ingested_at_ns;
            assert!(matches!(
                truth.enqueue(fact, time(now)).expect("admitted"),
                Admission::Queued
            ));
            let mut rounds = 0;
            loop {
                let views = truth.drain(time(now)).expect("drained");
                if views.is_empty() {
                    break;
                }
                rounds += 1;
                assert!(rounds <= 3, "the loop converges");
                for view in &views {
                    let _ = bars.observe(view);
                    fingerprints.push(view.semantic_fingerprint().expect("fingerprint"));
                    let facts = derivation.on_view(view, &bars).expect("derived");
                    published.extend(facts.iter().cloned());
                    truth.publish_derived(facts, time(now)).expect("published");
                }
            }
        }
        let served = truth
            .view(MarketId::Kr, FLOW, 0, kst(SESSION, 9, 17))
            .expect("view");
        (published, fingerprints, served)
    };
    let (published, fingerprints, served) = run();
    // Daily facts of the latest backfilled day, and one activity per
    // admitted print — the first print's too, though its S1 fact was not
    // served (2026-09-29: the session volume missed it, 90 000 here).
    let volumes: Vec<Fixed> = on(&published, "kr-session")
        .iter()
        .map(|fact| fact.values[derived::SESSION_VOLUME])
        .collect();
    assert_eq!(
        volumes,
        [10_000, 30_000, 60_000, 100_000].map(|volume| fixed(volume, 0))
    );
    assert_eq!(on(&published, "kr-atr").len(), 1);
    let activity = &served.facts[&CapabilityId(derived::SESSION_ACTIVITY.to_string())];
    assert_eq!(activity.values[derived::SESSION_VOLUME], fixed(100_000, 0));
    assert_eq!(
        served.capabilities[&CapabilityId(derived::SESSION_ACTIVITY.to_string())].quality,
        Quality::Healthy
    );
    let recorded = artifact("derive_e2e", &published);
    let (again, again_prints, again_served) = run();
    let replayed: Vec<NormalizedFact> = fs::read_to_string(&recorded)
        .expect("the artifact")
        .lines()
        .map(|line| serde_json::from_str(line).expect("a recorded fact"))
        .collect();
    assert_eq!(again, replayed, "{}", recorded.display());
    assert_eq!(fingerprints, again_prints);
    assert_eq!(
        served.semantic_fingerprint().expect("fingerprint"),
        again_served.semantic_fingerprint().expect("fingerprint")
    );
}

/// A derived datum has one source: a bar capability is never declared
/// derived, a derived route takes nothing from outside, and
/// `publish_derived` takes only the route's own facts — its market, its
/// registered provider, PIT-valid — queuing nothing when one is refused. A
/// derivation is refused a capability nothing derives and a store that can
/// never hold what it reads.
#[test]
fn the_derived_routes_are_declared_and_closed_to_outside_facts() {
    let doc = document(&ROUTES);
    assert!(composition(&doc).with_derived_facts(&["OHLCV.D1"]).is_err());
    assert_eq!(
        declared(&doc)
            .derived_routes()
            .iter()
            .map(|route| (route.route.as_str(), route.provider.as_str()))
            .collect::<Vec<_>>(),
        [
            ("kr-atr", KRX),
            ("kr-avgvol", KRX),
            ("kr-breakout", KRX),
            ("kr-session", KIS),
            ("kr-setups", KRX),
            ("kr-zones", KRX),
            ("us-session", KIS),
        ]
    );

    // Closed to outside facts; `publish_derived` takes its own only.
    let world = session_world();
    let mut truth = declared(&doc);
    let now = kst(SESSION, 10, 0) + NS;
    let fact = derivation_fact(&world, now);
    let mut outside = fact.clone();
    outside.provider = provider(KRX);
    assert!(truth.enqueue(fact.clone(), time(now)).is_err());
    for broken in [
        {
            let mut fact = fact.clone();
            fact.route = "kr-d1".into();
            fact
        },
        outside,
        {
            let mut fact = fact.clone();
            fact.market = MarketId::Us;
            fact
        },
        {
            let mut fact = fact.clone();
            fact.ingested_at_ns = now + NS;
            fact
        },
    ] {
        assert!(
            truth
                .publish_derived(vec![fact.clone(), broken], time(now))
                .is_err()
        );
        assert!(
            truth.drain(time(now)).expect("drained").is_empty(),
            "nothing queued"
        );
    }
    truth
        .publish_derived(vec![fact], time(now))
        .expect("its own fact");
    assert_eq!(truth.drain(time(now)).expect("drained").len(), 1);

    // The derivation's own refusals.
    let bars = world.bars;
    let swings = [ROUTES[0], ROUTES[2], ("kr-swings", "STRUCTURE.SWINGS", KRX)];
    let with_swings = composition(&document(&swings))
        .with_derived_facts(&["STRUCTURE.SWINGS"])
        .expect("declared");
    assert!(
        Derivation::new(&with_swings, &bars, 0).is_err(),
        "nothing derives it"
    );
    let truth = declared(&doc);
    let no_weeks = BarStore::from_capabilities(&builtin())
        .with_calendar(truth.calendar_handle(MarketId::Kr))
        .expect("store");
    assert!(
        Derivation::new(&truth, &no_weeks, 0).is_err(),
        "zones read weeks"
    );
    // The registry's own D1 depth (264) is under the setups scan's window: a
    // store that keeps it would judge every lane on fewer bars than the lake.
    let registry_depth = BarStore::from_capabilities(&builtin())
        .with_calendar(truth.calendar_handle(MarketId::Kr))
        .and_then(|store| store.with_capacity(Timeframe::W1, 64))
        .expect("store");
    assert!(
        registry_depth
            .capacity(Timeframe::D1)
            .is_some_and(|held| held < derived::SETUPS_WINDOW)
    );
    match Derivation::new(&truth, &registry_depth, 0) {
        Err(refusal) => assert!(
            refusal
                .to_string()
                .contains(&format!("read {} D1 bars", derived::SETUPS_WINDOW)),
            "{refusal}"
        ),
        Ok(_) => panic!("a store under the setups window derives the setups"),
    }
    assert!(
        Derivation::new(&truth, &BarStore::default(), 0).is_err(),
        "no daily lane"
    );
}

/// One session-activity fact a derivation publishes for `FLOW` at `now`.
fn derivation_fact(world: &World, now: i64) -> NormalizedFact {
    let mut derivation = world.derivation(0);
    let fact = print(FLOW, now - NS - 200_000_000, 50_000, 1_000);
    let out = derivation
        .on_view(&printed(&fact), &world.bars)
        .expect("derived");
    one(&out, "kr-session").clone()
}

// ── the statistic → fixed rule ──────────────────────────────────────────────

/// A statistic becomes the shortest decimal that reads back as the same
/// `f64`, with at most six decimals — rounded half to even there — and no
/// trailing zero; NaN and infinities are refused, and so is a value outside
/// the fixed-point range.
#[test]
fn a_statistic_is_its_shortest_decimal_capped_at_six_places() {
    for (value, raw, scale) in [
        (165_000.0, 165_000, 0),
        (1_234.5, 12_345, 1),
        (0.1 + 0.2, 3, 1),
        (1.234_567_89, 1_234_568, 6),
        (0.000_012_5, 12, 6),
        (0.000_013_5, 14, 6),
        (0.000_000_4, 0, 0),
        (-2.5, -25, 1),
        (-0.0, 0, 0),
        (1e15, 1_000_000_000_000_000, 0),
    ] {
        assert_eq!(
            fixed_from_stat(value).expect("finite"),
            fixed(raw, scale),
            "{value}"
        );
    }
    for refused in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e19] {
        assert!(fixed_from_stat(refused).is_err(), "{refused}");
    }
}

/// With the lanes on the minute tape (`RuntimeComposition::lane_source` =
/// `M1`) the session activity accumulates the tape's minutes — the one tape
/// the lanes read — and the socket's `S1` prints add nothing: a slot that
/// moves between instruments never counts a minute twice.
#[test]
fn with_the_minute_tape_the_session_activity_accumulates_its_minutes_not_the_prints() {
    let world = session_world();
    let mut routes: Vec<(&str, &str, &str)> = ROUTES.to_vec();
    routes.push(("kr-m1", "OHLCV.M1", KIS));
    let truth = composition(&document(&routes))
        .with_bar_lanes_from(&[Timeframe::H1], SessionPolicy::RegularOnly, Timeframe::M1)
        .and_then(|truth| truth.with_weekly_from_daily())
        .and_then(|truth| truth.with_derived_facts(&DECLARED))
        .expect("declared");
    assert_eq!(truth.lane_source(MarketId::Kr), Some(Timeframe::M1));
    let mut derivation = measured(
        Derivation::new(&truth, &world.bars, 0).expect("a derivation"),
        &[SESSION],
    );

    // A print of the socket: no activity from it.
    let socket = print(FLOW, kst(SESSION, 9, 0), 50_000, 10_000);
    let out = derivation
        .on_view(&printed(&socket), &world.bars)
        .expect("derived");
    assert!(on(&out, "kr-session").is_empty());

    // Two minutes of the tape, 5,000 shares each at 50,000.
    let minute = |start: i64| {
        let mut fact = print(FLOW, start, 50_000, 5_000);
        fact.route = "kr-m1".to_string();
        fact.occurred_at_ns = start + 60 * NS;
        fact.available_at_ns = fact.occurred_at_ns + 2 * NS;
        fact.ingested_at_ns = fact.available_at_ns;
        fact
    };
    let mut last = None;
    for start in [kst(SESSION, 9, 0), kst(SESSION, 9, 1)] {
        let fact = minute(start);
        let at = fact.ingested_at_ns;
        let seen = TruthView {
            facts: BTreeMap::from([(CapabilityId("OHLCV.M1".to_string()), Arc::new(fact.clone()))]),
            ..view(MarketId::Kr, FLOW, at, Vec::new())
        };
        let out = derivation.on_view(&seen, &world.bars).expect("derived");
        last = Some((one(&out, "kr-session").clone(), fact.occurred_at_ns));
    }
    let (fact, measured) = last.expect("activity");
    assert_activity(
        &world,
        &fact,
        measured,
        SESSION,
        10_000,
        Some(2 * 50_000 * 5_000),
    );
    assert_eq!(fact.quality, Quality::Healthy);
}

/// A session's inputs are the runner's, one value per instrument and session
/// (`Derivation::set_session_inputs`): the same again is nothing, another is
/// refused, and so is a floor of a basis that is not an X-1 one (the §2
/// universe's `quantile_recalibrated`), a zero floor or baseline, and an
/// instrument's inputs in another market than its own. From the readings of
/// `regular_sessions.rs` they are the baseline's mean as a statistic and the
/// floor rounded up onto the market's money scale (KR whole won, US cents).
/// The intraday checkpoint carries them, and restores them.
#[test]
fn session_inputs_are_one_per_instrument_and_session_and_ride_the_checkpoint() {
    use derived::IntradayDerivationCheckpoint;
    use stock_host::composition::regular_sessions::RvolBaseline;
    use stock_strategy::x1_floor::{X1Basis, X1Floor, X1FloorReading, X1NotReady};

    let world = session_world();
    let session = date(SESSION);
    let mut derivation = world.derivation(0);
    assert!(!derivation.has_session_inputs(FLOW, session));
    derivation
        .set_session_inputs(FLOW, MarketId::Kr, session, kr_inputs())
        .expect("set");
    derivation
        .set_session_inputs(FLOW, MarketId::Kr, session, kr_inputs())
        .expect("the same again");
    assert!(derivation.has_session_inputs(FLOW, session));
    let other_floor = SessionInputs {
        floor: FloorTerms::Ready {
            floor_raw: KR_FLOOR + 1,
            basis: "regular_quantile_recalibrated",
        },
        ..kr_inputs()
    };
    let next = date(NEXT_SESSION);
    for refused in [
        other_floor,
        SessionInputs {
            floor: FloorTerms::Ready {
                floor_raw: KR_FLOOR,
                basis: "quantile_recalibrated",
            },
            ..kr_inputs()
        },
        SessionInputs {
            floor: FloorTerms::Ready {
                floor_raw: 0,
                basis: "regular_quantile_recalibrated",
            },
            ..kr_inputs()
        },
        SessionInputs {
            baseline: BaselineTerms::Ready(fixed(0, 0)),
            ..kr_inputs()
        },
    ] {
        let day = if refused == other_floor {
            session
        } else {
            next
        };
        assert!(
            derivation
                .set_session_inputs(FLOW, MarketId::Kr, day, refused)
                .is_err(),
            "{refused:?}"
        );
    }
    let first = print(FLOW, kst(SESSION, 9, 0), 50_000, 10_000);
    let out = derivation
        .on_view(&printed(&first), &world.bars)
        .expect("derived");
    assert_activity(
        &world,
        one(&out, "kr-session"),
        first.occurred_at_ns,
        SESSION,
        10_000,
        Some(500_000_000),
    );
    // FLOW is a KR instrument.
    assert!(
        derivation
            .set_session_inputs(FLOW, MarketId::Us, next, kr_inputs())
            .is_err()
    );

    // From the readings: the KR floor rounded up to the won, the US one to
    // the cent, a not-ready reading not ready.
    let reading = |value: f64, basis: X1Basis| {
        X1Floor::Ready(X1FloorReading {
            value,
            basis,
            raw_quantile: None,
            regular_share: None,
            sample_sessions: 20,
            sample_first: None,
            sample_last: None,
            skipped_sessions: 0,
        })
    };
    let baseline = RvolBaseline::Ready {
        mean_volume: 1_000_000.0,
        sessions: 20,
        first: session,
        last: session,
        skipped: 0,
    };
    assert_eq!(
        SessionInputs::from_readings(
            MarketId::Kr,
            &baseline,
            &reading(2_806_999_999.2, X1Basis::RegularQuantileRecalibrated)
        )
        .expect("inputs"),
        kr_inputs()
    );
    assert_eq!(
        SessionInputs::from_readings(
            MarketId::Us,
            &baseline,
            &reading(5_234_375.001, X1Basis::RegularVolumeShareOfThreshold)
        )
        .expect("inputs")
        .floor,
        FloorTerms::Ready {
            floor_raw: 523_437_501,
            basis: "regular_volume_share_of_threshold",
        }
    );
    let not_ready = SessionInputs::from_readings(
        MarketId::Kr,
        &RvolBaseline::NotReady {
            reason: "short".to_owned(),
            sessions: 3,
            skipped: 0,
        },
        &X1Floor::NotReady(X1NotReady {
            reason: "short".to_owned(),
            sample_sessions: 3,
            skipped_sessions: 0,
        }),
    )
    .expect("inputs");
    assert_eq!(not_ready, SessionInputs::NOT_READY);

    // The checkpoint carries the inputs its publication was made under.
    let capture = first.occurred_at_ns + NS;
    let saved = derivation.intraday_checkpoint(capture).expect("captured");
    let wire = serde_json::to_value(&saved).expect("encoded");
    assert_eq!(wire["schema"], json!("intraday_derivation.v3"));
    assert_eq!(wire["inputs"][0]["floor"][0], json!(KR_FLOOR));
    assert_eq!(
        wire["inputs"][0]["floor"][1],
        json!("regular_quantile_recalibrated")
    );
    let mut recipient = world.derivation(0);
    recipient
        .restore_intraday_checkpoint(&saved, capture)
        .expect("restored");
    assert!(recipient.has_session_inputs(FLOW, session));
    assert_eq!(
        recipient.intraday_checkpoint(capture).expect("re-captured"),
        saved
    );
    let decoded: IntradayDerivationCheckpoint = serde_json::from_value({
        let mut v2 = wire.clone();
        v2["schema"] = json!("intraday_derivation.v2");
        v2
    })
    .expect("decoded");
    assert!(
        world
            .derivation(0)
            .restore_intraday_checkpoint(&decoded, capture)
            .is_err(),
        "a v2 checkpoint is not restored"
    );
}

// ── the price basis (DAT-13 consumer switch, `derive_basis.rs`) ─────────────

/// A lane no ledger row reaches with a raw ×2 close five sessions before its
/// end: a MEA-16 break the derivation of an unreached lane reads as stored.
const CLIFF: &str = "KRX:000080";
/// The day the price-basis lanes end on.
const BASIS_END: &str = "2025-10-14";

/// A 40-session triangle wave between 18,000 and 22,000 over `n` sessions,
/// every close doubled over the last five.
fn cliff_series(n: usize) -> Vec<Row> {
    let mut rows = Vec::with_capacity(n);
    let mut prev = 20_000_i64;
    for i in 0..n as i64 {
        let phase = i % 40;
        let mut close = if phase < 20 {
            18_000 + phase * 200
        } else {
            22_000 - (phase - 20) * 200
        };
        if i >= n as i64 - 5 {
            close *= 2;
        }
        rows.push(bar_row(prev, close, 60, 500_000 + (i % 7) * 10_000));
        prev = close;
    }
    rows
}

/// The unreached lanes: the rectangle (with its night correction), the
/// 52-week breakout and the raw cliff, each through [`BASIS_END`].
fn unaffected_world() -> World {
    World::new(&unaffected_rows())
}

/// The rows of [`unaffected_world`].
fn unaffected_rows() -> Vec<BarRow> {
    let mut series = rectangle_base();
    let before = series.len();
    series.extend(after_breakout());
    let mut days = days_ending(BREAKOUT_DAY, before);
    days.extend(AFTER_DAYS.map(date));
    let mut all = rows(RECT, &days, &series);
    let mut correction = all[before - 1].clone();
    correction.revision = 1;
    correction.volume = 460_000;
    correction.pit_available_at_ns = kst(BREAKOUT_DAY, 21, 0);
    correction.ingested_at_ns = Some(kst(BREAKOUT_DAY, 21, 0) + NS);
    all.push(correction);
    all.extend(rows(MOM, &days_ending(BASIS_END, 260), &momentum_base()));
    all.extend(rows(
        CLIFF,
        &days_ending(BASIS_END, 260),
        &cliff_series(260),
    ));
    all
}

/// Every fact one derivation publishes over the unreached lanes: each
/// lane's view at 20:00 of the last eight sessions, an hour between two of
/// them and two hours of the session after, in that order.
fn unaffected_run(
    derive: &mut dyn FnMut(&mut Derivation, &TruthView, &BarStore) -> Vec<NormalizedFact>,
) -> Vec<NormalizedFact> {
    let mut world = unaffected_world();
    let mut derivation = world.derivation(0);
    let mut out = Vec::new();
    let lanes = [RECT, MOM, CLIFF];
    let hour_close = |instrument: &str| match instrument {
        RECT => 9_900,
        MOM => 9_870,
        _ => 41_000,
    };
    for day in days_ending(BASIS_END, 8) {
        let day = day.to_string();
        if day == "2025-10-13" {
            for instrument in lanes {
                let end = kst(&day, 11, 0);
                let hour = hour_bar(instrument, end, hour_close(instrument));
                let at = end + 2 * NS;
                out.extend(derive(
                    &mut derivation,
                    &view(MarketId::Kr, instrument, at, vec![hour]),
                    &world.bars,
                ));
            }
        }
        let evening = kst(&day, 20, 0);
        world.until(evening);
        for instrument in lanes {
            out.extend(derive(
                &mut derivation,
                &view(MarketId::Kr, instrument, evening, vec![]),
                &world.bars,
            ));
        }
    }
    for hour in [10, 11] {
        for instrument in lanes {
            let end = kst("2025-10-15", hour, 0);
            let bar = hour_bar(
                instrument,
                end,
                hour_close(instrument) - 10 * i64::from(hour),
            );
            out.extend(derive(
                &mut derivation,
                &view(MarketId::Kr, instrument, end + 2 * NS, vec![bar]),
                &world.bars,
            ));
        }
    }
    out
}

/// `tests/fixtures/derive/<name>.json`: written when
/// `STOCK_HOST_UPDATE_GOLDEN` is set (scope it to the test's name), compared
/// otherwise.
fn golden(name: &str, actual: &serde_json::Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/derive")
        .join(format!("{name}.json"));
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        fs::create_dir_all(path.parent().expect("a parent")).expect("golden directory");
        fs::write(
            &path,
            serde_json::to_string_pretty(actual).expect("json") + "\n",
        )
        .expect("golden written");
        return;
    }
    let text = fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_HOST_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let expected: serde_json::Value = serde_json::from_str(&text).expect("golden json");
    assert_eq!(actual, &expected, "golden {name} differs");
}

/// The unreached lanes derive what the derivation derived before it read a
/// price basis (golden written by the pre-basis code, 2026-10-10): every
/// daily fact, the 52-week and rectangle breakouts, the zones of each hour
/// and the ATR across the raw cliff.
#[test]
fn unreached_lanes_derive_as_before_the_price_basis() {
    let facts = unaffected_run(&mut |derivation, view, bars| {
        derivation.on_view(view, bars).expect("derived")
    });
    assert!(
        facts.iter().any(|fact| fact.route == "kr-breakout"
            && fact.flags.get(derived::BREAKOUT_DETECTED) == Some(&true)),
        "a live breakout is in the golden"
    );
    assert!(
        facts
            .iter()
            .any(|fact| fact.route == "kr-zones" && fact.values.contains_key(derived::ZONE_LO)),
        "a zone is in the golden"
    );
    golden(
        "unreached_lanes",
        &serde_json::to_value(before_setups(&facts)).expect("facts serialize"),
    );
}

/// `facts` without `STRUCTURE.SETUPS`: the `unreached_lanes` golden predates
/// it (STR-31) and stays the pre-basis code's bytes; the setups facts of the
/// same run are judged against their kernel
/// (`setups_are_the_kernels_on_the_lakes_windows_only`).
fn before_setups(facts: &[NormalizedFact]) -> Vec<&NormalizedFact> {
    facts
        .iter()
        .filter(|fact| fact.route != "kr-setups")
        .collect()
}

/// A row of `id` of `kind`: ex on `ex`, `num:den` shares after to before,
/// public and received at `known_ns`.
fn action_row(
    id: &str,
    kind: CorporateActionKind,
    (num, den): (i64, i64),
    ex: NaiveDate,
    known_ns: i64,
) -> RawAction {
    RawAction {
        action_row_id: format!("fixture:{id}:{ex}:r0"),
        action_id: format!("fixture:{id}:{ex}"),
        instrument_id: id.into(),
        kind,
        ex_date: Some(price_basis::bar_date(MarketId::Kr, at(ex, 9, 0, KST))),
        record_date: None,
        ratio: Some(Ratio::new(i128::from(num), i128::from(den)).expect("ratio")),
        cash: None,
        knowable: Knowable::At(known_ns),
        ingested_at_ns: known_ns,
        source_id: "kis_ksd".into(),
        source_revision: "kis_ksd:fixture".into(),
        revision: 0,
        supersedes: None,
        quality: Quality::Healthy,
    }
}

/// A KR book of `actions` (ticker, row): each ticker mapped to its row's id,
/// every bar of `lanes` a raw print (`krx_openapi`).
fn basis_book(actions: Vec<(&str, RawAction)>, lanes: &[BarRow]) -> PriceBasisBook {
    let windows = actions
        .iter()
        .map(|(ticker, row)| ((*ticker).to_string(), row.instrument_id.clone(), 0, None))
        .collect();
    let ledger = Ledger::from_parts(actions.into_iter().map(|(_, row)| row).collect(), windows);
    let mut sources: HashMap<String, BTreeMap<i32, String>> = HashMap::new();
    for row in lanes {
        sources
            .entry(row.instrument_id.clone())
            .or_default()
            .insert(
                price_basis::bar_date(MarketId::Kr, row.ts_ns),
                "krx_openapi".to_string(),
            );
    }
    PriceBasisBook::from_parts(MarketId::Kr, ledger, BasisLineage::of([]), sources)
}

/// A 2:1 split of `MOM` ex on `ex`, after its last bar — a view that moves
/// no bar and cuts nowhere —, knowable from 2025-10-02.
fn mom_split(ex: &str) -> RawAction {
    action_row(
        "KR-000000020",
        CorporateActionKind::Split,
        (2, 1),
        date(ex),
        kst("2025-10-02", 18, 0),
    )
}

/// A ledger over the unreached lanes' market: a row of another ticker that
/// becomes knowable mid-run, and `mom`, a row of `MOM`.
fn unaffected_book(mom: RawAction) -> PriceBasisBook {
    basis_book(
        vec![
            (
                "KRX:000099",
                action_row(
                    "KR-000000099",
                    CorporateActionKind::Split,
                    (2, 1),
                    date("2025-10-01"),
                    kst("2025-10-10", 18, 0),
                ),
            ),
            (MOM, mom),
        ],
        &unaffected_rows(),
    )
}

/// (d) A lane no ledger row reaches derives what it derived before the price
/// basis on a book whose ledger has rows (one becoming knowable mid-run), and
/// so does a lane a row reaches whose view moves no bar and cuts nowhere (a
/// split ex after its last bar): the pre-basis golden, unchanged.
#[test]
fn unreached_and_unmoved_lanes_derive_the_golden_on_a_ledger() {
    let book = unaffected_book(mom_split("2025-10-16"));
    let facts = unaffected_run(&mut |derivation, view, bars| {
        derivation.on_view_on(view, bars, &book).expect("derived")
    });
    golden(
        "unreached_lanes",
        &serde_json::to_value(before_setups(&facts)).expect("facts serialize"),
    );
}

/// An action that states no factor carries nothing forward (LIVE-12 4/4): an hour
/// of its session is not on the day's levels — a cut, no zone is derived from
/// that session's hours for the lane the action re-bases; every other fact, and
/// every other lane, is the golden's. A KR split stated with a record date and no
/// ex-date (no factor) is placed by its record date.
#[test]
fn an_hour_from_an_ex_date_on_is_not_judged_against_the_days_levels() {
    let record_only = RawAction {
        ex_date: None,
        record_date: Some(price_basis::bar_date(MarketId::Kr, kst("2025-10-15", 9, 0))),
        ..mom_split("2025-10-15")
    };
    hours_of_the_ex_session_are_cut(&unaffected_book(record_only));
}

/// With a factor (LIVE-12 4/4) the lane is carried forward through its ex session,
/// so that session's hours re-anchor on the levels carried with it: MOM's two hours
/// of the ex session derive their zones, which the plain derivation (no ledger)
/// derives too — no hour of the session is cut.
#[test]
fn an_hour_of_an_ex_session_with_a_factor_reads_the_levels_carried_forward() {
    let book = unaffected_book(mom_split("2025-10-15"));
    let facts = unaffected_run(&mut |derivation, view, bars| {
        derivation.on_view_on(view, bars, &book).expect("derived")
    });
    let ex_session = kst("2025-10-15", 0, 0);
    let hours = |facts: &[NormalizedFact]| {
        facts
            .iter()
            .filter(|fact| {
                fact.instrument == MOM
                    && fact.route == "kr-zones"
                    && fact.occurred_at_ns > ex_session
            })
            .count()
    };
    let plain = unaffected_run(&mut |derivation, view, bars| {
        derivation.on_view(view, bars).expect("derived")
    });
    assert_eq!(hours(&plain), 2, "MOM's two hours of the ex session");
    assert!(
        hours(&facts) >= 2,
        "the ex session's hours are not cut: {}",
        hours(&facts)
    );
}

fn hours_of_the_ex_session_are_cut(book: &PriceBasisBook) {
    let facts = unaffected_run(&mut |derivation, view, bars| {
        derivation.on_view_on(view, bars, book).expect("derived")
    });
    let plain = unaffected_run(&mut |derivation, view, bars| {
        derivation.on_view(view, bars).expect("derived")
    });
    let ex_session = kst("2025-10-15", 0, 0);
    let expected: Vec<&NormalizedFact> = plain
        .iter()
        .filter(|fact| {
            !(fact.instrument == MOM
                && fact.route == "kr-zones"
                && fact.occurred_at_ns > ex_session)
        })
        .collect();
    assert_eq!(
        plain.len() - expected.len(),
        2,
        "MOM's two hours of the ex session"
    );
    assert_eq!(facts.iter().collect::<Vec<_>>(), expected);
}

/// The lane a raw board stores across an action of `num:den` shares (after
/// to before) at `ex`, from `twin` — the series in the post-action unit: the
/// rows before `ex` print `num/den` times its prices, `den/num` times its
/// volume.
fn raw_across(twin: &[Row], ex: usize, (num, den): (i64, i64)) -> Vec<Row> {
    let price = |p: i64| {
        assert_eq!(p * num % den, 0, "an exact pre-action price");
        p * num / den
    };
    twin.iter()
        .enumerate()
        .map(|(i, &[open, high, low, close, volume])| {
            if i >= ex {
                return [open, high, low, close, volume];
            }
            assert_eq!(volume * den % num, 0, "an exact pre-action volume");
            [
                price(open),
                price(high),
                price(low),
                price(close),
                volume * den / num,
            ]
        })
        .collect()
}

/// The last `n` open days to [`BASIS_END`], `n` the least at or above
/// `at_least` whose first day is its week's first session — a lane of whole
/// weeks, which the store's weekly lane and a view's weeks both read whole.
fn whole_weeks(at_least: usize) -> Vec<NaiveDate> {
    (at_least..at_least + 7)
        .map(|n| days_ending(BASIS_END, n))
        .find(|days| {
            let first = days[0];
            let monday =
                first - chrono::Days::new(u64::from(first.weekday().num_days_from_monday()));
            open_days().range(monday..first).next().is_none()
        })
        .expect("a whole first week")
}

/// The split lane and its twin, the series that never split (the split
/// lane's post-action unit throughout).
const SPLIT: &str = "KRX:000090";
const TWIN: &str = "KRX:000091";

struct Split {
    world: World,
    days: Vec<NaiveDate>,
    raw: Vec<Row>,
    twin: Vec<Row>,
    rows: Vec<BarRow>,
    /// The ex-date's index.
    ex: usize,
}

/// `twin` (padded at its start with its first row to whole weeks) and the
/// raw lane across an action of `ratio` ex `from_end` sessions before the
/// end, in one lake.
fn split_world(twin: Vec<Row>, from_end: usize, ratio: (i64, i64)) -> Split {
    let days = whole_weeks(twin.len());
    let mut padded = vec![twin[0]; days.len() - twin.len()];
    padded.extend(twin);
    let ex = days.len() - from_end;
    let raw = raw_across(&padded, ex, ratio);
    let mut all = rows(SPLIT, &days, &raw);
    all.extend(rows(TWIN, &days, &padded));
    Split {
        world: World::new(&all),
        days,
        raw,
        twin: padded,
        rows: all,
        ex,
    }
}

impl Split {
    /// The book that states the action, received at `known_ns`.
    fn book(&self, kind: CorporateActionKind, ratio: (i64, i64), known_ns: i64) -> PriceBasisBook {
        basis_book(
            vec![(
                SPLIT,
                action_row("KR-000000090", kind, ratio, self.days[self.ex], known_ns),
            )],
            &self.rows,
        )
    }

    /// Both lanes' facts at `at_ns` on `book`, the split lane first.
    fn derive(&self, book: &PriceBasisBook, at_ns: i64) -> Vec<NormalizedFact> {
        let mut derivation = self.world.derivation(0);
        [SPLIT, TWIN]
            .into_iter()
            .flat_map(|instrument| {
                derivation
                    .on_view_on(
                        &view(MarketId::Kr, instrument, at_ns, vec![]),
                        &self.world.bars,
                        book,
                    )
                    .expect("derived")
            })
            .collect()
    }

    /// The split lane's facts read as stored (no book).
    fn stored(&self, at_ns: i64) -> Vec<NormalizedFact> {
        self.world
            .derivation(0)
            .on_view(&view(MarketId::Kr, SPLIT, at_ns, vec![]), &self.world.bars)
            .expect("derived")
    }
}

/// Values, flags and codes of a fact, without its input digest (the split
/// lane's carries its view's factor revision).
type FactDatum = (
    BTreeMap<String, Fixed>,
    BTreeMap<String, bool>,
    BTreeMap<String, String>,
);

/// Every fact of `instrument` among `facts`, by route.
fn datum(facts: &[NormalizedFact], instrument: &str) -> BTreeMap<String, FactDatum> {
    facts
        .iter()
        .filter(|fact| fact.instrument == instrument)
        .map(|fact| {
            let mut codes = fact.codes.clone();
            codes.remove(derived::BAR_INPUT_DIGEST);
            (
                fact.route.clone(),
                (fact.values.clone(), fact.flags.clone(), codes),
            )
        })
        .collect()
}

/// The fact on `route` of `instrument` among `facts`.
fn of<'f>(facts: &'f [NormalizedFact], instrument: &str, route: &str) -> &'f NormalizedFact {
    let found: Vec<&NormalizedFact> = facts
        .iter()
        .filter(|fact| fact.instrument == instrument && fact.route == route)
        .collect();
    match found.as_slice() {
        [fact] => fact,
        other => panic!("{instrument} {route}: {} facts, one expected", other.len()),
    }
}

/// The wave of [`cliff_series`] without its cliff, in half its unit: even
/// prices on the pre-action side of a 2:1 split.
fn half_wave(n: usize) -> Vec<Row> {
    cliff_series(n + 5)
        .into_iter()
        .take(n)
        .map(|[open, high, low, close, volume]| {
            [open / 2, high / 2, low / 2, close / 2, volume * 2]
        })
        .collect()
}

/// (a) A 2:1 split five sessions before the lane's end — inside the ATR's 14
/// and the mean volume's 20. Its factor knowable, the daily facts are those
/// of the series that never split (ATR, mean volume, breakout, zones — the
/// view's weeks read as the store's weekly lane reads the twin's), available
/// from the factor's receipt; the stored lane's ATR spans the cliff. Only the
/// split known, not its factor (the row received after the decision): the
/// view cuts at the ex-date and no daily fact is derived — each warmup is
/// unmet after the cut.
#[test]
fn a_split_inside_the_atr_window_derives_the_adjusted_series() {
    let mut split = split_world(half_wave(255), 5, (2, 1));
    let evening = kst(BASIS_END, 20, 0);
    split.world.until(evening);
    let known = kst(BASIS_END, 18, 0);
    let out = split.derive(
        &split.book(CorporateActionKind::Split, (2, 1), known),
        evening,
    );
    let twin = datum(&out, TWIN);
    assert_eq!(datum(&out, SPLIT), twin, "the split lane derives its twin");
    assert_eq!(
        twin.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "kr-atr",
            "kr-avgvol",
            "kr-breakout",
            "kr-setups",
            "kr-zones"
        ]
    );
    let adjusted = wilder_atr(&bars_of(&split.twin), 14)
        .expect("kernel")
        .expect("warm");
    let atr = of(&out, SPLIT, "kr-atr");
    assert_eq!(
        atr.values[derived::ATR_14_KEY],
        fixed_from_stat(adjusted.stat()).expect("finite")
    );
    assert_eq!(
        atr.available_at_ns, known,
        "the factor's receipt is an input clock"
    );
    let zones = of(&out, SPLIT, "kr-zones");
    assert!(zones.values.contains_key(derived::ZONE_LO));
    // The view's last bar is the stored print: the anchor is the stored close.
    let last = split.raw.last().expect("a last row");
    assert_eq!(zones.values[derived::ZONE_ANCHOR], fixed(last[3], 0));

    // As stored: the cliff inside the window.
    let raw = wilder_atr(&bars_of(&split.raw), 14)
        .expect("kernel")
        .expect("warm");
    assert!(raw.stat() > 1.5 * adjusted.stat(), "{raw:?} {adjusted:?}");
    assert_eq!(
        one(&split.stored(evening), "kr-atr").values[derived::ATR_14_KEY],
        fixed_from_stat(raw.stat()).expect("finite")
    );

    // The row received after the decision: cut at the ex-date, no fact but the
    // setups' stated shortfall (lead 46 #2-5).
    let late = split.book(CorporateActionKind::Split, (2, 1), evening + HOUR);
    let lane = split
        .world
        .bars
        .bars(SPLIT, Timeframe::D1, split.days.len())
        .expect("the lane")
        .to_vec();
    let calendar = split.world.truth.calendar_handle(MarketId::Kr);
    let cut = late.series(MarketId::Kr, SPLIT, &lane, Some(calendar.as_ref()), evening);
    assert_eq!((cut.after_last_cut, cut.adjusted), (split.ex, false));
    // Why: the row is not read before it is knowable, so the cliff is a break
    // nothing explains (not an action without a factor).
    let row = action_row(
        "KR-000000090",
        CorporateActionKind::Split,
        (2, 1),
        split.days[split.ex],
        evening + HOUR,
    );
    let ledger = Ledger::from_parts(
        vec![row],
        vec![(SPLIT.to_string(), "KR-000000090".to_string(), 0, None)],
    );
    let dates: Vec<i32> = lane
        .iter()
        .map(|bar| price_basis::bar_date(MarketId::Kr, bar.ts_ns()))
        .collect();
    let sessions: Vec<i32> = open_days()
        .into_iter()
        .map(stock_analysis::time::date32)
        .collect();
    let viewed = price_basis::view(
        SPLIT,
        MarketId::Kr,
        &lane,
        &dates,
        Some(&vec![BarBasis::Raw; lane.len()]),
        &ledger,
        &sessions,
        &price_basis::as_of(MarketId::Kr, evening),
    )
    .expect("a view");
    assert_eq!(
        viewed
            .cuts
            .last()
            .map(|cut| (cut.index, cut.reason.clone())),
        Some((split.ex, CutReason::UnexplainedBreak))
    );
    let early = split.derive(&late, evening);
    let early = datum(&early, SPLIT);
    assert_eq!(
        early.keys().map(String::as_str).collect::<Vec<_>>(),
        ["kr-setups"],
        "{early:?}"
    );
    assert_eq!(
        early["kr-setups"].2[derived::SETUPS_UNJUDGED],
        "PRICE_BREAK_UNADJUSTED:5/60"
    );
}

/// (b) The 52-week detector after a 2:1 split 140 sessions back: as stored,
/// the 52-week high is a pre-split print and nothing can break out; on the
/// adjusted series the breakout fires at the split-adjusted level — the
/// twin's.
#[test]
fn a_forward_split_months_back_lets_the_52_week_breakout_fire() {
    let twin: Vec<Row> = momentum_base()
        .into_iter()
        .map(|[open, high, low, close, volume]| {
            [open / 2, high / 2, low / 2, close / 2, volume * 2]
        })
        .collect();
    let mut split = split_world(twin, 140, (2, 1));
    assert!(
        momentum_52w(&bars_of(&split.twin))
            .expect("kernel")
            .is_some()
    );
    assert_eq!(momentum_52w(&bars_of(&split.raw)).expect("kernel"), None);
    let evening = kst(BASIS_END, 20, 0);
    split.world.until(evening);
    let book = split.book(CorporateActionKind::Split, (2, 1), kst("2025-06-02", 18, 0));
    let out = split.derive(&book, evening);
    assert_eq!(datum(&out, SPLIT), datum(&out, TWIN));
    let breakout = of(&out, SPLIT, "kr-breakout");
    assert!(breakout.flags[derived::BREAKOUT_DETECTED]);
    assert_eq!(breakout.codes[derived::BREAKOUT_DETECTOR], "MOMENTUM_52W");
    assert_eq!(breakout.values[derived::BREAKOUT_LEVEL], fixed(5_000, 0));
    assert!(!one(&split.stored(evening), "kr-breakout").flags[derived::BREAKOUT_DETECTED]);
}

/// (c) A 1:5 reverse split on the lane's last day, a heavy print: as stored
/// the close is five times every 52-week high and the lane breaks out; on the
/// adjusted series the close sits inside its range — no breakout, the twin's.
#[test]
fn a_reverse_split_is_no_breakout() {
    // The post-action unit: a tight wave about 10,000; the last day closes
    // 10,000 on twelve times the volume.
    let mut prev = 10_000;
    let mut twin: Vec<Row> = (0..259_i64)
        .map(|i| {
            let step = i % 12;
            let close = 9_850 + 50 * if step < 6 { step } else { 12 - step };
            let row = bar_row(prev, close, 50, 200_000);
            prev = close;
            row
        })
        .collect();
    twin.push([9_950, 10_025, 9_925, 10_000, 2_400_000]);
    let mut split = split_world(twin, 1, (1, 5));
    let evening = kst(BASIS_END, 20, 0);
    split.world.until(evening);
    let calendar = split.world.truth.calendar_handle(MarketId::Kr);
    let held = |instrument: &str| {
        split
            .world
            .bars
            .bars(instrument, Timeframe::D1, split.days.len())
            .expect("the lane")
            .to_vec()
    };
    let stored = derived::lane_breakout(&held(SPLIT), calendar.as_ref()).expect("kernel");
    assert!(stored.live.is_some(), "as stored it breaks out: {stored:?}");
    let adjusted = derived::lane_breakout(&held(TWIN), calendar.as_ref()).expect("kernel");
    assert_eq!(adjusted.live, None);
    let book = split.book(
        CorporateActionKind::ReverseSplit,
        (1, 5),
        kst("2025-10-01", 18, 0),
    );
    let out = split.derive(&book, evening);
    assert_eq!(datum(&out, SPLIT), datum(&out, TWIN));
    assert!(!of(&out, SPLIT, "kr-breakout").flags[derived::BREAKOUT_DETECTED]);
    assert!(one(&split.stored(evening), "kr-breakout").flags[derived::BREAKOUT_DETECTED]);
}

/// (e) Replay: a decision before the split's row was knowable reads the view
/// of its instant — cut at the ex-date, no daily fact; the next view of the
/// same bars after the row is knowable derives the adjusted facts (the
/// book's stamp moved, the day did not); the same views replayed give the
/// same facts, bit for bit.
#[test]
fn a_replay_reads_the_basis_knowable_at_each_instant() {
    let mut split = split_world(half_wave(255), 5, (2, 1));
    let evening = kst(BASIS_END, 20, 0);
    split.world.until(evening);
    let known = kst(BASIS_END, 21, 0);
    let book = split.book(CorporateActionKind::Split, (2, 1), known);
    let views = [
        view(MarketId::Kr, SPLIT, evening, vec![]),
        view(MarketId::Kr, TWIN, evening, vec![]),
        view(MarketId::Kr, SPLIT, known + MINUTE, vec![]),
    ];
    let run = || {
        let mut derivation = split.world.derivation(0);
        views
            .iter()
            .map(|view| {
                derivation
                    .on_view_on(view, &split.world.bars, &book)
                    .expect("derived")
            })
            .collect::<Vec<_>>()
    };
    let first = run();
    // Before the row: no daily fact but the setups fact, which states why it judges nothing —
    // five bars after a cut nothing knowable explains (lead 46 C1-1: every lane has one).
    assert_eq!(first[0].len(), 1, "before the row: {:?}", first[0]);
    assert_eq!(
        first[0][0].route, "kr-setups",
        "before the row: {:?}",
        first[0]
    );
    assert_unjudged(&first[0][0], 20_251_014, "PRICE_BREAK_UNADJUSTED:5/60");
    assert_eq!(datum(&first[2], SPLIT), datum(&first[1], TWIN));
    // Every fact derived at the view after the row; each new but the setups fact, which
    // restates the unjudged one of the same session (revision 1).
    assert!(first[2].iter().all(|fact| {
        fact.ingested_at_ns == known + MINUTE
            && fact.revision == u32::from(fact.route == "kr-setups")
    }));
    assert_eq!(run(), first, "a replay derives the same facts");
}

/// A cut inside a week: the view's weeks begin with the first whole week
/// after it — the store's weekly lane of the same bars holds the cut week's
/// last sessions as a week, the view does not — while ATR, mean volume and
/// breakout read exactly the bars after the cut. Here the left-out week is
/// the difference between 20 weeks and the weekly source's 20-week minimum.
#[test]
fn a_cut_inside_a_week_leaves_that_week_out_of_the_zones() {
    // After the cut: Wednesday 2025-01-01 to Friday, then the weekly wave's
    // twenty weeks; before it, forty sessions at twice the price.
    let mut post: Vec<Row> = vec![bar_row(10_000, 10_000, 5, 100_000); 3];
    post.extend(weekly_wave());
    let days = days_ending("2025-05-23", post.len() + 40);
    assert_eq!(days[40], date("2025-01-01"));
    let mut raw = vec![[20_000, 20_050, 19_950, 20_000, 50_000]; 40];
    raw.extend(post.iter().copied());
    let mut all = rows(SPLIT, &days, &raw);
    all.extend(rows(TWIN, &days[40..], &post));
    let mut world = World::new(&all);
    let evening = kst("2025-05-23", 20, 0);
    world.until(evening);
    // The split's row is received after the decision: the view cuts at its
    // ex-date, a Wednesday.
    let book = basis_book(
        vec![(
            SPLIT,
            action_row(
                "KR-000000090",
                CorporateActionKind::Split,
                (2, 1),
                date("2025-01-01"),
                evening + HOUR,
            ),
        )],
        &all,
    );
    let mut derivation = world.derivation(0);
    let out: Vec<NormalizedFact> = [SPLIT, TWIN]
        .into_iter()
        .flat_map(|instrument| {
            derivation
                .on_view_on(
                    &view(MarketId::Kr, instrument, evening, vec![]),
                    &world.bars,
                    &book,
                )
                .expect("derived")
        })
        .collect();
    let (split_facts, twin_facts) = (datum(&out, SPLIT), datum(&out, TWIN));
    for route in ["kr-atr", "kr-avgvol", "kr-breakout"] {
        assert_eq!(split_facts[route], twin_facts[route], "{route}");
    }

    // The oracle: the kernels over the twin's lane and its store weeks.
    let lane = world
        .bars
        .bars(TWIN, Timeframe::D1, post.len())
        .expect("the lane")
        .to_vec();
    let held = world.bars.completed_len(TWIN, Timeframe::W1);
    let weeks = world
        .bars
        .bars(TWIN, Timeframe::W1, held)
        .expect("weeks")
        .to_vec();
    assert_eq!(
        weeks[0].ts_ns(),
        kst("2024-12-30", 9, 0),
        "the cut week, partial"
    );
    let own = weeks
        .iter()
        .position(|week| week.ts_ns() == kst("2025-05-19", 9, 0))
        .expect("the day's own week");
    assert_eq!(own, 20);
    let atr = wilder_atr(&lane, 14).expect("kernel").expect("warm");
    let close = lane.last().expect("a last bar").close();
    let today: Vec<_> = [
        momentum_52w(&lane).expect("kernel"),
        rectangle(&lane).expect("kernel"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let zone = |w1: &[Bar]| {
        let levels = build_key_levels(
            &KeyLevelInputs {
                d1: &lane,
                w1,
                price: close,
                atr: Some(atr),
                detections: &today,
            },
            None,
        )
        .expect("key levels");
        nearest_support_zone(&levels, close, Some(atr), None, false).expect("kernel")
    };
    let (whole, with_part) = (zone(&weeks[1..own]), zone(&weeks[..own]));
    assert_ne!(whole, with_part, "the fixture tells the two apart");
    let bounds = |instrument: &str| {
        let zones = of(&out, instrument, "kr-zones");
        (
            zones.values.get(derived::ZONE_LO).copied(),
            zones.values.get(derived::ZONE_HI).copied(),
        )
    };
    let edges = |zone: &Option<LevelZone>| {
        (
            zone.as_ref().map(|zone| zone.lo),
            zone.as_ref().map(|zone| zone.hi),
        )
    };
    assert_eq!(bounds(SPLIT), edges(&whole), "the view: whole weeks");
    assert_eq!(bounds(TWIN), edges(&with_part), "the store: the part too");
}

/// LIVE-12 4/4: the ex session of a 2:1 split before its daily bar exists — the
/// lane's last bar is the session before — carries the lane forward onto the new
/// basis: every daily fact of the split lane is its never-split twin's (the series
/// in the post-action unit throughout). The evening before the ex-date the factor's
/// session has not begun: the split lane reads as stored.
#[test]
fn the_ex_session_carries_the_daily_facts_onto_the_new_basis() {
    let twin = half_wave(255);
    let days = whole_weeks(twin.len());
    let mut padded = vec![twin[0]; days.len() - twin.len()];
    padded.extend(twin);
    // Every stored bar is before the action: the lane in the pre-action unit.
    let raw = raw_across(&padded, days.len(), (2, 1));
    let mut all = rows(SPLIT, &days, &raw);
    all.extend(rows(TWIN, &days, &padded));
    let mut world = World::new(&all);
    let last = *days.last().expect("days");
    let ex = *open_days()
        .range(last.succ_opt().expect("next")..)
        .next()
        .expect("an open day after the lane");
    let book = basis_book(
        vec![(
            SPLIT,
            action_row(
                "KR-000000090",
                CorporateActionKind::Split,
                (2, 1),
                ex,
                at(last, 18, 0, KST),
            ),
        )],
        &all,
    );
    let session = at(ex, 10, 0, KST);
    world.until(session);
    let derive = |world: &World, at_ns: i64| -> Vec<NormalizedFact> {
        let mut derivation = world.derivation(0);
        [SPLIT, TWIN]
            .into_iter()
            .flat_map(|instrument| {
                derivation
                    .on_view_on(
                        &view(MarketId::Kr, instrument, at_ns, vec![]),
                        &world.bars,
                        &book,
                    )
                    .expect("derived")
            })
            .collect()
    };
    let carried = derive(&world, session);
    let twin = datum(&carried, TWIN);
    assert!(!twin.is_empty(), "the twin derives its facts");
    assert_eq!(datum(&carried, SPLIT), twin);

    let evening = derive(&world, at(last, 20, 0, KST));
    assert_ne!(
        datum(&evening, SPLIT),
        datum(&evening, TWIN),
        "before the ex session the lane is the stored, pre-action one"
    );
}

// ── the setups (STR-31, `plan/impl/STR-31-setups.md` §1) ────────────────────

/// A lane halted for 17 sessions before its last 310 bars.
const HALT_BEFORE: &str = "KRX:000100";
/// The same lane halted inside its last 310 bars.
const HALT_INSIDE: &str = "KRX:000101";
/// A lane whose halt leaves 40 sessions after it.
const HALT_LATE: &str = "KRX:000104";

/// Local (KST) date of a KR daily bar labelled `ts_ns`.
fn kst_day(ts_ns: i64) -> NaiveDate {
    chrono::DateTime::from_timestamp_nanos(ts_ns + KST).date_naive()
}

/// Values and flags of a `STRUCTURE.SETUPS` fact.
type SetupsDatum = (BTreeMap<String, Fixed>, BTreeMap<String, bool>);

/// What the kernel states for the last day of `window` (the bars the scan
/// reads, oldest first, each day its KST date as the lake's `Date32`):
/// `setups_judged`, `setups_as_of` and every candidate-shaped pair of
/// `setups::scan` — READY, within the timing's reach, not observe-only — with
/// its lines and flags, detected at `detected_at_ns`.
fn kernel_setups(window: &[Bar], detected_at_ns: i64) -> SetupsDatum {
    let days: Vec<i32> = window
        .iter()
        .map(|bar| stock_analysis::time::date32(kst_day(bar.ts_ns())))
        .collect();
    let judged = kst_day(window.last().expect("a window").ts_ns());
    let as_of: i64 = judged.format("%Y%m%d").to_string().parse().expect("a date");
    let mut values = BTreeMap::from([(derived::SETUPS_AS_OF.to_string(), fixed(as_of, 0))]);
    let mut flags = BTreeMap::from([(derived::SETUPS_JUDGED.to_string(), true)]);
    // KR lanes: the stated money floor (C6), as the lake's and the runner's.
    let floor = Some(stock_data::screen::patterns::daily::KRW_MONEY_FLOOR);
    for hit in setups::scan(window, &days, floor) {
        let fired = SetupFired {
            setup: hit.setup,
            timing: hit.timing,
            ready: hit.bucket == Bucket::Ready,
            proximity_ok: hit.proximity_ok(),
            observe_only: hit.observe_only(),
        };
        let id = setups::fact_id(hit.setup, hit.timing);
        // The WATCH list, apart (`derive.rs` "Setups").
        if let Some(d_atr) = derived::setup_watch_d_atr(&hit) {
            let key = |field: &str| {
                format!(
                    "{}{}",
                    derived::SETUP_WATCH_PREFIX,
                    derived::setup_key(&id, field)
                )
            };
            values.insert(
                key(derived::SETUP_ENTRY),
                fixed_from_stat(hit.entry).expect("a finite line"),
            );
            values.insert(
                key(derived::SETUP_WATCH_D_ATR),
                fixed_from_stat(d_atr).expect("a finite distance"),
            );
            continue;
        }
        if !fired.candidate_shaped() {
            continue;
        }
        let key = |field: &str| derived::setup_key(&id, field);
        values.insert(
            key(derived::SETUP_ENTRY),
            fixed_from_stat(hit.entry).expect("a finite line"),
        );
        values.insert(
            key(derived::SETUP_INVALIDATION),
            fixed_from_stat(hit.invalidation).expect("a finite line"),
        );
        values.insert(key(derived::SETUP_DETECTED_AT_NS), fixed(detected_at_ns, 0));
        flags.insert(key(derived::SETUP_FIRED), hit.fired);
        flags.insert(key(derived::SETUP_BUCKET_READY), true);
        flags.insert(key(derived::SETUP_PROXIMITY_OK), true);
    }
    (values, flags)
}

/// The values and flags `fact` carries.
fn setups_datum(fact: &NormalizedFact) -> SetupsDatum {
    (fact.values.clone(), fact.flags.clone())
}

/// `fact` is the setups fact of a window the lake does not judge, of the
/// session `as_of` (`YYYYMMDD`), for `why` (`setups_unjudged`): no pair,
/// which decides nothing.
fn assert_unjudged(fact: &NormalizedFact, as_of: i64, why: &str) {
    assert_eq!(
        setups_datum(fact),
        (
            BTreeMap::from([(derived::SETUPS_AS_OF.to_string(), fixed(as_of, 0))]),
            BTreeMap::from([(derived::SETUPS_JUDGED.to_string(), false)]),
        ),
        "{} {}",
        fact.instrument,
        fact.route
    );
    assert_eq!(fact.codes[derived::SETUPS_UNJUDGED], why);
}

/// The end of `day`'s regular session in `world`'s KR calendar — a setups
/// detection's instant.
fn session_end(world: &World, day: NaiveDate) -> i64 {
    let calendar = world.truth.calendar_handle(MarketId::Kr);
    session_interval(Timeframe::D1, calendar.as_ref(), day)
        .expect("the calendar")
        .expect("a session")
        .end_ns
}

/// The unreached lanes, read as stored and on a ledger that reaches MOM
/// without moving a bar: every lane has its setups fact on each evening
/// (lead 46 #2-5), the last on BASIS_END, MOM's clocked as the breakout. MOM
/// and RECT are one segment: judged, and each fact is exactly the kernel's
/// candidate-shaped pairs over the bars the store holds (RECT's 135 — under
/// the 252-bar setups' need, judged all the same: lead 46 C1-1). CLIFF's
/// closes double over its last five sessions — outside the KR price limit, a
/// cut the ledger does not explain, five bars after it: the fact says so,
/// with no pair.
#[test]
fn setups_are_the_kernels_on_the_lakes_windows_only() {
    let mut world = unaffected_world();
    world.until(kst(BASIS_END, 20, 0));
    let held = world
        .bars
        .bars(MOM, Timeframe::D1, 260)
        .expect("MOM's lane")
        .to_vec();
    let expected = kernel_setups(&held, session_end(&world, date(BASIS_END)));
    assert!(
        expected.1.len() > 1,
        "the fixture names a candidate-shaped pair: {expected:?}"
    );
    let rect_held = world
        .bars
        .bars(RECT, Timeframe::D1, 135)
        .expect("RECT's lane")
        .to_vec();
    assert_eq!(rect_held.len(), 135);
    let rect_expected = kernel_setups(&rect_held, session_end(&world, date(BASIS_END)));
    let book = unaffected_book(mom_split("2025-10-16"));
    let runs = [
        unaffected_run(&mut |derivation, view, bars| {
            derivation.on_view(view, bars).expect("derived")
        }),
        unaffected_run(&mut |derivation, view, bars| {
            derivation.on_view_on(view, bars, &book).expect("derived")
        }),
    ];
    for facts in &runs {
        let setups = on(facts, "kr-setups");
        let last = |instrument: &str| last_of(&setups, instrument);
        let mom = last(MOM);
        assert_eq!(setups_datum(mom), expected);
        assert_eq!(setups_datum(last(RECT)), rect_expected);
        assert!(!mom.codes.contains_key(derived::SETUPS_UNJUDGED));
        // MOM's last breakout fact is BASIS_END evening's: the hour views of the
        // next session carry no new daily bar, so no daily fact is derived again.
        let breakout = on(facts, "kr-breakout")
            .into_iter()
            .rfind(|fact| fact.instrument == MOM)
            .expect("MOM's breakout fact");
        assert_eq!(
            (mom.occurred_at_ns, mom.available_at_ns, mom.quality),
            (
                breakout.occurred_at_ns,
                breakout.available_at_ns,
                breakout.quality
            ),
            "the setups read the breakout's whole lane here: its clocks"
        );
        assert_unjudged(last(CLIFF), 20_251_014, "PRICE_BREAK_UNADJUSTED:5/60");
    }
}

/// The last of `setups` of `instrument`.
fn last_of<'f>(setups: &[&'f NormalizedFact], instrument: &str) -> &'f NormalizedFact {
    setups
        .iter()
        .rfind(|fact| fact.instrument == instrument)
        .copied()
        .unwrap_or_else(|| panic!("{instrument}: no setups fact"))
}

/// The intraday setups (`derive.rs`, "Intraday setups"; B v1): the 52-week fixture judged on
/// BASIS_END's close, then each completed M15 bar of the next session judges that window with
/// the session's bar so far — open, range and close of its quarters, its volume the time-of-day
/// RVOL × the window's mean volume — keeping the T2/T4 candidate-shaped pairs, detected at the
/// quarter's end. Without the past sessions' profiles it says why, never a guessed volume.
#[test]
fn intraday_setups_judge_the_window_with_the_sessions_bar_so_far() {
    const M15_ROUTE: (&str, &str, &str) = ("kr-setups-m15", derived::SETUPS_M15, KRX);
    let mut routes = ROUTES.to_vec();
    routes.push(M15_ROUTE);
    let facts: Vec<&str> = DECLARED.into_iter().chain([derived::SETUPS_M15]).collect();
    let rows = rows(MOM, &days_ending(BASIS_END, 260), &momentum_base());
    let mut world = World::holding_on(&rows, derived::SETUPS_WINDOW, &routes, &facts);
    world.bars = std::mem::take(&mut world.bars)
        .with_capacity(Timeframe::M15, 64)
        .expect("an M15 lane");
    let evening = kst(BASIS_END, 20, 0);
    world.until(evening);
    let held = world
        .bars
        .bars(MOM, Timeframe::D1, 260)
        .expect("MOM's lane")
        .to_vec();
    let mut derivation = world.derivation(0);
    let out = derivation
        .on_view(&view(MarketId::Kr, MOM, evening, vec![]), &world.bars)
        .expect("derived");
    assert!(
        one(&out, "kr-setups").flags[derived::SETUPS_JUDGED],
        "the window an intraday judgment extends"
    );
    let next = "2025-10-15";
    let close = held.last().expect("a day").close().raw();
    let quarter = |k: i64, world: &mut World, derivation: &mut Derivation| -> NormalizedFact {
        let end = kst(next, 9, 15) + k * 15 * MINUTE;
        let mut bar = ranged_hour(MOM, end, close + 10 * k, 20);
        bar.route = "kr-m15".into();
        let mut quarter_view = view(MarketId::Kr, MOM, end + 2 * NS, vec![]);
        quarter_view
            .facts
            .insert(CapabilityId("OHLCV.M15".into()), Arc::new(bar));
        assert!(
            world
                .bars
                .observe(&quarter_view)
                .iter()
                .all(|(_, admitted)| admitted.is_ok()),
            "the store takes quarter {k}"
        );
        let out = derivation
            .on_view(&quarter_view, &world.bars)
            .expect("derived");
        one(&out, "kr-setups-m15").clone()
    };
    // No profiles set: not judged, and why.
    let first = quarter(0, &mut world, &mut derivation);
    assert!(!first.flags[derived::SETUPS_JUDGED]);
    assert_eq!(
        first.codes[derived::SETUPS_UNJUDGED],
        "INTRADAY_VOLUME_PARTIAL:TOD_PROFILES_NOT_SET"
    );
    // Twenty past sessions of 200 shares through each 30-minute step: at 09:30 the two quarters'
    // 200 (100 each) are an RVOL of exactly 1.
    let profile: derived::TodProfile = std::array::from_fn(|step| 200 * (step as i64 + 1));
    derivation.set_tod_profiles(MOM, date(next), Ok(vec![profile; 20]));
    let second = quarter(1, &mut world, &mut derivation);
    assert!(second.flags[derived::SETUPS_JUDGED], "{second:?}");
    assert_eq!(
        second.values[derived::SETUPS_M15_TOD_RVOL],
        fixed(10_000, 4)
    );
    assert_eq!(
        second.codes[derived::VOLUME_BASIS],
        derived::VOLUME_BASIS_TOD_RVOL
    );
    // The kernel over the same window and bar.
    let quarters: Vec<Bar> = world
        .bars
        .completed(MOM, Timeframe::M15)
        .map(|done| *done.bar)
        .collect();
    assert_eq!(quarters.len(), 2);
    let open_ns = kst(next, 9, 0);
    let recent = &held[held.len() - 20..];
    let mean = recent.iter().map(|bar| bar.volume() as f64).sum::<f64>() / 20.0;
    let partial = Bar::new(
        open_ns,
        quarters[0].open(),
        quarters
            .iter()
            .map(Bar::high)
            .max_by(|a, b| a.raw().cmp(&b.raw()))
            .expect("a quarter"),
        quarters
            .iter()
            .map(Bar::low)
            .min_by(|a, b| a.raw().cmp(&b.raw()))
            .expect("a quarter"),
        quarters[1].close(),
        mean.round() as i64,
    )
    .expect("a bar");
    let mut window = held.clone();
    window.push(partial);
    let days: Vec<i32> = window
        .iter()
        .map(|bar| stock_analysis::time::date32(kst_day(bar.ts_ns())))
        .collect();
    let end = kst(next, 9, 30);
    let mut expected = BTreeMap::new();
    for hit in setups::scan(
        &window,
        &days,
        Some(stock_data::screen::patterns::daily::KRW_MONEY_FLOOR),
    ) {
        let shaped = SetupFired {
            setup: hit.setup,
            timing: hit.timing,
            ready: hit.bucket == Bucket::Ready,
            proximity_ok: hit.proximity_ok(),
            observe_only: hit.observe_only(),
        }
        .candidate_shaped();
        if !shaped || !derived::INTRADAY_TIMINGS.contains(&hit.timing) {
            continue;
        }
        let id = setups::fact_id(hit.setup, hit.timing);
        expected.insert(
            derived::setup_key(&id, derived::SETUP_ENTRY),
            fixed_from_stat(hit.entry).expect("a line"),
        );
        expected.insert(
            derived::setup_key(&id, derived::SETUP_INVALIDATION),
            fixed_from_stat(hit.invalidation).expect("a line"),
        );
        expected.insert(
            derived::setup_key(&id, derived::SETUP_DETECTED_AT_NS),
            fixed(end, 0),
        );
    }
    let pairs: BTreeMap<String, Fixed> = second
        .values
        .iter()
        .filter(|(key, _)| key.contains("__"))
        .map(|(key, value)| (key.clone(), *value))
        .collect();
    assert_eq!(pairs, expected);
    assert_eq!(second.occurred_at_ns, end);
}

/// A new listing: 30 sessions — the §2 gates admit it from 5, the setups
/// judge from 60. Its fact states the shortfall (lead 46 #2-5, C1-1): not
/// judged, `BARS_SHORT_FOR_SETUP:30/60`, no pair.
#[test]
fn a_lane_short_of_the_judges_minimum_states_it() {
    const NEW: &str = "KRX:000105";
    let rows = rows(NEW, &days_ending(BASIS_END, 30), &half_wave(30));
    let mut world = World::holding(&rows, 400);
    let evening = kst(BASIS_END, 20, 0);
    world.until(evening);
    let out = world
        .derivation(0)
        .on_view(&view(MarketId::Kr, NEW, evening, vec![]), &world.bars)
        .expect("derived");
    assert_unjudged(
        one(&out, "kr-setups"),
        20_251_014,
        "BARS_SHORT_FOR_SETUP:30/60",
    );
}

/// A lane of 330 sessions in a store keeping 400: the setups read its last 310
/// (`SETUPS_WINDOW`) — a 17-session halt (over 20 calendar days) before them
/// is outside the window and the fact is the kernel's over those 310; the same
/// halt inside them leaves 230 bars after it, which the fact reads — never
/// across the halt (lead 46 C1-1) — read as stored and on a ledger that
/// reaches the lane alike (a lane the ledger reaches is cut by its view only;
/// the gaps of its bars after the last cut are still cut); a halt 40 sessions
/// before the end leaves too few: `SESSION_GAP_OVER_20D:40/60`.
#[test]
fn setups_read_their_window_and_never_across_a_halt() {
    let halted = |at: usize| -> Vec<NaiveDate> {
        let mut days = days_ending(BASIS_END, 330 + 17);
        days.drain(at..at + 17);
        days
    };
    let series = half_wave(330);
    let before = halted(10);
    let inside = halted(100);
    let late = halted(290);
    assert!(
        (before[10] - before[9]).num_days() > 20,
        "a halt, not a holiday"
    );
    let mut all = rows(HALT_BEFORE, &before, &series);
    all.extend(rows(HALT_INSIDE, &inside, &series));
    all.extend(rows(HALT_LATE, &late, &series));
    let mut world = World::holding(&all, 400);
    let evening = kst(BASIS_END, 20, 0);
    world.until(evening);
    let held = world
        .bars
        .bars(HALT_BEFORE, Timeframe::D1, 330)
        .expect("the whole lane is held")
        .to_vec();
    let expected = kernel_setups(
        &held[330 - derived::SETUPS_WINDOW..],
        session_end(&world, date(BASIS_END)),
    );
    let inside_held = world
        .bars
        .bars(HALT_INSIDE, Timeframe::D1, 330)
        .expect("the whole lane is held")
        .to_vec();
    let after_halt = kernel_setups(&inside_held[100..], session_end(&world, date(BASIS_END)));
    let derive = |instrument: &str, book: &PriceBasisBook| {
        world
            .derivation(0)
            .on_view_on(
                &view(MarketId::Kr, instrument, evening, vec![]),
                &world.bars,
                book,
            )
            .expect("derived")
    };
    let stored = PriceBasisBook::default();
    assert_eq!(
        setups_datum(one(&derive(HALT_BEFORE, &stored), "kr-setups")),
        expected
    );
    assert_eq!(
        setups_datum(one(&derive(HALT_INSIDE, &stored), "kr-setups")),
        after_halt
    );
    assert_unjudged(
        one(&derive(HALT_LATE, &stored), "kr-setups"),
        20_251_014,
        "SESSION_GAP_OVER_20D:40/60",
    );
    let ledger = basis_book(
        vec![(
            HALT_INSIDE,
            action_row(
                "KR-000000101",
                CorporateActionKind::Split,
                (2, 1),
                date("2025-10-16"),
                kst("2025-10-02", 18, 0),
            ),
        )],
        &all,
    );
    assert_eq!(
        setups_datum(one(&derive(HALT_INSIDE, &ledger), "kr-setups")),
        after_halt
    );
}

/// The 52-week fixture in half its unit, split 2:1 140 sessions back (a ×½
/// close, outside the KR limit). Read as stored, that break is a cut and the
/// fact reads the 140 bars after it (lead 46 C1-1); on the ledger that states
/// the split the lane is its never-split twin, and both facts are the
/// kernel's over the twin's bars.
#[test]
fn setups_fact_equals_kernel_on_basis_lane() {
    let twin: Vec<Row> = momentum_base()
        .into_iter()
        .map(|[open, high, low, close, volume]| {
            [open / 2, high / 2, low / 2, close / 2, volume * 2]
        })
        .collect();
    let mut split = split_world(twin, 140, (2, 1));
    let evening = kst(BASIS_END, 20, 0);
    split.world.until(evening);
    let held = split
        .world
        .bars
        .bars(TWIN, Timeframe::D1, split.days.len())
        .expect("the twin's lane")
        .to_vec();
    let expected = kernel_setups(&held, session_end(&split.world, date(BASIS_END)));
    assert!(
        expected.1.len() > 1,
        "the fixture names a candidate-shaped pair: {expected:?}"
    );
    let book = split.book(CorporateActionKind::Split, (2, 1), kst("2025-06-02", 18, 0));
    let out = split.derive(&book, evening);
    assert_eq!(setups_datum(of(&out, TWIN, "kr-setups")), expected);
    assert_eq!(
        setups_datum(of(&out, SPLIT, "kr-setups")),
        expected,
        "the split lane on its basis"
    );
    let stored_held = split
        .world
        .bars
        .bars(SPLIT, Timeframe::D1, split.days.len())
        .expect("the split lane")
        .to_vec();
    assert_eq!(split.days.len() - split.ex, 140);
    assert_eq!(
        setups_datum(one(&split.stored(evening), "kr-setups")),
        kernel_setups(
            &stored_held[split.ex..],
            session_end(&split.world, date(BASIS_END))
        ),
        "read as stored: the bars after the break"
    );
}

/// A lane of `n` sessions to [`BASIS_END`] whose prices double from its bar
/// `n − after` on, in a store keeping 400 daily bars, and the book whose one
/// row — a 3:1 split ex that day, a factor that does not explain the move —
/// cuts the view there (the ratio left standing at a ledger action): the
/// lane after the cut holds `after` bars.
fn cut_lane(id: &str, row_id: &str, n: usize, after: usize) -> (World, PriceBasisBook) {
    let days = days_ending(BASIS_END, n);
    let at = n - after;
    let series: Vec<Row> = half_wave(n)
        .into_iter()
        .enumerate()
        .map(|(i, [open, high, low, close, volume])| {
            if i >= at {
                [open * 2, high * 2, low * 2, close * 2, volume]
            } else {
                [open, high, low, close, volume]
            }
        })
        .collect();
    let rows = rows(id, &days, &series);
    let book = basis_book(
        vec![(
            id,
            action_row(
                row_id,
                CorporateActionKind::Split,
                (3, 1),
                days[at],
                kst("2025-06-02", 18, 0),
            ),
        )],
        &rows,
    );
    (World::holding(&rows, 400), book)
}

/// The view's last cut 285 bars back, inside the lake's 310-bar window: the
/// fact reads the 285 bars after it (lead 46 C1-1, the lake's
/// `judge_window`), never across it.
#[test]
fn setups_with_a_view_cut_inside_the_window_read_the_bars_after_it() {
    let (mut world, book) = cut_lane("KRX:000102", "KR-000000102", 330, 285);
    let evening = kst(BASIS_END, 20, 0);
    world.until(evening);
    assert_eq!(
        world
            .bars
            .bars("KRX:000102", Timeframe::D1, 330)
            .expect("the whole lane is held")
            .len(),
        330
    );
    let out = world
        .derivation(0)
        .on_view_on(
            &view(MarketId::Kr, "KRX:000102", evening, vec![]),
            &world.bars,
            &book,
        )
        .expect("derived");
    let held = world
        .bars
        .bars("KRX:000102", Timeframe::D1, 330)
        .expect("the whole lane is held")
        .to_vec();
    assert_eq!(
        setups_datum(one(&out, "kr-setups")),
        kernel_setups(&held[45..], session_end(&world, date(BASIS_END)))
    );
}

/// The view's last cut 40 bars back: under the judge's 60 after it — the fact
/// says so (`PRICE_BREAK_UNADJUSTED:40/60`), no pair.
#[test]
fn setups_with_too_few_bars_after_a_view_cut_state_it() {
    let (mut world, book) = cut_lane("KRX:000106", "KR-000000106", 330, 40);
    let evening = kst(BASIS_END, 20, 0);
    world.until(evening);
    let out = world
        .derivation(0)
        .on_view_on(
            &view(MarketId::Kr, "KRX:000106", evening, vec![]),
            &world.bars,
            &book,
        )
        .expect("derived");
    assert_unjudged(
        one(&out, "kr-setups"),
        20_251_014,
        "PRICE_BREAK_UNADJUSTED:40/60",
    );
}

/// The view's last cut 325 bars back, before the lake's 310-bar window: the
/// window lies after it and is judged — the kernel's pairs over the last 310
/// stored bars.
#[test]
fn setups_with_a_view_cut_before_the_window_judge_its_last_310_bars() {
    let (mut world, book) = cut_lane("KRX:000103", "KR-000000103", 340, 325);
    let evening = kst(BASIS_END, 20, 0);
    world.until(evening);
    let held = world
        .bars
        .bars("KRX:000103", Timeframe::D1, 340)
        .expect("the whole lane is held")
        .to_vec();
    let expected = kernel_setups(
        &held[340 - derived::SETUPS_WINDOW..],
        session_end(&world, date(BASIS_END)),
    );
    let out = world
        .derivation(0)
        .on_view_on(
            &view(MarketId::Kr, "KRX:000103", evening, vec![]),
            &world.bars,
            &book,
        )
        .expect("derived");
    assert_eq!(setups_datum(one(&out, "kr-setups")), expected);
}

// ── market regime and breadth ───────────────────────────────────────────────

/// The KR benchmark of the regime golden.
const BENCH: &str = "KRX:KOSPI";

/// The regime and breadth (`derive_regime.rs`) are the kernels over the
/// benchmark's `D1` lane and the universe's `D1` lanes on the benchmark's
/// session axis, clocked at the benchmark's day and published to each
/// instrument of the market; the benchmark's own view publishes nothing.
#[test]
fn regime_and_breadth_are_the_kernels_over_the_benchmark_and_the_universe() {
    let last = "2025-06-30";
    let days = days_ending(last, 300);
    let bench: Vec<Row> = (0..300_i64)
        .map(|k| {
            let close = 2_500 + 2 * k + k % 17 - 8;
            bar_row(close - 3, close, 4, 1_000_000)
        })
        .collect();
    let mut lake = rows(BENCH, &days, &bench);
    let universe: Vec<String> = (0..25).map(|i| format!("KRX:1{i:05}")).collect();
    for (i, id) in universe.iter().enumerate() {
        let i = i as i64;
        let series: Vec<Row> = (0..300_i64)
            .map(|k| {
                let close = 10_000 + 100 * i + k * (i % 5 - 2) * 3 + (k * (7 + i)) % 40 * 5;
                bar_row(close - 10, close, 15, 100_000 + 1_000 * i)
            })
            .collect();
        lake.extend(rows(id, &days, &series));
    }
    let mut routes = ROUTES.to_vec();
    routes.push(("kr-regime", derive_regime::REGIME, KRX));
    routes.push(("kr-breadth", derive_regime::BREADTH, KRX));
    let facts: Vec<&str> = DECLARED
        .into_iter()
        .chain(derive_regime::DERIVED_CAPABILITIES)
        .collect();
    let mut world = World::holding_on(&lake, derived::SETUPS_WINDOW, &routes, &facts);
    let evening = kst(last, 20, 0);
    world.until(evening);
    let members: BTreeSet<String> = universe.iter().cloned().collect();
    let mut derivation = world
        .derivation(0)
        .with_benchmarks(&[(MarketId::Kr, BENCH.to_string())])
        .expect("a benchmark")
        .with_regime_universe(&[(MarketId::Kr, members)]);

    // The benchmark is context.
    let out = derivation
        .on_view(&view(MarketId::Kr, BENCH, evening, vec![]), &world.bars)
        .expect("derived");
    assert!(on(&out, "kr-regime").is_empty() && on(&out, "kr-breadth").is_empty());

    // The oracle: the kernels over the same lanes.
    let lane = world
        .bars
        .bars(
            BENCH,
            Timeframe::D1,
            world.bars.completed_len(BENCH, Timeframe::D1),
        )
        .expect("the benchmark lane")
        .to_vec();
    let (trend, metrics) = compute_trend_state(&lane)
        .expect("kernel")
        .expect("300 bars decide the trend");
    let posture = compute_market_posture(&lane, Some(trend)).expect("kernel");
    let volatility = compute_volatility_state(&lane, Board::Kospi).expect("kernel");
    let sessions: Vec<NaiveDate> = lane.iter().map(|bar| kst_day(bar.ts_ns())).collect();
    let panel_bars: Vec<(String, Vec<(NaiveDate, Bar)>)> = universe
        .iter()
        .map(|id| {
            let held = world.bars.completed_len(id, Timeframe::D1);
            let bars = world.bars.bars(id, Timeframe::D1, held).expect("a lane");
            let dated = bars
                .iter()
                .map(|bar| (kst_day(bar.ts_ns()), *bar))
                .collect();
            (id.clone(), dated)
        })
        .collect();
    let panel: Vec<(&str, &[(NaiveDate, Bar)])> = panel_bars
        .iter()
        .map(|(id, bars)| (id.as_str(), bars.as_slice()))
        .collect();
    let guard: CaJump<'_> = &kr_limit_jump;
    let snapshot = compute_breadth_internals(
        &panel,
        &sessions,
        BreadthInternalsParams::default(),
        Some(guard),
    )
    .expect("kernel")
    .expect("25 members");

    for instrument in [&universe[0], &universe[7]] {
        let at = evening + NS;
        let out = derivation
            .on_view(&view(MarketId::Kr, instrument, at, vec![]), &world.bars)
            .expect("derived");
        let regime = one(&out, "kr-regime");
        assert_eq!(regime.instrument, *instrument);
        assert_eq!(regime.occurred_at_ns, kst(last, 15, 30));
        assert_eq!(regime.ingested_at_ns, at);
        assert_eq!(regime.codes[derive_regime::REGIME_BENCHMARK], BENCH);
        assert_eq!(regime.codes[derive_regime::REGIME_TREND], trend.code());
        assert_eq!(
            regime.values.get("ma200_dist_pct"),
            metrics
                .ma200_dist_pct
                .map(|value| fixed_from_stat(value).expect("a stat"))
                .as_ref()
        );
        assert_eq!(
            regime.values["trend_vote"],
            fixed_from_stat(f64::from(metrics.vote)).expect("a stat")
        );
        if let Some((state, _)) = posture {
            assert_eq!(regime.codes[derive_regime::REGIME_POSTURE], state.code());
        }
        match volatility {
            Some((state, _)) => {
                assert_eq!(regime.codes[derive_regime::REGIME_VOLATILITY], state.code());
                assert_eq!(
                    Some(regime.codes[derive_regime::REGIME_COMPOSITE].clone()),
                    compute_composite_regime(Some(trend), Some(state))
                );
            }
            None => assert!(
                regime.codes[derive_regime::REGIME_VOLATILITY].starts_with("판정 불가"),
                "a cause, not a blank"
            ),
        }

        let breadth = one(&out, "kr-breadth");
        assert_eq!(breadth.quality, Quality::Healthy);
        assert_eq!(breadth.occurred_at_ns, kst(last, 15, 30));
        assert_eq!(
            breadth.codes[derive_regime::BREADTH_COVERAGE],
            format!("25/25 종목 {last} 봉 보유")
        );
        assert_eq!(breadth.codes[derive_regime::BREADTH_SESSION], last);
        for (key, field) in snapshot.to_flat_dict() {
            match field {
                BreadthField::Count(count) => {
                    assert_eq!(breadth.values[&key], fixed(count as i64, 0), "{key}");
                }
                BreadthField::Stat(Some(stat)) => {
                    let want = fixed_from_stat(stat).expect("a stat");
                    assert_eq!(breadth.values[&key], want, "{key}");
                }
                BreadthField::Stat(None) => assert!(!breadth.values.contains_key(&key), "{key}"),
                BreadthField::Session(_) | BreadthField::Reasons(_) => {}
            }
        }
    }
    // The same readings again are not news.
    let again = derivation
        .on_view(
            &view(MarketId::Kr, &universe[0], evening + 2 * NS, vec![]),
            &world.bars,
        )
        .expect("derived");
    assert!(on(&again, "kr-regime").is_empty() && on(&again, "kr-breadth").is_empty());
}

/// The KR regime is read by board (SB-56, `derive_regime.rs` "Boards"): a KOSDAQ name's
/// `REGIME.COMPOSITE` is the kernels over the KOSDAQ index lane — the volatility on the rule
/// without absolute cuts — a KOSPI name's the market benchmark's, each naming its board; the
/// breadth stays the market's; neither index's own view publishes; a name whose board is not
/// stated reads no regime — a `MISSING` fact saying why, never KOSPI's; a transfer of listing
/// moves the name's regime at its next view.
#[test]
fn a_kosdaq_name_reads_the_kosdaq_index_regime() {
    const KOSDAQ: &str = "KRX:KOSDAQ";
    let last = "2025-06-30";
    let days = days_ending(last, 300);
    // KOSPI climbs, the KOSDAQ index falls: the two boards trend apart.
    let kospi: Vec<Row> = (0..300_i64)
        .map(|k| {
            let close = 2_500 + 2 * k + k % 17 - 8;
            bar_row(close - 3, close, 4, 1_000_000)
        })
        .collect();
    let kosdaq: Vec<Row> = (0..300_i64)
        .map(|k| {
            let close = 1_400 - 2 * k + k % 3;
            bar_row(close + 2, close, 5, 800_000)
        })
        .collect();
    let mut lake = rows(BENCH, &days, &kospi);
    lake.extend(rows(KOSDAQ, &days, &kosdaq));
    let universe: Vec<String> = (0..25).map(|i| format!("KRX:1{i:05}")).collect();
    for (i, id) in universe.iter().enumerate() {
        let i = i as i64;
        let series: Vec<Row> = (0..300_i64)
            .map(|k| {
                let close = 10_000 + 100 * i + k * (i % 5 - 2) * 3 + (k * (7 + i)) % 40 * 5;
                bar_row(close - 10, close, 15, 100_000 + 1_000 * i)
            })
            .collect();
        lake.extend(rows(id, &days, &series));
    }
    let mut routes = ROUTES.to_vec();
    routes.push(("kr-regime", derive_regime::REGIME, KRX));
    routes.push(("kr-breadth", derive_regime::BREADTH, KRX));
    let facts: Vec<&str> = DECLARED
        .into_iter()
        .chain(derive_regime::DERIVED_CAPABILITIES)
        .collect();
    let mut world = World::holding_on(&lake, derived::SETUPS_WINDOW, &routes, &facts);
    let evening = kst(last, 20, 0);
    world.until(evening);
    let members: BTreeSet<String> = universe.iter().cloned().collect();
    let mut derivation = world
        .derivation(0)
        .with_benchmarks(&[(MarketId::Kr, BENCH.to_string())])
        .expect("a benchmark")
        .with_board_benchmarks(&[
            (MarketId::Kr, "KOSPI".to_string(), BENCH.to_string()),
            (MarketId::Kr, "KOSDAQ".to_string(), KOSDAQ.to_string()),
        ])
        .with_regime_universe(&[(MarketId::Kr, members)]);

    // Both indexes are context.
    for index in [BENCH, KOSDAQ] {
        let out = derivation
            .on_view(&view(MarketId::Kr, index, evening, vec![]), &world.bars)
            .expect("derived");
        assert!(
            on(&out, "kr-regime").is_empty() && on(&out, "kr-breadth").is_empty(),
            "{index}"
        );
    }

    // The oracle: the kernels over each index lane.
    let lane_of = |id: &str| {
        world
            .bars
            .bars(
                id,
                Timeframe::D1,
                world.bars.completed_len(id, Timeframe::D1),
            )
            .expect("an index lane")
            .to_vec()
    };
    let kospi_lane = lane_of(BENCH);
    let kosdaq_lane = lane_of(KOSDAQ);
    let (kospi_trend, _) = compute_trend_state(&kospi_lane)
        .expect("kernel")
        .expect("300 bars decide the trend");
    let (kosdaq_trend, kosdaq_metrics) = compute_trend_state(&kosdaq_lane)
        .expect("kernel")
        .expect("300 bars decide the trend");
    assert_ne!(
        kospi_trend, kosdaq_trend,
        "the fixture's boards trend apart"
    );
    let kosdaq_volatility = compute_volatility_state(&kosdaq_lane, Board::Kosdaq).expect("kernel");

    let at = evening + NS;
    derivation.set_board(&universe[0], Some("KOSPI".to_string()));
    derivation.set_board(&universe[1], Some("KOSDAQ".to_string()));
    derivation.set_board(&universe[2], None);
    let kospi_out = derivation
        .on_view(&view(MarketId::Kr, &universe[0], at, vec![]), &world.bars)
        .expect("derived");
    let kosdaq_out = derivation
        .on_view(&view(MarketId::Kr, &universe[1], at, vec![]), &world.bars)
        .expect("derived");
    let unknown_out = derivation
        .on_view(&view(MarketId::Kr, &universe[2], at, vec![]), &world.bars)
        .expect("derived");

    let regime = one(&kospi_out, "kr-regime");
    assert_eq!(regime.codes[derive_regime::REGIME_BENCHMARK], BENCH);
    assert_eq!(regime.codes[derive_regime::REGIME_BOARD], "KOSPI");
    assert_eq!(
        regime.codes[derive_regime::REGIME_TREND],
        kospi_trend.code()
    );

    let regime = one(&kosdaq_out, "kr-regime");
    assert_eq!(regime.quality, Quality::Healthy);
    assert_eq!(regime.occurred_at_ns, kst(last, 15, 30));
    assert_eq!(regime.codes[derive_regime::REGIME_BENCHMARK], KOSDAQ);
    assert_eq!(regime.codes[derive_regime::REGIME_BOARD], "KOSDAQ");
    assert_eq!(
        regime.codes[derive_regime::REGIME_TREND],
        kosdaq_trend.code()
    );
    assert_eq!(
        regime.values.get("ma200_dist_pct"),
        kosdaq_metrics
            .ma200_dist_pct
            .map(|value| fixed_from_stat(value).expect("a stat"))
            .as_ref()
    );
    match kosdaq_volatility {
        Some((state, _)) => {
            assert_eq!(regime.codes[derive_regime::REGIME_VOLATILITY], state.code());
            assert_eq!(
                Some(regime.codes[derive_regime::REGIME_COMPOSITE].clone()),
                compute_composite_regime(Some(kosdaq_trend), Some(state))
            );
        }
        None => assert!(
            regime.codes[derive_regime::REGIME_VOLATILITY].contains("KOSPI 외 보드 지수"),
            "{}",
            regime.codes[derive_regime::REGIME_VOLATILITY]
        ),
    }

    // The breadth is the market's, whatever the board.
    let (kospi_breadth, kosdaq_breadth) = (
        one(&kospi_out, "kr-breadth"),
        one(&kosdaq_out, "kr-breadth"),
    );
    assert_eq!(kospi_breadth.values, kosdaq_breadth.values);
    assert_eq!(kospi_breadth.codes, kosdaq_breadth.codes);

    // No board stated: no regime in its place, the cause said.
    let regime = one(&unknown_out, "kr-regime");
    assert_eq!(regime.quality, Quality::Missing);
    assert!(
        regime.codes[derive_regime::REGIME_CAUSE].starts_with("BOARD_UNKNOWN: "),
        "{:?}",
        regime.codes
    );
    assert!(!regime.codes.contains_key(derive_regime::REGIME_TREND));
    assert_eq!(one(&unknown_out, "kr-breadth").values, kospi_breadth.values);

    // A transfer of listing moves the name's regime at its next view; the breadth is no news.
    derivation.set_board(&universe[0], Some("KOSDAQ".to_string()));
    let moved = derivation
        .on_view(
            &view(MarketId::Kr, &universe[0], at + NS, vec![]),
            &world.bars,
        )
        .expect("derived");
    assert_eq!(
        one(&moved, "kr-regime").codes[derive_regime::REGIME_BENCHMARK],
        KOSDAQ
    );
    assert!(on(&moved, "kr-breadth").is_empty());
}

// ── holes (review E-X1) ─────────────────────────────────────────────────────

/// A session the source collected and did not deliver (review E-X1,
/// `lake_daily.rs` "Holes"): one missing day inside the lane hides no bar, but
/// every window over it reads `DEGRADED` and names it — the daily ATR fact
/// included; a 25-session gap (over the 20-day rule) cuts the lane at its last
/// missing session, so the lane reads only what follows.
#[test]
fn a_missing_day_degrades_its_windows_and_a_long_gap_cuts_the_lane() {
    const SHORT: &str = "KRX:200001";
    const LONG: &str = "KRX:200002";
    let last = "2025-06-30";
    let days = days_ending(last, 85);
    let series = |n: usize| -> Vec<Row> {
        (0..n as i64)
            .map(|k| {
                let close = 10_000 + 7 * k + (k % 9) * 11;
                bar_row(close - 20, close, 30, 50_000)
            })
            .collect()
    };
    // SHORT: the last 40 sessions but its 26th; LONG: 30, a gap of 25, 30.
    let short_days: Vec<NaiveDate> = days[45..]
        .iter()
        .enumerate()
        .filter(|(k, _)| *k != 25)
        .map(|(_, day)| *day)
        .collect();
    let missing_day = days[45 + 25];
    let long_days: Vec<NaiveDate> = days[..30].iter().chain(&days[55..]).copied().collect();
    let mut lake = rows(SHORT, &short_days, &series(short_days.len()));
    lake.extend(rows(LONG, &long_days, &series(long_days.len())));
    let lineage: Vec<String> = days
        .iter()
        .map(|day| format!("coverage:D1:{day}:krx_openapi:ALL"))
        .collect();
    let mut world =
        World::holding_with(&lake, derived::SETUPS_WINDOW, &ROUTES, &DECLARED, &lineage);
    let evening = kst(last, 20, 0);
    // A generation's lineage is knowable from its commit (`lake_daily.rs`,
    // "Coverage"), and the fixture's commits carry the wall clock: warm the
    // store as of after them, so the coverage statements are read. The bars
    // themselves were knowable on their own days; the views stay at `evening`.
    let after_commits = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after the epoch")
        .as_nanos() as i64
        + 60 * NS;
    world.until(after_commits);

    // The short hole: noted, nothing hidden, every window over it degraded.
    let held = world.bars.completed_len(SHORT, Timeframe::D1);
    assert_eq!(held, 39);
    assert_eq!(
        world.bars.holes_in(SHORT, Timeframe::D1, 0..held),
        vec![(missing_day, MISSING_SESSION)]
    );
    let whole = world
        .bars
        .input_window(SHORT, Timeframe::D1, 0..held)
        .expect("a window");
    assert_eq!(whole.quality, Quality::Degraded);
    let after = world
        .bars
        .input_window(SHORT, Timeframe::D1, 25..held)
        .expect("a window after the hole");
    assert_eq!(after.quality, Quality::Healthy);
    assert!(
        world
            .bars
            .holes_in(SHORT, Timeframe::D1, 25..held)
            .is_empty()
    );
    let out = world
        .derivation(0)
        .on_view(&view(MarketId::Kr, SHORT, evening, vec![]), &world.bars)
        .expect("derived");
    assert_eq!(one(&out, "kr-atr").quality, Quality::Degraded);

    // The long gap: the lane cut at its last missing session.
    let refused: Vec<(NaiveDate, String)> = world
        .bars
        .refused_sessions(LONG)
        .map(|(session, why)| (session, why.to_string()))
        .collect();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0].0, days[54]);
    assert!(
        refused[0].1.starts_with("MISSING_RUN: "),
        "{}",
        refused[0].1
    );
    assert_eq!(world.bars.completed_len(LONG, Timeframe::D1), 30);
    assert!(
        world.bars.holes_in(LONG, Timeframe::D1, 0..30).is_empty(),
        "a cut run is no hole"
    );
}

// ── structure tiers (STR-32 §0-3 1) ─────────────────────────────────────────

/// The tiers fact is the kernel over the store's lanes: at the day's close the
/// W1 tier of the completed weeks before the day's own and the D1 tier of the
/// lane, the lower tiers saying their lane is not kept; on each completed hour
/// the H1 tier of the store's hour bars through it beside the day's tiers.
#[test]
fn tiers_are_the_kernel_over_each_lane_with_their_alignment() {
    use stock_data::structure::tiers::{self, alignment};
    use stock_host::composition::derive_tiers::{
        TIERS_ALIGNMENT, TIERS_BASIS, TIERS_NOT_READY, tier_key,
    };
    let (rows, _) = rectangle_rows();
    let mut routes = ROUTES.to_vec();
    routes.push(("kr-tiers", derived::TIERS, KRX));
    let facts: Vec<&str> = DECLARED.into_iter().chain([derived::TIERS]).collect();
    let mut world = World::holding_on(&rows, derived::SETUPS_WINDOW, &routes, &facts);
    let evening = kst(BREAKOUT_DAY, 20, 0);
    world.until(evening);
    let calendar = world.truth.calendar_handle(MarketId::Kr);
    let held = world.bars.completed_len(RECT, Timeframe::D1);
    let lane = world
        .bars
        .bars(RECT, Timeframe::D1, held)
        .expect("the lane")
        .to_vec();
    let week_start = session_interval(Timeframe::W1, calendar.as_ref(), date(BREAKOUT_DAY))
        .expect("known")
        .expect("a week")
        .start_ns;
    let weeks_held = world.bars.completed_len(RECT, Timeframe::W1);
    let weeks: Vec<Bar> = world
        .bars
        .bars(RECT, Timeframe::W1, weeks_held)
        .expect("weeks")
        .iter()
        .filter(|bar| bar.ts_ns() < week_start)
        .cloned()
        .collect();
    let d1 = tiers::tier(PivotTimeframe::D1, &lane).expect("D1 tier");
    let w1 = tiers::tier(PivotTimeframe::W1, &weeks).expect("W1 tier");
    let code_of = |tier: &tiers::Tier| match tier.state {
        Some(state) => state.code().to_string(),
        None => format!("피벗 부족: 고점 {}/2 · 저점 {}/2", tier.highs, tier.lows),
    };

    let mut derivation = world.derivation(0);
    let out = derivation
        .on_view(&view(MarketId::Kr, RECT, evening, vec![]), &world.bars)
        .expect("derived");
    let day = one(&out, "kr-tiers");
    assert_eq!(day.occurred_at_ns, kst(BREAKOUT_DAY, 15, 30));
    assert_eq!(day.codes[&tier_key("d1", "structure")], code_of(&d1));
    assert_eq!(day.codes[&tier_key("w1", "structure")], code_of(&w1));
    assert_eq!(
        day.values[&tier_key("d1", "pivot_run")],
        fixed(i64::from(d1.pivot_run), 0)
    );
    for lower in ["h1", "m15"] {
        assert!(
            day.codes[&tier_key(lower, "structure")].starts_with("봉 없음"),
            "{lower}: {}",
            day.codes[&tier_key(lower, "structure")]
        );
    }
    match alignment(Some(&w1), Some(&d1), None, None) {
        Some((reading, basis)) => {
            assert_eq!(day.codes[TIERS_ALIGNMENT], reading.code());
            let basis: Vec<&str> = basis.iter().map(|tf| tf.code()).collect();
            assert_eq!(day.codes[TIERS_BASIS], basis.join("+"));
        }
        None => assert_eq!(day.codes[TIERS_ALIGNMENT], TIERS_NOT_READY),
    }

    // A session of hours, admitted into the store: each hour reads its lane.
    let mut price = 9_700;
    let mut last = None;
    for (i, session) in AFTER_DAYS[..3].iter().enumerate() {
        for hour in 10..=15 {
            price += if i % 2 == 0 { 100 } else { -100 };
            let fact = hour_bar(RECT, kst(session, hour, 0), price);
            let at = fact.ingested_at_ns + NS;
            let hour_view = view(MarketId::Kr, RECT, at, vec![fact.clone()]);
            assert!(
                world
                    .bars
                    .observe(&hour_view)
                    .iter()
                    .all(|(_, admitted)| admitted.is_ok())
            );
            let out = derivation
                .on_view(&hour_view, &world.bars)
                .expect("derived");
            let fact_out = one(&out, "kr-tiers").clone();
            assert_eq!(fact_out.occurred_at_ns, fact.occurred_at_ns);
            last = Some(fact_out);
        }
    }
    let last = last.expect("hours");
    let hours = world.bars.completed_len(RECT, Timeframe::H1);
    let lane_h1 = world
        .bars
        .bars(RECT, Timeframe::H1, hours)
        .expect("hours")
        .to_vec();
    let h1 = tiers::tier(PivotTimeframe::H1, &lane_h1).expect("H1 tier");
    assert_eq!(last.codes[&tier_key("h1", "structure")], code_of(&h1));
    assert_eq!(
        last.codes[&tier_key("d1", "structure")],
        code_of(&d1),
        "the day's tiers ride along"
    );
}
