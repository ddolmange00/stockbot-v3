//! Golden (STR-25 S5, 2026-10-03): the runner end to end — the §3-3 grade's
//! producers (`composition::derive_grade` over the bar store: the engine
//! layer, the confluence, the scan bar's candidate types, the market's RS
//! cross-section) decide an S04 candidate's grade, and with
//! `S04_SWING_BREAKOUT@1.1.0` (`SWING_STARTER_LADDER_V1`) the §5-2 starter is
//! planned and admitted — on KR and on US alike (대표님 2026-09-26 "US 동일
//! 깊이").
//!
//! The deployment in miniature, per market: the packaged S04@1.1.0, the
//! discovery planner, the daily facts derived by the host (ATR, breakout,
//! zones, session activity), 24 instruments with 260 daily bars each — the
//! leader is `gen_breakout_parity.py` `momentum_base` (a rise, a tight base,
//! a 52-week breakout on its last bar, the 52-week high its trigger), the 23
//! others steady drifts below its strength — the boot's backfill all but the
//! last three, the evening's daily feed those three. The next morning the
//! leader's first hour closes above its trigger (Family F02), and then trades
//! under it inside the 3 % breakout band: a candidate waiting for its trigger,
//! graded A (SEPA: template PASS ∧ RS leader, RS leader, playbook ≥ 50).
//!
//! | instant (local) | what happens |
//! |---|---|
//! | breakout day 19:30 | boot: the backfill, S04@1.1.0 active |
//! | breakout day 20:00 | the daily feed's three bars of every instrument: the breakout is derived and discovered (`OBSERVING`) |
//! | next day open + 60 m 30 s | the first hour's `M15` / `M30` / `H1` bars and the prints: the scenario (`WATCH`), the Family, the grade, the starter admitted |
//!
//! The grade's sector membership and market caps are the analysis lake's
//! `instrument_reference` rows of the breakout day, committed by
//! `stock_analysis::ingest::ingest_reference` and read by the runner
//! (`runner.derivations.analysis_lake`): four sectors of six members, every
//! cap above the KR pool's 1,000억 floor.
//!
//! The price basis (DAT-13, `derive_basis.rs`), wired in the runner: the
//! lanes the grade reads are the back-adjusted views of the runner's lake root
//! (`lake_root`: `corporate_actions` + the symbol master + the `D1`
//! partitions' sources), read at boot and at every daily probe.
//!
//! * a lake root with no `corporate_actions` dataset grades the day exactly as
//!   no lake root does — the whole `SCENARIO` document, bit for bit;
//! * member 7 split 2:1 ten sessions before the breakout day (its prints halve,
//!   its volume doubles): with the split's row in the lake the leader's grade
//!   is, field for field, the grade of the same day without a split (member 7
//!   at twice the prices throughout — the back-adjusted view's series exactly);
//!   without it member 7's 21-session sector window holds the break and the
//!   sector cross-section leaves it out;
//! * the probe reads again only the `D1` partition whose generation moved;
//! * member 7's months before the split a provider's history fetched on the
//!   ex-date (DAT-13c, the receipt-day horizon): already on the new basis, the
//!   lane is one series and the leader's grade the unsplit day's — taken as
//!   received each session it is raw, the factor cuts member 7 out — and a
//!   probe that reads only the split's month again keeps the imported months'
//!   receipt days.

#[path = "support/world.rs"]
mod world;

#[path = "support/kr_status.rs"]
mod kr_status;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::cost::{KrCostModel, UsCostModel};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::CandidateState;
use stock_domain::entry::EntryState;
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty};
use stock_domain::quality::Quality;
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterId};
use stock_domain::time::Clock as Freshness;
use stock_execution::{AccountKey, FeeSchedule, PreflightQuote};
use stock_host::composition::derive::{ATR_14, BREAKOUT, SESSION_ACTIVITY, ZONES};
use stock_host::composition::discovery::DiscoveryPlanner;
use stock_host::composition::runner::{
    DailyBackfill, Derivations, NamedSource, PinnedBoot, QuoteSource, Runner, RunnerAccount,
    RunnerConfig, TickBudget, TickReport, TrialProvenance,
};
use stock_host::composition::vi::ViState;
use stock_host::composition::{
    Admitted, BarStore, BootDocument, BootInputs, CalendarInput, IngestClock, KrCalendarInput,
    MarketSource, RuntimeInput, SourceError, SourceProvenance, session_revision,
};
use stock_host::execution::{ObservationScope, ReconcileObservation};
use stock_host::packages::{self, Member};
use stock_host::service::{Clock, HostError, HostService, Result as HostResult, Time};
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_runtime::lifecycle::ServiceKind;
use stock_strategy::registry::capability::CapabilityId;
use stock_stream::facts::NormalizedFact;
use world::{Temp, clock_policy, synchronized};

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

const S04: &str = "S04_SWING_BREAKOUT";
const VERSION: &str = "1.1.0";
const BUDGET: usize = 4_096;
/// The breakout day (a Wednesday both exchanges trade).
const BREAKOUT_DAY: &str = "2026-09-23";
/// The next day: the session the starter is taken in.
const NEXT_DAY: &str = "2026-09-24";
/// The daily feed's bars of the evening.
const FED: usize = 3;
/// Instruments of a market: the leader and 23 others (the RS map's floor is 20).
const MEMBERS: usize = 24;
/// The member the price-basis variants split (sector `Auto`).
const SPLIT_MEMBER: usize = 7;
/// The session (of 260) the split is ex on: ten before the breakout day,
/// inside the 21-session sector window, in the boot's backfill.
const SPLIT_SESSION: usize = 250;

/// One market's fixture.
#[derive(Clone, Copy)]
struct Mkt {
    market: MarketId,
    prefix: &'static str,
    unit: &'static str,
    scale: u8,
    /// KR whole won → this market's raw price.
    mult: i64,
    /// The smallest price step at the leader's price, raw.
    tick: i64,
    account: &'static str,
    /// Opening cash, raw at `scale`.
    opening: i64,
}

const KR: Mkt = Mkt {
    market: MarketId::Kr,
    prefix: "kr",
    unit: "KRW",
    scale: 0,
    mult: 1,
    tick: 10,
    account: "KR-GRADE-1",
    opening: 20_000_000,
};

const US: Mkt = Mkt {
    market: MarketId::Us,
    prefix: "us",
    unit: "USD",
    scale: 4,
    mult: 100,
    tick: 100,
    account: "US-GRADE-1",
    opening: 150_000_000,
};

impl Mkt {
    fn instrument(&self, index: usize) -> String {
        match self.market {
            MarketId::Kr => format!("KRX:{:06}", 100 + index),
            MarketId::Us => format!("T{index:03}"),
        }
    }

    fn leader(&self) -> String {
        self.instrument(0)
    }

    fn route(&self, name: &str) -> String {
        format!("{}-{name}", self.prefix)
    }

    fn account(&self) -> AccountKey {
        AccountKey::new(self.account, self.market).expect("account")
    }

    fn fees(&self) -> FeeSchedule {
        match self.market {
            MarketId::Kr => FeeSchedule::Kr(KrCostModel::default_2026().expect("KR fees")),
            MarketId::Us => FeeSchedule::Us(UsCostModel::default_2026().expect("US fees")),
        }
    }

    fn fixed(&self, raw: i64) -> Fixed {
        Fixed::new(raw, self.scale).expect("fixed")
    }
}

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

fn provider(id: &str) -> ProviderId {
    ProviderId::new(id).expect("provider id")
}

/// The engine's time at `unix_ns`; the monotonic frame starts in 2020.
fn time(unix_ns: i64) -> Time {
    Time {
        unix_ns,
        monotonic_ns: unix_ns - 1_577_836_800 * NS,
    }
}

/// Every weekday of 2024–2026 (the KR table the boot document states).
fn kr_open_days() -> BTreeSet<NaiveDate> {
    use chrono::Datelike;
    let mut open = BTreeSet::new();
    let mut cursor = date("2024-01-01");
    while cursor <= date("2026-12-31") {
        if cursor.weekday().num_days_from_monday() < 5 {
            open.insert(cursor);
        }
        cursor = cursor.succ_opt().expect("next day");
    }
    open
}

/// Route, capability, provider, freshness (session time).
fn routes(m: Mkt) -> Vec<(String, &'static str, &'static str, i64)> {
    vec![
        (m.route("s1"), "OHLCV.S1", "KIS_WS", 300 * NS),
        (m.route("m15"), "OHLCV.M15", "KIS_WS", 1_350 * NS),
        (m.route("m30"), "OHLCV.M30", "KIS_WS", 2_700 * NS),
        (m.route("h1"), "OHLCV.H1", "KIS_WS", 5_400 * NS),
        (m.route("d1"), "OHLCV.D1", "LAKE_D1", 35_100 * NS),
        (m.route("w1"), "OHLCV.W1", "LAKE_D1", 175_500 * NS),
        (m.route("zones"), ZONES, "LAKE_D1", 5_400 * NS),
        (m.route("activity"), SESSION_ACTIVITY, "KIS_WS", 1_350 * NS),
        (m.route("atr"), ATR_14, "LAKE_D1", 35_100 * NS),
        (m.route("breakout"), BREAKOUT, "LAKE_D1", 35_100 * NS),
    ]
}

fn document(m: Mkt) -> BootDocument {
    let route = |id: &str, primary: &str| {
        json!({
            "capability": id, "primary": primary, "fallback": [],
            "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
            "revision_policy": "append_revision", "unit": m.unit,
            "class": "NEW_ENTRY", "budget_priority": "REQUIRED_LIVE_TRUTH"
        })
    };
    let budget = json!({"req_per_sec": 100, "concurrent": 4, "daily_quota": 1_000_000,
        "monthly_quota": 30_000_000, "monthly_cost_cap": {"raw": 0, "scale": 0},
        "cost_per_request": {"raw": 0, "scale": 0}});
    let table = routes(m);
    let routes: Vec<_> = table
        .iter()
        .map(|(id, _, primary, _)| route(id, primary))
        .collect();
    let mut budgets = serde_json::Map::new();
    budgets.insert("KIS_WS".into(), budget.clone());
    budgets.insert("LAKE_D1".into(), budget);
    let mut rows = serde_json::Map::new();
    rows.insert(
        "KIS_WS".into(),
        json!({"auth": "KEYED", "hysteresis_n": 2, "requires_resync": true}),
    );
    rows.insert(
        "LAKE_D1".into(),
        json!({"auth": "ANONYMOUS", "hysteresis_n": 2, "requires_resync": false}),
    );
    let registry = json!({"route": routes, "budget": budgets});
    let profile = json!({"provider": rows});
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-grade-starter-v1".into(),
            start: date("2024-01-01"),
            end: date("2026-12-31"),
            open_days: kr_open_days(),
        },
        us_revision: "nyse-grade-starter-v1".into(),
        us: None,
    };
    let bindings = table
        .iter()
        .map(|(route, capability, _, freshness_ns)| CapabilityBinding {
            route: route.clone(),
            capability: (*capability).into(),
            market: m.market,
            freshness_ns: *freshness_ns,
            freshness_clock: Freshness::Event,
            conflict_tolerance: Fixed::new(0, 0).expect("fixed"),
        })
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

fn pinned_boot(m: Mkt) -> PinnedBoot {
    let bytes = serde_json::to_vec(&document(m)).expect("boot bytes");
    PinnedBoot {
        sha256: digest(&bytes),
        bytes,
    }
}

fn calendar(m: Mkt) -> std::sync::Arc<dyn MarketCalendar + Send + Sync> {
    let pinned = pinned_boot(m);
    BootInputs::load(&pinned.bytes, &pinned.sha256)
        .expect("boot")
        .calendar_handle(m.market)
}

/// `(regular open, session completion)` of `day`.
fn session(m: Mkt, day: NaiveDate) -> (i64, i64) {
    let interval = session_interval(Timeframe::D1, calendar(m).as_ref(), day)
        .expect("a known day")
        .expect("a session");
    (interval.start_ns, interval.end_ns)
}

/// The local wall-clock instant `h:m` of `day` in `m`'s market.
fn local(m: Mkt, day: NaiveDate, h: u32, minute: u32) -> i64 {
    let (open, _) = session(m, day);
    let opened = local_datetime(open, market_tz(m.market));
    let delta = (i64::from(h) * 60 + i64::from(minute))
        - (i64::from(chrono::Timelike::hour(&opened)) * 60
            + i64::from(chrono::Timelike::minute(&opened)));
    open + delta * MINUTE
}

// ── the bars ────────────────────────────────────────────────────────────────

/// `[open, high, low, close, volume]`, KR whole won.
type Row = [i64; 5];

fn bar_row(open: i64, close: i64, wick: i64, volume: i64) -> Row {
    [
        open,
        open.max(close) + wick,
        open.min(close) - wick,
        close,
        volume,
    ]
}

/// `gen_breakout_parity.py` `momentum_base` (`tests/boot_discovery.rs`) with
/// fifty times its volume (a liquid name: 50억 traded on KR, $10M on US):
/// a rise with one 10,000 spike, a tight 30-bar base and a bullish
/// three-times-volume close of 9,950 — the 52-week detector fires on its
/// last bar (260 bars), the trend template passes.
fn leader_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    let mut prev = 7_000_i64;
    for i in 0..229_i64 {
        let mut close = 7_000 + (i * 2_300) / 228;
        close -= close % 10;
        rows.push(bar_row(prev, close, 30, 5_000_000 + (i % 5) * 100_000));
        prev = close;
    }
    rows[150][1] = 10_000;
    let base = [9_760, 9_800, 9_840, 9_820, 9_780, 9_800];
    for k in 0..30_i64 {
        let close = base[(k % 6) as usize];
        rows.push(bar_row(
            prev,
            close,
            20,
            5_000_000 + ((229 + k) % 5) * 100_000,
        ));
        prev = close;
    }
    rows.push([9_800, 9_960, 9_790, 9_950, 15_000_000]);
    assert_eq!(rows.len(), 260);
    rows
}

/// Another instrument: a steady drift of `drift` won a session from 10,000
/// with a small oscillation, a million shares a day.
fn member_rows(index: usize) -> Vec<Row> {
    let drift = (index as i64 % 9) - 6; // −6 … +2 won a session
    let mut rows = Vec::new();
    let mut prev = 10_000_i64;
    for i in 0..260_i64 {
        let wobble = [0, 20, -10, 30, -20, 10][(i % 6) as usize];
        let close = 10_000 + drift * i * 3 + wobble;
        rows.push(bar_row(prev, close, 25, 1_000_000 + (i % 7) * 10_000));
        prev = close;
    }
    rows
}

/// The 260 sessions ending on the breakout day: `(day, open, completion)`.
fn days(m: Mkt) -> Vec<(NaiveDate, i64, i64)> {
    let calendar = calendar(m);
    let mut out = Vec::new();
    let mut cursor = date(BREAKOUT_DAY);
    while out.len() < 260 {
        if let Some(interval) =
            session_interval(Timeframe::D1, calendar.as_ref(), cursor).expect("a known day")
        {
            out.push((cursor, interval.start_ns, interval.end_ns));
        }
        cursor = cursor.pred_opt().expect("a day before");
    }
    out.reverse();
    out
}

/// One `D1` fact: labelled at its session's completion, received 35 minutes
/// later.
fn daily_fact(m: Mkt, instrument: &str, end_ns: i64, row: Row) -> NormalizedFact {
    let [open, high, low, close, volume] = row;
    let received = end_ns + 35 * MINUTE;
    let p = |raw: i64| m.fixed(raw * m.mult);
    NormalizedFact {
        provider: provider("LAKE_D1"),
        route: m.route("d1"),
        instrument: instrument.into(),
        market: m.market,
        occurred_at_ns: end_ns,
        available_at_ns: received,
        ingested_at_ns: received + NS,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([
            ("open".to_string(), p(open)),
            ("high".to_string(), p(high)),
            ("low".to_string(), p(low)),
            ("close".to_string(), p(close)),
            ("volume".to_string(), Fixed::new(volume, 0).expect("count")),
            // The board's official traded value (`ACC_TRDVAL`).
            ("turnover".to_string(), p(close * volume)),
        ]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// What [`SPLIT_MEMBER`]'s history is in a variant of the day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MemberHistory {
    /// [`member_rows`].
    #[default]
    Plain,
    /// [`member_rows`] at twice the prices: the series a 2:1 split's
    /// back-adjusted view is.
    Doubled,
    /// Twice the prices until [`SPLIT_SESSION`], then [`member_rows`] with
    /// twice the volume: a 2:1 split, as printed.
    Split,
    /// [`MemberHistory::Split`] whose months before the split's month are a
    /// provider's adjusted history (`stock-migrate`; [`imported_sessions`]):
    /// those sessions already on the post-split basis — [`member_rows`] with
    /// twice the volume — the split's month the exchange's prints.
    Imported,
}

/// The sessions (of 260, oldest first) before the month [`SPLIT_SESSION`]
/// lies in: the months [`MemberHistory::Imported`] took from the provider.
fn imported_sessions() -> usize {
    use chrono::Datelike;
    let days = days(KR);
    let (ex_day, _, _) = days[SPLIT_SESSION];
    days.iter()
        .take_while(|(day, _, _)| (day.year(), day.month()) < (ex_day.year(), ex_day.month()))
        .count()
}

/// [`SPLIT_MEMBER`]'s rows in `member`'s variant.
fn split_member_rows(member: MemberHistory) -> Vec<Row> {
    let imported = match member {
        MemberHistory::Imported => imported_sessions(),
        _ => 0,
    };
    member_rows(SPLIT_MEMBER)
        .into_iter()
        .enumerate()
        .map(|(i, [open, high, low, close, volume])| match member {
            MemberHistory::Plain => [open, high, low, close, volume],
            MemberHistory::Split | MemberHistory::Imported
                if i >= SPLIT_SESSION || i < imported =>
            {
                [open, high, low, close, volume * 2]
            }
            MemberHistory::Doubled | MemberHistory::Split | MemberHistory::Imported => {
                [open * 2, high * 2, low * 2, close * 2, volume]
            }
        })
        .collect()
}

/// Every instrument's daily rows, oldest first.
fn rows_of(member: MemberHistory) -> Vec<Vec<Row>> {
    (0..MEMBERS)
        .map(|index| match index {
            0 => leader_rows(),
            SPLIT_MEMBER => split_member_rows(member),
            _ => member_rows(index),
        })
        .collect()
}

/// Every instrument's daily facts, oldest first.
fn histories(m: Mkt, member: MemberHistory) -> Vec<Vec<NormalizedFact>> {
    let days = days(m);
    rows_of(member)
        .into_iter()
        .enumerate()
        .map(|(index, rows)| {
            days.iter()
                .zip(rows)
                .map(|((_, _, end), row)| daily_fact(m, &m.instrument(index), *end, row))
                .collect()
        })
        .collect()
}

/// The lake's history: every instrument's bars but the evening's.
struct Backfill(Vec<NormalizedFact>);

impl DailyBackfill for Backfill {
    fn backfill(&mut self, bars: &mut BarStore, until_ns: i64) -> HostResult<usize> {
        let capability = CapabilityId("OHLCV.D1".into());
        let mut admitted = 0;
        for fact in self.0.iter().filter(|fact| fact.ingested_at_ns <= until_ns) {
            assert_eq!(
                bars.admit(&capability, fact, until_ns),
                Ok(Admitted::Appended)
            );
            admitted += 1;
        }
        Ok(admitted)
    }
}

/// A list of facts, each due at its ingest instant.
struct Facts {
    facts: VecDeque<NormalizedFact>,
    rows: usize,
    route: String,
    provider: &'static str,
}

impl Facts {
    fn new(mut facts: Vec<NormalizedFact>, route: String, provider: &'static str) -> Facts {
        facts.sort_by_key(|f| (f.ingested_at_ns, f.instrument.clone()));
        Facts {
            rows: facts.len(),
            facts: facts.into(),
            route,
            provider,
        }
    }
}

impl MarketSource for Facts {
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
            kind: "TEST_FACTS",
            dataset: "facts".into(),
            partition: self.route.clone(),
            generation: 1,
            schema_version: "facts.v1".into(),
            committed_at_ns: 0,
            ingest_clock: IngestClock::Row,
            route: self.route.clone(),
            provider: provider(self.provider),
            rows: self.rows,
            quarantined: Vec::new(),
            universe: None,
        }
    }
}

/// An intraday bar of the leader on `route`, ending at `end`.
fn intraday(m: Mkt, route: &str, end: i64, row: Row) -> NormalizedFact {
    let mut fact = daily_fact(m, &m.leader(), end, row);
    fact.provider = provider("KIS_WS");
    fact.route = m.route(route);
    fact.available_at_ns = end;
    fact.ingested_at_ns = end + NS;
    fact
}

/// The next morning's first hour of the leader (prices in KR won):
/// `M15` / `M30` closes around the trigger, the hour closing at 10,010
/// (above the 52-week high: Family F02), and prints — the last at 9,960,
/// under the trigger inside the 3 % breakout band. The previous session's
/// last bars of each intraday route come first (the provider's two-fact
/// streak).
fn morning(m: Mkt) -> Vec<NormalizedFact> {
    let (_, yesterday_end) = session(m, date(BREAKOUT_DAY));
    let (open, _) = session(m, date(NEXT_DAY));
    let mut facts = Vec::new();
    let bar = |close: i64, volume: i64| bar_row(9_950, close, 10, volume);
    for (route, step) in [("m15", 15), ("m30", 30), ("h1", 60)] {
        facts.push(intraday(m, route, yesterday_end, bar(9_950, 200_000)));
        let mut end = open + step * MINUTE;
        while end <= open + HOUR {
            let close = if end == open + HOUR { 10_010 } else { 9_990 };
            facts.push(intraday(m, route, end, bar(close, 400_000)));
            end += step * MINUTE;
        }
    }
    for (offset, close) in [
        (MINUTE, 9_960),
        (30 * MINUTE, 9_990),
        (HOUR + 20 * NS, 9_960),
        (HOUR + 25 * NS, 9_960),
    ] {
        let at = open + offset;
        let mut print = intraday(m, "s1", at, [close, close, close, close, 1_000]);
        print.occurred_at_ns = at;
        print.available_at_ns = at;
        print.ingested_at_ns = at + NS / 2;
        facts.push(print);
    }
    facts
}

/// The leader's book: one tick wide around 9,960, fresh at every instant.
struct Book(Mkt);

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
        let m = self.0;
        if instrument != m.leader() {
            return Ok(None);
        }
        let ask = 9_960 * m.mult;
        let p = |raw: i64| Price::new(raw, m.scale).expect("price");
        let q = |raw: i64| Qty::new(raw, 0).expect("qty");
        PreflightQuote::new(
            p(ask - m.tick),
            p(ask),
            q(10_000),
            q(10_000),
            at_ns,
            Quality::Healthy,
        )
        .map(Some)
        .map_err(|deny| HostError::Composition(deny.to_string()))
    }
}

/// The sector of member `index`: four sectors of six.
fn sector_of(index: usize) -> &'static str {
    ["Tech", "Bank", "Bio", "Auto"][index % 4]
}

/// The analysis lake below `dir` with the breakout day's reference rows of
/// every member (module doc), staged two hours after the session closed: KR =
/// the KIS sector and value masters and the KRX daily board, US = the NASDAQ
/// screener.
fn analysis_lake(m: Mkt, dir: &Path) -> PathBuf {
    use stock_analysis::staging::ReferenceRow;
    use stock_lake::analysis_schema::{REFERENCE_NUMBER_COLUMNS, REFERENCE_TEXT_COLUMNS};
    let root = dir.join("analysis");
    let (_, end) = session(m, date(BREAKOUT_DAY));
    let staged = end + 2 * HOUR;
    let as_of = i32::try_from(
        (date(BREAKOUT_DAY) - NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch")).num_days(),
    )
    .expect("days");
    let row = |instrument: String, source: &str, sector: Option<&str>, cap: Option<f64>| {
        let mut texts = vec![None; REFERENCE_TEXT_COLUMNS.len()];
        let mut numbers = vec![None; REFERENCE_NUMBER_COLUMNS.len()];
        let at =
            |columns: &[&str], name: &str| columns.iter().position(|c| *c == name).expect("column");
        texts[at(&REFERENCE_TEXT_COLUMNS, "sector")] = sector.map(str::to_owned);
        numbers[at(&REFERENCE_NUMBER_COLUMNS, "market_cap")] = cap;
        ReferenceRow {
            instrument_id: instrument,
            market: m.market.code().to_owned(),
            as_of_date: as_of,
            source_id: source.to_owned(),
            source_revision: format!("{source}:{BREAKOUT_DAY}:grade-starter"),
            texts,
            numbers,
            shares_basis: None,
            shares_as_of: None,
            equity_as_of: None,
            fiscal_month: None,
            available_at_ns: Some(staged),
            ingested_at_ns: staged,
            quality: "HEALTHY".to_owned(),
            revision: 0,
        }
    };
    let mut rows = Vec::new();
    for index in 0..MEMBERS {
        let id = m.instrument(index);
        let cap = 3e11 + index as f64 * 1e10;
        match m.market {
            MarketId::Kr => {
                rows.push(row(
                    id.clone(),
                    "kis_sector_master",
                    Some(sector_of(index)),
                    None,
                ));
                rows.push(row(id.clone(), "kis_value_master", None, Some(cap)));
                rows.push(row(id, "krx_openapi_daily", None, Some(cap)));
            }
            MarketId::Us => {
                use stock_host::composition::derive_reference::{US_CAP_SOURCE, US_SECTOR_SOURCE};
                // The US sector and cap sources (T4.12): one row when they are one source, else
                // one each.
                if US_SECTOR_SOURCE == US_CAP_SOURCE {
                    rows.push(row(
                        id,
                        US_SECTOR_SOURCE.id(),
                        Some(sector_of(index)),
                        Some(cap),
                    ));
                } else {
                    rows.push(row(
                        id.clone(),
                        US_SECTOR_SOURCE.id(),
                        Some(sector_of(index)),
                        None,
                    ));
                    rows.push(row(id, US_CAP_SOURCE.id(), None, Some(cap)));
                }
            }
        }
    }
    stock_analysis::ingest::ingest_reference(&root, m.market.code(), &rows)
        .expect("the reference rows are committed");
    root
}

/// The KR `acc_inputs.v1` snapshot of the breakout day: the DART list (the
/// A11 gate's input) of every instrument, complete and empty.
fn acc_inputs(m: Mkt, dir: &Path) -> Option<PathBuf> {
    acc_inputs_through(m, dir, BREAKOUT_DAY)
}

/// [`acc_inputs`] of the session `day`: the list complete through it.
fn acc_inputs_through(m: Mkt, dir: &Path, day: &str) -> Option<PathBuf> {
    if m.market != MarketId::Kr {
        return None;
    }
    let (_, end) = session(m, date(day));
    let produced = end + 4 * HOUR;
    let feed = json!({
        "status": "PRESENT", "quality": "HEALTHY",
        "complete_from": "2026-06-01", "complete_through": day,
        "records": [],
    });
    let mut instruments = serde_json::Map::new();
    for index in 0..MEMBERS {
        instruments.insert(m.instrument(index), json!({ "disclosures": feed.clone() }));
    }
    let snapshot = json!({
        "schema": "acc_inputs.v1", "market": "KR", "as_of_date": day,
        "as_of_ns": end, "produced_at_ns": produced,
        "producer": {"job": "grade-starter", "version": "1"}, "sources": [],
        "instruments": instruments,
    });
    let folder = dir.join("KR");
    std::fs::create_dir_all(&folder).expect("acc_inputs folder");
    std::fs::write(
        folder.join(format!("{day}.{produced}.acc_inputs.v1.json")),
        serde_json::to_vec(&snapshot).expect("snapshot bytes"),
    )
    .expect("the snapshot is written");
    Some(dir.to_path_buf())
}

/// A variant of the day: the lake root the runner reads its price basis
/// from, and [`SPLIT_MEMBER`]'s history.
#[derive(Clone, Debug, Default)]
struct Variant {
    lake: Option<PathBuf>,
    member: MemberHistory,
    /// Facts the tape carries after the next morning's (LIVE-12: the ex session's
    /// prints a restarted runner reads).
    extra_tape: Vec<NormalizedFact>,
    /// US: no SEC fetch receipt is committed ([`us_sec_receipts`]) — the A11 window unknown.
    sec_unread: bool,
}

/// The US A11 window's cover (owner D5 2026-10-14, SB-54): the symbol master listing every
/// member's ticker under provider `kis`, and for each one SEC `submissions` read an hour before
/// the decision day's open — asked from 91 days before that day, its list complete (empty, not
/// truncated) — committed a minute later: the 90-day window through the breakout session is
/// covered and holds no 8-K.
fn us_sec_receipts(m: Mkt, root: &Path, open_ns: i64) {
    use stock_domain::canonical::{
        SEC_FETCH_RECEIPTS_DATASET, SecFetchReceiptRow, sec_fetch_receipt_id,
        sec_fetch_receipts_batch,
    };
    use stock_lake::commit::{CommitRequest, commit_partition};
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

    let listed_ns = days(m)[0].1 - DAY;
    let mut master = SymbolMaster::new();
    let mut events = Vec::new();
    let mut ids: Vec<(String, String)> = Vec::new();
    for index in 0..MEMBERS {
        let ticker = m.instrument(index);
        let id = master
            .mint(MarketId::Us, "grade-starter", "grade-starter-rev")
            .expect("mint");
        let listing = ListingEvent::new(NewListingEvent {
            event_id: format!("grade-starter-us-listing-{index}"),
            revision: 0,
            kind: EventKind::Listed,
            instrument: id.clone(),
            provider_id: "kis".into(),
            alias: Alias::Venue {
                venue: Venue::Nas,
                provider_symbol: ticker.clone(),
            },
            valid_from_ns: listed_ns,
            valid_to_ns: None,
            source_id: "symbol-master-fixture".into(),
            source_revision: "us-1".into(),
            occurred_at_ns: listed_ns,
            available_at_ns: listed_ns,
            ingested_at_ns: listed_ns,
            supersedes: None,
        })
        .expect("listing");
        master.append(listing.clone()).expect("appended");
        events.push(listing);
        ids.push((ticker, id.as_str().to_owned()));
    }
    arrow_io::commit(&CommitLedger {
        root,
        market: MarketId::Us,
        period: "2026",
        events: &events,
        writer_id: "grade-starter",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("the US symbol master");

    let fetched_ns = open_ns - HOUR;
    let since = date(NEXT_DAY)
        .checked_sub_days(chrono::Days::new(91))
        .expect("a day");
    let receipt_ids: Vec<String> = ids
        .iter()
        .map(|(_, id)| sec_fetch_receipt_id("US", id, fetched_ns))
        .collect();
    let rows: Vec<SecFetchReceiptRow<'_>> = ids
        .iter()
        .zip(&receipt_ids)
        .enumerate()
        .map(|(index, ((ticker, id), receipt_id))| SecFetchReceiptRow {
            receipt_id: receipt_id.as_str(),
            market: "US",
            instrument_id: id.as_str(),
            ticker: ticker.as_str(),
            cik: 1_000 + index as i64,
            fetched_at_ns: fetched_ns,
            recent_from_ns: None,
            recent_count: 0,
            recent_truncated: false,
            since_date: stock_analysis::time::date32(since),
            source: "poll",
            source_id: "sec_edgar",
            available_at_ns: fetched_ns,
            ingested_at_ns: fetched_ns + MINUTE,
        })
        .collect();
    commit_partition(&CommitRequest {
        root,
        dataset: SEC_FETCH_RECEIPTS_DATASET,
        partition: &format!("market=US/period={NEXT_DAY}"),
        batches: &[sec_fetch_receipts_batch(&rows).expect("the receipts")],
        schema_version: stock_lake::schema::SEC_FETCH_RECEIPTS_V1,
        key_columns: &["receipt_id"],
        expected_prev: 0,
        writer_id: "grade-starter",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("the SEC fetch receipts");
}

fn config(m: Mkt, dir: &Path, variant: &Variant) -> RunnerConfig {
    let all = histories(m, variant.member);
    let mut backfill = Vec::new();
    let mut evening = Vec::new();
    for lane in all {
        let split = lane.len() - FED;
        backfill.extend_from_slice(&lane[..split]);
        evening.extend_from_slice(&lane[split..]);
    }
    let (open, _) = session(m, date(NEXT_DAY));
    // KR: what the §2 universe gate and the A16 gate read
    // (`tests/support/kr_status.rs`) — the symbol master in the canonical
    // lake (the variant's, else one of its own), the board caps beside the
    // analysis lake's, a clear designation observed the morning of the
    // breakout day and of the next.
    let (lake_root, features) = if m.market == MarketId::Kr {
        let canonical = variant
            .lake
            .clone()
            .unwrap_or_else(|| dir.join("canonical-inputs"));
        std::fs::create_dir_all(&canonical).expect("canonical lake");
        let tickers: Vec<String> = (0..MEMBERS).map(|index| m.instrument(index)).collect();
        let tickers: Vec<&str> = tickers.iter().map(String::as_str).collect();
        let (_, features) = kr_status::kr_universe(
            &canonical,
            &tickers,
            date("2026-09-14"),
            &[date(BREAKOUT_DAY), date(NEXT_DAY)],
        );
        (Some(canonical), Some(features))
    } else if variant.sec_unread {
        (variant.lake.clone(), None)
    } else {
        // US: the SEC fetch receipts that state the A11 window covered (owner D5, SB-54) — in
        // the canonical lake (the variant's, else one of its own).
        let canonical = variant
            .lake
            .clone()
            .unwrap_or_else(|| dir.join("canonical-inputs"));
        std::fs::create_dir_all(&canonical).expect("canonical lake");
        us_sec_receipts(m, &canonical, open);
        (Some(canonical), None)
    };
    RunnerConfig {
        boot: pinned_boot(m),
        accounts: vec![RunnerAccount {
            key: m.account(),
            fees: m.fees(),
        }],
        quote_max_age_ns: 30 * NS,
        lake_root,
        feeds: Vec::new(),
        tails: Vec::new(),
        daily_feeds: Vec::new(),
        history: Vec::new(),
        sources: [
            NamedSource {
                name: "daily".into(),
                source: Box::new(Facts::new(evening, m.route("d1"), "LAKE_D1")),
            },
            NamedSource {
                name: "tape".into(),
                source: Box::new(Facts::new(morning(m), m.route("s1"), "KIS_WS")),
            },
        ]
        .into_iter()
        // The ex session's prints (LIVE-12): a source of their own, so a restarted
        // runner's tape is the bytes its journal counted.
        .chain((!variant.extra_tape.is_empty()).then(|| NamedSource {
            name: "ex-tape".into(),
            source: Box::new(Facts::new(
                variant.extra_tape.clone(),
                m.route("s1"),
                "KIS_WS",
            )),
        }))
        .collect(),
        bar_lanes: None,
        derivations: Derivations {
            weekly_from_daily: true,
            facts: vec![ATR_14, BREAKOUT, ZONES, SESSION_ACTIVITY],
            tape_from_ns: open - HOUR,
            benchmarks: Vec::new(),
            board_benchmarks: Vec::new(),
            acc_inputs: acc_inputs(m, &dir.join("acc_inputs")),
            analysis_lake: Some(analysis_lake(m, dir)),
            features_lake: features,
            regime_basis: None,
            setup_priority: None,
            regular_cache: None,
        },
        release_identity: "release-grade-starter".into(),
        mode: ExecutionMode::Shadow,
        trial: TrialProvenance {
            universe_snapshot: "universe-grade-starter".into(),
            corporate_action_revision: "ca-grade-starter".into(),
            execution_model_version: "realistic_fill.v3".into(),
            preregistered_change_axis: "NONE".into(),
        },
        inputs: Box::new(DiscoveryPlanner),
        quotes: Box::new(Book(m)),
        daily: Some(Box::new(Backfill(backfill))),
    }
}

// ── the runtime ─────────────────────────────────────────────────────────────

struct Script(Time);

impl Clock for Script {
    fn sample(&mut self) -> HostResult<Time> {
        Ok(self.0)
    }
}

struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> Result<i64, DomainError> {
        Ok(self.0)
    }
}

fn lease() -> LeasePolicy {
    LeasePolicy::new(30 * DAY, 12 * HOUR, 5_000).expect("lease")
}

fn s04_source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../strategies/packages/S04_SWING_BREAKOUT/1.1.0/strategy.toml")
}

/// A state directory with S04@1.1.0 active, both services open and
/// connected, the account opened. Field order is drop order.
struct Rig {
    runner: Option<Runner>,
    runtime: Option<HostService>,
    execd: Option<HostService>,
    clock: Script,
    m: Mkt,
    variant: Variant,
    dir: Temp,
}

impl Rig {
    fn new(m: Mkt) -> Rig {
        Rig::with(m, Variant::default())
    }

    fn with(m: Mkt, variant: Variant) -> Rig {
        let dir = Temp::new();
        let start = local(m, date(BREAKOUT_DAY), 19, 0);
        sqlite::open_with_wal_at(
            &dir.0.join(packages::RUNTIME_DATABASE),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
            start,
            LeasePolicy::DEFAULT,
        )
        .expect("runtime.sqlite")
        .release_lease()
        .expect("a clean stop releases");
        packages::register(&dir.0, &[s04_source()], &At(start + NS), "grade-starter")
            .expect("S04 registers");
        packages::activate(
            &dir.0,
            &[Member::parse(&format!("{S04}@{VERSION}")).expect("member")],
            0,
            &At(start + 2 * NS),
            "grade-starter",
        )
        .expect("S04 activates");
        let opened = time(start + 3 * NS);
        let mut execd = HostService::open(
            &dir.0,
            ServiceKind::Execd,
            "grade-starter",
            opened,
            lease(),
            DAY,
        )
        .expect("execd opens");
        let mut runtime = HostService::open(
            &dir.0,
            ServiceKind::Runtime,
            "grade-starter",
            opened,
            lease(),
            DAY,
        )
        .expect("the runtime opens");
        runtime.note_clock_sync(Ok(synchronized(opened)), &clock_policy(), opened);
        let hello_runtime = runtime.begin_connection(opened).expect("hello");
        let hello_execd = execd.begin_connection(opened).expect("hello");
        runtime
            .receive_frame(hello_execd, opened)
            .expect("connected");
        execd
            .receive_frame(hello_runtime, opened)
            .expect("connected");
        runtime
            .initialize_execution_account(
                &m.account(),
                Money::new(m.opening, m.scale).expect("money"),
                opened,
            )
            .expect("the account opens");
        Rig {
            runner: None,
            runtime: Some(runtime),
            execd: Some(execd),
            clock: Script(opened),
            m,
            variant,
            dir,
        }
    }

    /// Moves every committed frame both ways until both outboxes are empty.
    fn pump(&mut self, at: i64) {
        let now = time(at);
        let runtime = self.runtime.as_mut().expect("runtime");
        let execd = self.execd.as_mut().expect("execd");
        for _ in 0..64 {
            let mut moved = false;
            for frame in runtime.replay(now).expect("replay") {
                moved = true;
                if let Some(ack) = execd.receive_frame(frame, now).expect("frame") {
                    runtime.receive_frame(ack, now).expect("ack");
                }
            }
            for frame in execd.replay(now).expect("replay") {
                moved = true;
                if let Some(ack) = runtime.receive_frame(frame, now).expect("frame") {
                    execd.receive_frame(ack, now).expect("ack");
                }
            }
            if !moved {
                return;
            }
        }
        panic!("execution frames never settled");
    }

    /// The broker's answer for the leader: no position, no order — what the
    /// planner's broker-truth gate reads.
    fn reconcile(&mut self, at: i64) {
        let observation = ReconcileObservation {
            observation_id: format!("obs-{at}"),
            account_id: self.m.account.to_string(),
            instrument_id: InstrumentId::new(self.m.leader()).expect("instrument"),
            observed_at_ns: at,
            valid_until_ns: at + 10 * MINUTE,
            position_qty: Some(Qty::new(0, 0).expect("qty")),
            orders: Vec::new(),
            scope: ObservationScope::AllOrders,
        };
        self.execd
            .as_mut()
            .expect("execd")
            .reconcile_execution(observation, time(at))
            .expect("reconciled");
        self.pump(at);
    }

    /// Drives `intent` at the venue `adapter` scripts, then moves the frames.
    fn drive(&mut self, intent: &str, adapter: &mut world::ScriptAdapter, at: i64) {
        self.execd
            .as_mut()
            .expect("execd")
            .drive_execution(
                intent,
                adapter,
                time(at),
                stock_host::execution::CrashPoint::None,
            )
            .expect("driven");
        self.pump(at);
    }

    /// The broker agreeing with execd's own record, order for order and fill for fill.
    fn mirror(&self) -> Vec<stock_host::execution::ObservedOrder> {
        let db = rusqlite::Connection::open(self.dir.0.join("execution.sqlite")).expect("db");
        let mut stmt = db
            .prepare("SELECT intent_id,record_json FROM execution_intents ORDER BY intent_id")
            .expect("prepared");
        let records: Vec<(String, stock_execution::OrderRecord)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    serde_json::from_str(&r.get::<_, String>(1)?).expect("record"),
                ))
            })
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        records
            .into_iter()
            .filter(|(_, record)| {
                !matches!(
                    record.state(),
                    stock_domain::execution::OrderState::Intent
                        | stock_domain::execution::OrderState::Preflight
                ) && record.order_id().is_some()
            })
            .map(|(intent, record)| {
                let mut fills = db
                    .prepare(
                        "SELECT broker_fill_id,qty_raw,price_raw,fee_raw FROM fills \
                         WHERE order_id=?1 ORDER BY broker_fill_id",
                    )
                    .expect("prepared");
                let scale = self.m.scale;
                let fills = fills
                    .query_map([&intent], |r| {
                        Ok(stock_host::execution::ObservedFill {
                            fill_id: stock_position::FillId::new(r.get::<_, String>(0)?)
                                .expect("fill id"),
                            qty: Qty::new(r.get(1)?, 0).expect("qty"),
                            price: Price::new(r.get(2)?, scale).expect("price"),
                            fee: Money::new(r.get(3)?, scale).expect("fee"),
                        })
                    })
                    .expect("query")
                    .collect::<Result<_, _>>()
                    .expect("fills");
                stock_host::execution::ObservedOrder {
                    intent_id: intent.clone(),
                    broker_order_id: record.order_id().cloned().expect("order id"),
                    state: record.state(),
                    cumulative_filled: record.cumulative_filled(),
                    cancelled: record.cancelled(),
                    avg_fill_price: record.avg_fill_price(),
                    fills,
                }
            })
            .collect()
    }

    /// The broker's answer for the leader at `at`, valid until `until`: `held` shares
    /// and the orders execd records.
    fn reconcile_held(&mut self, held: i64, at: i64, until: i64) {
        let observation = ReconcileObservation {
            observation_id: format!("obs-held-{at}"),
            account_id: self.m.account.to_string(),
            instrument_id: InstrumentId::new(self.m.leader()).expect("instrument"),
            observed_at_ns: at,
            valid_until_ns: until,
            position_qty: Some(Qty::new(held, 0).expect("qty")),
            orders: self.mirror(),
            scope: ObservationScope::AllOrders,
        };
        self.execd
            .as_mut()
            .expect("execd")
            .reconcile_execution(observation, time(at))
            .expect("reconciled");
        self.pump(at);
    }

    fn boot(&mut self, at: i64) {
        let config = config(self.m, &self.dir.0, &self.variant);
        let runtime = self.runtime.as_mut().expect("runtime");
        self.runner = Some(Runner::boot(runtime, config, time(at)).expect("the runner boots"));
    }

    fn tick(&mut self, at: i64) -> TickReport {
        self.clock.0 = time(at);
        let runtime = self.runtime.as_mut().expect("runtime");
        let runner = self.runner.as_mut().expect("runner");
        let report = runner
            .tick(runtime, &mut self.clock, TickBudget { inputs: BUDGET })
            .unwrap_or_else(|error| panic!("the tick at {at} failed: {error:?}"));
        assert!(
            report.refused.is_none() && report.refusals.is_empty(),
            "{:?} {:?}",
            report.refused,
            report.refusals
        );
        report
    }

    fn runner(&self) -> &Runner {
        self.runner.as_ref().expect("runner")
    }

    /// The leader's candidate: its state and entry state.
    fn leader_candidate(&self) -> Option<(String, CandidateState, Option<EntryState>)> {
        let leader = self.m.leader();
        self.runner()
            .scan()
            .candidates()
            .iter()
            .find(|record| record.id().instrument_id() == leader)
            .map(|record| {
                (
                    record.id().as_str().to_owned(),
                    record.state(),
                    record.entry(),
                )
            })
    }

    /// The SCENARIO valuation document of `candidate` the runner values at
    /// `at`.
    fn scenario_doc(&mut self, candidate: &str, at: i64) -> Value {
        let runtime = self.runtime.as_ref().expect("runtime");
        let runner = self.runner.as_mut().expect("runner");
        let snapshot = runner.valuation(runtime, time(at)).expect("valued");
        snapshot
            .rows
            .iter()
            .find(|row| row.scope == "SCENARIO" && row.subject_id == candidate)
            .map(|row| row.doc.clone())
            .unwrap_or(Value::Null)
    }
}

/// The day end to end in `m`: the evening discovers the leader's breakout,
/// the next morning's first hour gives it its scenario and Family, the
/// producers grade it A on every axis the runner can measure, and the §5-2
/// starter is admitted.
fn the_starter_fires(m: Mkt) {
    let mut rig = Rig::new(m);
    rig.boot(local(m, date(BREAKOUT_DAY), 19, 30));
    let evening = rig.tick(local(m, date(BREAKOUT_DAY), 20, 0));
    // FIX-1025 B2 (no journal): the evening's bars are due before the 19:30 boot, so the boot's
    // seed applies them and the first tick takes none — it decides on every member's view at its
    // instant (the boot's views).
    assert_eq!(evening.inputs, 0, "{evening:?}");
    assert!(evening.boot_views >= MEMBERS, "{evening:?}");
    let (candidate, state, _) = rig.leader_candidate().unwrap_or_else(|| {
        panic!(
            "the leader's breakout is discovered: {:?}",
            rig.runner()
                .scan()
                .candidates()
                .iter()
                .map(|r| r.id().as_str().to_owned())
                .collect::<Vec<_>>()
        )
    });
    assert_eq!(state, CandidateState::Observing);

    let (open, _) = session(m, date(NEXT_DAY));
    rig.reconcile(open + HOUR + 10 * NS);
    let mut admitted: Vec<String> = Vec::new();
    let mut reports = Vec::new();
    for at in [
        open + HOUR + 30 * NS,
        open + HOUR + 31 * NS,
        open + HOUR + 32 * NS,
    ] {
        let report = rig.tick(at);
        if let Some(receipt) = &report.receipt {
            admitted.extend(receipt.admitted.iter().cloned());
        }
        reports.push(report);
    }
    let doc = rig.scenario_doc(&candidate, open + HOUR + 33 * NS);
    let grade = &doc["candidate_grade"];
    assert!(
        admitted.iter().any(|intent| intent.starts_with("starter:")),
        "no starter admitted: {admitted:?}\ncandidate {:?}\nskipped {:?}\ngrade {grade:#}",
        rig.leader_candidate(),
        reports
            .iter()
            .map(|r| r.skipped.clone())
            .collect::<Vec<_>>(),
    );
    // The grade the starter read: A on decided axes, the engine layer and
    // the cross-section measured.
    assert_eq!(grade["grade"], "A", "{grade:#}");
    assert_eq!(grade["starter_grade"], "A");
    assert_eq!(grade["source_eligible"], true);
    let screen = &grade["screen"];
    // The cross-section: RS and dynamic momentum rated over the 24-member
    // pool; residual momentum has no benchmark here (and would need ~401
    // sessions): open, never "not a leader".
    assert_eq!(screen["rs"]["state"], "RATED", "{screen:#}");
    assert_eq!(screen["rs"]["pool"], MEMBERS);
    assert_eq!(screen["rs"]["is_leader"], true);
    assert_eq!(screen["dynamic"]["state"], "RATED");
    assert_eq!(screen["residual"]["state"], "NO_MAP");
    // The sector map (DAT-2): the leader's sector ranked among four, from the
    // lake's membership and cap snapshots of the breakout day.
    assert_eq!(screen["sector"]["state"], "RATED", "{screen:#}");
    assert_eq!(screen["sector"]["sector"], sector_of(0));
    assert_eq!(screen["sector"]["n_sectors"], 4);
    assert_eq!(screen["sector"]["members"], MEMBERS);
    assert!(screen["sector"]["pctile"].is_number(), "{screen:#}");
    assert_eq!(screen["reference"]["sector_as_of"], BREAKOUT_DAY);
    assert_eq!(screen["reference"]["market_cap"], 3e11);
    // The engine layer ran on the leader's history: the 52-week breakout and
    // the cup are its base structure, the overhead is clear, both confluence
    // zones are decided.
    // The runner's display facts (generation 17): the section it publishes for
    // the market is the one this grade read — the same session, and the
    // leader's sector read from the published row exactly as the grade reads
    // it (the lead's condition on the publication: never a recomputation that
    // could differ).
    let pass = rig
        .runner
        .as_mut()
        .expect("runner")
        .runner_facts(open + HOUR + 33 * NS);
    let section = pass
        .sections
        .iter()
        .find(|s| s.doc.market == m.market.code())
        .unwrap_or_else(|| panic!("the market's section: {:?}", pass.sections));
    section.doc.validate().expect("the section validates");
    // No benchmark in this world: the section the book held, its own session.
    assert_eq!(
        section.doc.basis,
        stock_strategy::runner_facts::SectionBasis::GradeLastHeld
    );
    assert_eq!(
        Some(section.doc.as_of_ns),
        screen["as_of_bar_ns"].as_i64(),
        "the session the grade read"
    );
    assert_eq!(
        serde_json::to_value(
            section
                .doc
                .reading(sector_of(0))
                .expect("the leader's sector ranked")
        )
        .expect("a reading"),
        screen["sector"],
        "the published row reads as the grade's"
    );
    let leader = m.leader();
    let row = section
        .members
        .iter()
        .find(|row| row.instrument_id == leader)
        .expect("the leader's member row");
    assert_eq!(row.sector.as_deref(), Some(sector_of(0)));
    let engines = &screen["engines"];
    let present: Vec<&str> = engines["present"]
        .as_array()
        .expect("present tags")
        .iter()
        .map(|t| t.as_str().expect("tag"))
        .collect();
    assert!(
        present.contains(&"MOMENTUM_52W_BREAKOUT_DETECTED"),
        "{engines:#}"
    );
    assert!(present.contains(&"OVERHEAD_SUPPLY_CLEAR"), "{engines:#}");
    assert_eq!(engines["support_zone"]["state"], "DECIDED");
    assert_eq!(engines["resistance_zone"]["state"], "DECIDED");
    let undecided = engines["undecided"].as_array().cloned().unwrap_or_default();
    match m.market {
        // KR: every engine tag decided (the limit-up distance included).
        MarketId::Kr => assert!(undecided.is_empty(), "{engines:#}"),
        // US: no KRX price limit — the limit-up tags are undecided.
        MarketId::Us => assert_eq!(
            undecided,
            vec![
                json!("LIMIT_UP_NEAR"),
                json!("LIMIT_UP_MID"),
                json!("LIMIT_UP_FAR")
            ]
        ),
    }
    // Every grade axis decided: the classifier ran on the scan bar, and the
    // missing support zone is the legacy's own "missing".
    assert!(grade["candidate_types"].is_array());
    for axis in grade["axes_missing"].as_array().expect("missing") {
        assert_eq!(axis["outcome"], "LEGACY_MISSING", "{axis}");
    }
    assert_eq!(grade["a_reachable"], false);
    // The playbook score: every axis but the residual part of leadership
    // (a range) scored — the sector RS among them; decided above 50.
    let playbook = &grade["playbook"];
    assert!(
        playbook["range"][0].as_f64().is_some_and(|lo| lo >= 50.0),
        "{playbook:#}"
    );
    for axis in playbook["axes"].as_array().expect("axes") {
        let expected = match axis["axis"].as_str().expect("axis") {
            "leadership" => "undecided",
            _ => "scored",
        };
        assert_eq!(axis["state"], expected, "{axis}");
    }
    assert_eq!(
        grade["source_tags"],
        json!(["SCREENER_SEPA_STAGE2"]),
        "{grade:#}"
    );
}

#[test]
fn a_kr_leader_graded_a_takes_its_starter() {
    the_starter_fires(KR);
}

#[test]
fn a_us_leader_graded_a_takes_its_starter() {
    the_starter_fires(US);
}

/// The same US day without a SEC fetch receipt (owner D5 2026-10-14): nothing states the 8-K
/// list complete over the A11 window, so it is unknown — never clear — and the starter is
/// refused `DATA_NOT_READY` with the disclosure gate's cause.
#[test]
fn a_us_leader_without_sec_receipts_takes_no_starter() {
    let m = US;
    let mut rig = Rig::with(
        m,
        Variant {
            sec_unread: true,
            ..Variant::default()
        },
    );
    rig.boot(local(m, date(BREAKOUT_DAY), 19, 30));
    rig.tick(local(m, date(BREAKOUT_DAY), 20, 0));
    rig.leader_candidate().expect("the leader is discovered");
    let (open, _) = session(m, date(NEXT_DAY));
    rig.reconcile(open + HOUR + 10 * NS);
    let mut admitted: Vec<String> = Vec::new();
    let mut skipped = Vec::new();
    for at in [
        open + HOUR + 30 * NS,
        open + HOUR + 31 * NS,
        open + HOUR + 32 * NS,
    ] {
        let report = rig.tick(at);
        if let Some(receipt) = &report.receipt {
            admitted.extend(receipt.admitted.iter().cloned());
        }
        skipped.extend(report.skipped.iter().cloned());
    }
    assert!(
        !admitted.iter().any(|intent| intent.starts_with("starter:")),
        "{admitted:?}"
    );
    assert!(
        skipped.iter().any(|skip| skip.code == "STARTER_REFUSED"
            && skip.detail.contains("DATA_NOT_READY")
            && skip.detail.contains("DISCLOSURE_UNKNOWN")
            && skip.detail.contains("no SEC fetch receipt")),
        "{skipped:?}"
    );
}

// ── the price basis (DAT-13, `derive_basis.rs`) ─────────────────────────────

/// The day of `variant` in KR up to the starter's tick: the leader's
/// candidate, its `SCENARIO` document a second later and the intents
/// admitted on the way, and the rig.
fn the_day(variant: Variant) -> (String, Value, Vec<String>, Rig) {
    let m = KR;
    let mut rig = Rig::with(m, variant);
    rig.boot(local(m, date(BREAKOUT_DAY), 19, 30));
    rig.tick(local(m, date(BREAKOUT_DAY), 20, 0));
    let (candidate, _, _) = rig.leader_candidate().expect("the leader is discovered");
    let (open, _) = session(m, date(NEXT_DAY));
    rig.reconcile(open + HOUR + 10 * NS);
    let mut admitted = Vec::new();
    for at in [
        open + HOUR + 30 * NS,
        open + HOUR + 31 * NS,
        open + HOUR + 32 * NS,
    ] {
        if let Some(receipt) = &rig.tick(at).receipt {
            admitted.extend(receipt.admitted.iter().cloned());
        }
    }
    let doc = rig.scenario_doc(&candidate, open + HOUR + 33 * NS);
    (candidate, doc, admitted, rig)
}

/// `market=KR/tf=D1/period=YYYY-MM` of `day`.
fn d1_partition(day: NaiveDate) -> String {
    use chrono::Datelike;
    format!(
        "market=KR/tf=D1/period={:04}-{:02}",
        day.year(),
        day.month()
    )
}

/// [`SPLIT_MEMBER`]'s `D1` rows of `member`'s variant as the KRX ingest
/// commits them (`source_id` `krx_openapi`: raw prints), by month partition.
fn member_partitions(
    m: Mkt,
    member: MemberHistory,
) -> BTreeMap<String, Vec<stock_stream::pipeline::BarRow>> {
    let mut months: BTreeMap<String, Vec<stock_stream::pipeline::BarRow>> = BTreeMap::new();
    for ((day, open_ns, end_ns), [open, high, low, close, volume]) in
        days(m).into_iter().zip(split_member_rows(member))
    {
        months
            .entry(d1_partition(day))
            .or_default()
            .push(stock_stream::pipeline::BarRow {
                instrument_id: m.instrument(SPLIT_MEMBER),
                market: "KR".into(),
                ts_ns: open_ns,
                open,
                high,
                low,
                close,
                price_scale: m.scale,
                volume,
                turnover: None,
                pit_available_at_ns: end_ns + 35 * MINUTE,
                quality: "HEALTHY".into(),
                source_id: "krx_openapi".into(),
                revision: 0,
                ingested_at_ns: None,
            });
    }
    months
}

/// A canonical lake below `dir` with [`SPLIT_MEMBER`]'s `D1` rows of the
/// split variant — and, with `ledger`, the symbol master listing its ticker
/// and the split's `corporate_actions` row (2:1, ex on [`SPLIT_SESSION`],
/// public and received a week before it).
fn canonical_lake(m: Mkt, dir: &Path, ledger: bool) -> PathBuf {
    use stock_stream::pipeline::{CommitUnit, LakeWriter};

    let root = dir.join("canonical");
    std::fs::create_dir_all(&root).expect("lake root");
    let mut writer = LakeWriter::without_row_ingest_clock(root.clone(), "grade-starter");
    for (partition, rows) in member_partitions(m, MemberHistory::Split) {
        writer
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .expect("a D1 month");
    }
    if ledger {
        commit_split_ledger(m, &root);
    }
    root
}

/// The symbol master listing [`SPLIT_MEMBER`]'s ticker and the split's
/// `corporate_actions` row (2:1, ex on [`SPLIT_SESSION`], public and received
/// a week before it) in the canonical lake `root`.
fn commit_split_ledger(m: Mkt, root: &Path) {
    use stock_domain::canonical::{CorporateActionRow, corporate_actions_batch};
    use stock_lake::commit::{CommitRequest, commit_partition};
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

    let days = days(m);
    let listed_ns = days[0].1 - DAY;
    let mut master = SymbolMaster::new();
    let id = master
        .mint(MarketId::Kr, "grade-starter", "grade-starter-rev")
        .expect("mint");
    let listing = ListingEvent::new(NewListingEvent {
        event_id: "krx-listing-7".into(),
        revision: 0,
        kind: EventKind::Listed,
        instrument: id.clone(),
        provider_id: "kis".into(),
        alias: Alias::Venue {
            venue: Venue::Krx,
            provider_symbol: m.instrument(SPLIT_MEMBER),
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
    .expect("listing");
    arrow_io::commit(&CommitLedger {
        root,
        market: MarketId::Kr,
        period: "2024",
        events: &[listing],
        writer_id: "grade-starter",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("the symbol master");
    let (ex_day, _, _) = days[SPLIT_SESSION];
    let known_ns = days[SPLIT_SESSION - 5].2;
    let row = CorporateActionRow {
        action_row_id: "dart_ds005:grade-starter:SPLIT:r0",
        action_id: "dart_ds005:grade-starter",
        record_kind: "RAW_EVENT",
        instrument_id: id.as_str(),
        action_kind: "SPLIT",
        ex_date: Some(stock_analysis::time::date32(ex_day)),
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
        source_id: "dart_ds005",
        source_revision: "dart_ds005:grade-starter:0",
        revision: 0,
        supersedes: None,
        quality: "HEALTHY",
    };
    commit_partition(&CommitRequest {
        root,
        dataset: "corporate_actions",
        partition: &format!("market=KR/period={}", &BREAKOUT_DAY[..4]),
        batches: &[corporate_actions_batch(&[row]).expect("batch")],
        schema_version: stock_lake::schema::CORPORATE_ACTIONS_V1,
        key_columns: &["action_row_id"],
        expected_prev: 0,
        writer_id: "grade-starter",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("the corporate action");
}

/// The source the provider's adjusted history of [`MemberHistory::Imported`]
/// carries (its migration generations' lineage names it).
const IMPORTED_SOURCE: &str = "legacy_kis_adjusted";

/// A canonical lake below `dir` with [`SPLIT_MEMBER`]'s `D1` rows of the
/// [`MemberHistory::Imported`] variant and the split's ledger row: each month
/// before the split's a `stock-migrate` generation (`legacy-chart-series:`
/// lineage, `source_id` [`IMPORTED_SOURCE`]) received — with
/// `fetched_on_ex_day` — on the split's ex-date at 11:00 (the provider's
/// history then already carries the split, DAT-13c's receipt-day horizon) or
/// else 35 minutes after each session (each bar on its own day's basis); the
/// split's month the exchange's prints (`krx_openapi`).
fn imported_lake(m: Mkt, dir: &Path, fetched_on_ex_day: bool) -> PathBuf {
    use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter};

    let root = dir.join("canonical");
    std::fs::create_dir_all(&root).expect("lake root");
    let days = days(m);
    let imported = imported_sessions();
    let (ex_day, _, _) = days[SPLIT_SESSION];
    let fetched_ns = local(m, ex_day, 11, 0);
    let mut months: BTreeMap<String, (bool, Vec<BarRow>)> = BTreeMap::new();
    for (i, ((day, open_ns, end_ns), [open, high, low, close, volume])) in days
        .iter()
        .copied()
        .zip(split_member_rows(MemberHistory::Imported))
        .enumerate()
    {
        let migrated = i < imported;
        let (source, received) = match (migrated, fetched_on_ex_day) {
            (true, true) => (IMPORTED_SOURCE, fetched_ns),
            (true, false) => (IMPORTED_SOURCE, end_ns + 35 * MINUTE),
            (false, _) => ("krx_openapi", end_ns + 35 * MINUTE),
        };
        let month = months
            .entry(d1_partition(day))
            .or_insert_with(|| (migrated, Vec::new()));
        assert_eq!(month.0, migrated, "a month is imported or printed whole");
        month.1.push(BarRow {
            instrument_id: m.instrument(SPLIT_MEMBER),
            market: "KR".into(),
            ts_ns: open_ns,
            open,
            high,
            low,
            close,
            price_scale: m.scale,
            volume,
            turnover: None,
            pit_available_at_ns: received,
            quality: "HEALTHY".into(),
            source_id: source.into(),
            revision: 0,
            ingested_at_ns: None,
        });
    }
    let mut writer = LakeWriter::without_row_ingest_clock(root.clone(), "grade-starter");
    for (partition, (migrated, rows)) in months {
        writer
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: if migrated {
                    vec![format!(
                        "{}{}",
                        stock_lake::price_basis::LEGACY_LINEAGE_PREFIX,
                        m.instrument(SPLIT_MEMBER)
                    )]
                } else {
                    Vec::new()
                },
            })
            .expect("a D1 month");
    }
    commit_split_ledger(m, &root);
    root
}

/// A lake root without a `corporate_actions` dataset is no ledger: the day
/// grades, plans and admits exactly as with no lake root — the leader's
/// whole `SCENARIO` document bit for bit.
#[test]
fn an_empty_ledger_grades_the_day_bit_for_bit() {
    let lake = Temp::new();
    let (_, without, admitted_without, _) = the_day(Variant::default());
    let (_, with, admitted_with, rig) = the_day(Variant {
        lake: Some(canonical_lake(KR, &lake.0, false)),
        member: MemberHistory::Plain,
        ..Variant::default()
    });
    assert_eq!(rig.runner().price_basis().rows(MarketId::Kr), 0);
    assert!(
        rig.runner()
            .price_basis()
            .bars_read(MarketId::Kr)
            .is_empty()
    );
    assert_eq!(
        serde_json::to_vec(&with).expect("bytes"),
        serde_json::to_vec(&without).expect("bytes")
    );
    assert_eq!(admitted_with, admitted_without);
    assert!(
        admitted_with
            .iter()
            .any(|intent| intent.starts_with("starter:"))
    );
}

/// Member 7 split 2:1 ten sessions before the breakout day (module doc).
/// With the split's row in the runner's lake its lane is one back-adjusted
/// series — the leader's grade is the grade of the day without a split, field
/// for field; without the row the break cuts member 7 out of the sector
/// window. A probe reads again only the `D1` month a new generation moved.
#[test]
fn a_split_member_with_its_factor_in_the_lake_reads_as_one_series() {
    let lake = Temp::new();
    let (_, unsplit, _, _) = the_day(Variant {
        lake: None,
        member: MemberHistory::Doubled,
        ..Variant::default()
    });
    let (_, cut, _, _) = the_day(Variant {
        lake: None,
        member: MemberHistory::Split,
        ..Variant::default()
    });
    let root = canonical_lake(KR, &lake.0, true);
    let (_, joined, _, mut rig) = the_day(Variant {
        lake: Some(root.clone()),
        member: MemberHistory::Split,
        ..Variant::default()
    });

    let grade = |doc: &Value| doc["candidate_grade"].clone();
    // The basis the runner read: the row, and the member's months.
    let basis = rig.runner().price_basis();
    assert_eq!(basis.rows(MarketId::Kr), 1);
    let months = basis.bars_read(MarketId::Kr);
    assert!(
        months
            .iter()
            .any(|(partition, _)| *partition == d1_partition(date(BREAKOUT_DAY))),
        "{months:?}"
    );
    // One series: the leader's grade is the unsplit day's.
    assert_eq!(
        grade(&joined),
        grade(&unsplit),
        "joined {:#}\nunsplit {:#}",
        grade(&joined),
        grade(&unsplit)
    );
    assert_eq!(grade(&unsplit)["screen"]["sector"]["members"], MEMBERS);
    // No factor: member 7's window holds the break and leaves the sector map.
    assert_ne!(grade(&cut), grade(&unsplit));
    assert_eq!(grade(&cut)["screen"]["sector"]["members"], MEMBERS - 1);

    // The probe reads again only what moved: nothing, then the one month a
    // new generation was committed to.
    let (open, _) = session(KR, date(NEXT_DAY));
    let reads = rig.runner().price_basis().partition_reads();
    rig.tick(open + HOUR + 3 * MINUTE);
    assert_eq!(rig.runner().price_basis().partition_reads(), reads);
    let month = d1_partition(date(BREAKOUT_DAY));
    let rows = member_partitions(KR, MemberHistory::Split)
        .remove(&month)
        .expect("the month");
    let mut writer =
        stock_stream::pipeline::LakeWriter::without_row_ingest_clock(root, "grade-starter");
    writer
        .commit(&stock_stream::pipeline::CommitUnit {
            partition: month.clone(),
            rows,
            source_revisions: Vec::new(),
        })
        .expect("a second generation");
    rig.tick(open + HOUR + 5 * MINUTE);
    assert_eq!(rig.runner().price_basis().partition_reads(), reads + 1);
    let generation = rig
        .runner()
        .price_basis()
        .bars_read(MarketId::Kr)
        .into_iter()
        .find(|(partition, _)| *partition == month)
        .map(|(_, generation)| generation);
    assert_eq!(generation, Some(2));
}

/// DAT-13c's receipt-day horizon in the runner's basis (module doc): member 7's
/// months before the split are a provider's history fetched on the ex-date —
/// already on the new basis — so its lane is one series and the leader's
/// grade is the unsplit day's; the same history taken as received each
/// session (adjusted only through its last bar) is raw before the split, the
/// factor applies to it and member 7 leaves the sector map. A probe that reads
/// again only the split's month keeps the imported months' receipt days: the
/// lane stays one series.
#[test]
fn an_imported_history_fetched_on_the_ex_day_is_on_the_new_basis() {
    let grade = |doc: &Value| doc["candidate_grade"].clone();
    let (_, unsplit, _, _) = the_day(Variant {
        lake: None,
        member: MemberHistory::Doubled,
        ..Variant::default()
    });
    let daily = Temp::new();
    let (_, as_of_each_day, _, _) = the_day(Variant {
        lake: Some(imported_lake(KR, &daily.0, false)),
        member: MemberHistory::Imported,
        ..Variant::default()
    });
    assert_eq!(
        grade(&as_of_each_day)["screen"]["sector"]["members"],
        MEMBERS - 1
    );
    let lake = Temp::new();
    let root = imported_lake(KR, &lake.0, true);
    let (_, joined, _, mut rig) = the_day(Variant {
        lake: Some(root.clone()),
        member: MemberHistory::Imported,
        ..Variant::default()
    });
    assert_eq!(
        grade(&joined),
        grade(&unsplit),
        "joined {:#}\nunsplit {:#}",
        grade(&joined),
        grade(&unsplit)
    );
    assert_eq!(grade(&joined)["screen"]["sector"]["members"], MEMBERS);

    // Member 7's lane on the basis the runner holds.
    let calendar = calendar(KR);
    let lane: Vec<stock_data::bar::Bar> = days(KR)
        .into_iter()
        .zip(split_member_rows(MemberHistory::Imported))
        .map(|((_, open_ns, _), [open, high, low, close, volume])| {
            let p = |raw: i64| Price::new(raw * KR.mult, KR.scale).expect("price");
            stock_data::bar::Bar::new(open_ns, p(open), p(high), p(low), p(close), volume)
                .expect("bar")
        })
        .collect();
    let (open, _) = session(KR, date(NEXT_DAY));
    let series = |rig: &Rig, at: i64| {
        rig.runner().price_basis().series(
            MarketId::Kr,
            &KR.instrument(SPLIT_MEMBER),
            &lane,
            Some(calendar.as_ref() as &dyn MarketCalendar),
            at,
        )
    };
    let before = series(&rig, open + HOUR + 4 * MINUTE);
    assert_eq!(before.segments.len(), 1, "{:?}", before.segments);
    assert_eq!(before.last_segment().len(), lane.len());

    // A new generation of the split's month (the prints only): the probe
    // reads that month again and keeps the imported ones as read.
    let reads = rig.runner().price_basis().partition_reads();
    let month = d1_partition(days(KR)[SPLIT_SESSION].0);
    let rows = member_partitions(KR, MemberHistory::Imported)
        .remove(&month)
        .expect("the month");
    let mut writer =
        stock_stream::pipeline::LakeWriter::without_row_ingest_clock(root, "grade-starter");
    writer
        .commit(&stock_stream::pipeline::CommitUnit {
            partition: month.clone(),
            rows,
            source_revisions: Vec::new(),
        })
        .expect("a second generation");
    rig.tick(open + HOUR + 5 * MINUTE);
    assert_eq!(rig.runner().price_basis().partition_reads(), reads + 1);
    assert!(
        rig.runner()
            .price_basis()
            .bars_read(MarketId::Kr)
            .contains(&(month, 2))
    );
    let after = series(&rig, open + HOUR + 6 * MINUTE);
    assert_eq!(after.segments.len(), 1, "{:?}", after.segments);
    assert_eq!(after.bars, before.bars);
}

// ── capital actions on the starter lot (LIVE-12) ────────────────────────────

/// The day after the breakout's next day: the ex session of the fixture's split.
fn ex_day() -> NaiveDate {
    let next = date(NEXT_DAY);
    let mut day = next.succ_opt().expect("a day");
    while !kr_open_days().contains(&day) {
        day = day.succ_opt().expect("a day");
    }
    day
}

/// One tick's add blocks: account -> instrument -> why (`TickReport::add_blocks`).
type AddBlocks = BTreeMap<String, BTreeMap<String, String>>;

/// The starter taken and filled on the next day, then the runner restarted the
/// evening after with the ex session's prints: a pullback that comes within the
/// arming band of the first planned leg — on the new basis when `split` (a 2:1 split
/// of the leader ex the following session, public that evening). Returns what the
/// ex session's ticks admitted and the gates' add blocks they reported.
fn ladder_ex_session(split: bool) -> (Vec<String>, Vec<AddBlocks>) {
    let m = KR;
    let (_, _, admitted, mut rig) = the_day(Variant::default());
    let starter = admitted
        .iter()
        .find(|intent| intent.starts_with("starter:"))
        .cloned()
        .expect("the starter is admitted");
    let (open, close) = session(m, date(NEXT_DAY));
    rig.pump(open + HOUR + 33 * NS);
    rig.drive(
        &starter,
        &mut world::ScriptAdapter::filling_at("F-STARTER", 9_960, 10),
        open + HOUR + 34 * NS,
    );
    rig.tick(open + HOUR + 35 * NS);
    let lot = rig
        .runner()
        .manage()
        .lots()
        .find(|lot| lot.state().instrument_id().as_str() == m.leader())
        .expect("the starter lot");
    let held = lot.state().qty().raw();
    let leg = lot
        .state()
        .ladder()
        .rungs()
        .iter()
        .find(|rung| {
            rung.kind() == stock_position::RungKind::Ladder
                && rung.status() == stock_position::RungStatus::Planned
        })
        .map(|rung| rung.trigger_price().raw())
        .expect("a planned leg");
    let factor = if split { 2 } else { 1 };
    let level = leg / factor;
    // Inside the band above the leg (100 bp), never through it.
    let arm = level + (level / 200).max(1);
    let ex = ex_day();
    let (ex_open, _) = session(m, ex);
    let mut prints = Vec::new();
    for (offset, price) in [(5 * MINUTE, arm + (level / 50).max(2)), (6 * MINUTE, arm)] {
        let at = ex_open + offset;
        let mut print = intraday(m, "s1", at, [price, price, price, price, 1_000]);
        print.occurred_at_ns = at;
        print.available_at_ns = at;
        print.ingested_at_ns = at + NS / 2;
        prints.push(print);
    }
    rig.variant.extra_tape = prints;
    // The DART list complete through the next day: the A11 gate's input for the ex
    // session's adds (the breakout day's covers only the next morning).
    acc_inputs_through(m, &rig.dir.0.join("acc_inputs"), NEXT_DAY);
    // A clear designation observed the ex session's morning: the A16 gate's input.
    let canonical = rig.dir.0.join("canonical-inputs");
    let ids = kr_status::list_tickers(&canonical, &[m.leader().as_str()], close);
    kr_status::observe(
        &canonical.join("features"),
        &[(ids[&m.leader()].as_str(), kr_status::CLEAR.map(Some))],
        local(m, ex, 7, 40),
    );
    if split {
        commit_leader_split(&canonical, &ids[&m.leader()], ex, close + HOUR);
    }
    rig.runner = None;
    // The broker's matched answer of the evening before, valid through the ex
    // session's first hour: the instrument's truth is fresh for an add, and — observed
    // before the ex-date — it confirms no capital action.
    rig.reconcile_held(held, close + 4 * HOUR, ex_open + HOUR);
    // After the snapshot's production (its session's close + 4 h): found, admissible.
    rig.boot(close + 5 * HOUR);
    rig.tick(close + 5 * HOUR + NS);
    let mut admitted = Vec::new();
    let mut blocks = Vec::new();
    let before_open = local(m, ex, 8, 0);
    let report = rig.tick(before_open);
    blocks.push(report.add_blocks.clone());
    // The ex session's own answer, the same holding restated at 09:04: FIX-1021 A1 admits an add on truth under five minutes old at its decision,
    // so the evening's answer no longer carries the 09:05 add. Both arms get it alike.
    let renewed = ex_open + 4 * MINUTE;
    rig.reconcile_held(held, renewed, ex_open + HOUR);
    rig.pump(renewed + NS);
    for at in [ex_open + 5 * MINUTE + NS, ex_open + 6 * MINUTE + NS] {
        let report = rig.tick(at);
        if let Some(receipt) = &report.receipt {
            admitted.extend(receipt.admitted.iter().cloned());
        }
        blocks.push(report.add_blocks.clone());
    }
    (admitted, blocks)
}

/// Commits a `kis_ksd` 2:1 split row of the master id `id` ex `ex`, public and
/// received at `known_ns`, into the canonical lake at `root`.
fn commit_leader_split(root: &Path, id: &str, ex: NaiveDate, known_ns: i64) {
    use stock_domain::canonical::{CorporateActionRow, corporate_actions_batch};
    use stock_lake::commit::{CommitRequest, commit_partition};
    let ex_days = i32::try_from((ex - date("1970-01-01")).num_days()).expect("date");
    let row = CorporateActionRow {
        action_row_id: "kis_ksd:grade-starter:split:r0",
        action_id: "kis_ksd:grade-starter:split",
        record_kind: "RAW_EVENT",
        instrument_id: id,
        action_kind: "SPLIT",
        ex_date: Some(ex_days),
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
        source_id: "kis_ksd",
        source_revision: "kis_ksd:grade-starter:0",
        revision: 0,
        supersedes: None,
        quality: "HEALTHY",
    };
    use chrono::Datelike;
    commit_partition(&CommitRequest {
        root,
        dataset: "corporate_actions",
        partition: &format!("market=KR/period={}", ex.year()),
        batches: &[corporate_actions_batch(&[row]).expect("batch")],
        schema_version: stock_lake::schema::CORPORATE_ACTIONS_V1,
        key_columns: &["action_row_id"],
        expected_prev: 0,
        writer_id: "grade-starter",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("corporate actions committed");
}

/// LIVE-12 on the runner (lead 2026-10-11): a pullback into the first leg's arming
/// band sends the ladder add on a lot no capital action reached; the same pullback
/// on the new basis, while a split of the lot is provisional, sends none — the
/// runner's gates hold the leader's adds (`CORPORATE_ACTION_UNRESOLVED`).
#[test]
fn a_provisional_split_holds_the_starters_ladder_add_on_the_runner() {
    let (control, _) = ladder_ex_session(false);
    assert!(
        control.iter().any(|intent| !intent.starts_with("starter:")),
        "the control sends the leg: {control:?}"
    );
    let (split, blocks) = ladder_ex_session(true);
    assert!(split.is_empty(), "no add goes out: {split:?}");
    let leader = KR.leader();
    for tick in &blocks {
        assert!(
            tick.values().any(|blocks| blocks
                .get(&leader)
                .is_some_and(|why| why.contains("CORPORATE_ACTION_UNRESOLVED"))),
            "{tick:?}"
        );
    }
}

// ── US-LIVE-1 (LIVE-3; the KR-LIVE-1 runner tests' mirror) ─────────────────

/// The owner's US Toss account (정민님 2026-10-25, "입금액 비율로 자동").
const US_LIVE: &str = "US-LIVE-1";

/// An account's ON as a test states it: the runtime's ON source.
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
                approved_at_ns: 0,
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

/// The Toss venue's US cash answer as `TossLiveVenue::cash_observation` states it: `orderable`
/// buying power and a balance whose broker evaluation is `total` (no deposit, no reads, no
/// holding rows), observed at `at`, valid a minute; raw at the US money scale.
fn us_live_cash(
    orderable: i64,
    total: i64,
    at: i64,
) -> stock_host::execution::BrokerCashObservation {
    stock_host::execution::BrokerCashObservation {
        account_id: US_LIVE.to_owned(),
        market: MarketId::Us,
        venue: "TOSS".to_owned(),
        orderable_cash: Some(Money::new(orderable, US.scale).unwrap()),
        deposit: None,
        as_of_ns: Some(at),
        observed_at_ns: at,
        valid_until_ns: at + MINUTE,
        source_tr: "GET /api/v1/buying-power".to_owned(),
        quality: Quality::Healthy,
        daily_new_risk_sent: None,
        reason: None,
        balance: Some(stock_host::execution::BrokerBalanceFacts {
            source_tr: "GET /api/v1/holdings".to_owned(),
            as_of_ns: at,
            held_instruments: Some(0),
            total_eval: Some(Money::new(total, US.scale).unwrap()),
            fees_today: None,
            buy_amount_today: None,
            sell_amount_today: None,
            unfilled_buy_amount: None,
            unsettled_proceeds: None,
            account_totals: std::collections::BTreeMap::new(),
            holdings: Vec::new(),
            active_after: Vec::new(),
            orders_read: None,
        }),
        reads: None,
    }
}

/// The US day with [`US_LIVE`] at its deployed shape — ON, 30 % per order and 100 % a day of the
/// broker evaluation (`CapRule::Ratio`), its ledger opened at 0 — and the Toss answer `cash`
/// stated before the starter's ticks. Returns what the ticks admitted, their reports and the rig.
fn us_live_day(
    cash: impl Fn(i64) -> stock_host::execution::BrokerCashObservation,
) -> (Vec<String>, Vec<TickReport>, Rig) {
    use stock_host::composition::runner::RunnerLiveAccount;
    use stock_host::execution::live_caps::CapRule;
    let m = US;
    let mut rig = Rig::new(m);
    let key = AccountKey::new(US_LIVE, MarketId::Us).expect("the live account");
    let opened = local(m, date(BREAKOUT_DAY), 19, 10);
    rig.runtime
        .as_mut()
        .expect("runtime")
        .initialize_execution_account(&key, Money::new(0, m.scale).unwrap(), time(opened))
        .expect("the live ledger opens at the declared opening cash 0");
    let boot = local(m, date(BREAKOUT_DAY), 19, 30);
    rig.boot(boot);
    {
        let runtime = rig.runtime.as_mut().expect("runtime");
        let runner = rig.runner.as_mut().expect("runner");
        runner
            .admit_live(
                runtime,
                RunnerLiveAccount {
                    key,
                    fees: m.fees(),
                    order_notional_cap: CapRule::Ratio(300_000),
                    daily_new_risk_cap: CapRule::Ratio(1_000_000),
                    venue: stock_execution::BrokerVenue::Toss,
                },
                time(boot),
            )
            .expect("the live account is admitted");
        runtime.declare_live_accounts([US_LIVE.to_owned()]);
        runtime.declare_live_on([(
            US_LIVE.to_owned(),
            stock_host::live_on::LiveDeclared {
                venue: "TOSS".to_owned(),
                declaration_sha256: "0".repeat(64),
                cash_validity_ns: MINUTE,
                market: stock_domain::market::MarketId::Us,
            },
        )]);
        runtime.read_live_approvals_from(std::sync::Arc::new(ScriptedOn(true)));
    }
    rig.tick(local(m, date(BREAKOUT_DAY), 20, 0));
    rig.leader_candidate().expect("the leader is discovered");
    let (open, _) = session(m, date(NEXT_DAY));
    let before = open + HOUR + 10 * NS;
    rig.reconcile(before);
    let observation = cash(before);
    {
        let execd = rig.execd.as_mut().expect("execd");
        assert!(
            execd
                .publish_broker_cash(observation, time(before))
                .expect("published")
        );
    }
    rig.pump(before);
    let mut admitted = Vec::new();
    let mut reports = Vec::new();
    for at in [
        open + HOUR + 30 * NS,
        open + HOUR + 31 * NS,
        open + HOUR + 32 * NS,
    ] {
        let report = rig.tick(at);
        if let Some(receipt) = &report.receipt {
            admitted.extend(receipt.admitted.iter().cloned());
        }
        reports.push(report);
    }
    rig.pump(open + HOUR + 33 * NS);
    (admitted, reports, rig)
}

/// [`US_LIVE`]'s orders execd holds, `(qty_raw, limit_price_raw)`.
fn us_live_orders(rig: &Rig) -> Vec<(i64, i64)> {
    let db = rusqlite::Connection::open(rig.dir.0.join("execution.sqlite")).expect("db");
    let mut stmt = db
        .prepare(
            "SELECT qty_raw, limit_price_raw FROM orders WHERE account_id = ?1 ORDER BY intent_id",
        )
        .unwrap();
    stmt.query_map([US_LIVE], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// US-LIVE-1 at the deployed shape plans the US leader's starter beside the Shadow account's,
/// from the fresh Toss evaluation: once, on its own ledger, suffixed with its account, its new
/// risk ready, and its order's notional within 30 % of the evaluation (`live_caps::cap_raw` over
/// `view.broker_equity`) — the KR-LIVE-1 runner test (`runner.rs`
/// `a_share_capped_live_account_plans_the_trigger_within_its_share_of_the_evaluation`) on US.
#[test]
fn us_live_1_plans_the_starter_within_its_share_of_the_evaluation() {
    let evaluation = US.opening;
    let (admitted, reports, rig) = us_live_day(|at| us_live_cash(evaluation, evaluation, at));
    let live: Vec<&String> = admitted
        .iter()
        .filter(|intent| intent.starts_with("starter:") && intent.ends_with(&format!("#{US_LIVE}")))
        .collect();
    assert_eq!(live.len(), 1, "{admitted:?}\n{reports:?}");
    assert!(
        admitted
            .iter()
            .any(|intent| intent.starts_with("starter:") && !intent.contains('#')),
        "the Shadow account's starter too: {admitted:?}"
    );
    for report in &reports {
        assert!(
            !report.account_not_ready.contains_key(US_LIVE),
            "{report:?}"
        );
    }
    let orders = us_live_orders(&rig);
    let [(qty, limit)] = orders[..] else {
        panic!("one live order: {orders:?}");
    };
    assert!(qty >= 1 && limit > 0, "{qty} @ {limit}");
    let per_order = i128::from(evaluation) * 3 / 10;
    assert!(
        i128::from(qty) * i128::from(limit) <= per_order,
        "{qty} x {limit} is within 30 % of the evaluation ({per_order})"
    );
}

/// The owner's US account on 2026-10-25 (USD 2.30, the hand-bought ATOM outside the system): ON
/// with a fresh answer of no buying power buys nothing — its new risk is ready (no refusal of
/// the account), the starter's live request is refused by the planner's capital gate
/// (`CAPITAL_DENY`, never an error) and no order reaches execd.
#[test]
fn us_live_1_with_no_cash_plans_no_buy_and_says_why() {
    let (admitted, reports, rig) = us_live_day(|at| us_live_cash(0, 0, at));
    assert!(
        !admitted
            .iter()
            .any(|intent| intent.ends_with(&format!("#{US_LIVE}"))),
        "{admitted:?}"
    );
    for report in &reports {
        assert!(
            !report.account_not_ready.contains_key(US_LIVE),
            "cash 0 is not a broken read: {report:?}"
        );
    }
    let said: Vec<String> = reports
        .iter()
        .flat_map(|report| {
            report
                .account_notes
                .iter()
                .filter(|note| note.account_id == US_LIVE)
                .map(|note| format!("{} {}", note.code, note.detail))
                .chain(
                    report
                        .skipped
                        .iter()
                        .filter(|skip| skip.detail.contains(US_LIVE))
                        .map(|skip| format!("{} {}", skip.code, skip.detail)),
                )
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        said.iter().any(|why| why.contains("CAPITAL_DENY")),
        "{said:?}\n{reports:?}"
    );
    assert!(us_live_orders(&rig).is_empty());
}

/// F25 M3 follow-up: KR-LIVE-1 and US-LIVE-1 trade one Toss account, so the day's 100 % is one
/// tally. The venue states it with the cash (`daily_new_risk_sent`): with nine tenths of the
/// day already sent by the KR account, the US starter is planned within the tenth left; with
/// all of it sent, the planner plans no US buy rather than burn one on the venue's
/// `VENUE_DAILY_NEW_RISK_CAP`.
#[test]
fn us_live_1_plans_within_the_daily_room_the_kr_account_left_of_the_shared_tally() {
    let evaluation = US.opening;
    let tenth = evaluation / 10;
    let (_, reports, rig) = us_live_day(|at| {
        let mut cash = us_live_cash(evaluation, evaluation, at);
        cash.daily_new_risk_sent = Some(Money::new(evaluation - tenth, US.scale).unwrap());
        cash
    });
    for report in &reports {
        assert!(
            !report.account_not_ready.contains_key(US_LIVE),
            "{report:?}"
        );
    }
    let orders = us_live_orders(&rig);
    let [(qty, limit)] = orders[..] else {
        panic!("one live order within the room: {orders:?}");
    };
    assert!(
        i128::from(qty) * i128::from(limit) <= i128::from(tenth),
        "{qty} x {limit} fits the {tenth} the shared day leaves"
    );

    let (admitted, _, rig) = us_live_day(|at| {
        let mut cash = us_live_cash(evaluation, evaluation, at);
        cash.daily_new_risk_sent = Some(Money::new(evaluation, US.scale).unwrap());
        cash
    });
    assert!(
        !admitted
            .iter()
            .any(|intent| intent.ends_with(&format!("#{US_LIVE}"))),
        "the shared day is spent: {admitted:?}"
    );
    assert!(us_live_orders(&rig).is_empty());
}
