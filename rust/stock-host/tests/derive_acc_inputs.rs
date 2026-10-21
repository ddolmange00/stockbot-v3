//! Golden: the ACCUMULATE facts the host derives beside the market-direction
//! gate (`composition/derive_acc.rs`) — `HIDDEN_GEM.GRADE` from the
//! `acc_inputs.v1` snapshots (`composition/acc_inputs.rs`, graded by
//! `stock_strategy::accumulate`, ④ from completed daily bars),
//! `THESIS.INVALIDATION` beside it, `ACCUMULATION.TRANCHE_DUE` over the
//! running plans and `CALENDAR.TRADING_DAYS` off the boot calendar — for KR
//! and US through one engine (대표님 확정 2026-09-27 for ④, the thesis and
//! the weekly cadence).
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
//! * ④ is judged from the instrument's completed daily bars (met → the grade
//!   can be decided `B`), unknown without them;
//! * the thesis is invalidated by a block disclosure or a condition not met,
//!   and a stale disclosure feed is `MISSING`, never "intact";
//! * the tranche schedule is due once per trading week, the first tranche on
//!   any open day, and says nothing decided for a day the calendar does not
//!   know;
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
use stock_data::resample::{SessionInterval, session_interval};
use stock_domain::arrow_schema::Timeframe;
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
    INPUT_SNAPSHOT, NEXT_SESSION_DATE, NEXT_TRANCHE_DUE, PLAN_STATE, PREVIOUS_SESSION_DATE,
    SESSION_DATE, THESIS_INVALIDATION, THESIS_INVALIDATION_FLAG, THESIS_REASON, TRADING_DAY_FLAG,
    TRADING_DAYS, TRANCHE_DUE, TRANCHE_INDEX, TRANCHE_WEEK,
};
use stock_host::composition::lake_daily::daily_fact;
use stock_host::composition::{
    BarStore, BootDocument, BootInputs, CalendarInput, KrCalendarInput, RuntimeComposition,
    TruthView, session_revision,
};
use stock_host::service::Time;
use stock_provider::orchestrator::registry::ProviderId;
use stock_provider::orchestrator::registry::ProviderRegistry;
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_strategy::accumulate::tranche::AccPlan;
use stock_strategy::registry::capability::CapabilityId;
use stock_strategy::registry::capability::builtin;
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::BarRow;

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const KRX: &str = "KRX_DAILY";
const NYSE: &str = "US_DAILY";
/// ACC's `max_staleness_ms` for both capabilities, in ns (585 session minutes).
const ACC_BUDGET_NS: i64 = 35_100_000 * 1_000_000;

const ROUTES: [(&str, &str, &str); 10] = [
    ("kr-d1", "OHLCV.D1", KRX),
    ("us-d1", "OHLCV.D1", NYSE),
    ("kr-grade", HIDDEN_GEM_GRADE, KRX),
    ("us-grade", HIDDEN_GEM_GRADE, NYSE),
    ("kr-days", TRADING_DAYS, KRX),
    ("us-days", TRADING_DAYS, NYSE),
    ("kr-thesis", THESIS_INVALIDATION, KRX),
    ("us-thesis", THESIS_INVALIDATION, NYSE),
    ("kr-tranche", TRANCHE_DUE, KRX),
    ("us-tranche", TRANCHE_DUE, NYSE),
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

/// KR: weekdays of 2025–2026 except 2026-10-05 (a fixture holiday) — enough
/// sessions before September 2026 for ④'s 252 daily bars.
fn kr_open_days() -> BTreeSet<NaiveDate> {
    let mut open = BTreeSet::new();
    let mut day = date("2025-01-02");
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
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-acc-inputs-fixture-v1".into(),
            start: date("2025-01-02"),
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
        let truth = truth(
            &ROUTES,
            &[
                HIDDEN_GEM_GRADE,
                TRADING_DAYS,
                THESIS_INVALIDATION,
                TRANCHE_DUE,
            ],
        );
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
            tape: None,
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

    /// Admits `closes` as KR daily bars of `instrument` on the sessions
    /// ending 2026-09-25, each received five minutes after its session.
    fn fill_kr(&mut self, instrument: &str, closes: &[i64]) {
        let calendar = self.calendar(MarketId::Kr);
        let mut days: Vec<SessionInterval> = Vec::new();
        let mut day = date("2026-09-25");
        while days.len() < closes.len() {
            if let Some(session) =
                session_interval(Timeframe::D1, calendar.as_ref(), day).expect("known day")
            {
                days.push(session);
            }
            day = day.pred_opt().expect("previous day");
        }
        days.reverse();
        for (session, close) in days.iter().zip(closes) {
            let received = session.end_ns + 5 * MINUTE;
            let row = BarRow {
                instrument_id: instrument.to_string(),
                market: "KR".to_string(),
                ts_ns: session.start_ns,
                open: *close,
                high: *close,
                low: *close,
                close: *close,
                price_scale: 0,
                volume: 1_000,
                turnover: None,
                pit_available_at_ns: received,
                quality: "HEALTHY".to_string(),
                source_id: "fixture".to_string(),
                revision: 0,
                ingested_at_ns: Some(received + NS),
            };
            let fact = daily_fact(
                &row,
                calendar.as_ref(),
                "kr-d1",
                ProviderId::new(KRX).expect("provider"),
                received + NS,
            )
            .expect("a daily fact");
            self.bars
                .admit(
                    &CapabilityId("OHLCV.D1".to_string()),
                    &fact,
                    fact.ingested_at_ns,
                )
                .expect("admitted");
        }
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
/// undecided (① met — the interim cash-flow TTM read from `frmtrm_q_amount`,
/// ③ met, ② has a report, ④ unknown: two met, one open), every US name
/// undecided (no coverage, buyback or flow source; ②'s turnover is read). No
/// grade either way, and each says so.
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
    assert_eq!(samsung.codes[COND_QUALITY], "MET");
    assert_eq!(samsung.codes[COND_NEGLECT], "NOT_MET");
    assert_eq!(samsung.codes[COND_CATALYST], "MET");
    assert_eq!(samsung.codes[AT_LEAST_THREE], "UNKNOWN");
    // The producer's block list holds a halt lifted (no block) over a complete
    // 90 days, ① and ③ met: the thesis is intact.
    let thesis = of(&facts, "kr-thesis", "005930").expect("a thesis fact");
    assert_eq!(thesis.codes[THESIS_REASON], "INTACT");
    assert_eq!(thesis.flags.get(THESIS_INVALIDATION_FLAG), Some(&false));
    let facts = world.view(MarketId::Us, "ZZA", us_at.max(et(2026, 9, 28, 9, 0)));
    let zeta = of(&facts, "us-grade", "ZZA").expect("a fact");
    assert_eq!(zeta.quality, Quality::Missing);
    assert_eq!(zeta.codes[COND_NEGLECT], "UNKNOWN");
    assert_eq!(zeta.codes[COND_CATALYST], "UNKNOWN");
    // No US block-list source: never "intact".
    let thesis = of(&facts, "us-thesis", "ZZA").expect("a thesis fact");
    assert!(!thesis.flags.contains_key(THESIS_INVALIDATION_FLAG));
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
    assert!(axis.flags[TRADING_DAY_FLAG]);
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
        assert!(!fact.flags[TRADING_DAY_FLAG]);
        assert_eq!(fact.codes[SESSION_DATE], "2026-10-02");
        assert_eq!(fact.codes[NEXT_SESSION_DATE], "2026-10-06");
    }
    // US on the NYSE rule: Thanksgiving 2026-11-26 is closed.
    let thanksgiving = world.view(MarketId::Us, "ZZA", et(2026, 11, 26, 10, 0));
    let fact = of(&thanksgiving, "us-days", "ZZA").expect("US axis");
    assert!(!fact.flags[TRADING_DAY_FLAG]);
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

/// A derivation of the grade needs a snapshot directory. One that does not
/// derive it may still name one: the runner's A11 entry gate and §7-1 ⑤ exit
/// read the DART list from it whatever is derived (`composition/disclosure.rs`).
#[test]
fn the_grade_needs_its_directory_and_the_disclosure_gate_may_name_one_alone() {
    let world = World::new();
    let derivation = || Derivation::new(&world.truth, &world.bars, 0).expect("a derivation");
    assert!(derivation().with_acc_inputs(None).is_err());
    let no_grade = truth(&[ROUTES[0], ROUTES[4]], &[TRADING_DAYS]);
    let bars = BarStore::from_capabilities(&builtin())
        .with_calendar(no_grade.calendar_handle(MarketId::Kr))
        .expect("the store");
    let plain = || Derivation::new(&no_grade, &bars, 0).expect("a derivation");
    let named = plain()
        .with_acc_inputs(Some(PathBuf::from("x")))
        .expect("the disclosure gate's directory alone");
    assert_eq!(named.acc_inputs().dir(), Some(Path::new("x")));
    assert!(plain().with_acc_inputs(None).is_ok());
}

// ── ④ from bars, the thesis, the tranche schedule (대표님 확정 2026-09-27) ──

fn strong() -> Value {
    json!({"status": "PRESENT", "quality": "HEALTHY", "source_id": "fixture", "basis": "CFS",
           "currency": "KRW", "period_end": "2026-06-30", "available_date": "2026-08-14",
           "filings": ["x"], "operating_income_ttm": 50, "operating_cash_flow_ttm": 40,
           "net_income_ttm": 30, "equity": 100, "equity_year_ago": 90,
           "total_liabilities": 60, "cash": 20, "short_term_investments": 5,
           "interest_bearing_debt": 10, "eps_quarter": {"raw": 130, "scale": 0},
           "eps_quarter_year_ago": {"raw": 100, "scale": 0}})
}

fn disclosures(through: &str, records: Value) -> Value {
    json!({"status": "PRESENT", "quality": "HEALTHY", "complete_from": "2026-06-01",
           "complete_through": through, "records": records})
}

/// A KR snapshot as of 2026-09-25: every name has ① met (except `000001`, a
/// loss-maker), ② not met (a report on 2026-08-01) and ③ met (a buyback
/// running to 2026-11-09).
///
/// | name | disclosures | thesis |
/// |---|---|---|
/// | `000001` | none | ① not met → invalidated |
/// | `000003` | a trading halt on 2026-09-10 | block → invalidated |
/// | `000004` | complete, no block | intact |
/// | `000005` | complete only through 2026-09-18 | not decided |
fn thesis_snapshot(produced_at_ns: i64) -> Vec<u8> {
    let entry = |financials: Value, disclosures: Option<Value>| {
        let mut e = quiet_feeds("2026-01-01", "2026-09-25");
        e["buybacks"]["records"] = json!([{"disclosed": "2026-08-10",
            "acquisition_end": "2026-11-09", "purpose": "주가안정", "filing": "b1"}]);
        e["financials"] = financials;
        e["coverage"] = json!({"status": "PRESENT", "quality": "HEALTHY",
            "report_dates": ["2026-08-01"], "census": null, "sources": ["kis_invest_opinion"]});
        e["flows"] = json!({"status": "MISSING", "reason": "fixture"});
        if let Some(d) = disclosures {
            e["disclosures"] = d;
        }
        e
    };
    let doc = json!({
        "schema": "acc_inputs.v1", "market": "KR", "as_of_date": "2026-09-25",
        "as_of_ns": kst(2026, 9, 25, 15, 30), "produced_at_ns": produced_at_ns,
        "producer": {"job": "fixture", "version": "1.0.0"},
        "sources": [{"source_id": "fixture", "status": "OK"}],
        "defaults": {"holdings": {"status": "UNSUPPORTED", "reason": "기관 보유율 원천 없음"}},
        "instruments": {
            "000001": entry(loss_maker(), None),
            "000003": entry(strong(), Some(disclosures("2026-09-25",
                json!([{"date": "2026-09-10", "title": "주권매매거래정지", "filing": "d3"}])))),
            "000004": entry(strong(), Some(disclosures("2026-09-25",
                json!([{"date": "2026-09-01", "title": "분기보고서", "filing": "d4"}])))),
            "000005": entry(strong(), Some(disclosures("2026-09-18", json!([])))),
        },
    });
    serde_json::to_vec(&doc).expect("bytes")
}

/// Published beside the grade from the same evaluation: invalidated by a
/// condition not met or a block within 90 days, intact only on a complete
/// feed, and a stale feed is a `MISSING` fact without the flag.
#[test]
fn the_thesis_is_invalidated_by_a_block_or_a_breach_and_never_intact_on_stale_data() {
    let produced = kst(2026, 9, 25, 20, 0);
    let mut world = World::new();
    world
        .derivation
        .insert_acc_snapshot(AccSnapshot::parse(&thesis_snapshot(produced)).expect("parses"));
    let monday = kst(2026, 9, 28, 8, 50);
    for (k, (instrument, flag, reason)) in [
        ("000001", Some(true), "FINANCIALS_NOT_MET"),
        ("000003", Some(true), "BLOCK_EVENT"),
        ("000004", Some(false), "INTACT"),
        ("000005", None, "UNDECIDED"),
    ]
    .into_iter()
    .enumerate()
    {
        let at = monday + i64::try_from(k).expect("small") * MINUTE;
        let facts = world.view(MarketId::Kr, instrument, at);
        let fact = of(&facts, "kr-thesis", instrument).expect(instrument);
        assert_eq!(
            fact.flags.get(THESIS_INVALIDATION_FLAG).copied(),
            flag,
            "{instrument}"
        );
        assert_eq!(fact.codes[THESIS_REASON], reason, "{instrument}");
        assert_eq!(
            fact.quality,
            if flag.is_some() {
                Quality::Healthy
            } else {
                Quality::Missing
            },
            "{instrument}"
        );
        assert_eq!(fact.codes[DECISION_DATE], "2026-09-28");
        assert_eq!(fact.occurred_at_ns, kst(2026, 9, 25, 15, 30));
        assert_eq!(fact.available_at_ns, produced);
    }
}

/// 220 rising closes, then an 80-session box 10 000 ↔ 12 000 (the kernel's
/// golden series): ④ met from the store's bars, so `000004` (① met, ② not
/// met, ③ met) is decided `B`; `000005` has no bars: ④ unknown, no grade.
#[test]
fn the_chart_is_judged_from_the_instruments_completed_daily_bars() {
    let produced = kst(2026, 9, 25, 20, 0);
    let mut world = World::new();
    world
        .derivation
        .insert_acc_snapshot(AccSnapshot::parse(&thesis_snapshot(produced)).expect("parses"));
    let mut closes: Vec<i64> = (0..220).map(|i| 5_000 + 20 * i).collect();
    for k in 0..80_i64 {
        let (leg, into) = (k / 10, k % 10);
        closes.push(if leg % 2 == 0 {
            10_000 + 200 * into
        } else {
            12_000 - 200 * into
        });
    }
    world.fill_kr("000004", &closes);
    let monday = kst(2026, 9, 28, 8, 50);
    let facts = world.view(MarketId::Kr, "000004", monday);
    let graded = of(&facts, "kr-grade", "000004").expect("graded");
    assert_eq!(graded.codes[COND_CHART], "MET");
    assert_eq!(graded.codes[COND_QUALITY], "MET");
    assert_eq!(graded.codes[COND_NEGLECT], "NOT_MET");
    assert_eq!(graded.codes[COND_CATALYST], "MET");
    assert_eq!(graded.codes[HIDDEN_GEM_GRADE_CODE], "B");
    assert_eq!(graded.quality, Quality::Healthy);
    let mut latest_grade = graded.clone();

    // The last 252 of these 300 bars are chart inputs. A correction to
    // quality outside them must not taint the grade; inside them it must.
    for (bad, offset) in [(0, 1), (60, 2)] {
        let held = world
            .bars
            .completed("000004", Timeframe::D1)
            .nth(bad)
            .expect("historical bar");
        let known = monday + offset * MINUTE;
        let correction = NormalizedFact {
            provider: ProviderId::new(KRX).expect("provider"),
            route: "kr-d1".into(),
            instrument: "000004".into(),
            market: MarketId::Kr,
            occurred_at_ns: held.provenance.occurred_at_ns,
            available_at_ns: known,
            ingested_at_ns: known,
            revision: 1,
            quality: Quality::Degraded,
            values: BTreeMap::from([
                ("open".into(), held.bar.open()),
                ("high".into(), held.bar.high()),
                ("low".into(), held.bar.low()),
                ("close".into(), held.bar.close()),
                (
                    "volume".into(),
                    Fixed::new(held.bar.volume(), 0).expect("volume"),
                ),
            ]),
            codes: BTreeMap::new(),
            flags: BTreeMap::new(),
        };
        world
            .bars
            .admit(&CapabilityId("OHLCV.D1".into()), &correction, known)
            .expect("quality correction");
        let facts = world.view(MarketId::Kr, "000004", known);
        let changed = of(&facts, "kr-grade", "000004");
        if bad == 0 {
            assert!(
                changed.is_none(),
                "an unused bar does not change grade quality"
            );
        } else {
            let changed = changed.expect("chart dependency quality changed");
            assert_eq!(changed.quality, Quality::Degraded);
            let input_key = stock_host::composition::derive::BAR_INPUT_DIGEST;
            assert_ne!(changed.codes[input_key], graded.codes[input_key]);
            let mut expected = graded.codes.clone();
            expected.insert(input_key.into(), changed.codes[input_key].clone());
            assert_eq!(changed.codes, expected);
            assert_eq!(changed.values, graded.values);
            assert_eq!(changed.available_at_ns, known);
            assert_eq!(changed.revision, graded.revision + 1);
            latest_grade = changed.clone();
        }
    }

    // A used row with identical numbers and quality is still a new source
    // revision. A stable grade must retain it in evidence, once.
    let held = world
        .bars
        .completed("000004", Timeframe::D1)
        .nth(241)
        .unwrap();
    let known = monday + 2 * MINUTE + 30 * NS;
    let mut correction = NormalizedFact {
        provider: ProviderId::new(KRX).unwrap(),
        route: "kr-d1".into(),
        instrument: "000004".into(),
        market: MarketId::Kr,
        occurred_at_ns: held.provenance.occurred_at_ns,
        available_at_ns: known,
        ingested_at_ns: known,
        revision: 1,
        quality: held.provenance.quality,
        values: BTreeMap::from([
            ("open".into(), held.bar.open()),
            ("high".into(), held.bar.high()),
            ("low".into(), held.bar.low()),
            ("close".into(), held.bar.close()),
            ("volume".into(), Fixed::new(held.bar.volume(), 0).unwrap()),
        ]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    };
    world
        .bars
        .admit(&CapabilityId("OHLCV.D1".into()), &correction, known)
        .unwrap();
    let facts = world.view(MarketId::Kr, "000004", known);
    let same_grade = of(&facts, "kr-grade", "000004").expect("input lineage changed");
    assert_eq!(same_grade.values, latest_grade.values);
    assert_eq!(same_grade.quality, latest_grade.quality);
    assert_eq!(
        same_grade.codes[HIDDEN_GEM_GRADE_CODE],
        latest_grade.codes[HIDDEN_GEM_GRADE_CODE]
    );
    assert_eq!(same_grade.available_at_ns, known);
    assert_eq!(same_grade.revision, latest_grade.revision + 1);
    assert_ne!(
        same_grade.codes[stock_host::composition::derive::BAR_INPUT_DIGEST],
        latest_grade.codes[stock_host::composition::derive::BAR_INPUT_DIGEST]
    );
    correction.ingested_at_ns += NS;
    world
        .bars
        .admit(
            &CapabilityId("OHLCV.D1".into()),
            &correction,
            correction.ingested_at_ns,
        )
        .unwrap();
    assert!(
        of(
            &world.view(MarketId::Kr, "000004", correction.ingested_at_ns),
            "kr-grade",
            "000004"
        )
        .is_none()
    );

    // A price correction inside the chart window, with an unchanged latest
    // day, must regrade ④ and carry when that correction became knowable.
    let held = world
        .bars
        .completed("000004", Timeframe::D1)
        .nth(240)
        .expect("old day");
    let old_end = held.provenance.occurred_at_ns;
    let known = monday + 3 * MINUTE;
    let correction = NormalizedFact {
        provider: ProviderId::new(KRX).expect("provider"),
        route: "kr-d1".into(),
        instrument: "000004".into(),
        market: MarketId::Kr,
        occurred_at_ns: old_end,
        available_at_ns: known,
        ingested_at_ns: known,
        revision: 1,
        quality: Quality::Healthy,
        values: BTreeMap::from([
            (
                "open".into(),
                stock_domain::numeric::Fixed::new(1_000_000, 0).unwrap(),
            ),
            (
                "high".into(),
                stock_domain::numeric::Fixed::new(1_000_000, 0).unwrap(),
            ),
            (
                "low".into(),
                stock_domain::numeric::Fixed::new(1_000_000, 0).unwrap(),
            ),
            (
                "close".into(),
                stock_domain::numeric::Fixed::new(1_000_000, 0).unwrap(),
            ),
            (
                "volume".into(),
                stock_domain::numeric::Fixed::new(1_000, 0).unwrap(),
            ),
        ]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    };
    world
        .bars
        .admit(&CapabilityId("OHLCV.D1".into()), &correction, known)
        .expect("correction");
    let changed = world.view(MarketId::Kr, "000004", known);
    let regraded = of(&changed, "kr-grade", "000004").expect("regraded");
    assert_eq!(regraded.codes[COND_CHART], "NOT_MET");
    assert_eq!(regraded.available_at_ns, known);
    // The quality correction, unchanged input revision and price correction
    // are distinct knowable changes to the published grade.
    assert_eq!(regraded.revision, same_grade.revision + 1);

    let facts = world.view(MarketId::Kr, "000005", monday + MINUTE);
    let bare = of(&facts, "kr-grade", "000005").expect("a fact");
    assert_eq!(bare.codes[COND_CHART], "UNKNOWN");
    assert_eq!(bare.quality, Quality::Missing);
    assert!(!bare.codes.contains_key(HIDDEN_GEM_GRADE_CODE));
}

/// No plan: the first tranche is due on an open day. A plan bought this week:
/// nothing more until next week. The fixture holiday Monday 2026-10-05 is
/// closed, and its week is still tranche 2 from Tuesday. A day the calendar
/// does not know is `MISSING`.
#[test]
fn the_tranche_schedule_is_due_once_per_trading_week() {
    let mut world = World::new();
    let monday = kst(2026, 9, 28, 8, 50);
    let facts = world.view(MarketId::Kr, "000004", monday);
    let first = of(&facts, "kr-tranche", "000004").expect("a schedule fact");
    assert!(first.flags[NEXT_TRANCHE_DUE]);
    assert_eq!(first.values[TRANCHE_INDEX], Fixed::new(1, 0).unwrap());
    assert_eq!(first.codes[PLAN_STATE], "NO_PLAN");
    assert_eq!(first.codes[TRANCHE_WEEK], "2026-09-28");
    assert_eq!(first.occurred_at_ns, kst(2026, 9, 28, 0, 0));
    assert_eq!(first.quality, Quality::Healthy);

    world.derivation.set_acc_plans(BTreeMap::from([(
        "000004".to_string(),
        AccPlan {
            start: Some(date("2026-09-28")),
            bought_weeks: BTreeSet::from([date("2026-09-28")]),
        },
    )]));
    let due = |world: &mut World, at: i64| {
        let facts = world.view(MarketId::Kr, "000004", at);
        let fact = of(&facts, "kr-tranche", "000004")
            .expect("a schedule fact")
            .clone();
        (
            fact.flags.get(NEXT_TRANCHE_DUE).copied(),
            fact.values.get(TRANCHE_INDEX).copied(),
            fact.quality,
        )
    };
    let one = Some(Fixed::new(1, 0).unwrap());
    let two = Some(Fixed::new(2, 0).unwrap());
    // The plan changed: the same day's next view republishes.
    assert_eq!(
        due(&mut world, monday + MINUTE),
        (Some(false), one, Quality::Healthy)
    );
    assert_eq!(
        due(&mut world, kst(2026, 10, 3, 10, 0)),
        (Some(false), one, Quality::Healthy)
    );
    assert_eq!(
        due(&mut world, kst(2026, 10, 5, 10, 0)),
        (Some(false), two, Quality::Healthy)
    );
    assert_eq!(
        due(&mut world, kst(2026, 10, 6, 9, 0)),
        (Some(true), two, Quality::Healthy)
    );
    // Past the KR table: the week is not known.
    let (flag, _, quality) = due(&mut world, kst(2027, 1, 4, 9, 0));
    assert_eq!((flag, quality), (None, Quality::Missing));
}

// ── ui.instrument_outlook.v1 reads what the runner publishes ─────────────────

/// Golden (`plan/UI.md` §19.2): the desk's 종목 종합 전망 grades an instrument
/// from the same bar store and snapshot with the runner's own functions, so
/// for every instrument — graded B from its bars, invalidated by a block,
/// breached, undecided, unlisted — its conditions, grade, counts, decision
/// date and thesis are exactly the `HIDDEN_GEM.GRADE` and
/// `THESIS.INVALIDATION` facts the runner derives at the same instant.
#[test]
fn the_outlook_reads_the_grade_and_thesis_the_runner_publishes() {
    use stock_host::surface_http::outlook::{AccCore, acc_value};

    let produced = kst(2026, 9, 25, 20, 0);
    let mut world = World::new();
    world
        .derivation
        .insert_acc_snapshot(AccSnapshot::parse(&thesis_snapshot(produced)).expect("parses"));
    let snapshot =
        std::sync::Arc::new(AccSnapshot::parse(&thesis_snapshot(produced)).expect("parses"));
    let mut closes: Vec<i64> = (0..220).map(|i| 5_000 + 20 * i).collect();
    for k in 0..80_i64 {
        let (leg, into) = (k / 10, k % 10);
        closes.push(if leg % 2 == 0 {
            10_000 + 200 * into
        } else {
            12_000 - 200 * into
        });
    }
    world.fill_kr("000004", &closes);
    world.fill_kr("000003", &closes[..120]);
    let monday = kst(2026, 9, 28, 8, 50);
    let calendar = world.calendar(MarketId::Kr);
    let mut graded = Vec::new();
    for (k, instrument) in ["000001", "000003", "000004", "000005", "999999"]
        .into_iter()
        .enumerate()
    {
        let at = monday + i64::try_from(k).expect("small") * MINUTE;
        let facts = world.view(MarketId::Kr, instrument, at);
        let grade = of(&facts, "kr-grade", instrument)
            .expect(instrument)
            .clone();
        let thesis = of(&facts, "kr-thesis", instrument)
            .expect(instrument)
            .clone();
        let acc = acc_value(AccCore {
            store: &world.bars,
            calendar: calendar.as_ref(),
            market: MarketId::Kr,
            instrument,
            benchmark: None,
            acc_dir: None,
            snapshot: Ok(Some(std::sync::Arc::clone(&snapshot))),
            package: Value::Null,
            now_ns: at,
        });
        let gem = &acc["hidden_gem"];
        let conditions = gem["conditions"].as_array().expect("four conditions");
        for (row, code) in
            conditions
                .iter()
                .zip([COND_QUALITY, COND_NEGLECT, COND_CATALYST, COND_CHART])
        {
            assert_eq!(
                row["verdict"],
                grade.codes[code].as_str(),
                "{instrument} {code}"
            );
        }
        assert_eq!(
            gem["grade"].as_str(),
            grade.codes.get(HIDDEN_GEM_GRADE_CODE).map(String::as_str),
            "{instrument}"
        );
        assert_eq!(
            gem["at_least_three"],
            match grade.codes[AT_LEAST_THREE].as_str() {
                "TRUE" => json!(true),
                "FALSE" => json!(false),
                _ => Value::Null,
            },
            "{instrument}"
        );
        assert_eq!(
            Fixed::new(gem["met"].as_i64().expect("met"), 0).unwrap(),
            grade.values[CONDITIONS_MET]
        );
        assert_eq!(
            Fixed::new(gem["unknown"].as_i64().expect("unknown"), 0).unwrap(),
            grade.values[CONDITIONS_UNKNOWN]
        );
        assert_eq!(gem["decision_date"], grade.codes[DECISION_DATE].as_str());
        assert_eq!(gem["snapshot"]["id"], grade.codes[INPUT_SNAPSHOT].as_str());
        assert_eq!(
            acc["thesis"]["reason"],
            thesis.codes[THESIS_REASON].as_str()
        );
        assert_eq!(
            acc["thesis"]["invalidated"].as_bool(),
            thesis.flags.get(THESIS_INVALIDATION_FLAG).copied(),
            "{instrument}"
        );
        graded.push((instrument, gem["grade"].clone()));
    }
    // The cases are the ones the runner goldens above decide.
    assert_eq!(graded[2], ("000004", json!("B")));
    assert_eq!(graded[4], ("999999", Value::Null));
}
