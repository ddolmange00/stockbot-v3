//! Golden: the ACCUMULATE facts the host derives beside the market-direction
//! gate (`composition/derive_acc.rs`) — `HIDDEN_GEM.GRADE` from the
//! `acc_inputs.v1` snapshots (`composition/acc_inputs.rs`, graded by
//! `stock_strategy::accumulate`) and `CALENDAR.TRADING_DAYS` off the boot
//! calendar — for KR and US through one engine.
//!
//! The KR and US snapshots under `tests/fixtures/acc_inputs/` are the Python
//! producer's own output (`tests/unit/test_stockbot_io_acc_inputs.py` with
//! `STOCKBOT_ACC_FIXTURE_DIR`), so the wire contract is tested on both sides
//! with the same bytes. The graded cases are small snapshots written here.
//!
//! What this file proves:
//!
//! * a snapshot is read only once admissible (`produced_at + 120 s`), and a
//!   grade is published only when the open conditions cannot change it; an
//!   undecided or unlisted instrument gets a `MISSING` fact that carries the
//!   condition codes and no grade — the gate blocks it;
//! * the fact is clocked at the snapshot's as-of close, so without a new
//!   snapshot it ages past the package's 585 session minutes (stale);
//! * a new decision date re-grades every instrument of the market seen;
//! * the trading-day axis names the session, its neighbours and the calendar
//!   revision, KR and US, and says nothing for a day the calendar does not
//!   know;
//! * the reader refuses a file that is not what it claims.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate, TimeZone};
use serde_json::{Value, json};
use stock_data::calendar::{MarketCalendar, market_tz};
use stock_data::intraday::session_elapsed_ns;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_domain::time::Clock;
use stock_host::composition::acc_inputs::{
    ADMISSION_DELAY_NS, AccInputBook, AccSnapshot, KEEP_PER_MARKET,
};
use stock_host::composition::derive::Derivation;
use stock_host::composition::derive_acc::{
    AT_LEAST_THREE, CALENDAR_REVISION, COND_CATALYST, COND_CHART, COND_NEGLECT, COND_QUALITY,
    CONDITIONS_MET, CONDITIONS_UNKNOWN, DECISION_DATE, HIDDEN_GEM_GRADE, HIDDEN_GEM_GRADE_CODE,
    INPUT_SNAPSHOT, NEXT_SESSION_DATE, PREVIOUS_SESSION_DATE, SESSION_DATE, TRADING_DAY_FLAG,
    TRADING_DAYS,
};
use stock_host::composition::{
    BarStore, BootDocument, BootInputs, CalendarInput, KrCalendarInput, RuntimeComposition,
    TruthView, session_revision,
};
use stock_host::service::Time;
use stock_provider::orchestrator::registry::ProviderRegistry;
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_strategy::registry::capability::builtin;
use stock_stream::facts::NormalizedFact;

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const KRX: &str = "KRX_DAILY";
const NYSE: &str = "US_DAILY";
/// ACC's `max_staleness_ms` for both capabilities, in ns (585 session minutes).
const ACC_BUDGET_NS: i64 = 35_100_000 * 1_000_000;

const ROUTES: [(&str, &str, &str); 6] = [
    ("kr-d1", "OHLCV.D1", KRX),
    ("us-d1", "OHLCV.D1", NYSE),
    ("kr-grade", HIDDEN_GEM_GRADE, KRX),
    ("us-grade", HIDDEN_GEM_GRADE, NYSE),
    ("kr-days", TRADING_DAYS, KRX),
    ("us-days", TRADING_DAYS, NYSE),
];

fn date(text: &str) -> NaiveDate {
    text.parse().expect("fixture date")
}

fn market_of(route: &str) -> MarketId {
    if route.starts_with("us-") {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

/// KR: weekdays of 2026 except 2026-10-05 (a fixture holiday).
fn kr_open_days() -> BTreeSet<NaiveDate> {
    let mut open = BTreeSet::new();
    let mut day = date("2026-01-02");
    while day <= date("2026-12-31") {
        if day.weekday().num_days_from_monday() < 5 && day != date("2026-10-05") {
            open.insert(day);
        }
        day = day.succ_opt().expect("next");
    }
    open
}

fn document(routes: &[(&str, &str, &str)]) -> BootDocument {
    let registry_routes: Vec<Value> = routes
        .iter()
        .map(|(id, _, provider)| {
            json!({
                "capability": id, "primary": provider, "fallback": [],
                "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
                "revision_policy": "append_revision",
                "unit": if market_of(id) == MarketId::Kr { "KRW" } else { "USD" },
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
            revision: "kr-acc-inputs-fixture-v1".into(),
            start: date("2026-01-02"),
            end: date("2026-12-31"),
            open_days: kr_open_days(),
        },
        us_revision: "nyse-acc-inputs-fixture-v1".into(),
        us: None,
    };
    let bindings = routes
        .iter()
        .map(|(route, capability, _)| CapabilityBinding {
            route: (*route).into(),
            capability: (*capability).into(),
            market: market_of(route),
            freshness_ns: ACC_BUDGET_NS,
            freshness_clock: Clock::Event,
            conflict_tolerance: Fixed::new(0, 0).expect("zero"),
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

fn truth(routes: &[(&str, &str, &str)], derived: &[&str]) -> RuntimeComposition {
    let bytes = serde_json::to_vec(&document(routes)).expect("boot bytes");
    let boot = BootInputs::load(&bytes, &digest(&bytes)).expect("boot inputs");
    RuntimeComposition::new(
        boot,
        Time {
            unix_ns: kst(2026, 1, 2, 0, 0),
            monotonic_ns: 0,
        },
    )
    .and_then(|truth| truth.with_derived_facts(derived))
    .expect("declared")
}

fn kst(y: i32, m: u32, d: u32, hh: u32, mm: u32) -> i64 {
    market_tz(MarketId::Kr)
        .with_ymd_and_hms(y, m, d, hh, mm, 0)
        .single()
        .and_then(|t| t.timestamp_nanos_opt())
        .expect("KST instant")
}

fn et(y: i32, m: u32, d: u32, hh: u32, mm: u32) -> i64 {
    market_tz(MarketId::Us)
        .with_ymd_and_hms(y, m, d, hh, mm, 0)
        .single()
        .and_then(|t| t.timestamp_nanos_opt())
        .expect("ET instant")
}

struct World {
    truth: RuntimeComposition,
    bars: BarStore,
    derivation: Derivation,
}

impl World {
    fn new() -> World {
        let truth = truth(&ROUTES, &[HIDDEN_GEM_GRADE, TRADING_DAYS]);
        let bars = BarStore::from_capabilities(&builtin())
            .with_calendar(truth.calendar_handle(MarketId::Kr))
            .and_then(|store| store.with_calendar(truth.calendar_handle(MarketId::Us)))
            .expect("the store");
        let derivation = Derivation::new(&truth, &bars, 0)
            .and_then(|d| d.with_benchmarks(&[]))
            .and_then(|d| d.with_acc_inputs(Some(PathBuf::from("unused-in-memory"))))
            .expect("a derivation");
        World {
            truth,
            bars,
            derivation,
        }
    }

    fn view(&mut self, market: MarketId, instrument: &str, at_ns: i64) -> Vec<NormalizedFact> {
        let view = TruthView {
            market,
            instrument: instrument.to_string(),
            delivery_seq: 0,
            decision_at_ns: at_ns,
            session: None,
            calendar_revision: String::new(),
            session_revision: String::new(),
            semantic_config_hash: String::new(),
            clock_healthy: true,
            capabilities: BTreeMap::new(),
            facts: BTreeMap::new(),
        };
        self.derivation
            .on_view(&view, &self.bars)
            .expect("a view derives")
    }

    fn calendar(&self, market: MarketId) -> std::sync::Arc<dyn MarketCalendar + Send + Sync> {
        self.truth.calendar_handle(market)
    }
}

fn of<'f>(
    facts: &'f [NormalizedFact],
    route: &str,
    instrument: &str,
) -> Option<&'f NormalizedFact> {
    facts
        .iter()
        .find(|fact| fact.route == route && fact.instrument == instrument)
}

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acc_inputs")
}

fn producer_file(market: &str) -> (PathBuf, Vec<u8>) {
    let dir = fixture_dir().join(market);
    let path = std::fs::read_dir(&dir)
        .expect("fixture folder")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .find(|path| path.to_string_lossy().ends_with(".acc_inputs.v1.json"))
        .expect("a producer snapshot");
    let bytes = std::fs::read(&path).expect("bytes");
    (path, bytes)
}

// ── a hand-made snapshot ─────────────────────────────────────────────────────

fn quiet_feeds(from: &str, through: &str) -> Value {
    json!({
        "buybacks": {"status": "PRESENT", "quality": "HEALTHY", "complete_from": from,
                     "complete_through": through, "records": []},
        "insider": {"status": "PRESENT", "quality": "HEALTHY", "complete_from": from,
                    "complete_through": through, "records": []},
        "earnings": {"status": "PRESENT", "quality": "HEALTHY", "complete_from": from,
                     "complete_through": through, "records": []},
    })
}

fn loss_maker() -> Value {
    json!({"status": "PRESENT", "quality": "HEALTHY", "source_id": "fixture", "basis": "CFS",
           "currency": "KRW", "period_end": "2026-06-30", "available_date": "2026-08-14",
           "filings": ["x"], "operating_income_ttm": -5, "operating_cash_flow_ttm": 10,
           "net_income_ttm": -1, "equity": 100, "equity_year_ago": null,
           "total_liabilities": 50, "cash": 10, "short_term_investments": null,
           "interest_bearing_debt": 0, "eps_quarter": null, "eps_quarter_year_ago": null})
}

/// A KR snapshot as of Friday 2026-09-25 (close 15:30 KST), produced at 20:00.
/// `000001` is a loss-maker with coverage and no catalyst in complete feeds:
/// ① ② ③ not met, ④ unknown → C. `000002` has no coverage evidence and an
/// unsupported flow feed: undecided.
fn kr_snapshot(produced_at_ns: i64) -> Vec<u8> {
    let mut quiet = quiet_feeds("2026-06-01", "2026-09-25");
    quiet["flows"] = json!({"status": "PRESENT", "quality": "HEALTHY",
        "complete_from": "2026-06-01", "complete_through": "2026-09-25",
        "records": [{"date": "2026-09-24", "foreign": -1, "institution": -1},
                    {"date": "2026-09-25", "foreign": -1, "institution": -1}]});
    let mut one = quiet.clone();
    one["financials"] = loss_maker();
    one["coverage"] = json!({"status": "PRESENT", "quality": "HEALTHY",
        "report_dates": ["2026-08-01"], "census": null, "sources": ["kis_invest_opinion"]});
    let mut two = quiet;
    two["financials"] = loss_maker();
    two["coverage"] = json!({"status": "PRESENT", "quality": "HEALTHY",
        "report_dates": [], "census": null, "sources": ["kis_invest_opinion"]});
    two["flows"] = json!({"status": "MISSING", "reason": "수급 조회 실패"});
    let doc = json!({
        "schema": "acc_inputs.v1", "market": "KR", "as_of_date": "2026-09-25",
        "as_of_ns": kst(2026, 9, 25, 15, 30), "produced_at_ns": produced_at_ns,
        "producer": {"job": "fixture", "version": "1.0.0"},
        "sources": [{"source_id": "fixture", "status": "OK"}],
        "defaults": {"holdings": {"status": "UNSUPPORTED", "reason": "기관 보유율 원천 없음"}},
        "instruments": {"000001": one, "000002": two},
    });
    serde_json::to_vec(&doc).expect("bytes")
}

// ── the grade ────────────────────────────────────────────────────────────────

/// Admitted two probe intervals after production; a decided grade is
/// published `HEALTHY` with its evidence, an undecided one and an unlisted
/// instrument `MISSING` with the condition codes and no grade.
#[test]
fn a_grade_is_published_only_where_the_unknowns_cannot_change_it() {
    let produced = kst(2026, 9, 25, 20, 0);
    let snapshot = AccSnapshot::parse(&kr_snapshot(produced)).expect("parses");
    let id = snapshot.id.clone();
    let mut world = World::new();
    world.derivation.insert_acc_snapshot(snapshot);

    // Before admission: nothing.
    let early = produced + ADMISSION_DELAY_NS - NS;
    assert!(
        of(
            &world.view(MarketId::Kr, "000001", early),
            "kr-grade",
            "000001"
        )
        .is_none()
    );

    // Monday before the open: C for 000001.
    let monday = kst(2026, 9, 28, 8, 50);
    let facts = world.view(MarketId::Kr, "000001", monday);
    let c = of(&facts, "kr-grade", "000001").expect("a grade fact");
    assert_eq!(c.quality, Quality::Healthy);
    assert_eq!(c.codes[HIDDEN_GEM_GRADE_CODE], "C");
    for (key, code) in [
        (COND_QUALITY, "NOT_MET"),
        (COND_NEGLECT, "NOT_MET"),
        (COND_CATALYST, "NOT_MET"),
        (COND_CHART, "UNKNOWN"),
        (AT_LEAST_THREE, "FALSE"),
    ] {
        assert_eq!(c.codes[key], code, "{key}");
    }
    assert_eq!(c.codes[INPUT_SNAPSHOT], id);
    assert_eq!(c.codes[DECISION_DATE], "2026-09-28");
    assert_eq!(c.values[CONDITIONS_MET], Fixed::new(0, 0).unwrap());
    assert_eq!(c.values[CONDITIONS_UNKNOWN], Fixed::new(1, 0).unwrap());
    // Clocked at the as-of close, available at production, ingested at the view.
    assert_eq!(c.occurred_at_ns, kst(2026, 9, 25, 15, 30));
    assert_eq!(c.available_at_ns, produced);
    assert_eq!(c.ingested_at_ns, monday);

    // 000002: ② has no census and ③'s flows are missing → undecided.
    let facts = world.view(MarketId::Kr, "000002", monday + MINUTE);
    let open = of(&facts, "kr-grade", "000002").expect("a fact");
    assert_eq!(open.quality, Quality::Missing);
    assert!(!open.codes.contains_key(HIDDEN_GEM_GRADE_CODE));
    assert_eq!(open.codes[COND_NEGLECT], "UNKNOWN");
    assert_eq!(open.codes[COND_CATALYST], "UNKNOWN");

    // An instrument the snapshot does not list: every condition unknown.
    let facts = world.view(MarketId::Kr, "999999", monday + 2 * MINUTE);
    let unlisted = of(&facts, "kr-grade", "999999").expect("a fact");
    assert_eq!(unlisted.quality, Quality::Missing);
    assert_eq!(
        unlisted.values[CONDITIONS_UNKNOWN],
        Fixed::new(4, 0).unwrap()
    );

    // The same reading again publishes nothing.
    let again = world.view(MarketId::Kr, "000001", monday + 3 * MINUTE);
    assert!(of(&again, "kr-grade", "000001").is_none());
}

/// Without a new snapshot the grade keeps the as-of close as its instant, so
/// the package's 585 session minutes run out during Tuesday's session.
#[test]
fn a_grade_without_a_new_snapshot_goes_stale_in_session_time() {
    let produced = kst(2026, 9, 25, 20, 0);
    let mut world = World::new();
    world
        .derivation
        .insert_acc_snapshot(AccSnapshot::parse(&kr_snapshot(produced)).expect("parses"));
    let calendar = world.calendar(MarketId::Kr);
    let age = |fact: &NormalizedFact, at: i64| {
        session_elapsed_ns(calendar.as_ref(), MarketId::Kr, fact.occurred_at_ns, at)
            .expect("known days")
    };
    let monday = kst(2026, 9, 28, 15, 0);
    let facts = world.view(MarketId::Kr, "000001", monday);
    let fact = of(&facts, "kr-grade", "000001").expect("graded").clone();
    assert!(
        age(&fact, monday) <= ACC_BUDGET_NS,
        "fresh through Monday's session"
    );
    // Tuesday: re-graded on the new date, still the Friday snapshot's instant.
    let tuesday = kst(2026, 9, 29, 13, 0);
    let facts = world.view(MarketId::Kr, "000001", tuesday);
    let tuesday_fact = of(&facts, "kr-grade", "000001").expect("re-graded on the new date");
    assert_eq!(tuesday_fact.occurred_at_ns, fact.occurred_at_ns);
    assert_eq!(tuesday_fact.revision, fact.revision + 1);
    assert!(
        age(tuesday_fact, tuesday) > ACC_BUDGET_NS,
        "390 + 240 session minutes > 585: stale"
    );
}

/// A new decision date re-grades every instrument of the market seen so far,
/// not only the view's own.
#[test]
fn a_new_date_regrades_every_instrument_seen() {
    let produced = kst(2026, 9, 25, 20, 0);
    let mut world = World::new();
    world
        .derivation
        .insert_acc_snapshot(AccSnapshot::parse(&kr_snapshot(produced)).expect("parses"));
    world.view(MarketId::Kr, "000001", kst(2026, 9, 28, 9, 0));
    world.view(MarketId::Kr, "000002", kst(2026, 9, 28, 9, 1));
    let facts = world.view(MarketId::Kr, "000002", kst(2026, 9, 29, 9, 0));
    for instrument in ["000001", "000002"] {
        let fact = of(&facts, "kr-grade", instrument).expect(instrument);
        assert_eq!(fact.codes[DECISION_DATE], "2026-09-29");
    }
}

/// The producer's own KR and US snapshots parse and grade: the KR name is
/// undecided (① has no TTM cash flow, ③ a qualifying buyback is met, ② has a
/// report), every US name undecided (no coverage, holdings, buyback or flow
/// source). No grade either way, and each says so.
#[test]
fn the_producer_snapshots_parse_and_grade_in_both_markets() {
    let (_, kr) = producer_file("KR");
    let (_, us) = producer_file("US");
    let kr = AccSnapshot::parse(&kr).expect("the KR producer file");
    let us = AccSnapshot::parse(&us).expect("the US producer file");
    assert!(kr.lists("005930") && us.lists("ZZA") && us.lists("NOCIK"));
    assert_eq!(
        kr.statements("005930").map(|s| s.basis.as_str()),
        Some("CFS")
    );
    let (kr_at, us_at) = (
        kr.produced_at_ns + ADMISSION_DELAY_NS,
        us.produced_at_ns + ADMISSION_DELAY_NS,
    );
    let mut world = World::new();
    world.derivation.insert_acc_snapshot(kr);
    world.derivation.insert_acc_snapshot(us);
    let facts = world.view(MarketId::Kr, "005930", kr_at.max(kst(2026, 9, 28, 8, 0)));
    let samsung = of(&facts, "kr-grade", "005930").expect("a fact");
    assert_eq!(samsung.quality, Quality::Missing);
    assert_eq!(samsung.codes[COND_QUALITY], "UNKNOWN");
    assert_eq!(samsung.codes[COND_NEGLECT], "NOT_MET");
    assert_eq!(samsung.codes[COND_CATALYST], "MET");
    assert_eq!(samsung.codes[AT_LEAST_THREE], "UNKNOWN");
    let facts = world.view(MarketId::Us, "ZZA", us_at.max(et(2026, 9, 28, 9, 0)));
    let zeta = of(&facts, "us-grade", "ZZA").expect("a fact");
    assert_eq!(zeta.quality, Quality::Missing);
    assert_eq!(zeta.codes[COND_NEGLECT], "UNKNOWN");
    assert_eq!(zeta.codes[COND_CATALYST], "UNKNOWN");
}

// ── the trading-day axis ─────────────────────────────────────────────────────

/// KR and US from their boot calendars: a trading day names itself, a
/// weekend and a holiday name the session before; every instrument of the
/// market seen gets the new date's fact.
#[test]
fn the_trading_day_axis_in_both_markets() {
    let mut world = World::new();
    let monday = world.view(MarketId::Kr, "000001", kst(2026, 9, 28, 8, 0));
    let axis = of(&monday, "kr-days", "000001").expect("an axis fact");
    assert_eq!(axis.flags[TRADING_DAY_FLAG], true);
    assert_eq!(axis.codes[SESSION_DATE], "2026-09-28");
    assert_eq!(axis.codes[PREVIOUS_SESSION_DATE], "2026-09-25");
    assert_eq!(axis.codes[NEXT_SESSION_DATE], "2026-09-29");
    assert_eq!(axis.codes[CALENDAR_REVISION], "kr-acc-inputs-fixture-v1");
    assert_eq!(axis.occurred_at_ns, kst(2026, 9, 28, 0, 0));
    assert_eq!(axis.quality, Quality::Healthy);
    // The fixture holiday Monday 2026-10-05: the session is the Friday before.
    world.view(MarketId::Kr, "000002", kst(2026, 10, 2, 9, 0));
    let holiday = world.view(MarketId::Kr, "000002", kst(2026, 10, 5, 10, 0));
    for instrument in ["000001", "000002"] {
        let fact = of(&holiday, "kr-days", instrument).expect(instrument);
        assert_eq!(fact.flags[TRADING_DAY_FLAG], false);
        assert_eq!(fact.codes[SESSION_DATE], "2026-10-02");
        assert_eq!(fact.codes[NEXT_SESSION_DATE], "2026-10-06");
    }
    // US on the NYSE rule: Thanksgiving 2026-11-26 is closed.
    let thanksgiving = world.view(MarketId::Us, "ZZA", et(2026, 11, 26, 10, 0));
    let fact = of(&thanksgiving, "us-days", "ZZA").expect("US axis");
    assert_eq!(fact.flags[TRADING_DAY_FLAG], false);
    assert_eq!(fact.codes[SESSION_DATE], "2026-11-25");
    assert_eq!(fact.codes[NEXT_SESSION_DATE], "2026-11-27");
    assert_eq!(fact.codes[CALENDAR_REVISION], "nyse-acc-inputs-fixture-v1");
    // Past the end of the KR table the calendar does not know the day: nothing.
    let unknown = world.view(MarketId::Kr, "000001", kst(2027, 1, 4, 9, 0));
    assert!(of(&unknown, "kr-days", "000001").is_none());
}

// ── the reader and the declaration ───────────────────────────────────────────

#[test]
fn the_reader_refuses_what_a_file_is_not() {
    let produced = kst(2026, 9, 25, 20, 0);
    let good: Value = serde_json::from_slice(&kr_snapshot(produced)).unwrap();
    let edit = |change: &dyn Fn(&mut Value)| {
        let mut doc = good.clone();
        change(&mut doc);
        AccSnapshot::parse(&serde_json::to_vec(&doc).unwrap())
    };
    assert!(edit(&|_| {}).is_ok());
    assert!(edit(&|d| d["extra"] = json!(1)).is_err(), "unknown field");
    assert!(
        edit(&|d| d["instruments"]["000001"]["insider"]["quality"] = json!("STALE")).is_err(),
        "a present input is HEALTHY or DEGRADED"
    );
    assert!(
        edit(&|d| d["instruments"]["000001"]["flows"]["records"][0]["date"] = json!("2026-09-26"))
            .is_err(),
        "flow sessions ascending inside their span"
    );
    assert!(
        edit(&|d| d["instruments"]["000001"]["coverage"] =
            json!({"status": "MISSING", "reason": " "}))
        .is_err(),
        "a status states why"
    );
    assert!(
        edit(&|d| d["produced_at_ns"] = json!(1)).is_err(),
        "produced before as-of"
    );

    // The book: the name must be the content's, a future production is
    // refused, and it keeps the latest few per market.
    let root = std::env::temp_dir().join(format!("acc-inputs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let kr = root.join("KR");
    std::fs::create_dir_all(&kr).unwrap();
    std::fs::write(
        kr.join("2026-09-25.1.acc_inputs.v1.json"),
        kr_snapshot(produced),
    )
    .unwrap();
    for n in 0..=KEEP_PER_MARKET as i64 {
        let at = produced + n * MINUTE;
        std::fs::write(
            kr.join(format!("2026-09-25.{at}.acc_inputs.v1.json")),
            kr_snapshot(at),
        )
        .unwrap();
    }
    let future = produced + 3_600 * NS;
    std::fs::write(
        kr.join(format!("2026-09-25.{future}.acc_inputs.v1.json")),
        kr_snapshot(future),
    )
    .unwrap();
    let mut book = AccInputBook::new(Some(root.clone()));
    book.refresh(produced + 30 * MINUTE).expect("listed");
    assert_eq!(book.held(MarketId::Kr).len(), KEEP_PER_MARKET);
    assert!(
        book.refused()
            .keys()
            .any(|name| name.contains(".1.acc_inputs")),
        "misnamed"
    );
    assert!(
        book.refused()
            .keys()
            .any(|name| name.contains(&future.to_string())),
        "produced after it was found"
    );
    let latest = produced + KEEP_PER_MARKET as i64 * MINUTE;
    assert_eq!(
        book.admissible(MarketId::Kr, latest + ADMISSION_DELAY_NS)
            .map(|s| s.produced_at_ns),
        Some(latest)
    );
    assert_eq!(
        book.admissible(MarketId::Kr, latest + ADMISSION_DELAY_NS - 1)
            .map(|s| s.produced_at_ns),
        Some(latest - MINUTE)
    );
    assert!(book.admissible(MarketId::Us, latest * 2).is_none());
    std::fs::remove_dir_all(&root).unwrap();
}

/// A derivation of the grade needs a snapshot directory, and one that does
/// not derive it must not name one.
#[test]
fn the_grade_and_its_directory_are_declared_together() {
    let world = World::new();
    let derivation = || Derivation::new(&world.truth, &world.bars, 0).expect("a derivation");
    assert!(derivation().with_acc_inputs(None).is_err());
    let no_grade = truth(&[ROUTES[0], ROUTES[4]], &[TRADING_DAYS]);
    let bars = BarStore::from_capabilities(&builtin())
        .with_calendar(no_grade.calendar_handle(MarketId::Kr))
        .expect("the store");
    let plain = Derivation::new(&no_grade, &bars, 0).expect("a derivation");
    assert!(plain.with_acc_inputs(Some(PathBuf::from("x"))).is_err());
}
