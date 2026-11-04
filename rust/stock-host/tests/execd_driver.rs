//! Execd driver goldens (Shadow runner wave 3, R2): the lake-fed Shadow venue
//! driven through the public `HostService` seam, one bounded tick at a time.
//!
//! The market is a real lake written by the streaming process's own writer
//! (`stock_stream::pipeline::LakeWriter`) and read back through the committed
//! generation; the two services are real `HostService`s over one directory, with
//! frames moved between them as the transport would move them. Every behaviour
//! is pinned at its success boundary and at the very next failure boundary.
//!
//! The session day is 2026-09-15 (KST), 09:00:00 is the regular open, and a bar
//! of second `s` becomes knowable `KNOWABLE_AFTER_NS` after its second starts,
//! as the pipeline stamps a bar it closed itself.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use chrono::{Datelike, NaiveDate, Weekday};
use rusqlite::Connection;
use stock_data::calendar::{MarketCalendar, SessionState, TradingDaySet};
use stock_data::cost::{KrCostModel, UsCostModel};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, bars_partition, bars_partition_bucketed};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::sqlite::LeasePolicy;
use stock_domain::time::OrderingKey;
use stock_execution::{
    AccountKey, Arm, ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS, FeeSchedule, IntentId, LotId, ModelVersions,
    Ppm, QuoteSnapshot, REALISTIC_FILL_RULE_ID, SessionPhase, StaleThresholds, StrategyId,
    StrategyIntent, StressProfile, TimeInForce, TradeOrigin, WARN_TIER_NS,
};
use stock_host::clock_sync::{ClockSyncPolicy, ClockSyncVerdict};
use stock_host::composition::quotes::LakeQuotes;
use stock_host::execution::driver::{
    DriverReport, EXECD_OUTSTANDING_FRAMES, ExecdDriver, MAX_DRIVES_PER_TICK,
    MAX_RECONCILES_PER_TICK, OUTBOX_BUDGET, RECONCILE_INTERVAL_NS, RECONCILE_PRE_OPEN_NS,
    RECONCILE_VALIDITY_NS, ReconcileTier, ShadowAccountConfig, reconcile_frames,
};
use stock_host::execution::market_feed::{
    HINT_SESSIONS, ImpactHint, ImpactHints, LakeDailyHints, NoImpactHints, POINT_OFFSETS_NS,
    ShadowMarketFeed, bar_path, bar_points, phase_of,
};
use stock_host::execution::{
    ArmResults, CancelRequest, CrashPoint, ExecutionPlan, KrOrderRouting, ObservationScope,
    ReconcileObservation, ShadowExecutionAdapter, ShadowVenue, TickCommit, UsOrderRouting,
};
use stock_host::service::{HostService, Time};
use stock_position::{Purpose, Side};
use stock_provider::quote::QuoteQualityKind;
use stock_runtime::event::EventId;
use stock_runtime::lifecycle::ServiceKind as K;
use stock_runtime::tape::{DecisionStep, StepItem, StepKind};
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter, SOURCE_ID};
use stock_stream::quotes::{QuoteCommitUnit, QuoteRow, QuoteWriter, quotes_partition};

// ── fixtures ────────────────────────────────────────────────────────────────

const SECOND: i64 = 1_000_000_000;
const ACCOUNT: &str = "KR-ACCT-1";
const INSTRUMENT: &str = "KR:005930";
const OTHER: &str = "KR:000660";
const OPENING: i64 = 100_000_000;
/// A price on the KRX grid (100-won tick between 50,000 and 200,000).
const PRICE: i64 = 70_000;
const SHARES: i64 = 10;
const FEE_BUDGET: i64 = 1_000;
/// When a bar becomes knowable, counted from the start of its second: the
/// second has ended and the pipeline has closed it.
const KNOWABLE_AFTER_NS: i64 = 1_200_000_000;

/// The session day every golden trades on (a Tuesday).
fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 9, 15).unwrap()
}

/// 09:00:00 KST of `day()` in unix nanoseconds (00:00:00 UTC).
fn open_ns() -> i64 {
    day()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
}

/// 15:30:00 KST of `day()` — the KR session completes.
fn close_ns() -> i64 {
    open_ns() + (6 * 3_600 + 30 * 60) * SECOND
}

/// Second `s` of the session.
fn sec(s: i64) -> i64 {
    open_ns() + s * SECOND
}

fn instrument() -> InstrumentId {
    InstrumentId::new(INSTRUMENT).unwrap()
}

fn other() -> InstrumentId {
    InstrumentId::new(OTHER).unwrap()
}

fn kr() -> AccountKey {
    AccountKey::new(ACCOUNT, MarketId::Kr).unwrap()
}

fn money(raw: i64) -> Money {
    Money::new(raw, 0).unwrap()
}

fn qty(raw: i64) -> Qty {
    Qty::new(raw, 0).unwrap()
}

fn price(raw: i64) -> Price {
    Price::new(raw, 0).unwrap()
}

fn ordering(seq: u64) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 0,
        source_seq: seq,
        stable_id: format!("evt-{seq:04}"),
    }
}

fn pin(strategy: &str) -> PositionPin {
    PositionPin::new(
        format!("pkg-{strategy}"),
        "b".repeat(64),
        "1.0.0".to_string(),
        format!("scn-{strategy}"),
        3,
        "pm.v1".to_string(),
        format!("dec-{strategy}"),
        strategy.to_string(),
    )
    .unwrap()
}

/// The KR session table over every weekday of June–September 2026.
fn calendar() -> Arc<dyn MarketCalendar + Send + Sync> {
    let start = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
    let end = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();
    let open_days: BTreeSet<NaiveDate> = start
        .iter_days()
        .take_while(|date| *date <= end)
        .filter(|date| !matches!(date.weekday(), Weekday::Sat | Weekday::Sun))
        .collect();
    Arc::new(TradingDaySet::kr(open_days, (start, end), "execd-driver-golden").unwrap())
}

// ── the lake ────────────────────────────────────────────────────────────────

/// The S1 partition `instrument`'s bars of `day()` are committed to.
fn s1_partition(instrument: &str) -> String {
    let domain = bars_partition_bucketed(
        MarketId::Kr,
        Timeframe::S1,
        &day().to_string(),
        instrument,
        INTRADAY_DEFAULT_BUCKETS,
    )
    .unwrap();
    stock_lake::layout::from_domain_partition("bars", &domain).unwrap()
}

/// One traded second: `(open, high, low, close)`, `volume`, knowable
/// `KNOWABLE_AFTER_NS` into its second.
fn bar(instrument: &str, second: i64, ohlc: (i64, i64, i64, i64), volume: i64) -> BarRow {
    let (open, high, low, close) = ohlc;
    BarRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns: sec(second),
        open,
        high,
        low,
        close,
        price_scale: 0,
        volume,
        turnover: None,
        pit_available_at_ns: sec(second) + KNOWABLE_AFTER_NS,
        quality: "HEALTHY".to_string(),
        source_id: SOURCE_ID.to_string(),
        revision: 0,
        ingested_at_ns: Some(sec(second) + KNOWABLE_AFTER_NS),
    }
}

/// A flat second at `PRICE`.
fn flat(instrument: &str, second: i64) -> BarRow {
    bar(instrument, second, (PRICE, PRICE, PRICE, PRICE), 400)
}

/// Commits `rows` to `partition` under `lake`.
fn commit_rows(lake: &Path, partition: &str, rows: Vec<BarRow>) {
    LakeWriter::new(lake, "execd-driver-golden")
        .commit(&CommitUnit {
            partition: partition.to_string(),
            rows,
            source_revisions: Vec::new(),
        })
        .unwrap();
}

/// One `D1` session of `instrument`: labelled at its 09:00 open, knowable at
/// 16:00 of its own date.
fn daily(instrument: &str, date: NaiveDate, close: i64, volume: i64) -> BarRow {
    let label = date
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap();
    let mut row = bar(instrument, 0, (close, close, close, close), volume);
    row.ts_ns = label;
    row.pit_available_at_ns = label + 7 * 3_600 * SECOND;
    row.ingested_at_ns = Some(row.pit_available_at_ns);
    row
}

/// Commits `rows` of `D1` sessions, one generation per month partition.
fn commit_daily(lake: &Path, rows: Vec<BarRow>) {
    let mut months: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
    for row in rows {
        let date = chrono::DateTime::from_timestamp_nanos(row.ts_ns)
            .date_naive()
            .to_string();
        let domain = bars_partition(MarketId::Kr, Timeframe::D1, &date).unwrap();
        let partition = stock_lake::layout::from_domain_partition("bars", &domain).unwrap();
        months.entry(partition).or_default().push(row);
    }
    for (partition, rows) in months {
        commit_rows(lake, &partition, rows);
    }
}

/// The `count` weekdays before `day()`, oldest first.
fn sessions_before(count: usize) -> Vec<NaiveDate> {
    let mut dates = Vec::new();
    let mut date = day();
    while dates.len() < count {
        date = date.pred_opt().unwrap();
        if !matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
            dates.push(date);
        }
    }
    dates.reverse();
    dates
}

/// `count` sessions of `instrument` before `day()`: closes wander around
/// `PRICE`, volumes climb, so every window has its own mean and σ.
fn history(instrument: &str, count: usize) -> Vec<BarRow> {
    sessions_before(count)
        .into_iter()
        .enumerate()
        .map(|(index, date)| {
            let index = i64::try_from(index).unwrap();
            let close =
                PRICE + [0, 700, -400, 1_100, -900, 300][usize::try_from(index % 6).unwrap()];
            daily(instrument, date, close, 1_000_000 + 10_000 * index)
        })
        .collect()
}

/// The hint the formula states for `window` (oldest first, 21 rows), computed
/// here independently of the feed: floor of the mean of the last 20 volumes,
/// and the ceiling of the sample σ of the 20 log returns in ppm.
fn expected_hint(window: &[BarRow]) -> ImpactHint {
    assert_eq!(window.len(), HINT_SESSIONS + 1);
    let volume: i64 = window[1..].iter().map(|row| row.volume).sum::<i64>() / 20;
    let returns: Vec<f64> = window
        .windows(2)
        .map(|pair| (pair[1].close as f64 / pair[0].close as f64).ln())
        .collect();
    let mean = returns.iter().sum::<f64>() / returns.len() as f64;
    let variance =
        returns.iter().map(|r| (r - mean) * (r - mean)).sum::<f64>() / (returns.len() - 1) as f64;
    ImpactHint {
        volume: qty(volume),
        volatility: Ppm::new((variance.sqrt() * 1_000_000.0).ceil() as i64).unwrap(),
    }
}

// ── the venue ───────────────────────────────────────────────────────────────

/// The KR Shadow venue of a session ending at `end_ns` — the day's close, or a market's next
/// session's (OVERHAUL-1103 R3).
fn venue_ending(end_ns: i64) -> ShadowVenue {
    let fees = KrCostModel::default_2026().unwrap();
    let versions = ModelVersions::new(REALISTIC_FILL_RULE_ID, fees.version().as_str()).unwrap();
    ShadowVenue::new(
        FeeSchedule::Kr(fees),
        StressProfile::new(
            Ppm::new(2_000_000).unwrap(),
            Ppm::new(2_000_000).unwrap(),
            Ppm::new(2_000_000).unwrap(),
            Ppm::new(1_000).unwrap(),
        )
        .unwrap(),
        versions,
        StaleThresholds::new(
            WARN_TIER_NS,
            ENTRY_BLOCK_TIER_NS,
            ESCALATE_TIER_NS,
            60 * SECOND,
        )
        .unwrap(),
        KrOrderRouting::new("SHADOW-BOOK", "01").unwrap(),
        0,
        0,
        end_ns,
        1,
    )
    .unwrap()
}

/// A venue that knows both tickers, and nothing of the market or the account.
fn shadow_venue() -> ShadowExecutionAdapter {
    shadow_venue_ending(close_ns())
}

/// [`shadow_venue`] for a session ending at `end_ns`.
fn shadow_venue_ending(end_ns: i64) -> ShadowExecutionAdapter {
    let mut venue = ShadowExecutionAdapter::new(venue_ending(end_ns));
    for (id, ticker) in [(INSTRUMENT, "005930"), (OTHER, "000660")] {
        venue
            .declare_symbol(
                &InstrumentId::new(id).unwrap(),
                VenueSymbol::new(MarketId::Kr, ticker, 0, None).unwrap(),
            )
            .unwrap();
    }
    venue
}

fn feed_over(lake: &Path, hints: Box<dyn ImpactHints + Send>) -> ShadowMarketFeed {
    ShadowMarketFeed::new(lake, MarketId::Kr, calendar(), hints).unwrap()
}

/// The one account the venue books, opened with the cash the runtime's capital
/// account opens with.
fn accounts() -> ShadowAccountConfig {
    ShadowAccountConfig::new()
        .with_account(ACCOUNT, money(OPENING))
        .unwrap()
}

/// The driver a Shadow execd runs: the lake-fed venue booking the account,
/// hints from the lake's `D1` partitions, the account's instrument watched.
fn driver(lake: &Path) -> ExecdDriver {
    let feed = feed_over(lake, Box::new(LakeDailyHints::new(lake, MarketId::Kr)));
    let mut driver = ExecdDriver::new(shadow_venue(), feed, &accounts()).unwrap();
    driver.watch(ACCOUNT, instrument());
    driver
}

// ── the two services ────────────────────────────────────────────────────────

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-host-execd-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, AtomicOrdering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("LEAK {:?}: {error}", self.0);
        }
    }
}

/// A lease long enough for a golden to move the clock by minutes in one step;
/// the lease itself is `service.rs`'s to test.
fn lease() -> LeasePolicy {
    LeasePolicy::new(12 * 3_600 * SECOND, 3_600 * SECOND, 5_000).unwrap()
}

fn clock_policy() -> ClockSyncPolicy {
    ClockSyncPolicy {
        servers: vec!["127.0.0.1:123".to_string()],
        timeout_ns: 1_000_000,
        max_rtt_ns: 1_000_000,
        skew_budget_ns: 1_000,
        max_age_ns: i64::MAX,
    }
}

/// The runtime and execd over one directory, and a lake beside them. Field
/// order is load-bearing: the hosts drop before `Temp` removes the directory.
struct Rig {
    runtime: Option<HostService>,
    execd: Option<HostService>,
    /// Unix instant of the last host call.
    unix_ns: i64,
    dir: Temp,
    lake: PathBuf,
    /// The three-arm result of each of execd's orders, as the driving process's venue priced
    /// it, taken after every tick: execution generation 10 stores none (FIX-1025 B7), so this
    /// is the record a golden compares — what the process held, not what a restart gets back.
    arms: BTreeMap<String, ArmResults>,
}

/// Where every rig's monotonic clock reads zero: a day before the session, so
/// it is positive at every instant a golden uses (the host only compares it).
fn mono_origin() -> i64 {
    open_ns() - 24 * 3_600 * SECOND
}

impl Rig {
    /// Both services opened at `start`, connected, the account initialized,
    /// and the runtime's clock synchronized. The lake is `lake` when given (a
    /// golden that compares two rigs over one market), else the rig's own.
    fn at(start: i64, lake: Option<&Path>) -> Rig {
        let dir = Temp::new();
        let lake = lake.map_or_else(|| dir.0.join("lake"), Path::to_path_buf);
        std::fs::create_dir_all(&lake).unwrap();
        let mut rig = Rig {
            runtime: None,
            execd: None,
            unix_ns: start,
            dir,
            lake,
            arms: BTreeMap::new(),
        };
        let now = rig.now();
        let mut runtime =
            HostService::open(&rig.dir.0, K::Runtime, "execd-golden", now, lease(), 8_000).unwrap();
        runtime.note_clock_sync(
            Ok(ClockSyncVerdict {
                source: "127.0.0.1:123".to_string(),
                offset_ns: 0,
                rtt_ns: 1,
                measured_mono_ns: now.monotonic_ns,
                measured_unix_ns: now.unix_ns,
            }),
            &clock_policy(),
            now,
        );
        rig.runtime = Some(runtime);
        rig.open_execd();
        let now = rig.step();
        rig.runtime()
            .initialize_execution_account(&kr(), money(OPENING), now)
            .unwrap();
        rig
    }

    /// A rig opened a minute before the open.
    fn new() -> Rig {
        Rig::at(open_ns() - 60 * SECOND, None)
    }

    fn open_execd(&mut self) {
        let now = self.step();
        self.execd = Some(
            HostService::open(&self.dir.0, K::Execd, "execd-golden", now, lease(), 8_000).unwrap(),
        );
        let now = self.step();
        let hello_runtime = self.runtime().begin_connection(now).unwrap();
        let hello_execd = self.execd().begin_connection(now).unwrap();
        self.runtime().receive_frame(hello_execd, now).unwrap();
        self.execd().receive_frame(hello_runtime, now).unwrap();
    }

    /// Drops execd and opens the same file again — a process restart.
    fn restart_execd(&mut self) {
        drop(self.execd.take());
        self.open_execd();
    }

    /// Drops both services, runs `between` over the closed directory, and
    /// opens the runtime and execd again — a restart of the whole stack.
    fn restart_stack(&mut self, between: impl FnOnce(&Path)) {
        drop(self.execd.take());
        drop(self.runtime.take());
        between(&self.dir.0);
        let now = self.step();
        let mut runtime =
            HostService::open(&self.dir.0, K::Runtime, "execd-golden", now, lease(), 8_000)
                .unwrap();
        runtime.note_clock_sync(
            Ok(ClockSyncVerdict {
                source: "127.0.0.1:123".to_string(),
                offset_ns: 0,
                rtt_ns: 1,
                measured_mono_ns: now.monotonic_ns,
                measured_unix_ns: now.unix_ns,
            }),
            &clock_policy(),
            now,
        );
        self.runtime = Some(runtime);
        self.open_execd();
    }

    fn now(&self) -> Time {
        Time {
            monotonic_ns: self.unix_ns - mono_origin(),
            unix_ns: self.unix_ns,
        }
    }

    /// One nanosecond on.
    fn step(&mut self) -> Time {
        self.unix_ns += 1;
        self.now()
    }

    /// Moves the clock to `unix_ns`, which must not be in the past.
    fn to(&mut self, unix_ns: i64) -> Time {
        assert!(unix_ns >= self.unix_ns, "the rig's clock never goes back");
        self.unix_ns = unix_ns;
        self.now()
    }

    fn runtime(&mut self) -> &mut HostService {
        self.runtime.as_mut().unwrap()
    }

    fn execd(&mut self) -> &mut HostService {
        self.execd.as_mut().unwrap()
    }

    /// Moves every committed frame both ways until both outboxes are empty.
    fn pump(&mut self) {
        for _ in 0..64 {
            let now = self.step();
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

    /// One driver tick at `unix_ns`, then every frame it produced delivered.
    fn tick(&mut self, driver: &mut ExecdDriver, unix_ns: i64) -> DriverReport {
        let now = self.to(unix_ns);
        let report = driver.tick(self.execd(), now).unwrap();
        self.pump();
        let orders: Vec<String> = {
            let db = self.db(K::Execd);
            let mut stmt = db.prepare("SELECT order_id FROM orders").unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        for order in orders {
            if let Some(arms) = driver.venue().arms(&order) {
                self.arms.insert(order, arms.clone());
            }
        }
        report
    }

    fn db(&self, kind: K) -> Connection {
        Connection::open(self.dir.0.join(if kind == K::Runtime {
            "runtime.sqlite"
        } else {
            "execution.sqlite"
        }))
        .unwrap()
    }

    fn account_revision(&self) -> u64 {
        self.db(K::Runtime)
            .query_row(
                "SELECT revision FROM execution_accounts WHERE account_id=?1",
                [ACCOUNT],
                |r| r.get::<_, i64>(0),
            )
            .map(|value| u64::try_from(value).unwrap())
            .unwrap()
    }

    /// `(cash, reserved)` of the account, as the runtime books it.
    fn capital(&self) -> (i64, i64) {
        self.db(K::Runtime)
            .query_row(
                "SELECT cash_raw,reserved_raw FROM execution_accounts WHERE account_id=?1",
                [ACCOUNT],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    }

    fn order_state(&self, intent: &str) -> String {
        self.db(K::Execd)
            .query_row(
                "SELECT state FROM orders WHERE order_id=?1",
                [intent],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// Broker truth for `(ACCOUNT, instrument)` on `kind`'s side, if any.
    fn truth(&self, kind: K, instrument: &str) -> Option<String> {
        self.db(kind)
            .query_row(
                "SELECT state FROM execution_truth WHERE account_id=?1 AND instrument_id=?2",
                [ACCOUNT, instrument],
                |r| r.get(0),
            )
            .ok()
    }

    /// Everything two equally driven rigs must agree on.
    fn books(&self) -> Vec<String> {
        let mut rows = Vec::new();
        let execd = self.db(K::Execd);
        let mut stmt = execd
            .prepare("SELECT order_id,state,filled_qty_raw FROM orders ORDER BY order_id")
            .unwrap();
        rows.extend(
            stmt.query_map([], |r| {
                Ok(format!(
                    "order {}|{}|{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?
                ))
            })
            .unwrap()
            .map(Result::unwrap),
        );
        rows.extend(self.arm_rows());
        // Execd's truth only: the runtime holds none of execd's answers since
        // FIX-1025 A11, so the witness of a tape, its arms and fills is the
        // execd side's.
        {
            let kind = K::Execd;
            let db = self.db(kind);
            let mut stmt = db
                .prepare(
                    "SELECT account_id,instrument_id,observation_id,state,observed_at_ns \
                     FROM execution_truth ORDER BY account_id,instrument_id",
                )
                .unwrap();
            rows.extend(
                stmt.query_map([], |r| {
                    Ok(format!(
                        "truth {kind:?} {}|{}|{}|{}|{}",
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?
                    ))
                })
                .unwrap()
                .map(Result::unwrap),
            );
        }
        rows.push(format!("capital {:?}", self.capital()));
        rows
    }

    /// Commits one runner tick carrying `plans` and `cancels`, then delivers its frames. No
    /// decision tape is kept (runtime generation 29): a plan is admitted by its intent and its
    /// idempotency key alone.
    fn commit(&mut self, plans: Vec<ExecutionPlan>, cancels: Vec<CancelRequest>) -> Vec<String> {
        let state = self.runtime().runner_state().unwrap();
        let tick = TickCommit {
            tick_seq: state.last_tick_seq + 1,
            issued_seq: state.issued_seq,
            plans,
            cancels,
            ..TickCommit::default()
        };
        let now = self.step();
        let receipt = self
            .runtime()
            .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
            .unwrap();
        self.pump();
        receipt.admitted
    }

    /// Commits LIMIT BUY entries of `SHARES` at `limit` on `instrument`.
    fn enter(&mut self, instrument: &InstrumentId, intents: &[&str], limit: i64) -> Vec<String> {
        let revision = self.account_revision();
        let plans = intents
            .iter()
            .map(|intent| entry(intent, instrument, limit, revision))
            .collect();
        self.commit(plans, Vec::new())
    }

    /// Broker truth stated by hand for an instrument no order has touched — how
    /// a golden makes new risk admissible on an instrument the driver does not
    /// watch yet.
    fn reconcile_empty(&mut self, instrument: &InstrumentId) {
        let now = self.step();
        self.execd()
            .reconcile_execution(
                ReconcileObservation {
                    observation_id: format!("by-hand:{}:{}", instrument.as_str(), now.unix_ns),
                    account_id: ACCOUNT.to_string(),
                    instrument_id: instrument.clone(),
                    observed_at_ns: now.unix_ns,
                    valid_until_ns: now.unix_ns + RECONCILE_VALIDITY_NS,
                    position_qty: Some(qty(0)),
                    orders: Vec::new(),
                    scope: ObservationScope::AllOrders,
                },
                now,
            )
            .unwrap();
        self.pump();
    }
}

fn decision(tag: &str) -> DecisionStep {
    let item = |kind: StepKind, seq: u64| {
        StepItem::new(
            kind,
            format!("{tag}-{}", kind.code()),
            "c".repeat(64),
            ordering(seq),
            Vec::new(),
        )
        .unwrap()
    };
    DecisionStep::new(
        vec![EventId::new(format!("fact-{tag}")).unwrap()],
        vec![
            item(StepKind::CandidateTransition, 1),
            item(StepKind::ScenarioRevision, 2),
            item(StepKind::EntryPmIntent, 3),
        ],
    )
    .unwrap()
}

/// One LIMIT BUY of `SHARES` at `limit`.
fn entry(intent_id: &str, instrument: &InstrumentId, limit: i64, revision: u64) -> ExecutionPlan {
    let intent = StrategyIntent::new(
        IntentId::new(intent_id).unwrap(),
        StrategyId::new("S04").unwrap(),
        pin("S04"),
        Some(LotId::new(format!("lot-{intent_id}")).unwrap()),
        kr(),
        instrument.clone(),
        Side::Buy,
        qty(SHARES),
        Some(price(limit)),
        ordering(1),
    )
    .unwrap()
    .with_provenance(ActionProvenance {
        book: EconomicBook::Shadow,
        actor: ActionActor::Auto,
    });
    ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: revision,
        expected_position_revision: 0,
        purpose: Purpose::Add,
        tif: TimeInForce::Day,
        reservation_price: price(limit),
        fee_budget: money(FEE_BUDGET),
        decision: decision(intent_id),
        price_band: None,
        session: Default::default(),
    }
}

// ── bar → points ────────────────────────────────────────────────────────────

/// An up bar is laid `O, L, H, C` and a down bar `O, H, L, C`, at the quarter
/// marks of its own second; every point prints `floor(volume / 4)` under the
/// bar origin, with the bar's quality, the given session and the hint and the
/// book of its own instant — none where there is none — the book dated when it
/// was observed, never after its point.
#[test]
fn a_bar_becomes_four_points_in_bar_path_order_at_the_quarter_marks() {
    let hint = ImpactHint {
        volume: qty(1_000_000),
        volatility: Ppm::new(20_000).unwrap(),
    };
    let up = bar(INSTRUMENT, 7, (70_000, 70_300, 69_800, 70_200), 403);
    assert_eq!(bar_path(&up), [70_000, 69_800, 70_300, 70_200]);
    let down = bar(INSTRUMENT, 7, (70_200, 70_300, 69_800, 70_000), 403);
    assert_eq!(bar_path(&down), [70_200, 70_300, 69_800, 70_000]);
    // A flat bar closes at its open: the up-bar order.
    let level = bar(INSTRUMENT, 7, (70_000, 70_000, 70_000, 70_000), 8);
    assert_eq!(bar_path(&level), [70_000; 4]);

    let book = QuoteSnapshot::new(
        price(69_900),
        price(70_000),
        qty(50),
        qty(4),
        Quality::Healthy,
    )
    .unwrap();
    // Observed at the bar's first quarter mark, carried to its second.
    let observed = sec(7) + POINT_OFFSETS_NS[1];
    let points = bar_points(
        &up,
        SessionPhase::Regular,
        &[Some(hint), Some(hint), None, Some(hint)],
        &[None, Some((book, observed - 1)), None, None],
    )
    .unwrap();
    assert_eq!(points[1].book(), Some((book, observed - 1)));
    assert!(
        bar_points(
            &up,
            SessionPhase::Regular,
            &[None; 4],
            &[None, Some((book, observed)), None, None],
        )
        .is_ok(),
        "a book observed at its point"
    );
    assert!(
        bar_points(
            &up,
            SessionPhase::Regular,
            &[None; 4],
            &[None, Some((book, observed + 1)), None, None],
        )
        .is_err(),
        "a book observed after its point is refused"
    );
    for (index, snapshot) in points.iter().enumerate() {
        let point = snapshot.point();
        assert_eq!(point.at_ns(), sec(7) + POINT_OFFSETS_NS[index]);
        assert!(point.at_ns() < sec(8), "every point is inside its second");
        assert_eq!(point.session(), SessionPhase::Regular);
        assert_eq!(
            point.quote(),
            (index == 1).then_some(book),
            "the book of its own instant, and none where there is none"
        );
        let trade = point.trade().unwrap();
        assert_eq!(trade.price(), price(bar_path(&up)[index]));
        assert_eq!(trade.size(), qty(100), "floor(403 / 4)");
        assert_eq!(trade.origin(), TradeOrigin::BarClose);
        assert_eq!(snapshot.quality(), Quality::Healthy);
    }
    assert_eq!(points[0].point().volume_hint(), Some(qty(1_000_000)));
    assert_eq!(
        points[0].point().volatility_hint(),
        Some(Ppm::new(20_000).unwrap())
    );
    assert_eq!(points[2].point().volume_hint(), None, "no hint, no default");
    assert_eq!(points[2].point().volatility_hint(), None);

    let mut degraded = up.clone();
    degraded.quality = "DEGRADED".to_string();
    let points = bar_points(
        &degraded,
        SessionPhase::ClosingAuction,
        &[None; 4],
        &[None; 4],
    )
    .unwrap();
    assert!(points.iter().all(|p| p.quality() == Quality::Degraded
        && p.point().session() == SessionPhase::ClosingAuction
        && p.point().auction_price().is_none()));
}

/// A KIS US minute-history / REST-tape row is priced at the quality its values
/// earn, not at its label (`stock_data::volume_basis::effective_bar_quality`,
/// the readers' rule): written under the old blanket `DEGRADED` with its
/// turnover inside the bar it is `HEALTHY`, without turnover `HEALTHY` too (the
/// prices' quality, lead 46 2026-10-13), with one that contradicts the bar
/// `DEGRADED`; an S1 bar's `DEGRADED` (an outage overlapped its second) stands.
#[test]
fn a_us_kis_minute_row_is_taken_at_the_quality_its_values_earn() {
    let mut us = bar(
        "US:AAPL",
        0,
        (2_500_000, 2_510_000, 2_490_000, 2_505_000),
        400,
    );
    us.market = "US".to_string();
    us.price_scale = 4;
    us.source_id = "kis_overseas_minute".to_string();
    us.quality = "DEGRADED".to_string();
    us.turnover = Some(2_500_000 * 400);
    let quality = |row: &BarRow| {
        let points = bar_points(row, SessionPhase::Regular, &[None; 4], &[None; 4]).unwrap();
        assert!(points.iter().all(|p| p.quality() == points[0].quality()));
        points[0].quality()
    };
    assert_eq!(quality(&us), Quality::Healthy);
    // `kis_overseas_minute` states whole dollars: within one dollar (10,000 raw)
    // of the bar is tolerated, a tick beyond that is not; the REST tape alike (2026-10-13).
    let mut within = us.clone();
    within.turnover = Some(2_510_000 * 400 + 10_000);
    assert_eq!(quality(&within), Quality::Healthy, "within a dollar");
    let mut outside = us.clone();
    outside.turnover = Some(2_510_000 * 400 + 10_001);
    assert_eq!(
        quality(&outside),
        Quality::Degraded,
        "average price above the high by more than a dollar"
    );
    // The US REST tape reads the same whole-dollar `eamt` (lead 46 2026-10-13): the same dollar.
    let mut rest_within = within.clone();
    rest_within.source_id = "kis-rest".to_string();
    assert_eq!(
        quality(&rest_within),
        Quality::Healthy,
        "the REST tape tolerates the same dollar"
    );
    let mut rest_outside = outside.clone();
    rest_outside.source_id = "kis-rest".to_string();
    assert_eq!(quality(&rest_outside), Quality::Degraded);
    // No turnover is the traded value's gap, not the prices' (lead 46 2026-10-13).
    let mut no_turnover = us.clone();
    no_turnover.turnover = None;
    assert_eq!(quality(&no_turnover), Quality::Healthy);
    let mut rest = us.clone();
    rest.source_id = "kis-rest".to_string();
    assert_eq!(quality(&rest), Quality::Healthy);
    let mut s1 = us.clone();
    s1.source_id = "kis-ws".to_string();
    assert_eq!(quality(&s1), Quality::Degraded, "an S1 outage mark stands");
}

/// Four shares print one each; three print nothing — a point states its second
/// and no invented size. A row that cannot be true is refused, never repaired.
#[test]
fn fewer_than_four_shares_print_nothing_and_a_row_that_cannot_be_true_is_refused() {
    let four = bar(INSTRUMENT, 0, (PRICE, PRICE, PRICE, PRICE), 4);
    let points = bar_points(&four, SessionPhase::Regular, &[None; 4], &[None; 4]).unwrap();
    assert!(
        points
            .iter()
            .all(|p| p.point().trade().unwrap().size() == qty(1))
    );
    let three = bar(INSTRUMENT, 0, (PRICE, PRICE, PRICE, PRICE), 3);
    let points = bar_points(&three, SessionPhase::Regular, &[None; 4], &[None; 4]).unwrap();
    assert!(points.iter().all(|p| p.point().trade().is_none()));
    assert_eq!(points[3].point().at_ns(), sec(0) + POINT_OFFSETS_NS[3]);

    let refused =
        |row: BarRow| bar_points(&row, SessionPhase::Regular, &[None; 4], &[None; 4]).is_err();
    assert!(
        refused(bar(INSTRUMENT, 0, (70_000, 70_100, 70_050, 70_000), 8)),
        "low above open"
    );
    assert!(
        refused(bar(INSTRUMENT, 0, (70_000, 69_900, 69_800, 70_000), 8)),
        "high below open"
    );
    assert!(
        refused(bar(INSTRUMENT, 0, (0, 70_000, 0, 70_000), 8)),
        "a zero price"
    );
    assert!(
        refused(bar(INSTRUMENT, 0, (PRICE, PRICE, PRICE, PRICE), -1)),
        "negative volume"
    );
    let mut unknown = four.clone();
    unknown.quality = "FINE".to_string();
    assert!(refused(unknown), "an unknown quality code");
    // The boundary just inside: a bar whose low equals its close is true.
    assert!(!refused(bar(
        INSTRUMENT,
        0,
        (70_100, 70_100, 70_000, 70_000),
        8
    )));
}

/// The fill models' phase for every calendar state: after-hours is another
/// venue, so it is `CLOSED`.
#[test]
fn a_calendar_state_maps_to_the_fill_models_phase() {
    let cases = [
        (SessionState::Regular, SessionPhase::Regular),
        (SessionState::OpenAuction, SessionPhase::OpeningAuction),
        (SessionState::CloseAuction, SessionPhase::ClosingAuction),
        (SessionState::PreOpen, SessionPhase::PreOpen),
        (SessionState::AfterHours, SessionPhase::Closed),
        (SessionState::Closed, SessionPhase::Closed),
        (SessionState::Halted, SessionPhase::Halt),
    ];
    assert_eq!(cases.len(), SessionState::ALL.len());
    for (state, phase) in cases {
        assert_eq!(phase_of(state), phase, "{state:?}");
    }
}

// ── the tape ────────────────────────────────────────────────────────────────

/// A second enters the tape only once it is knowable, never ahead of an earlier
/// second the generation names, and a second with no row (no trade) becomes no
/// point at all.
#[test]
fn the_tape_holds_only_knowable_seconds_in_order_and_never_fills_a_gap() {
    let rig = Rig::new();
    let mut rows = vec![
        flat(INSTRUMENT, 0),
        flat(INSTRUMENT, 1),
        // Second 2 did not trade: no row.
        flat(INSTRUMENT, 3),
        flat(INSTRUMENT, 4),
        flat(INSTRUMENT, 5),
    ];
    // Second 4 was closed late (knowable 3 s into it); second 5 is knowable
    // before it.
    rows[3].pit_available_at_ns = sec(4) + 3 * SECOND;
    commit_rows(&rig.lake, &s1_partition(INSTRUMENT), rows);

    let mut venue = shadow_venue();
    let mut feed = feed_over(&rig.lake, Box::new(NoImpactHints));
    assert!(feed.register(instrument()));
    assert!(!feed.register(instrument()), "registration is idempotent");
    let at = |unix_ns: i64| Time {
        monotonic_ns: unix_ns - open_ns(),
        unix_ns,
    };

    // Before the first second is knowable: nothing.
    let report = feed
        .advance(&mut venue, at(sec(0) + KNOWABLE_AFTER_NS - 1))
        .unwrap();
    assert_eq!(report.points_admitted, 0);
    assert_eq!(report.partitions.len(), 1, "the partition was read once");
    assert_eq!(feed.last_point_ns(&instrument()), None);

    // Its boundary instant: second 0 is on the tape, second 1 is not — its four points and,
    // second 0 being the session's opening second, its opening auction (FIX-1021 A3).
    let report = feed
        .advance(&mut venue, at(sec(0) + KNOWABLE_AFTER_NS))
        .unwrap();
    assert_eq!((report.bars_released, report.points_admitted), (1, 5));
    assert_eq!(report.auctions, 1);
    assert!(
        report.partitions.is_empty(),
        "an unchanged generation is not re-read"
    );
    assert_eq!(
        feed.last_point_ns(&instrument()),
        Some(sec(0) + POINT_OFFSETS_NS[3])
    );
    assert_eq!(report.hints_missing, 4);

    // Second 5 is knowable, second 4 is not: in-order release holds at 3.
    let report = feed
        .advance(&mut venue, at(sec(5) + KNOWABLE_AFTER_NS))
        .unwrap();
    assert_eq!(
        report.bars_released, 2,
        "seconds 1 and 3; the gap stays a gap"
    );
    assert_eq!(
        feed.last_point_ns(&instrument()),
        Some(sec(3) + POINT_OFFSETS_NS[3])
    );
    let report = feed.advance(&mut venue, at(sec(4) + 3 * SECOND)).unwrap();
    assert_eq!(report.bars_released, 2, "seconds 4 and 5, in order");
    assert_eq!(
        feed.last_point_ns(&instrument()),
        Some(sec(5) + POINT_OFFSETS_NS[3])
    );
    // Nothing more exists: nothing more is admitted.
    let report = feed.advance(&mut venue, at(sec(30))).unwrap();
    assert_eq!(report.points_admitted, 0);
}

/// A bar can never enter the tape before its own second has ended, whatever
/// its stamp says, so no point is ever later than the `now` it was admitted at.
#[test]
fn a_bar_stamped_knowable_inside_its_own_second_still_waits_for_the_second_to_end() {
    let rig = Rig::new();
    let mut early = flat(INSTRUMENT, 0);
    early.pit_available_at_ns = sec(0) + 100_000_000;
    commit_rows(&rig.lake, &s1_partition(INSTRUMENT), vec![early]);
    let mut venue = shadow_venue();
    let mut feed = feed_over(&rig.lake, Box::new(NoImpactHints));
    feed.register(instrument());
    let at = |unix_ns: i64| Time {
        monotonic_ns: unix_ns - open_ns(),
        unix_ns,
    };
    let report = feed.advance(&mut venue, at(sec(1) - 1)).unwrap();
    assert_eq!(report.points_admitted, 0);
    let report = feed.advance(&mut venue, at(sec(1))).unwrap();
    // Its four points and the opening auction before them (FIX-1021 A3).
    assert_eq!(report.points_admitted, 5);
}

/// A correction committed after its second is on the tape is counted and not
/// applied; a feed rebuilt later from the same generations takes the revision
/// that was knowable first, so it rebuilds the same tape.
#[test]
fn a_revision_after_release_is_ignored_and_a_rebuilt_feed_rebuilds_the_same_tape() {
    let rig = Rig::new();
    let partition = s1_partition(INSTRUMENT);
    commit_rows(
        &rig.lake,
        &partition,
        (0..10).map(|second| flat(INSTRUMENT, second)).collect(),
    );
    let at = |unix_ns: i64| Time {
        monotonic_ns: unix_ns - open_ns(),
        unix_ns,
    };

    let mut venue = shadow_venue();
    let mut feed = feed_over(&rig.lake, Box::new(NoImpactHints));
    feed.register(instrument());
    for second in [2, 4, 6] {
        feed.advance(&mut venue, at(sec(second))).unwrap();
    }
    // Second 3 was corrected after it went on the tape.
    let mut corrected = bar(INSTRUMENT, 3, (PRICE, 70_500, PRICE, 70_500), 800);
    corrected.revision = 1;
    corrected.pit_available_at_ns = sec(3) + KNOWABLE_AFTER_NS + 300_000_000;
    commit_rows(&rig.lake, &partition, vec![corrected]);
    let report = feed.advance(&mut venue, at(sec(11))).unwrap();
    assert_eq!(report.revisions_ignored, 1);
    assert_eq!(report.partitions.len(), 1, "the new generation was read");
    let report = feed.advance(&mut venue, at(sec(12))).unwrap();
    assert_eq!(report.revisions_ignored, 0, "counted once");

    // Rebuilt from scratch once both revisions are knowable.
    let mut rebuilt_venue = shadow_venue();
    let mut rebuilt = feed_over(&rig.lake, Box::new(NoImpactHints));
    rebuilt.register(instrument());
    let report = rebuilt.advance(&mut rebuilt_venue, at(sec(12))).unwrap();
    assert_eq!(report.bars_released, 10);
    assert_eq!(
        rebuilt.tape_digest(&instrument()),
        feed.tape_digest(&instrument()),
        "the same seconds, the same revisions, the same tape"
    );
    assert_eq!(
        rebuilt.last_point_ns(&instrument()),
        feed.last_point_ns(&instrument())
    );
}

/// The release bound spreads a catch-up over advances, in order, and says how
/// much it held back.
#[test]
fn a_catch_up_is_bounded_per_advance_and_says_what_it_held_back() {
    let rig = Rig::new();
    let seconds =
        i64::try_from(stock_host::execution::market_feed::MAX_BARS_PER_ADVANCE).unwrap() + 3;
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..seconds)
            .map(|second| flat(INSTRUMENT, second))
            .collect(),
    );
    let mut venue = shadow_venue();
    let mut feed = feed_over(&rig.lake, Box::new(NoImpactHints));
    feed.register(instrument());
    let now = Time {
        monotonic_ns: seconds * SECOND,
        unix_ns: sec(seconds + 2),
    };
    let first = feed.advance(&mut venue, now).unwrap();
    assert_eq!(
        first.bars_released,
        stock_host::execution::market_feed::MAX_BARS_PER_ADVANCE
    );
    assert_eq!(first.backlog, 3);
    let second = feed.advance(&mut venue, now).unwrap();
    assert_eq!((second.bars_released, second.backlog), (3, 0));
    assert_eq!(
        feed.last_point_ns(&instrument()),
        Some(sec(seconds - 1) + POINT_OFFSETS_NS[3])
    );
}

/// Once the session is complete and every earlier second is on the tape, one
/// price-less `CLOSED` point states it, at the calendar's close instant.
#[test]
fn the_session_close_is_stated_once_after_the_last_second() {
    let rig = Rig::at(close_ns() - 60 * SECOND, None);
    let last = (close_ns() - open_ns()) / SECOND - 12 * 60;
    let mut late = flat(INSTRUMENT, last);
    // 15:18:00, knowable only after the close.
    late.pit_available_at_ns = close_ns() + 2 * SECOND;
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        vec![flat(INSTRUMENT, last - 1), late],
    );
    let mut venue = shadow_venue();
    let mut feed = feed_over(&rig.lake, Box::new(NoImpactHints));
    feed.register(instrument());
    let at = |unix_ns: i64| Time {
        monotonic_ns: unix_ns - open_ns(),
        unix_ns,
    };
    let before = feed.advance(&mut venue, at(close_ns() - 1)).unwrap();
    assert_eq!((before.bars_released, before.markers), (1, 0));
    // The close has passed, but a second before it is still to come.
    let held = feed.advance(&mut venue, at(close_ns() + SECOND)).unwrap();
    assert_eq!((held.bars_released, held.markers), (0, 0));
    let closed = feed
        .advance(&mut venue, at(close_ns() + 2 * SECOND))
        .unwrap();
    assert_eq!((closed.bars_released, closed.markers), (1, 1));
    assert_eq!(feed.last_point_ns(&instrument()), Some(close_ns()));
    let again = feed
        .advance(&mut venue, at(close_ns() + 3 * SECOND))
        .unwrap();
    assert_eq!(again.markers, 0, "stated once");
}

/// A day the calendar says is closed gets no close marker.
#[test]
fn a_closed_day_is_never_stated_as_a_session_that_ended() {
    let saturday = NaiveDate::from_ymd_opt(2026, 9, 19).unwrap();
    let evening = saturday
        .and_hms_opt(12, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap();
    let rig = Rig::at(evening, None);
    let mut venue = shadow_venue();
    let mut feed = feed_over(&rig.lake, Box::new(NoImpactHints));
    feed.register(instrument());
    let report = feed
        .advance(
            &mut venue,
            Time {
                monotonic_ns: 1,
                unix_ns: evening,
            },
        )
        .unwrap();
    assert_eq!((report.points_admitted, report.markers), (0, 0));
    assert_eq!(feed.last_point_ns(&instrument()), None);
}

// ── impact hints ────────────────────────────────────────────────────────────

/// The hint is the mean volume of the last 20 sessions before today and the
/// sample σ of their 20 log returns, from rows knowable at the point's instant.
#[test]
fn impact_hints_come_from_the_last_twenty_knowable_sessions_before_today() {
    let rig = Rig::new();
    let rows = history(INSTRUMENT, 30);
    commit_daily(&rig.lake, rows.clone());
    let mut hints = LakeDailyHints::new(&rig.lake, MarketId::Kr);
    let hint = hints.hint(&instrument(), open_ns()).unwrap().unwrap();
    assert_eq!(hint, expected_hint(&rows[rows.len() - 21..]));
    assert!(hint.volume.raw() > 1_000_000 && hint.volatility.get() > 0);
    // Every month of the window is pinned to the generation it was read at —
    // one pin per month, however many points asked.
    hints.hint(&instrument(), open_ns() + SECOND).unwrap();
    let pins = hints.provenance();
    assert_eq!(
        pins.len(),
        usize::try_from(stock_host::execution::market_feed::HINT_MONTHS).unwrap()
    );
    assert!(pins.iter().all(|pin| pin.partition.contains("tf=D1")));
    assert!(pins.iter().filter(|pin| pin.generation.is_some()).count() >= 2);

    // A row for today is not a completed session, even when stamped knowable.
    let mut today = daily(INSTRUMENT, day(), 90_000, 9_999_999);
    today.pit_available_at_ns = open_ns() - SECOND;
    commit_daily(&rig.lake, vec![today]);
    let mut hints = LakeDailyHints::new(&rig.lake, MarketId::Kr);
    assert_eq!(hints.hint(&instrument(), open_ns()).unwrap(), Some(hint));
}

/// Exactly `HINT_SESSIONS + 1` sessions give a hint and one fewer gives none;
/// a session not yet knowable at the point's instant is not in the window.
#[test]
fn a_hint_needs_twenty_one_sessions_and_never_reads_a_session_before_it_is_knowable() {
    let rig = Rig::new();
    let rows = history(INSTRUMENT, 21);
    commit_daily(&rig.lake, rows[1..].to_vec());
    let mut hints = LakeDailyHints::new(&rig.lake, MarketId::Kr);
    assert_eq!(
        hints.hint(&instrument(), open_ns()).unwrap(),
        None,
        "20 sessions"
    );

    let rig = Rig::new();
    commit_daily(&rig.lake, rows.clone());
    let mut hints = LakeDailyHints::new(&rig.lake, MarketId::Kr);
    assert_eq!(
        hints.hint(&instrument(), open_ns()).unwrap(),
        Some(expected_hint(&rows))
    );

    // The latest session becomes knowable only at 09:00:05 today: before that
    // the window is one session short.
    let rig = Rig::new();
    let mut late = rows.clone();
    late.last_mut().unwrap().pit_available_at_ns = sec(5);
    commit_daily(&rig.lake, late);
    let mut hints = LakeDailyHints::new(&rig.lake, MarketId::Kr);
    assert_eq!(hints.hint(&instrument(), sec(5) - 1).unwrap(), None);
    assert_eq!(
        hints.hint(&instrument(), sec(5)).unwrap(),
        Some(expected_hint(&rows))
    );
}

/// A point without hints is admitted without them and counted; with a `D1`
/// history it carries them.
#[test]
fn a_point_without_hints_is_counted_and_a_point_with_history_carries_them() {
    let rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        vec![flat(INSTRUMENT, 0), flat(INSTRUMENT, 1)],
    );
    let at = Time {
        monotonic_ns: 1,
        unix_ns: sec(3),
    };
    let mut venue = shadow_venue();
    let mut feed = feed_over(
        &rig.lake,
        Box::new(LakeDailyHints::new(&rig.lake, MarketId::Kr)),
    );
    feed.register(instrument());
    let bare = feed.advance(&mut venue, at).unwrap();
    // Eight points and the opening auction (FIX-1021 A3), which carries no volume to hint
    // and is not counted as a point without one.
    assert_eq!((bare.points_admitted, bare.hints_missing), (9, 8));

    let rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        vec![flat(INSTRUMENT, 0), flat(INSTRUMENT, 1)],
    );
    commit_daily(&rig.lake, history(INSTRUMENT, 21));
    let mut venue = shadow_venue();
    let mut feed = feed_over(
        &rig.lake,
        Box::new(LakeDailyHints::new(&rig.lake, MarketId::Kr)),
    );
    feed.register(instrument());
    let hinted = feed.advance(&mut venue, at).unwrap();
    assert_eq!((hinted.points_admitted, hinted.hints_missing), (9, 0));
    // What was read, S1 first: the partition and the generation the tape came
    // from, then the D1 months the hints came from.
    let pins = feed.provenance();
    assert_eq!(pins[0].partition, s1_partition(INSTRUMENT));
    assert_eq!(pins[0].generation, hinted.partitions[0].generation);
    assert!(pins[0].generation.is_some());
    assert!(pins[1..].iter().all(|pin| pin.partition.contains("tf=D1")));
}

/// A partition that cannot be read is reported and skipped — the other
/// instruments move on — and a hint source that cannot be read leaves the
/// points without hints, reported once rather than once per point.
#[test]
fn an_unreadable_partition_is_reported_once_and_the_rest_of_the_tape_moves_on() {
    let rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        vec![flat(INSTRUMENT, 0), flat(INSTRUMENT, 1)],
    );
    commit_daily(&rig.lake, history(INSTRUMENT, 21));
    let corrupt = |partition: &str| {
        let dir = stock_lake::layout::partition_dir(&rig.lake, "bars", partition).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(stock_lake::layout::CURRENT_FILE),
            "not a generation",
        )
        .unwrap();
    };
    corrupt(&s1_partition(OTHER));
    let september = bars_partition(MarketId::Kr, Timeframe::D1, &day().to_string()).unwrap();
    corrupt(&stock_lake::layout::from_domain_partition("bars", &september).unwrap());

    let mut venue = shadow_venue();
    let mut feed = feed_over(
        &rig.lake,
        Box::new(LakeDailyHints::new(&rig.lake, MarketId::Kr)),
    );
    feed.register(instrument());
    feed.register(other());
    let at = |unix_ns: i64| Time {
        monotonic_ns: 1,
        unix_ns,
    };
    let report = feed.advance(&mut venue, at(sec(3))).unwrap();
    // Eight points and the opening auction (FIX-1021 A3).
    assert_eq!(report.points_admitted, 9, "INSTRUMENT's tape moved on");
    assert_eq!(report.hints_missing, 8, "a month it cannot read: no hint");
    let s1 = report
        .degraded
        .iter()
        .filter(|reason| reason.contains(&s1_partition(OTHER)))
        .count();
    let d1 = report
        .degraded
        .iter()
        .filter(|reason| reason.contains("tf=D1"))
        .count();
    assert_eq!((s1, d1), (1, 1), "{:?}", report.degraded);
    assert_eq!(feed.last_point_ns(&other()), None);
    // The unreadable S1 partition is tried again next advance; the month
    // stays pinned unreadable for the date and is not reported again.
    let again = feed.advance(&mut venue, at(sec(4))).unwrap();
    assert!(
        again
            .degraded
            .iter()
            .all(|reason| !reason.contains("tf=D1"))
    );
    assert_eq!(
        again
            .degraded
            .iter()
            .filter(|reason| reason.contains(&s1_partition(OTHER)))
            .count(),
        1
    );
    assert!(
        feed.provenance()
            .iter()
            .any(|pin| pin.partition.contains("tf=D1") && pin.unreadable.is_some())
    );
}

// ── the driver ──────────────────────────────────────────────────────────────

/// The first tick hands truth back for every watched pair, which is what makes
/// the first entry on it admissible at all.
#[test]
fn the_first_tick_reconciles_every_watched_pair_and_new_risk_becomes_admissible() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..5).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    assert_eq!(rig.truth(K::Runtime, INSTRUMENT), None);
    let report = rig.tick(&mut driver, sec(2));
    assert!(report.reconcile_run());
    assert_eq!(report.reconciled.len(), 1);
    assert_eq!(
        report.reconciled[0].observation_id,
        format!("shadow-reconcile:{ACCOUNT}:{INSTRUMENT}:{}:0", sec(2))
    );
    // Second 0's four points and its opening auction (FIX-1021 A3).
    assert_eq!(report.points_admitted(), 5, "second 0 only");
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
    let admitted = rig.enter(&instrument(), &["int-first"], PRICE);
    assert_eq!(admitted, vec!["int-first".to_string()]);
}

/// D-5-BAND: the band a plan carries reaches execd's preflight (check 10). A
/// LIMIT buy above the session's 상한가 is refused there — `REJECTED`, its
/// refusal naming `PRICE_OUTSIDE_DAILY_LIMIT`, nothing sent — while one at
/// its 상한가 is not.
#[test]
fn a_limit_outside_the_band_its_plan_carries_is_refused_at_execds_preflight() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..10).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, sec(2));
    let revision = rig.account_revision();
    let band = |upper: i64| {
        Some(stock_execution::PriceBand {
            lower: price(49_000),
            upper: price(upper),
        })
    };
    let mut above = entry("int-band-above", &instrument(), PRICE, revision);
    above.price_band = band(PRICE - 100);
    assert_eq!(rig.commit(vec![above], Vec::new()).len(), 1);

    let report = rig.tick(&mut driver, sec(3));
    assert_eq!(rig.order_state("int-band-above"), "REJECTED", "{report:?}");
    let events: Vec<String> = rig
        .db(K::Execd)
        .prepare("SELECT event_json FROM execution_events WHERE intent_id=?1")
        .unwrap()
        .query_map(["int-band-above"], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(
        events.iter().any(|event| event.contains("PreflightDenied")
            && event.contains("PRICE_OUTSIDE_DAILY_LIMIT")),
        "{events:?}"
    );
    // At its 상한가, on its own tick: the refusal above, applied, left the
    // pair's truth `RECOVERING` (`invalidate_truth`), and a refusal at
    // preflight is no venue answer — the pair is restated at its interval,
    // not at once. New risk is admitted once it has been.
    let interval = sec(2) + RECONCILE_INTERVAL_NS;
    let restated = rig.tick(&mut driver, interval);
    assert!(
        restated.reconcile_run(),
        "due at the interval: {restated:?}"
    );
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
    let mut at = entry("int-band-at", &instrument(), PRICE, rig.account_revision());
    at.price_band = band(PRICE);
    assert_eq!(
        rig.commit(vec![at], Vec::new()).len(),
        1,
        "admitted once the pair is restated"
    );
    let report = rig.tick(&mut driver, interval + SECOND);
    assert_ne!(rig.order_state("int-band-at"), "REJECTED", "{report:?}");
}

/// Entries on one instrument in one tick all reach the venue: truth is
/// restated after each answer, so none is judged on `RECOVERING` truth (which
/// would refuse it at preflight, for good). The outbox budget bounds the tick —
/// once a restatement finds no room, nothing more is driven — and the next
/// tick restates first and drives the rest.
#[test]
fn entries_on_one_instrument_in_one_tick_all_reach_the_venue_within_the_outbox_budget() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..10).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, sec(2));
    let names: Vec<String> = (0..20).map(|n| format!("int-{n:02}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(rig.enter(&instrument(), &refs, PRICE).len(), 20);

    // Each answer is restated before the next drive, and a restatement replays
    // every working order of the pair, so the outbox fills faster with every
    // entry: the budget, not the per-tick cap, ends this tick.
    let now = rig.to(sec(3));
    let first = driver.tick(rig.execd(), now).unwrap();
    assert_eq!(first.queued, 20);
    assert!(
        (2..MAX_DRIVES_PER_TICK).contains(&first.drives),
        "{} drives",
        first.drives
    );
    assert_eq!(
        (first.intents_driven, first.submissions),
        (first.drives, first.drives)
    );
    assert!(first.refused.is_empty(), "{:?}", first.refused);
    assert_eq!(first.deferred, 20 - first.drives);
    assert_eq!(
        first.reconciled.len() + first.reconcile_deferred,
        first.drives,
        "every answer restated, or owed"
    );
    let outstanding = rig.execd().snapshot().unacked_frames;
    assert!(
        outstanding <= EXECD_OUTSTANDING_FRAMES,
        "the tick never met execd's own bound: {outstanding}"
    );
    // The restatement owed next is priced before it is made: working orders
    // are replayed one by one, so its cost grows with every entry.
    let owed = driver
        .venue_mut()
        .observe(ACCOUNT, &instrument(), now.unix_ns, RECONCILE_VALIDITY_NS)
        .unwrap();
    assert_eq!(
        reconcile_frames(&owed),
        1 + 2 * u64::try_from(first.drives).unwrap()
    );
    assert!(
        outstanding > OUTBOX_BUDGET
            || outstanding + reconcile_frames(&owed) > EXECD_OUTSTANDING_FRAMES,
        "a tick stops only for lack of room: {outstanding}"
    );
    rig.pump();
    for name in &names[..first.drives] {
        assert_eq!(rig.order_state(name), "ACK", "{name}");
    }
    for name in &names[first.drives..] {
        assert_eq!(rig.order_state(name), "INTENT", "{name}");
    }

    // Later ticks drive the rest; none is ever judged on stale truth.
    let mut second = 4;
    loop {
        let now = rig.now();
        if rig.execd().drive_queue(now).unwrap().is_empty() {
            break;
        }
        assert!(second < 30, "the queue never drained");
        let report = rig.tick(&mut driver, sec(second));
        assert!(report.drives >= 1, "{report:?}");
        assert!(report.refused.is_empty(), "{:?}", report.refused);
        assert_eq!(report.submissions + report.polls, report.drives);
        second += 1;
    }
    for name in &names {
        assert_eq!(rig.order_state(name), "ACK", "{name}");
    }
    // A restatement the last tick owed is made first thing on the next.
    rig.tick(&mut driver, sec(second));
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
}

/// Drives the venue refuses enqueue nothing, so the per-tick cap is what
/// bounds them: `MAX_DRIVES_PER_TICK`, the rest left queued.
#[test]
fn a_tick_drives_at_most_sixteen_intents_and_leaves_the_rest_queued() {
    // Twenty refused drives, then one fewer than the cap.
    for (count, driven, deferred) in [
        (20, MAX_DRIVES_PER_TICK, 20 - MAX_DRIVES_PER_TICK),
        (MAX_DRIVES_PER_TICK - 1, MAX_DRIVES_PER_TICK - 1, 0),
    ] {
        let mut rig = Rig::new();
        commit_rows(
            &rig.lake,
            &s1_partition(OTHER),
            (0..10).map(|s| flat(OTHER, s)).collect(),
        );
        let mut execd = driver(&rig.lake);
        rig.tick(&mut execd, sec(2));
        rig.reconcile_empty(&other());
        let names: Vec<String> = (0..count).map(|n| format!("int-{n:02}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(rig.enter(&other(), &refs, PRICE).len(), count);

        // The tape does not carry OTHER yet: every drive is refused, frame-free.
        let report = rig.tick(&mut execd, sec(3));
        assert_eq!(report.queued, count);
        assert_eq!(
            (report.drives, report.deferred),
            (driven, deferred),
            "{count}"
        );
        assert_eq!(report.refused.len(), driven);
        assert_eq!(report.submissions, 0);
        for name in &names {
            assert_eq!(rig.order_state(name), "INTENT", "{name}");
        }
    }
}

/// The venue prices a submission on the tape as it stands at the drive instant
/// and never on a second knowable later, and an order's three arms are priced
/// once, when it seals, on its life on the tape: from the last touch before
/// its submission to its fill — not the tape before it, not the tape after.
/// The REALISTIC row restates the ledger's fill.
#[test]
fn the_venue_prices_on_the_tape_up_to_now_and_the_arms_on_the_orders_life() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..10).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, sec(1) + 500_000_000);
    // A limit above every print: the first print after it is submitted trades
    // through it.
    rig.enter(&instrument(), &["int-tape"], PRICE + 100);
    let submitted = sec(5) + 500_000_000;
    let report = rig.tick(&mut driver, submitted);
    assert_eq!((report.submissions, report.fills), (1, 0));
    // Seconds 0..=4 are knowable at 09:00:05.5 (second 4 at 09:00:05.2);
    // second 5 is not (09:00:06.2), so nothing after the submission is priced.
    assert_eq!(
        driver.feed().last_point_ns(&instrument()),
        Some(sec(4) + POINT_OFFSETS_NS[3])
    );
    assert_eq!(rig.order_state("int-tape"), "ACK");
    assert!(
        driver.venue().arms("int-tape").is_none(),
        "working: no triple"
    );
    assert!(rig.arms.is_empty());

    // Asked about again at 09:00:07.5, with the tape through 09:00:06.75.
    let now = sec(7) + 500_000_000;
    let filled = rig.tick(&mut driver, now);
    assert_eq!((filled.polls, filled.fills), (1, 1));
    assert_eq!(rig.order_state("int-tape"), "FILLED");
    assert_eq!(
        driver.feed().last_point_ns(&instrument()),
        Some(sec(6) + POINT_OFFSETS_NS[3])
    );
    assert_eq!(rig.arms.len(), 1);
    let arms = &rig.arms["int-tape"];
    assert_eq!(arms.intent_id(), "int-tape");
    assert_eq!(arms.simulated_at_ns(), submitted);
    assert_eq!(driver.venue().arms("int-tape"), Some(arms));
    // The last touch before 09:00:05.5 is 09:00:05.25; the order meets the book
    // at 09:00:05.5 (a tie it loses) and fills on the print of 09:00:05.75.
    // The second after it was on the tape when the order sealed and is not
    // part of the order's life.
    let fill_at = sec(5) + POINT_OFFSETS_NS[3];
    assert_eq!(
        arms.headline().evidence_refs(),
        &[
            format!(
                "market_path:{INSTRUMENT}:{}..{fill_at}:3",
                sec(5) + POINT_OFFSETS_NS[1]
            ),
            "order:int-tape".to_string(),
            format!("life:{submitted}..{fill_at}"),
        ]
    );
    assert!(fill_at < sec(6) + POINT_OFFSETS_NS[3]);
    let fills = rig.fills("int-tape");
    assert_eq!(fills.len(), 1);
    assert_eq!(
        (
            arms.headline().filled_qty().raw(),
            arms.headline().avg_fill().map(|price| price.raw())
        ),
        (fills[0].1, Some(fills[0].2)),
        "the REALISTIC row is the ledger's fill"
    );
    assert_eq!(fills[0].2, PRICE + 100, "at its own limit");
}

/// A runtime cancel reaches execd as a frame; the next tick drives it to the
/// venue, the venue acknowledges the remainder, and the reservation comes back.
#[test]
fn a_cancel_attempt_is_driven_to_the_venue_and_releases_the_reservation() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..10).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, sec(2));
    rig.enter(&instrument(), &["int-cancel"], PRICE);
    rig.tick(&mut driver, sec(3));
    assert_eq!(rig.order_state("int-cancel"), "ACK");
    let (_, reserved) = rig.capital();
    assert_eq!(reserved, SHARES * PRICE + FEE_BUDGET);

    rig.commit(
        Vec::new(),
        vec![CancelRequest {
            intent_id: "int-cancel".to_string(),
            reason: "golden cancel".to_string(),
        }],
    );
    assert_eq!(rig.order_state("int-cancel"), "PENDING_CANCEL");
    let report = rig.tick(&mut driver, sec(4));
    assert_eq!(report.cancels_driven, 1);
    assert_eq!(report.intents_driven, 0);
    assert_eq!(rig.order_state("int-cancel"), "CANCELLED");
    assert_eq!(
        rig.capital(),
        (OPENING, 0),
        "released only by the CancelAck"
    );
    assert!(
        report.reconcile_run(),
        "the venue answered: truth is handed back"
    );
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
    // Answered: the next tick has nothing to drive.
    assert_eq!(rig.tick(&mut driver, sec(5)).drives, 0);
}

/// An intent on an instrument the tape does not carry yet is refused by the
/// venue — and nothing moves — while the driver learns the instrument; the
/// next tick's tape carries it and the intent is priced.
#[test]
fn an_intent_on_an_instrument_the_tape_lacks_is_refused_once_then_priced() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..10).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    commit_rows(
        &rig.lake,
        &s1_partition(OTHER),
        (0..10).map(|s| flat(OTHER, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, sec(2));
    rig.reconcile_empty(&other());
    assert_eq!(rig.enter(&other(), &["int-other"], PRICE).len(), 1);

    let refused = rig.tick(&mut driver, sec(3));
    assert_eq!(refused.refused.len(), 1);
    assert_eq!(refused.refused[0].intent_id, "int-other");
    assert!(
        refused.refused[0].reason.contains("observation"),
        "{:?}",
        refused.refused
    );
    assert_eq!(rig.order_state("int-other"), "INTENT");
    assert!(driver.feed().is_registered(&other()));
    assert!(
        driver.watched().contains(&(ACCOUNT.to_string(), other())),
        "the pair is known from now on"
    );

    let priced = rig.tick(&mut driver, sec(4));
    assert!(priced.refused.is_empty(), "{:?}", priced.refused);
    assert_eq!(priced.submissions, 1);
    assert_eq!(rig.order_state("int-other"), "ACK");
    // The refused intent never reached the venue, so nothing was at stake on
    // its pair before the drive (it is in no reconcile scope, and the truth
    // stated by hand is still fresh, so the drive asked for none): its truth
    // is restated once the venue answered.
    let stated: Vec<&str> = priced
        .reconciled
        .iter()
        .map(|r| r.observation_id.as_str())
        .collect();
    assert_eq!(
        stated,
        vec![format!("shadow-reconcile:{ACCOUNT}:{OTHER}:{}:0", sec(4)).as_str()]
    );
    assert_eq!(priced.reconcile_requested, 0);
    assert_eq!(priced.reconcile_deferred, 0);
}

/// A feed refuses what no writer can have produced: a calendar of another
/// market, a bucket count outside the lake's bounds.
#[test]
fn a_feed_refuses_a_foreign_calendar_or_an_impossible_bucket_count() {
    let rig = Rig::new();
    let bucketed = |buckets: u16| {
        ShadowMarketFeed::with_buckets(
            &rig.lake,
            MarketId::Kr,
            calendar(),
            Box::new(NoImpactHints),
            buckets,
        )
        .is_ok()
    };
    assert!(!bucketed(0));
    assert!(bucketed(1));
    assert!(bucketed(stock_domain::lake::MAX_BUCKETS));
    assert!(!bucketed(stock_domain::lake::MAX_BUCKETS + 1));
    let us: Arc<dyn MarketCalendar + Send + Sync> =
        Arc::new(stock_data::calendar::UsRuleCalendar::nyse("execd-driver-golden").unwrap());
    assert!(ShadowMarketFeed::new(&rig.lake, MarketId::Kr, us, Box::new(NoImpactHints)).is_err());
}

/// The execd feed reads every bar at its market's one price scale, the
/// runtime's rule (`composition/source.rs`, "One price scale per market"): a
/// US second whose frame carried two decimals comes onto the tape at four,
/// so the collector's book — which the quote reader answers at four — is on
/// its points, and the print is at four too. A bar at five decimals is finer
/// than the US scale and the lake's finest: refused, never rounded, and the
/// tape moves on without it.
#[test]
fn a_us_bar_at_cents_meets_the_book_at_the_us_price_scale_and_a_finer_one_is_refused() {
    const AAPL: &str = "US:AAPL";
    let date = NaiveDate::from_ymd_opt(2026, 9, 22).unwrap();
    // 09:30 EDT.
    let open = date
        .and_hms_opt(13, 30, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap();
    let us_sec = |second: i64| open + second * SECOND;
    let us_bar = |second: i64, close: i64, scale: u8| BarRow {
        instrument_id: AAPL.to_string(),
        market: "US".to_string(),
        price_scale: scale,
        ts_ns: us_sec(second),
        pit_available_at_ns: us_sec(second) + KNOWABLE_AFTER_NS,
        ingested_at_ns: Some(us_sec(second) + KNOWABLE_AFTER_NS),
        ..bar(AAPL, 0, (close, close, close, close), 400)
    };
    // $150.00 / $150.04 at four decimals, 100 ms into each second.
    let us_book = |second: i64| QuoteRow {
        instrument_id: AAPL.to_string(),
        market: "US".to_string(),
        venue: "NASD".to_string(),
        price_scale: Some(4),
        ..book_row(second, (1_500_000, 400), (1_500_400, 400))
    };
    let dir = Temp::new();
    let lake = dir.0.clone();
    let s1 = stock_lake::layout::from_domain_partition(
        "bars",
        &bars_partition_bucketed(
            MarketId::Us,
            Timeframe::S1,
            &date.to_string(),
            AAPL,
            INTRADAY_DEFAULT_BUCKETS,
        )
        .unwrap(),
    )
    .unwrap();
    // Seconds 0..4 at cents ($150.00), second 4 at five decimals.
    let mut rows: Vec<BarRow> = (0..4).map(|second| us_bar(second, 15_000, 2)).collect();
    rows.push(us_bar(4, 15_000_000, 5));
    commit_rows(&lake, &s1, rows);
    QuoteWriter::new(&lake, "execd-driver-golden")
        .commit(&QuoteCommitUnit {
            partition: quotes_partition(
                MarketId::Us,
                &date.to_string(),
                AAPL,
                INTRADAY_DEFAULT_BUCKETS,
            )
            .unwrap(),
            rows: (0..5)
                .map(|second| {
                    let mut row = us_book(second);
                    row.ts_ns = us_sec(second);
                    row.occurred_at_ns = us_sec(second) + 100_000_000;
                    row.pit_available_at_ns = us_sec(second) + 200_000_000;
                    row.ingested_at_ns = us_sec(second) + 200_000_000;
                    row
                })
                .collect(),
            source_revisions: Vec::new(),
        })
        .unwrap();

    let us: Arc<dyn MarketCalendar + Send + Sync> =
        Arc::new(stock_data::calendar::UsRuleCalendar::nyse("execd-driver-golden").unwrap());
    let mut feed = ShadowMarketFeed::new(&lake, MarketId::Us, us, Box::new(NoImpactHints))
        .unwrap()
        .with_book(
            Box::new(LakeQuotes::new(&lake)),
            Box::new(LakeQuotes::new(&lake)),
            BOOK_TOLERANCE,
        )
        .unwrap();
    feed.register(InstrumentId::new(AAPL).unwrap());
    let mut adapter = shadow_venue();
    let report = feed
        .advance(
            &mut adapter,
            Time {
                monotonic_ns: 10 * SECOND,
                unix_ns: us_sec(10),
            },
        )
        .unwrap();
    assert_eq!(report.bars_released, 4, "the four cent seconds");
    assert_eq!(
        report.points_quoted,
        4 * POINT_OFFSETS_NS.len() - 1,
        "every point carries the book — but the day's first, before any book was knowable"
    );
    assert_eq!(report.bars_malformed, 1, "the five-decimal second");
    assert_eq!(report.degraded.len(), 1, "{:?}", report.degraded);
    assert!(
        report.degraded[0].contains("finer than the US price scale 4"),
        "{:?}",
        report.degraded
    );

    // The print and the book of a cent bar, at four decimals.
    let book = QuoteSnapshot::new(
        Price::new(1_500_000, 4).unwrap(),
        Price::new(1_500_400, 4).unwrap(),
        qty(400),
        qty(400),
        Quality::Healthy,
    )
    .unwrap();
    let books = POINT_OFFSETS_NS.map(|offset| Some((book, us_sec(0) + offset - 1)));
    let points = bar_points(
        &us_bar(0, 15_000, 2),
        SessionPhase::Regular,
        &[None; POINT_OFFSETS_NS.len()],
        &books,
    )
    .expect("a cent bar meets a four-decimal book");
    for point in points {
        assert_eq!(
            point.point().trade().expect("a print").price(),
            Price::new(1_500_000, 4).unwrap()
        );
        assert!(point.point().quote().is_some());
    }
}

/// A pair is reconciled on the first tick, again only once the interval has
/// passed, and at the end of any tick in which the venue answered for it.
#[test]
fn reconcile_follows_its_interval_and_every_venue_answer() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..20).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    assert!(rig.tick(&mut driver, sec(2)).reconcile_run());
    assert!(!rig.tick(&mut driver, sec(3)).reconcile_run(), "not due");
    let boundary = sec(2) + RECONCILE_INTERVAL_NS;
    assert!(
        !rig.tick(&mut driver, boundary - 1).reconcile_run(),
        "one ns short"
    );
    assert!(
        rig.tick(&mut driver, boundary).reconcile_run(),
        "due at the interval"
    );

    rig.enter(&instrument(), &["int-dirty"], PRICE);
    let answered = rig.tick(&mut driver, boundary + SECOND);
    assert_eq!(answered.submissions, 1);
    assert!(answered.reconcile_run(), "the venue answered for the pair");
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
    assert!(!rig.tick(&mut driver, boundary + 2 * SECOND).reconcile_run());
}

/// A driver over the lake whose account's instrument is registered — fed and
/// drivable — but neither watched outright nor in the runner's demand.
fn registered_driver(lake: &Path) -> ExecdDriver {
    let feed = feed_over(lake, Box::new(LakeDailyHints::new(lake, MarketId::Kr)));
    let mut driver = ExecdDriver::new(shadow_venue(), feed, &accounts()).unwrap();
    assert!(driver.register(ACCOUNT, instrument()));
    driver
}

/// Whether the runtime's planner may take new risk on `instrument` now: the
/// instrument is in `CapitalView::fresh_instruments`, the rule `reserve`
/// applies as well.
fn admissible(rig: &mut Rig, instrument: &str) -> bool {
    let now = rig.step();
    rig.runtime()
        .capital_view(&kr(), now)
        .unwrap()
        .fresh_instruments
        .contains(instrument)
}

/// A pair outside the reconcile scope — known, fed, but nothing held,
/// ordered or near entry on it — is never restated, however many intervals
/// pass — and, never a candidate, a lot, an order or a row of the account,
/// it is no instrument new risk may be taken in; the runner's demand brings
/// it into the scope and it is restated at the next tick. Execd's answer is
/// its own (FIX-1025 A11): it makes no instrument admissible at the runtime —
/// a candidate, a lot or an order of the account does (D2). Once the demand
/// leaves it, it is restated no more.
#[test]
fn only_the_reconcile_scope_is_restated_and_execds_answer_names_no_instrument() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..40).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = registered_driver(&rig.lake);
    for second in [2, 8, 14, 20] {
        let report = rig.tick(&mut driver, sec(second));
        assert_eq!(
            (report.reconcile_scope, report.reconciled.len()),
            (0, 0),
            "{second}"
        );
    }
    assert_eq!(rig.truth(K::Execd, INSTRUMENT), None);
    assert_eq!(rig.truth(K::Runtime, INSTRUMENT), None);
    assert!(
        !admissible(&mut rig, INSTRUMENT),
        "nothing of the account names it"
    );

    assert_eq!(driver.set_demand([(ACCOUNT.to_string(), instrument())]), 1);
    let report = rig.tick(&mut driver, sec(21));
    assert_eq!((report.reconcile_scope, report.reconciled.len()), (1, 1));
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
    assert!(
        !admissible(&mut rig, INSTRUMENT),
        "execd's answer names no instrument at the runtime"
    );
    let report = rig.tick(&mut driver, sec(26));
    assert_eq!(report.reconciled.len(), 1, "every interval while demanded");

    assert_eq!(driver.set_demand([]), 0);
    let report = rig.tick(&mut driver, sec(31));
    assert_eq!((report.reconcile_scope, report.reconciled.len()), (0, 0));
}

/// Lead 46 2026-10-13 B: with more due pairs than one tick's budget, a
/// working order (`PENDING_ORDER`) is answered first
/// whatever its place in pair order, as positions and ready candidates are
/// before the rest, which go round-robin from the market's cursor — the rest
/// all get their turn. A demand-only pair of a market out of session leaves
/// the scope (a pair watched outright stays), from `RECONCILE_PRE_OPEN_NS`
/// before the open it is back. Each pair answered again states how long it
/// waited.
#[test]
fn the_reconcile_order_puts_the_deciding_candidate_first_and_skips_closed_markets() {
    let rig = Rig::new();
    let mut rig = rig;
    let mut driver = registered_driver(&rig.lake);
    let rest: Vec<String> = (0..20).map(|i| format!("KR:{:06}", 100_000 + i)).collect();
    let deciding = "KR:999990";
    let mut demand: Vec<(String, InstrumentId, ReconcileTier)> = rest
        .iter()
        .map(|id| {
            (
                ACCOUNT.to_string(),
                InstrumentId::new(id).unwrap(),
                ReconcileTier::Rest,
            )
        })
        .collect();
    demand.push((
        ACCOUNT.to_string(),
        InstrumentId::new(deciding).unwrap(),
        ReconcileTier::PendingOrder,
    ));
    assert_eq!(driver.set_demand_tiered(demand), 21);
    let first = rig.tick(&mut driver, sec(2));
    let answered: Vec<&str> = first
        .reconciled
        .iter()
        .map(|reconciled| reconciled.instrument_id.as_str())
        .collect();
    assert_eq!(answered.len(), MAX_RECONCILES_PER_TICK, "{answered:?}");
    assert_eq!(answered[0], deciding, "the deciding candidate first");
    assert!(first.reconcile_deferred > 0);
    // The rest take turns: every pair is answered within two ticks.
    let second = rig.tick(&mut driver, sec(3));
    let mut seen: BTreeSet<&str> = answered.iter().copied().collect();
    seen.extend(second.reconciled.iter().map(|r| r.instrument_id.as_str()));
    assert_eq!(seen.len(), 21, "{seen:?}");
    // An interval on, the deciding pair again first, its wait measured.
    let third = rig.tick(&mut driver, sec(8));
    assert_eq!(third.reconciled[0].instrument_id, deciding);
    assert!(
        third
            .revisits
            .iter()
            .any(|&(market, waited)| market == MarketId::Kr && waited == 6 * SECOND),
        "{:?}",
        third.revisits
    );

    // The market's session opens an hour on: the demand-only pairs leave the
    // scope; a pair watched outright stays.
    driver.watch(ACCOUNT, instrument());
    let open = sec(20) + 3_600 * SECOND;
    driver.set_session(MarketId::Kr, open, open + 6 * 3_600 * SECOND);
    let closed = rig.tick(&mut driver, sec(20));
    assert_eq!(closed.reconcile_out_of_session, 21);
    assert_eq!(closed.reconcile_scope, 1, "the watched pair only");
    let warm = rig.tick(&mut driver, open - RECONCILE_PRE_OPEN_NS);
    assert_eq!(warm.reconcile_out_of_session, 0);
    assert_eq!(warm.reconcile_scope, 22);
}

/// An intent that reaches execd on a pair whose truth lapsed after the
/// runtime admitted it has its pair answered on its request before it is
/// driven, so its preflight judges truth made for it — instead of refusing
/// the entry for good on truth nobody was restating. Once the venue holds
/// the order, the pair is in the scope because the book trades it, demand or
/// no demand.
#[test]
fn an_intent_on_a_lapsed_pair_is_driven_on_truth_made_at_its_request() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..40).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = registered_driver(&rig.lake);
    driver.set_demand([(ACCOUNT.to_string(), instrument())]);
    assert_eq!(rig.tick(&mut driver, sec(2)).reconciled.len(), 1);
    assert_eq!(
        rig.enter(&instrument(), &["int-late"], PRICE),
        vec!["int-late".to_string()]
    );
    // The demand moves on before execd gets to the intent, and the truth the
    // runtime admitted it on lapses (older than `TRUTH_MAX_AGE_NS`, FIX-1021 A1).
    driver.set_demand([]);
    let at = sec(2) + stock_features::TRUTH_MAX_AGE_NS + SECOND;
    let now = rig.to(at);
    assert!(
        !rig.execd()
            .execution_truth_fresh(ACCOUNT, INSTRUMENT, now)
            .unwrap()
    );
    let report = driver.tick(rig.execd(), now).unwrap();
    rig.pump();
    assert_eq!(report.reconcile_requested, 1);
    assert_eq!(
        report.reconciled[0].observation_id,
        format!("shadow-reconcile:{ACCOUNT}:{INSTRUMENT}:{at}:0"),
        "answered at the drive's instant, before it"
    );
    assert_eq!(report.submissions, 1);
    assert!(report.refused.is_empty(), "{:?}", report.refused);
    assert_ne!(rig.order_state("int-late"), "REJECTED");

    // The venue holds the order now: its pair is restated every interval.
    let report = rig.tick(&mut driver, at + RECONCILE_INTERVAL_NS);
    assert_eq!(report.reconcile_scope, 1);
    assert!(report.reconcile_run());
    assert_eq!(report.reconcile_requested, 0);
}

/// A restatement that only repeats the pair's MATCHED answer — same position,
/// same orders, only its name and instants moved — moves the truth and writes
/// no copy of the reconcile row already on file (and, FIX-1025 A11, no answer
/// leaves a receipt or a frame). A changed answer writes its rows again, and so does the first
/// restatement of a restarted process.
#[test]
fn a_repeated_matched_answer_moves_the_truth_without_copying_its_rows() {
    let mut rig = Rig::new();
    // Flat, and a print through `LIMIT` at second 28.
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..50)
            .map(|second| match second {
                28 => bar(INSTRUMENT, 28, (PRICE, PRICE, LIMIT - 100, LIMIT), 400),
                _ => flat(INSTRUMENT, second),
            })
            .collect(),
    );
    let mut first = driver(&rig.lake);
    let rows = |rig: &Rig| -> (i64, i64, i64) {
        let db = rig.db(K::Execd);
        let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        (
            count("SELECT count(*) FROM execution_reconcile WHERE order_id IS NULL"),
            count("SELECT count(*) FROM execution_reconcile WHERE order_id IS NOT NULL"),
            count("SELECT count(*) FROM idempotency_keys WHERE outcome='EXECUTION_TRUTH'"),
        )
    };
    let observed = |rig: &Rig| -> i64 {
        rig.db(K::Execd)
            .query_row(
                "SELECT observed_at_ns FROM execution_truth WHERE account_id=?1 AND instrument_id=?2",
                [ACCOUNT, INSTRUMENT],
                |r| r.get(0),
            )
            .unwrap()
    };
    // The first answer writes its row; a repeat writes none.
    for second in [2, 7, 12] {
        assert_eq!(rig.tick(&mut first, sec(second)).reconciled.len(), 1);
        assert_eq!(rows(&rig), (1, 0, 0), "one row, no receipt");
        assert_eq!(observed(&rig), sec(second), "the truth moves");
        assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
    }

    // An order fills: the answer changed, its rows are written; the next
    // answer repeats it and writes none.
    rig.enter(&instrument(), &["int-filled"], LIMIT);
    for second in 25..=31 {
        rig.tick(&mut first, sec(second) + 500_000_000);
    }
    assert_eq!(rig.order_state("int-filled"), "FILLED");
    let settled = rows(&rig);
    assert!(settled.0 > 1 && settled.1 >= 1, "{settled:?}");
    let report = rig.tick(&mut first, sec(37));
    assert_eq!(report.reconciled.len(), 1);
    let repeated = rows(&rig);
    assert_eq!(
        (repeated.0, repeated.1, repeated.2),
        (settled.0, settled.1, settled.2),
        "a repeat: no rows"
    );
    assert_eq!(observed(&rig), sec(37));
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));

    // A restarted process writes its first answer's rows again.
    drop(first);
    rig.restart_execd();
    let mut restarted = driver(&rig.lake);
    let report = rig.tick(&mut restarted, sec(43));
    assert_eq!(report.reconciled.len(), 1);
    let after = rows(&rig);
    assert_eq!(after.0, repeated.0 + 1, "the pair's row again");
    assert!(after.1 > repeated.1, "the sealed order's finding again");
    assert!(!rig.execd().snapshot().fenced);
}

/// A restarted execd's venue numbers its answers from one again; the driver
/// names each by its instant, so a restart never reuses a name for other truth
/// (which execd refuses by fencing). On its first tick the restored driver holds
/// no three-arm result (execution generation 10 keeps none — FIX-1025 B7), and
/// execd's book puts the venue's account book back exactly as it stood:
/// the cash the fill moved, the notional the resting order holds, the
/// revision of the lot the fill opened, the resting order's submission instant.
#[test]
fn a_restarted_driver_never_reuses_an_observation_name_and_restores_the_book() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let mut first = driver(&rig.lake);
    rig.tick(&mut first, sec(2));
    rig.enter(&instrument(), &["int-filled"], LIMIT);
    rig.enter(&instrument(), &["int-resting"], LIMIT - 1_000);
    for second in 5..=9 {
        rig.tick(&mut first, sec(second) + 500_000_000);
    }
    assert_eq!(rig.order_state("int-filled"), "FILLED");
    assert_eq!(rig.order_state("int-resting"), "ACK");
    assert!(first.venue().arms("int-filled").is_some());
    assert!(first.venue().arms("int-resting").is_none());
    let book = first.venue().account(ACCOUNT).unwrap();
    let fee = rig.fees("int-filled");
    assert_eq!(
        (
            book.snapshot().cash_available().raw(),
            book.snapshot().cash_reserved().raw(),
            book.snapshot().revision(),
        ),
        (OPENING - SHARES * LIMIT - fee, SHARES * (LIMIT - 1_000), 1)
    );
    assert_eq!(
        book.snapshot()
            .position_revision_of(&LotId::new("lot-int-filled").unwrap()),
        1
    );
    drop(first);
    rig.restart_execd();

    // A restarted process watching nothing yet: the restore alone.
    let feed = feed_over(&rig.lake, Box::new(NoImpactHints));
    let mut restored = ExecdDriver::new(shadow_venue(), feed, &accounts()).unwrap();
    let report = rig.tick(&mut restored, sec(10) + 500_000_000);
    assert_eq!(report.restored_orders, 2);
    assert!(restored.venue().arms("int-filled").is_none(), "no triple comes back");
    assert!(restored.venue().arms("int-resting").is_none());
    assert_eq!(
        restored.venue().submitted_at_ns("int-resting"),
        Some(sec(5) + 500_000_000)
    );
    assert_eq!(restored.venue().account(ACCOUNT).unwrap(), book);

    // An instrument with no history reconciles cleanly under the new process,
    // and so does the one whose resting order the venue seated back and polled.
    restored.watch(ACCOUNT, other());
    let report = rig.tick(&mut restored, sec(11) + 500_000_000);
    let reconciled: Vec<&str> = report
        .reconciled
        .iter()
        .map(|r| r.instrument_id.as_str())
        .collect();
    assert_eq!(
        reconciled,
        vec![INSTRUMENT, OTHER],
        "pair order: the booked pair's tier (HELD) before the watched one's (READY)"
    );
    assert!(!rig.execd().snapshot().fenced);
    assert_eq!(rig.truth(K::Execd, OTHER).as_deref(), Some("MATCHED"));
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
}

/// A wall clock that steps back is never used to restate truth with an older
/// instant: the due reconcile waits for the clock to pass the last one.
#[test]
fn a_reconcile_never_restates_truth_at_an_instant_it_already_used() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..5).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    let first = rig.tick(&mut driver, sec(2));
    assert_eq!(first.reconciled.len(), 1);
    // The engine clock moves a whole interval on; the wall clock stepped back
    // to just before the instant the last answer described.
    let still = Time {
        monotonic_ns: rig.now().monotonic_ns + RECONCILE_INTERVAL_NS,
        unix_ns: sec(2) - 1,
    };
    let report = driver.tick(rig.execd(), still).unwrap();
    assert!(!report.reconcile_run());
    assert_eq!(report.reconcile_clock_skipped, 1);
    assert!(!rig.execd().snapshot().fenced);

    // The next boundary: the same instant again is a second answer about it,
    // under its own name.
    let same = Time {
        monotonic_ns: still.monotonic_ns + 1,
        unix_ns: sec(2),
    };
    let report = driver.tick(rig.execd(), same).unwrap();
    assert_eq!(report.reconciled.len(), 1);
    assert_eq!(
        report.reconciled[0].observation_id,
        format!("shadow-reconcile:{ACCOUNT}:{INSTRUMENT}:{}:1", sec(2))
    );
    assert!(!rig.execd().snapshot().fenced);
}

/// Two rigs driven alike over one market produce the same reports tick by tick
/// and the same books on both sides.
#[test]
fn two_rigs_driven_alike_produce_the_same_reports_and_books() {
    let shared = Temp::new();
    let lake = shared.0.join("lake");
    std::fs::create_dir_all(&lake).unwrap();
    commit_rows(
        &lake,
        &s1_partition(INSTRUMENT),
        (0..30)
            .map(|s| {
                bar(
                    INSTRUMENT,
                    s,
                    (PRICE, PRICE + 200, PRICE - 200, PRICE + 100),
                    4_000,
                )
            })
            .collect(),
    );
    commit_daily(&lake, history(INSTRUMENT, 25));
    let run = || {
        let mut rig = Rig::at(open_ns() - 60 * SECOND, Some(&lake));
        let mut driver = driver(&lake);
        let mut reports = vec![rig.tick(&mut driver, sec(2))];
        rig.enter(&instrument(), &["int-a", "int-b"], PRICE - 100);
        reports.push(rig.tick(&mut driver, sec(4)));
        rig.commit(
            Vec::new(),
            vec![CancelRequest {
                intent_id: "int-a".to_string(),
                reason: "golden cancel".to_string(),
            }],
        );
        reports.push(rig.tick(&mut driver, sec(6)));
        reports.push(rig.tick(&mut driver, sec(12)));
        (
            reports,
            rig.books(),
            driver.feed().tape_digest(&instrument()),
        )
    };
    let (reports, books, tape) = run();
    let (twin_reports, twin_books, twin_tape) = run();
    assert_eq!(reports, twin_reports);
    assert_eq!(books, twin_books);
    assert_eq!(tape, twin_tape);
    assert!(tape.is_some());
    assert_eq!(reports[1].submissions, 2);
    assert_eq!(reports[2].cancels_driven, 1);
}

// ── the venue after submission ──────────────────────────────────────────────

/// A SELL of `shares` out of lot `lot` — a protective MARKET exit when `limit`
/// is `None`, a discretionary LIMIT exit otherwise — decided on account
/// revision `revision` and on the lot at `position_revision`.
fn exit(
    intent_id: &str,
    lot: &str,
    shares: i64,
    limit: Option<i64>,
    revision: u64,
    position_revision: u64,
) -> ExecutionPlan {
    exit_on(
        &kr(),
        intent_id,
        lot,
        shares,
        limit,
        revision,
        position_revision,
    )
}

/// [`exit`] on `account`'s lot.
fn exit_on(
    account: &AccountKey,
    intent_id: &str,
    lot: &str,
    shares: i64,
    limit: Option<i64>,
    revision: u64,
    position_revision: u64,
) -> ExecutionPlan {
    let intent = StrategyIntent::new(
        IntentId::new(intent_id).unwrap(),
        StrategyId::new("S04").unwrap(),
        pin("S04"),
        Some(LotId::new(lot).unwrap()),
        account.clone(),
        instrument(),
        Side::Sell,
        qty(shares),
        limit.map(price),
        ordering(1),
    )
    .unwrap()
    .with_provenance(ActionProvenance {
        book: EconomicBook::Shadow,
        actor: ActionActor::Auto,
    });
    ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: revision,
        expected_position_revision: position_revision,
        purpose: if limit.is_some() {
            Purpose::Exit
        } else {
            Purpose::ProtectiveExit
        },
        tif: TimeInForce::Day,
        reservation_price: price(PRICE),
        fee_budget: money(FEE_BUDGET),
        decision: decision(intent_id),
        price_band: None,
        session: Default::default(),
    }
}

impl Rig {
    /// The revision the runtime's book holds lot `lot` at
    /// (`open_positions.state_revision`) — what a manage exit is decided on.
    fn lot_revision(&self, lot: &str) -> u64 {
        self.lot_revision_on(ACCOUNT, lot)
    }

    /// [`Rig::lot_revision`] of `account`'s lot.
    fn lot_revision_on(&self, account: &str, lot: &str) -> u64 {
        self.db(K::Runtime)
            .query_row(
                "SELECT state_revision FROM open_positions WHERE position_id=?1",
                [format!("{account}:{lot}")],
                |r| r.get::<_, i64>(0),
            )
            .map(|value| u64::try_from(value).unwrap())
            .unwrap()
    }

    /// Fees execd booked for `intent`, over its fills.
    fn fees(&self, intent: &str) -> i64 {
        self.db(K::Execd)
            .query_row(
                "SELECT COALESCE(sum(fee_raw),0) FROM fills WHERE order_id=?1",
                [intent],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// Every event execd applied to `intent`, as stored.
    fn events(&self, intent: &str) -> Vec<String> {
        let db = self.db(K::Execd);
        let mut stmt = db
            .prepare(
                "SELECT event_json FROM execution_events WHERE intent_id=?1 ORDER BY causal_seq",
            )
            .unwrap();
        stmt.query_map([intent], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// Every three-arm result the driving processes priced ([`Rig::arms`]), one row an arm,
    /// by intent and arm.
    fn arm_rows(&self) -> Vec<String> {
        let mut rows: Vec<String> = self
            .arms
            .iter()
            .flat_map(|(intent, arms)| {
                arms.all().into_iter().map(move |result| {
                    format!(
                        "arm {intent}|{}|{}|{}|{}",
                        result.arm().code(),
                        serde_json::to_string(result).unwrap(),
                        arms.simulated_at_ns(),
                        arms.market_path_hash()
                    )
                })
            })
            .collect();
        rows.sort();
        rows
    }

    /// `(broker_fill_id, qty, price)` of every fill execd booked for `intent`.
    fn fills(&self, intent: &str) -> Vec<(String, i64, i64)> {
        let db = self.db(K::Execd);
        let mut stmt = db
            .prepare(
                "SELECT broker_fill_id,qty_raw,price_raw FROM fills \
                 WHERE order_id=?1 ORDER BY broker_fill_id",
            )
            .unwrap();
        stmt.query_map([intent], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// Shares the runtime holds, over every lot of the account.
    fn held(&self) -> i64 {
        self.db(K::Runtime)
            .query_row(
                "SELECT COALESCE(sum(qty_raw),0) FROM open_positions WHERE account_id=?1",
                [ACCOUNT],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// What two runs that end in the same market must agree on, whatever
    /// reconciles or restarts happened on the way: execd's orders and fills, the
    /// runtime's lots and capital.
    fn economics(&self) -> Vec<String> {
        let mut rows = Vec::new();
        let execd = self.db(K::Execd);
        let mut stmt = execd
            .prepare("SELECT order_id,state,filled_qty_raw FROM orders ORDER BY order_id")
            .unwrap();
        rows.extend(
            stmt.query_map([], |r| {
                Ok(format!(
                    "order {}|{}|{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?
                ))
            })
            .unwrap()
            .map(Result::unwrap),
        );
        let mut stmt = execd
            .prepare(
                "SELECT broker_fill_id,order_id,qty_raw,price_raw,fee_raw FROM fills \
                 ORDER BY broker_fill_id",
            )
            .unwrap();
        rows.extend(
            stmt.query_map([], |r| {
                Ok(format!(
                    "fill {}|{}|{}|{}|{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?
                ))
            })
            .unwrap()
            .map(Result::unwrap),
        );
        let runtime = self.db(K::Runtime);
        let mut stmt = runtime
            .prepare(
                "SELECT position_id,qty_raw,avg_price_raw FROM open_positions ORDER BY position_id",
            )
            .unwrap();
        rows.extend(
            stmt.query_map([], |r| {
                Ok(format!(
                    "lot {}|{}|{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?
                ))
            })
            .unwrap()
            .map(Result::unwrap),
        );
        rows.push(format!("capital {:?}", self.capital()));
        rows
    }
}

/// Flat seconds at `PRICE`, a touch of `LIMIT` at second 7 and a print through
/// it at second 8.
const LIMIT: i64 = PRICE - 100;

fn through_tape(instrument: &str) -> Vec<BarRow> {
    (0..20)
        .map(|second| match second {
            // A bar that reaches the limit and no further: its print at the
            // limit is a bar summary, which fills nothing.
            7 => bar(instrument, 7, (PRICE, PRICE, LIMIT, PRICE), 400),
            // A bar that trades through it (closes below its open: O, H, L, C).
            8 => bar(instrument, 8, (PRICE, PRICE, LIMIT - 100, LIMIT), 400),
            _ => flat(instrument, second),
        })
        .collect()
}

/// A resting LIMIT BUY fills only when a print trades through its price, at its
/// own price — never on a touch, and never before the second that trades
/// through is knowable, although the lake already holds it.
#[test]
fn a_resting_limit_fills_only_once_a_print_trades_through_it_and_never_earlier() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, sec(2));
    rig.enter(&instrument(), &["int-rest"], LIMIT);
    let submitted = rig.tick(&mut driver, sec(5) + 500_000_000);
    assert_eq!((submitted.submissions, submitted.fills), (1, 0));
    assert_eq!(rig.order_state("int-rest"), "ACK");

    // Seconds 5 and 6 print above the limit; second 7 touches it; second 8
    // trades through it but is not knowable until 09:00:09.2.
    for second in [6, 7, 8] {
        let report = rig.tick(&mut driver, sec(second) + 500_000_000);
        assert_eq!(report.polls, 1, "second {second}");
        assert_eq!(report.fills, 0, "second {second}");
        assert_eq!(rig.order_state("int-rest"), "ACK", "second {second}");
    }
    let filled = rig.tick(&mut driver, sec(9) + 500_000_000);
    assert_eq!(
        (filled.polls, filled.fills, filled.filled_qty),
        (1, 1, SHARES)
    );
    assert_eq!(rig.order_state("int-rest"), "FILLED");
    let fills = rig.fills("int-rest");
    assert_eq!(fills.len(), 1);
    assert_eq!(
        (fills[0].1, fills[0].2),
        (SHARES, LIMIT),
        "at its own limit"
    );
    assert_eq!(rig.held(), SHARES);
    assert!(
        filled.reconcile_run(),
        "the venue answered: truth handed back"
    );
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
    // Sealed: nothing more to ask.
    let after = rig.tick(&mut driver, sec(11));
    assert_eq!((after.polls, after.fills), (0, 0));
}

/// A protective MARKET SELL trades against the next print, priced with the
/// square-root impact and rounded against it, once the tape carries the
/// impact hints; before they are knowable it waits — the fill model's honest
/// answer — and fills at the first hinted point.
#[test]
fn a_protective_market_sell_waits_for_the_hints_and_then_trades_against_the_print() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..60)
            .map(|s| {
                if s == 8 {
                    bar(INSTRUMENT, 8, (PRICE, PRICE, LIMIT - 100, LIMIT), 400)
                } else {
                    flat(INSTRUMENT, s)
                }
            })
            .collect(),
    );
    // The last session before today becomes knowable only at 09:00:30.
    let mut history = history(INSTRUMENT, 21);
    history.last_mut().unwrap().pit_available_at_ns = sec(30);
    commit_daily(&rig.lake, history);
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, sec(2));
    rig.enter(&instrument(), &["int-lot"], LIMIT);
    for second in 5..=9 {
        rig.tick(&mut driver, sec(second) + 500_000_000);
    }
    assert_eq!(rig.order_state("int-lot"), "FILLED");

    let revision = rig.account_revision();
    let lot = rig.lot_revision("lot-int-lot");
    rig.commit(
        vec![exit("int-exit", "lot-int-lot", SHARES, None, revision, lot)],
        Vec::new(),
    );
    let submitted = rig.tick(&mut driver, sec(10) + 500_000_000);
    assert_eq!(submitted.submissions, 1);
    assert_eq!(rig.order_state("int-exit"), "ACK");
    let mut waited = 0;
    for second in 11..=30 {
        let report = rig.tick(&mut driver, sec(second) + 500_000_000);
        assert_eq!(report.fills, 0, "second {second}: no hint, no fill");
        waited += report.hints_missing();
    }
    assert!(waited > 0, "the points it waited on carried no hints");
    assert_eq!(rig.order_state("int-exit"), "ACK");
    // Second 30 is the first hinted second; knowable at 09:00:31.2.
    let traded = rig.tick(&mut driver, sec(31) + 500_000_000);
    assert_eq!((traded.fills, traded.filled_qty), (1, SHARES));
    assert_eq!(rig.order_state("int-exit"), "FILLED");
    let fills = rig.fills("int-exit");
    assert!(
        fills[0].2 < PRICE && fills[0].2 > PRICE - 1_000,
        "the print less impact, rounded down onto the grid: {}",
        fills[0].2
    );
    assert_eq!(fills[0].2 % 100, 0, "on the KRX grid");
    assert_eq!(rig.held(), 0, "the lot is closed");
}

/// A resting DAY order expires at the session close the tape states, and only
/// then: the venue's `CancelAck` releases the reservation.
#[test]
fn a_resting_order_expires_at_the_session_close() {
    let start = close_ns() - 12 * 60 * SECOND;
    let mut rig = Rig::at(start, None);
    let first = (start - open_ns()) / SECOND;
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (first..first + 120).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, start + 10 * SECOND);
    rig.enter(&instrument(), &["int-day"], PRICE - 1_000);
    rig.tick(&mut driver, start + 70 * SECOND);
    assert_eq!(rig.order_state("int-day"), "ACK");
    for at in [close_ns() - 5 * 60 * SECOND, close_ns() - SECOND] {
        rig.tick(&mut driver, at);
        assert_eq!(rig.order_state("int-day"), "ACK");
    }
    let (_, reserved) = rig.capital();
    assert!(reserved > 0);
    let closed = rig.tick(&mut driver, close_ns());
    assert_eq!(closed.feed.markers, 1);
    assert_eq!(rig.order_state("int-day"), "CANCELLED");
    assert_eq!(
        rig.capital(),
        (OPENING, 0),
        "released by the venue's CancelAck"
    );
}

/// 정민님 결정 ⑦: a protective sell for the KRX after-market passes
/// preflight inside the after-market's window (16:00–20:00 KST) with the
/// tape still at the regular close, rests until an after-market minute that
/// ended after it is on the tape, and fills there — never on a regular point,
/// never on a minute not yet knowable.
#[test]
fn an_after_market_protective_sell_fills_on_the_after_market_tape() {
    // The entry in continuous trading (15:15): a regular order in the closing
    // call (15:20–15:30) is SESSION_CLOSED.
    let start = close_ns() - 15 * 60 * SECOND;
    let mut rig = Rig::at(start, None);
    let first = (start - open_ns()) / SECOND;
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (first..first + 60)
            .map(|s| {
                if s == first + 8 {
                    bar(INSTRUMENT, s, (PRICE, PRICE, LIMIT - 100, LIMIT), 400)
                } else {
                    flat(INSTRUMENT, s)
                }
            })
            .collect(),
    );
    commit_daily(&rig.lake, history(INSTRUMENT, 21));
    // The after-market minute 16:05, received as it ended.
    let minute = open_ns() + (7 * 3_600 + 5 * 60) * SECOND;
    let domain = bars_partition_bucketed(
        MarketId::Kr,
        Timeframe::M1,
        &day().to_string(),
        INSTRUMENT,
        INTRADAY_DEFAULT_BUCKETS,
    )
    .unwrap();
    let partition = stock_lake::layout::from_domain_partition("bars", &domain).unwrap();
    let mut row = bar(
        INSTRUMENT,
        0,
        (PRICE - 300, PRICE - 200, PRICE - 600, PRICE - 500),
        4_000,
    );
    row.ts_ns = minute;
    row.pit_available_at_ns = minute + 60 * SECOND;
    row.ingested_at_ns = Some(minute + 60 * SECOND);
    LakeWriter::for_dataset(
        &rig.lake,
        "execd-driver-after-market",
        stock_stream::tape::TAPE_EXT_DATASET,
        Timeframe::M1,
    )
    .commit(&CommitUnit {
        partition,
        rows: vec![row],
        source_revisions: Vec::new(),
    })
    .unwrap();

    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, start + 2 * SECOND);
    rig.enter(&instrument(), &["int-lot"], LIMIT);
    for second in 5..=12 {
        rig.tick(&mut driver, start + second * SECOND + 500_000_000);
    }
    assert_eq!(rig.order_state("int-lot"), "FILLED");

    let submitted = minute + 30 * SECOND;
    rig.to(submitted);
    let revision = rig.account_revision();
    let lot = rig.lot_revision("lot-int-lot");
    let mut plan = exit("int-exit", "lot-int-lot", SHARES, None, revision, lot);
    plan.session = stock_execution::OrderSession::KrxAfterMarket;
    rig.commit(vec![plan], Vec::new());
    // The commit's frame took the clock's next nanosecond: the drive is a
    // second on, still inside the 16:05 minute.
    let sent = rig.tick(&mut driver, submitted + SECOND);
    assert_eq!(sent.submissions, 1, "inside the window: {sent:?}");
    assert_eq!(sent.fills, 0, "the 16:05 minute has not ended");
    assert_eq!(rig.order_state("int-exit"), "ACK");

    let landed = rig.tick(&mut driver, minute + 61 * SECOND);
    assert_eq!(landed.fills, 1, "{landed:?}");
    assert_eq!(rig.order_state("int-exit"), "FILLED");
    let fills = rig.fills("int-exit");
    assert!(
        fills[0].2 <= PRICE - 500 && fills[0].2 > PRICE - 1_500,
        "the after-market close less impact: {}",
        fills[0].2
    );
}

/// 정민님 결정 ⑦ D7: a protective sell for NXT's after-market is priced on
/// NXT's own minutes (`bars_nxt`), never on the KRX after-market's minute
/// (`bars_rest_ext`) printed at the same instant, and a KRX after-market sell
/// never on NXT's — each on its own tape. NXT's after-market fills on its own
/// before KRX's opens (15:50), and KRX's closing-price minutes, which NXT's
/// window holds, never reach the instrument's own tape.
///
/// Needs `bars_nxt` registered with the lake (`stock_lake::schema`, 064e5b941).
#[test]
fn an_nxt_protective_sell_fills_on_nxts_own_tape_and_a_krx_one_on_krxs() {
    let shared = Temp::new();
    let lake = shared.0.join("lake");
    std::fs::create_dir_all(&lake).unwrap();
    // The entry in continuous trading (15:15), as the KRX after-market golden.
    let start = close_ns() - 15 * 60 * SECOND;
    let first = (start - open_ns()) / SECOND;
    commit_rows(
        &lake,
        &s1_partition(INSTRUMENT),
        (first..first + 60)
            .map(|s| {
                if s == first + 8 {
                    bar(INSTRUMENT, s, (PRICE, PRICE, LIMIT - 100, LIMIT), 400)
                } else {
                    flat(INSTRUMENT, s)
                }
            })
            .collect(),
    );
    commit_daily(&lake, history(INSTRUMENT, 21));
    // `hour:minute` KST of `day()`.
    let at = |hour: i64, minute: i64| open_ns() + ((hour - 9) * 3_600 + minute * 60) * SECOND;
    // A falling minute from `open` (close `open − 200` at its last point, 45 s
    // in), received as it ended.
    let falling = |hour: i64, minute: i64, open: i64| {
        let mut row = bar(
            INSTRUMENT,
            0,
            (open, open + 100, open - 300, open - 200),
            4_000,
        );
        row.ts_ns = at(hour, minute);
        row.pit_available_at_ns = at(hour, minute) + 60 * SECOND;
        row.ingested_at_ns = Some(at(hour, minute) + 60 * SECOND);
        row
    };
    let domain = bars_partition_bucketed(
        MarketId::Kr,
        Timeframe::M1,
        &day().to_string(),
        INSTRUMENT,
        INTRADAY_DEFAULT_BUCKETS,
    )
    .unwrap();
    let partition = stock_lake::layout::from_domain_partition("bars", &domain).unwrap();
    for (dataset, rows) in [
        (
            stock_host::composition::extended_tape::NXT_DATASET,
            vec![
                // A point on the NXT tape before the first sell's preflight
                // reads it.
                falling(15, 45, PRICE - 1_800),
                falling(15, 50, PRICE - 2_800),
                falling(16, 5, PRICE - 5_800),
            ],
        ),
        (
            stock_stream::tape::TAPE_EXT_DATASET,
            vec![
                // KRX's closing-price session: no after-market print.
                falling(15, 50, PRICE + 2_000),
                falling(16, 5, PRICE - 300),
            ],
        ),
    ] {
        LakeWriter::for_dataset(&lake, "execd-driver-nxt", dataset, Timeframe::M1)
            .commit(&CommitUnit {
                partition: partition.clone(),
                rows,
                source_revisions: Vec::new(),
            })
            .unwrap();
    }

    // One rig over the lake: the entry, then a protective sell of the whole
    // lot for `session` committed at `submitted`, half a minute into the
    // minute it fills on. Answers its fill price, and the last instants of the
    // instrument's own tape and of its NXT tape.
    let run = |session: stock_execution::OrderSession, submitted: i64| {
        let mut rig = Rig::at(start, Some(&lake));
        let mut driver = driver(&lake);
        rig.tick(&mut driver, start + 2 * SECOND);
        rig.enter(&instrument(), &["int-lot"], LIMIT);
        for second in 5..=12 {
            rig.tick(&mut driver, start + second * SECOND + 500_000_000);
        }
        assert_eq!(rig.order_state("int-lot"), "FILLED");
        rig.to(submitted);
        let revision = rig.account_revision();
        let lot = rig.lot_revision("lot-int-lot");
        let mut plan = exit("int-exit", "lot-int-lot", SHARES, None, revision, lot);
        plan.session = session;
        rig.commit(vec![plan], Vec::new());
        // The commit's frame took the clock's next nanosecond: the drive is a
        // second on, still inside the minute.
        let sent = rig.tick(&mut driver, submitted + SECOND);
        assert_eq!(sent.submissions, 1, "{session:?}: {sent:?}");
        assert_eq!(sent.fills, 0, "{session:?}: the minute has not ended");
        assert_eq!(rig.order_state("int-exit"), "ACK");
        let landed = rig.tick(&mut driver, submitted + 31 * SECOND);
        assert_eq!(landed.fills, 1, "{session:?}: {landed:?}");
        assert_eq!(rig.order_state("int-exit"), "FILLED");
        let feed = driver.feed();
        (
            rig.fills("int-exit")[0].2,
            feed.last_point_ns(&instrument()),
            feed.nxt_last_point_ns(&instrument()),
        )
    };

    // NXT's after-market before KRX's opens: NXT's 15:50 minute (close
    // PRICE − 3,000).
    let (price, own, nxt) = run(
        stock_execution::OrderSession::NxtAfter,
        at(15, 50) + 30 * SECOND,
    );
    assert!(
        price <= PRICE - 3_000 && price > PRICE - 4_000,
        "NXT's 15:50 close less impact: {price}"
    );
    assert_eq!(
        own,
        Some(close_ns()),
        "the own tape ends at the regular close: KRX's 15:50 closing-price minute is not on it"
    );
    assert_eq!(nxt, Some(at(15, 50) + 45 * SECOND), "NXT's 15:50 minute");

    // 16:05, both after-markets open, each minute at its own price: NXT's
    // closes PRICE − 6,000, KRX's PRICE − 500.
    let (price, _, nxt) = run(
        stock_execution::OrderSession::NxtAfter,
        at(16, 5) + 30 * SECOND,
    );
    assert!(
        price <= PRICE - 6_000 && price > PRICE - 7_000,
        "NXT's 16:05 close less impact, not KRX's: {price}"
    );
    assert_eq!(nxt, Some(at(16, 5) + 45 * SECOND));
    let (price, own, _) = run(
        stock_execution::OrderSession::KrxAfterMarket,
        at(16, 5) + 30 * SECOND,
    );
    assert!(
        price <= PRICE - 500 && price > PRICE - 1_500,
        "KRX's 16:05 close less impact, not NXT's: {price}"
    );
    assert_eq!(own, Some(at(16, 5) + 45 * SECOND));
}

/// O-30 (safety audit 4): sixteen drives refused before any broker — entries waiting for their
/// market — take the queue's drives of the tick, never the working orders' polls: a working
/// order is still asked about on that tick.
#[test]
fn refused_drives_do_not_take_the_working_orders_polls() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    commit_rows(
        &rig.lake,
        &s1_partition(OTHER),
        (0..10).map(|s| flat(OTHER, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, sec(2));
    rig.reconcile_empty(&other());
    rig.enter(&instrument(), &["int-poll"], LIMIT - 1_000);
    rig.tick(&mut driver, sec(3));
    let names: Vec<String> = (0..20).map(|n| format!("int-{n:02}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(rig.enter(&other(), &refs, PRICE).len(), 20);
    // The tape does not carry OTHER yet: every one of its drives is refused.
    let report = rig.tick(&mut driver, sec(4) + 500_000_000);
    assert_eq!(report.refused.len(), MAX_DRIVES_PER_TICK, "{report:?}");
    assert_eq!(
        report.polls, 1,
        "the working order is still asked: {report:?}"
    );
}

/// A working order is asked about at most once per poll interval.
#[test]
fn a_working_order_is_asked_about_at_most_once_per_interval() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, sec(2));
    rig.enter(&instrument(), &["int-poll"], LIMIT - 1_000);
    rig.tick(&mut driver, sec(3));
    let asked = rig.tick(&mut driver, sec(4) + 500_000_000);
    assert_eq!(asked.polls, 1);
    let soon = rig.tick(&mut driver, sec(5) + 499_999_999);
    assert_eq!(soon.polls, 0, "one nanosecond short of the interval");
    let due = rig.tick(&mut driver, sec(5) + 500_000_000);
    assert_eq!(due.polls, 1);
}

/// An execd that restarts while an order rests continues exactly as the one
/// that did not: the venue seats execd's book back — the order's plan and its
/// submission instant — rebuilds the tape, and prices the order into the same
/// fill, and the three arms it prices when the order seals are the same.
#[test]
fn a_restarted_execd_prices_a_resting_order_exactly_as_the_uninterrupted_one() {
    let shared = Temp::new();
    let lake = shared.0.join("lake");
    std::fs::create_dir_all(&lake).unwrap();
    commit_rows(&lake, &s1_partition(INSTRUMENT), through_tape(INSTRUMENT));
    let run = |restart: bool| {
        let mut rig = Rig::at(open_ns() - 60 * SECOND, Some(&lake));
        let mut driver = driver(&lake);
        rig.tick(&mut driver, sec(2));
        rig.enter(&instrument(), &["int-restart"], LIMIT);
        rig.tick(&mut driver, sec(5) + 500_000_000);
        rig.tick(&mut driver, sec(6) + 500_000_000);
        if restart {
            drop(driver);
            rig.to(sec(7));
            rig.restart_execd();
            driver = self::driver(&lake);
        }
        let mut reports = Vec::new();
        for second in 7..=10 {
            reports.push(rig.tick(&mut driver, sec(second) + 500_000_000));
        }
        (
            rig.economics(),
            rig.arm_rows(),
            reports,
            rig.order_state("int-restart"),
        )
    };
    let (straight, straight_arms, _, state) = run(false);
    let (restarted, restarted_arms, reports, restarted_state) = run(true);
    assert_eq!(state, "FILLED");
    assert_eq!(restarted_state, "FILLED");
    assert_eq!(
        straight, restarted,
        "the same fill, the same lot, the same capital"
    );
    assert_eq!(straight_arms.len(), 3);
    assert_eq!(straight_arms, restarted_arms, "the same three arms");
    // The order was working at the restart: the restarted venue priced its triple when it
    // sealed.
    assert_eq!(reports[0].restored_orders, 1);
    assert!(reports.iter().all(|report| report.refused.is_empty()));
}

/// The whole-book reconcile — the Shadow venue's answer to "reconcile pending
/// broker state" — finds execd's book and the venue's in agreement through an
/// order's life (empty, working, filled) and after a restart seats the book
/// back; and it names every disagreement when one book lacks what the other
/// holds: the order, its position and the account's cash.
#[test]
fn the_whole_book_reconcile_agrees_through_an_orders_life_and_names_what_one_book_lacks() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let mut driver = driver(&rig.lake);
    let judge = |rig: &mut Rig, driver: &ExecdDriver| {
        let book = rig.execd().execution_book().unwrap();
        driver.reconcile_book(&book).unwrap()
    };
    rig.tick(&mut driver, sec(2));
    let empty = judge(&mut rig, &driver);
    assert!(empty.matched(), "{:?}", empty.divergences);
    assert_eq!(
        (empty.accounts, empty.orders, empty.working, empty.positions),
        (1, 0, 0, 0)
    );

    rig.enter(&instrument(), &["int-book"], LIMIT);
    rig.tick(&mut driver, sec(5) + 500_000_000);
    assert_eq!(rig.order_state("int-book"), "ACK");
    let working = judge(&mut rig, &driver);
    assert!(working.matched(), "{:?}", working.divergences);
    assert_eq!(
        (working.orders, working.working, working.positions),
        (1, 1, 1)
    );

    for second in 6..=9 {
        rig.tick(&mut driver, sec(second) + 500_000_000);
    }
    assert_eq!(rig.order_state("int-book"), "FILLED");
    let filled = judge(&mut rig, &driver);
    assert!(filled.matched(), "{:?}", filled.divergences);
    assert_eq!((filled.orders, filled.working, filled.positions), (1, 0, 1));

    // A restarted venue seats execd's book back on its first tick.
    let mut restarted = self::driver(&rig.lake);
    let lost = judge(&mut rig, &restarted);
    assert!(!lost.matched());
    assert_eq!(lost.divergences.len(), 3, "{:?}", lost.divergences);
    assert_eq!(
        lost.divergences[0],
        "order int-book: execd holds it (FILLED), the venue does not"
    );
    assert_eq!(
        lost.divergences[1],
        format!("position {ACCOUNT}/{INSTRUMENT}: execd {SHARES} vs venue 0")
    );
    // Execd's cash is the opening less the fill's notional and fee.
    let paid = SHARES * LIMIT;
    let cash = &lost.divergences[2];
    assert!(
        cash.starts_with(&format!("cash {ACCOUNT}: execd "))
            && cash.ends_with(&format!(" vs venue {OPENING} (raw, scale 0)")),
        "{cash}"
    );
    let execd_cash: i64 = cash
        .trim_start_matches(&format!("cash {ACCOUNT}: execd "))
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        execd_cash <= OPENING - paid && execd_cash > OPENING - paid - FEE_BUDGET,
        "{cash}"
    );
    rig.tick(&mut restarted, sec(11));
    let seated = judge(&mut rig, &restarted);
    assert!(seated.matched(), "{:?}", seated.divergences);

    // Execd without the order the venue holds: named the other way round.
    let blind = restarted.reconcile_book(&[]).unwrap();
    assert_eq!(
        blind.divergences[0],
        "order int-book: the venue holds it (FILLED), execd does not"
    );
    assert_eq!(
        blind.divergences[1],
        format!("position {ACCOUNT}/{INSTRUMENT}: execd 0 vs venue {SHARES}")
    );
    assert!(
        blind.divergences[2].starts_with(&format!("cash {ACCOUNT}: execd {OPENING} vs venue "))
    );
}

/// An order preflight refused never reached the venue; the venue's complete
/// answer rightly omits it, and the instrument's truth stays `MATCHED`.
#[test]
fn an_order_refused_at_preflight_never_diverges_its_instrument() {
    let start = close_ns() - 60 * SECOND;
    let mut rig = Rig::at(start, None);
    let first = (start - open_ns()) / SECOND - 15 * 60;
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (first..first + 30).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    let closed = rig.tick(&mut driver, close_ns() + 5 * SECOND);
    assert_eq!(closed.feed.markers, 1);
    rig.enter(&instrument(), &["int-late"], PRICE);
    let refused = rig.tick(&mut driver, close_ns() + 6 * SECOND);
    assert_eq!((refused.intents_driven, refused.submissions), (1, 0));
    assert_eq!(rig.order_state("int-late"), "REJECTED");
    let later = rig.tick(&mut driver, close_ns() + 11 * SECOND);
    assert!(later.reconcile_run());
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
    assert_eq!(rig.truth(K::Execd, INSTRUMENT).as_deref(), Some("MATCHED"));
}

// ── the venue's account book ────────────────────────────────────────────────

/// A Shadow account is declared, never defaulted: a blank id, negative cash
/// and an account declared twice are refused (zero cash is an opening), and a
/// venue that already books the account with other cash refuses the driver.
#[test]
fn shadow_accounts_are_declared_once_with_cash_that_is_not_negative() {
    let config = ShadowAccountConfig::new();
    assert!(config.clone().with_account(" ", money(1)).is_err());
    assert!(config.clone().with_account(ACCOUNT, money(-1)).is_err());
    let one = config.with_account(ACCOUNT, money(0)).unwrap();
    assert!(one.clone().with_account(ACCOUNT, money(0)).is_err());
    assert_eq!(
        one.accounts().collect::<Vec<_>>(),
        vec![(ACCOUNT, money(0))]
    );

    let dir = Temp::new();
    let feed = || feed_over(&dir.0, Box::new(NoImpactHints));
    let mut other_cash = shadow_venue();
    other_cash
        .open_account(ACCOUNT, money(OPENING + 1))
        .unwrap();
    assert!(ExecdDriver::new(other_cash, feed(), &accounts()).is_err());
    let mut same_cash = shadow_venue();
    same_cash.open_account(ACCOUNT, money(OPENING)).unwrap();
    let driver = ExecdDriver::new(same_cash, feed(), &accounts()).unwrap();
    let book = driver.venue().account(ACCOUNT).unwrap();
    assert_eq!(
        (
            book.snapshot().cash_available().raw(),
            book.snapshot().cash_reserved().raw(),
            book.snapshot().revision(),
            book.snapshot().position_revision(),
        ),
        (OPENING, 0, 0, 0)
    );
    assert_eq!(book.truth(), Quality::Healthy);
}

/// The round trip the runner's planner and position manager rely on: an entry
/// decided on a new lot (revision `0`) and, once it filled, a manage exit
/// decided on the lot's `open_positions.state_revision` both pass preflight
/// against the venue's own book. The venue's account follows its own fills:
/// the working entry holds its notional, the fill moves the cash and opens the
/// lot at revision `1`.
#[test]
fn a_planner_entry_and_a_manage_exit_pass_preflight_against_the_venues_own_book() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let mut driver = driver(&rig.lake);
    let lot = LotId::new("lot-int-e2e").unwrap();
    rig.tick(&mut driver, sec(2));
    assert_eq!(
        driver
            .venue()
            .account(ACCOUNT)
            .unwrap()
            .snapshot()
            .position_revision_of(&lot),
        0,
        "a lot with no fill"
    );

    rig.enter(&instrument(), &["int-e2e"], LIMIT);
    rig.tick(&mut driver, sec(5) + 500_000_000);
    assert_eq!(
        rig.order_state("int-e2e"),
        "ACK",
        "{:?}",
        rig.events("int-e2e")
    );
    let working = driver.venue().account(ACCOUNT).unwrap();
    assert_eq!(
        (
            working.snapshot().cash_available().raw(),
            working.snapshot().cash_reserved().raw()
        ),
        (OPENING, SHARES * LIMIT),
        "a working BUY holds its notional at its limit"
    );

    for second in 6..=9 {
        rig.tick(&mut driver, sec(second) + 500_000_000);
    }
    assert_eq!(rig.order_state("int-e2e"), "FILLED");
    let filled = driver.venue().account(ACCOUNT).unwrap();
    assert_eq!(
        (
            filled.snapshot().cash_available().raw(),
            filled.snapshot().cash_reserved().raw(),
            filled.snapshot().revision(),
            filled.snapshot().position_revision_of(&lot),
        ),
        (OPENING - SHARES * LIMIT - rig.fees("int-e2e"), 0, 1, 1)
    );
    assert_eq!(
        driver.venue().position(ACCOUNT, &instrument()).unwrap(),
        qty(SHARES)
    );
    assert_eq!(rig.lot_revision("lot-int-e2e"), 1);

    let revision = rig.account_revision();
    let position_revision = rig.lot_revision("lot-int-e2e");
    rig.commit(
        vec![exit(
            "int-manage",
            "lot-int-e2e",
            SHARES,
            Some(PRICE),
            revision,
            position_revision,
        )],
        Vec::new(),
    );
    let submitted = rig.tick(&mut driver, sec(10) + 500_000_000);
    assert_eq!(submitted.submissions, 1, "{:?}", rig.events("int-manage"));
    assert_eq!(rig.order_state("int-manage"), "ACK");
    assert!(
        rig.events("int-manage")
            .iter()
            .all(|event| !event.contains("PreflightDenied")),
        "{:?}",
        rig.events("int-manage")
    );
}

/// The next boundary: an exit decided on the lot before its fill (revision
/// `0`) reaches the venue after it and is refused as stale, naming the lot.
#[test]
fn an_exit_decided_before_its_lots_fill_is_refused_as_stale() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, sec(2));
    rig.enter(&instrument(), &["int-e2e"], LIMIT);
    for second in 5..=9 {
        rig.tick(&mut driver, sec(second) + 500_000_000);
    }
    assert_eq!(rig.order_state("int-e2e"), "FILLED");

    let revision = rig.account_revision();
    rig.commit(
        vec![exit(
            "int-stale",
            "lot-int-e2e",
            SHARES,
            Some(PRICE),
            revision,
            0,
        )],
        Vec::new(),
    );
    let refused = rig.tick(&mut driver, sec(10) + 500_000_000);
    assert_eq!((refused.intents_driven, refused.submissions), (1, 0));
    assert_eq!(rig.order_state("int-stale"), "REJECTED");
    let events = rig.events("int-stale");
    assert!(
        events
            .iter()
            .any(|event| event.contains("STALE_POSITION_REVISION")
                && event.contains("lot lot-int-e2e is at 1")),
        "{events:?}"
    );
}

/// A lot's revision is the number of fills applied to it, on both books: the
/// events of another order on the instrument — its preflight, submission,
/// acknowledgement, the reconciles that restate it while it works, and its
/// fill on another lot — leave the first lot's `open_positions.state_revision`
/// where its own fill put it, so a manage exit decided on it afterwards still
/// passes preflight against the venue's book, which counts the same fills.
#[test]
fn another_orders_events_leave_a_lots_revision_and_its_manage_exit_passes() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let mut driver = driver(&rig.lake);
    rig.tick(&mut driver, sec(2));
    rig.enter(&instrument(), &["int-first"], LIMIT);
    for second in 5..=9 {
        rig.tick(&mut driver, sec(second) + 500_000_000);
    }
    assert_eq!(rig.order_state("int-first"), "FILLED");
    assert_eq!(rig.lot_revision("lot-int-first"), 1);

    // A second entry on the instrument, above every print: it works for a
    // tick, is restated, and fills on the next print through it.
    rig.enter(&instrument(), &["int-second"], PRICE + 100);
    for second in 10..=12 {
        rig.tick(&mut driver, sec(second) + 500_000_000);
    }
    assert_eq!(rig.order_state("int-second"), "FILLED");
    assert_eq!(rig.lot_revision("lot-int-first"), 1, "only its own fill");
    assert_eq!(rig.lot_revision("lot-int-second"), 1);
    let book = driver.venue().account(ACCOUNT).unwrap();
    for lot in ["lot-int-first", "lot-int-second"] {
        assert_eq!(
            book.snapshot()
                .position_revision_of(&LotId::new(lot).unwrap()),
            1,
            "{lot}"
        );
    }

    let revision = rig.account_revision();
    let position_revision = rig.lot_revision("lot-int-first");
    rig.commit(
        vec![exit(
            "int-manage",
            "lot-int-first",
            SHARES,
            Some(PRICE),
            revision,
            position_revision,
        )],
        Vec::new(),
    );
    let submitted = rig.tick(&mut driver, sec(13) + 500_000_000);
    assert_eq!(submitted.submissions, 1, "{:?}", rig.events("int-manage"));
    assert_eq!(rig.order_state("int-manage"), "ACK");
}

// ── the book on the tape ────────────────────────────────────────────────────

/// The venue's quote tolerance (`venue()`'s `StaleThresholds::quote_ns`): the
/// book on the tape is held to the same number.
const BOOK_TOLERANCE: i64 = 60 * SECOND;

/// The collector's end-of-second book of second `second`, `(price, size)` a
/// side: the book's event 100 ms into its second, received 100 ms later.
fn book_row(second: i64, bid: (i64, i64), ask: (i64, i64)) -> QuoteRow {
    QuoteRow {
        instrument_id: INSTRUMENT.to_string(),
        market: "KR".to_string(),
        venue: "KRX".to_string(),
        ts_ns: sec(second),
        occurred_at_ns: sec(second) + 100_000_000,
        bid_price: Some(bid.0),
        bid_size: Some(bid.1),
        ask_price: Some(ask.0),
        ask_size: Some(ask.1),
        price_scale: Some(0),
        quality: QuoteQualityKind::Normal,
        pit_available_at_ns: sec(second) + 200_000_000,
        ingested_at_ns: sec(second) + 200_000_000,
        source_id: SOURCE_ID.to_string(),
        revision: 0,
        bid_depth: None,
        ask_depth: None,
        ladder: None,
    }
}

/// An empty book of second `second`: nothing quoted on either side.
fn empty_book(second: i64) -> QuoteRow {
    QuoteRow {
        bid_price: None,
        bid_size: None,
        ask_price: None,
        ask_size: None,
        price_scale: None,
        quality: QuoteQualityKind::Empty,
        ..book_row(second, (1, 1), (1, 1))
    }
}

/// Commits `rows` to `INSTRUMENT`'s partition of the `quotes` dataset, as the
/// collector's own writer does.
fn commit_book(lake: &Path, rows: Vec<QuoteRow>) {
    QuoteWriter::new(lake, "execd-driver-golden")
        .commit(&QuoteCommitUnit {
            partition: quotes_partition(
                MarketId::Kr,
                &day().to_string(),
                INSTRUMENT,
                INTRADAY_DEFAULT_BUCKETS,
            )
            .unwrap(),
            rows,
            source_revisions: Vec::new(),
        })
        .unwrap();
}

/// [`driver`] with the lake's book on its tape — the runner's own reader
/// (`LakeQuotes`), held to the venue's tolerance — as `ShadowExecd` builds it
/// from a `LAKE` book. The same reader states the VI lane, so the
/// collector's VI poll answers clear every 10 s from 08:59:50 through the
/// scenarios' last second, as it polls an instrument with a position or a
/// pending order: without it every point's VI is unknown (`MISSING`).
fn booked_driver(lake: &Path) -> ExecdDriver {
    vi_tape::commit_vi(lake, vi_tape::every_10s(-10, 120, "N"));
    vi_driver(lake)
}

/// [`booked_driver`] over whatever VI lane the lake already holds.
fn vi_driver(lake: &Path) -> ExecdDriver {
    let feed = feed_over(lake, Box::new(LakeDailyHints::new(lake, MarketId::Kr)))
        .with_book(
            Box::new(LakeQuotes::new(lake)),
            Box::new(LakeQuotes::new(lake)),
            BOOK_TOLERANCE,
        )
        .unwrap();
    let mut driver = ExecdDriver::new(shadow_venue(), feed, &accounts()).unwrap();
    driver.watch(ACCOUNT, instrument());
    driver
}

/// `(tick, report)` of every tick of a scenario, one JSON line each, left in
/// `target/tmp/execd_driver/<name>.jsonl` for a person to read again.
fn artifact(name: &str, reports: &[(String, DriverReport)]) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("execd_driver");
    std::fs::create_dir_all(&dir).unwrap();
    let mut lines = String::new();
    for (tick, report) in reports {
        lines.push_str(&serde_json::json!({ "tick": tick, "report": report }).to_string());
        lines.push('\n');
    }
    std::fs::write(dir.join(format!("{name}.jsonl")), lines).unwrap();
}

impl Rig {
    /// `precision_tier` of `intent`'s REALISTIC arm, once the order sealed.
    fn realistic_precision(&self, intent: &str) -> String {
        self.arms[intent]
            .get(Arm::Realistic)
            .precision_tier()
            .code()
            .to_owned()
    }
}

/// Seconds `0..seconds` flat at `PRICE`, second 8 trading through `LIMIT`.
fn tape_through(seconds: i64) -> Vec<BarRow> {
    (0..seconds)
        .map(|second| match second {
            8 => bar(INSTRUMENT, 8, (PRICE, PRICE, LIMIT - 100, LIMIT), 400),
            _ => flat(INSTRUMENT, second),
        })
        .collect()
}

/// The lot `int-lot` of `SHARES`, bought at `LIMIT` on the second-8 print
/// through it, then a MARKET SELL of it for `purpose` committed before
/// second `sell_at`.5 and ticked for `after` more seconds: every tick's
/// report, by name.
fn sell_on_the_book(
    rig: &mut Rig,
    driver: &mut ExecdDriver,
    purpose: Purpose,
    sell_at: i64,
    after: i64,
) -> Vec<(String, DriverReport)> {
    let mut reports = vec![("open".to_string(), rig.tick(driver, sec(2)))];
    rig.enter(&instrument(), &["int-lot"], LIMIT);
    for second in 5..=9 {
        reports.push((
            format!("entry-{second}"),
            rig.tick(driver, sec(second) + 500_000_000),
        ));
    }
    assert_eq!(rig.order_state("int-lot"), "FILLED");
    let revision = rig.account_revision();
    let lot = rig.lot_revision("lot-int-lot");
    let mut sell = exit("int-sell", "lot-int-lot", SHARES, None, revision, lot);
    sell.purpose = purpose;
    rig.commit(vec![sell], Vec::new());
    for second in sell_at..=sell_at + after {
        reports.push((
            format!("sell-{second}"),
            rig.tick(driver, sec(second) + 500_000_000),
        ));
    }
    reports
}

/// A discretionary MARKET SELL passes preflight check 13 on the book the tape
/// carries and trades against it — the bid less the square-root impact of its
/// ten shares (a few won), rounded down onto the 100-won grid — so the
/// REALISTIC arm rests on the quote. With the book source and no book
/// committed, the same sell is refused `QUOTE_REQUIRED`, as on a bars-only
/// tape. Both runs' driver reports are left in
/// `target/tmp/execd_driver/book_market_sell{,_without_book}.jsonl`.
#[test]
fn a_discretionary_market_sell_trades_against_the_book_and_without_one_is_refused() {
    const BID: i64 = PRICE - 500;
    let mut rig = Rig::new();
    commit_rows(&rig.lake, &s1_partition(INSTRUMENT), tape_through(20));
    commit_daily(&rig.lake, history(INSTRUMENT, 21));
    commit_book(
        &rig.lake,
        (0..20)
            .map(|second| book_row(second, (BID, 400), (PRICE, 400)))
            .collect(),
    );
    let mut driver = booked_driver(&rig.lake);
    let reports = sell_on_the_book(&mut rig, &mut driver, Purpose::Exit, 10, 3);
    artifact("book_market_sell", &reports);

    let events = rig.events("int-sell");
    assert!(
        events
            .iter()
            .all(|event| !event.contains("PreflightDenied")),
        "{events:?}"
    );
    assert_eq!(rig.order_state("int-sell"), "FILLED");
    let fills = rig.fills("int-sell");
    assert_eq!(fills.len(), 1, "the bid shows 400: one fill");
    assert_eq!(
        (fills[0].1, fills[0].2),
        (SHARES, BID - 100),
        "the bid less its impact, rounded down onto the grid — not the print"
    );
    assert_eq!(rig.realistic_precision("int-sell"), "QUOTE");
    assert_eq!(rig.held(), 0, "the lot is closed");
    assert!(
        reports
            .iter()
            .all(|(_, report)| report.feed.degraded.is_empty()),
        "the book was read at every point"
    );
    assert!(
        reports
            .iter()
            .any(|(_, report)| report.feed.points_quoted > 0)
    );

    let mut bare = Rig::new();
    commit_rows(&bare.lake, &s1_partition(INSTRUMENT), tape_through(20));
    commit_daily(&bare.lake, history(INSTRUMENT, 21));
    let mut driver = booked_driver(&bare.lake);
    let reports = sell_on_the_book(&mut bare, &mut driver, Purpose::Exit, 10, 1);
    artifact("book_market_sell_without_book", &reports);
    assert_eq!(bare.order_state("int-sell"), "REJECTED");
    let events = bare.events("int-sell");
    assert!(
        events.iter().any(|event| event.contains("QUOTE_REQUIRED")),
        "{events:?}"
    );
    assert!(
        reports
            .iter()
            .all(|(_, report)| report.feed.points_quoted == 0)
    );
}

/// A LIMIT BUY at the offer meets the book at its own price: it takes what the
/// offer displays there, point by point and never more, each fill at its limit
/// — where a bars-only tape prints only at the limit, and a bar summary at the
/// limit fills nothing (`realistic_fill.v3`). Left in
/// `target/tmp/execd_driver/book_limit_at_offer{,_without_book}.jsonl`.
#[test]
fn a_limit_buy_at_the_offer_takes_what_the_book_shows_at_its_price() {
    const OFFER: i64 = 4;
    let run = |book: bool, name: &str| {
        let mut rig = Rig::new();
        commit_rows(
            &rig.lake,
            &s1_partition(INSTRUMENT),
            (0..20).map(|second| flat(INSTRUMENT, second)).collect(),
        );
        if book {
            commit_book(
                &rig.lake,
                (0..20)
                    .map(|second| book_row(second, (PRICE - 100, 50), (PRICE, OFFER)))
                    .collect(),
            );
        }
        let mut driver = booked_driver(&rig.lake);
        let mut reports = vec![("open".to_string(), rig.tick(&mut driver, sec(2)))];
        rig.enter(&instrument(), &["int-offer"], PRICE);
        for second in 5..=9 {
            reports.push((
                format!("tick-{second}"),
                rig.tick(&mut driver, sec(second) + 500_000_000),
            ));
        }
        artifact(name, &reports);
        rig
    };

    let booked = run(true, "book_limit_at_offer");
    assert_eq!(booked.order_state("int-offer"), "FILLED");
    let fills = booked.fills("int-offer");
    let mut sizes: Vec<i64> = fills.iter().map(|fill| fill.1).collect();
    sizes.sort_unstable();
    assert_eq!(
        sizes,
        [SHARES - 2 * OFFER, OFFER, OFFER],
        "the offer shows four a point: 4, 4, then the last 2"
    );
    assert!(fills.iter().all(|fill| fill.2 == PRICE), "at its own price");
    assert_eq!(booked.realistic_precision("int-offer"), "QUOTE");

    let bare = run(false, "book_limit_at_offer_without_book");
    assert_eq!(bare.order_state("int-offer"), "ACK", "it rests");
    assert!(bare.fills("int-offer").is_empty());
}

impl Rig {
    /// The warnings preflight recorded on `intent`'s `PreflightPassed` event.
    fn preflight_warnings(&self, intent: &str) -> Vec<String> {
        let event: String = self
            .db(K::Execd)
            .query_row(
                "SELECT event_json FROM execution_events WHERE event_id=?1",
                [format!("{intent}:preflight")],
                |r| r.get(0),
            )
            .unwrap();
        let event: serde_json::Value = serde_json::from_str(&event).unwrap();
        event["preflight"]["warnings"]
            .as_array()
            .expect("a passed preflight records its permit")
            .iter()
            .map(|warning| warning.as_str().unwrap().to_string())
            .collect()
    }
}

/// The collector writes a book only when it changes, so the tape keeps the
/// last one — and preflight holds it to its own age. At 09:01:09.5 the last
/// book (09:00:09.1) is 60.4 s old, though the newest point (09:01:08.75)
/// carried it at 59.65 s, inside the venue's 60 s tolerance: a discretionary
/// MARKET SELL is refused `QUOTE_STALE`, and a protective one passes with
/// `QUOTE_PAST_TOLERANCE` and trades against the next print — the book is
/// past the tolerance at that point, `STALE` there, so no fill prices on it.
/// A book that empties is no book at all, never the one before it: the
/// discretionary sell is refused `QUOTE_REQUIRED`. Left in
/// `target/tmp/execd_driver/book_{aged_discretionary,aged_protective,emptied}.jsonl`.
#[test]
fn a_book_is_held_to_its_own_age_and_an_empty_one_is_no_book() {
    const SELL_AT: i64 = 69;
    let run = |books: Vec<QuoteRow>, purpose: Purpose, after: i64| {
        let mut rig = Rig::new();
        commit_rows(&rig.lake, &s1_partition(INSTRUMENT), tape_through(90));
        commit_daily(&rig.lake, history(INSTRUMENT, 21));
        commit_book(&rig.lake, books);
        let mut driver = booked_driver(&rig.lake);
        let reports = sell_on_the_book(&mut rig, &mut driver, purpose, SELL_AT, after);
        (rig, reports)
    };
    let quiet: Vec<QuoteRow> = (0..10)
        .map(|second| book_row(second, (PRICE - 500, 400), (PRICE, 400)))
        .collect();

    let (discretionary, reports) = run(quiet.clone(), Purpose::Exit, 0);
    artifact("book_aged_discretionary", &reports);
    assert_eq!(discretionary.order_state("int-sell"), "REJECTED");
    let events = discretionary.events("int-sell");
    assert!(
        events.iter().any(|event| event.contains("QUOTE_STALE")),
        "{events:?}"
    );
    let (_, sell) = reports.last().unwrap();
    assert_eq!(
        (sell.feed.books_past_tolerance, sell.feed.points_quoted),
        (0, sell.feed.points_admitted - sell.feed.markers),
        "every point carried the book, none past the tolerance at its own instant"
    );

    let (protective, reports) = run(quiet.clone(), Purpose::ProtectiveExit, 1);
    artifact("book_aged_protective", &reports);
    assert_eq!(
        protective.preflight_warnings("int-sell"),
        ["QUOTE_PAST_TOLERANCE", "PROTECTIVE_OVERRIDE"]
    );
    assert_eq!(protective.order_state("int-sell"), "FILLED");
    let fills = protective.fills("int-sell");
    assert_eq!(
        (fills.len(), fills[0].2),
        (1, PRICE - 100),
        "the print less its impact, not the stale book's bid"
    );
    let (_, filled) = reports.last().unwrap();
    assert!(filled.feed.books_past_tolerance > 0, "{:?}", filled.feed);

    let mut emptied = quiet;
    emptied.push(empty_book(10));
    let (empty, reports) = run(emptied, Purpose::Exit, 0);
    artifact("book_emptied", &reports);
    assert_eq!(empty.order_state("int-sell"), "REJECTED");
    let events = empty.events("int-sell");
    assert!(
        events.iter().any(|event| event.contains("QUOTE_REQUIRED")),
        "{events:?}"
    );
    // The sell's tick put seconds 9..=68 on the tape: second 9's four points
    // and 10.000 still carry the last two-sided book; from 10.250 on — the
    // empty book is knowable at 10.200 — no point carries one.
    let (_, sell) = reports.last().unwrap();
    assert_eq!(sell.feed.points_quoted, 5, "{:?}", sell.feed);
}

/// Owner decision 2026-10-08 (REST 호가 신선도 = 조회 시각), lead (가): a quiet
/// REST book — its last change at 08:50:00, ten minutes before the open, and
/// queried at 09:00:09.2 — is the current book. The tape dates it at its
/// query, so a discretionary MARKET SELL at 09:00:10.5 passes check 13 and,
/// ticked to 09:00:13.5, trades against it (the bid less its impact, on the grid), the REALISTIC arm
/// resting on the quote. The same snapshot asked at 09:01:10.5, 61.3 s after
/// its query, is past the venue's 60 s tolerance: refused `QUOTE_STALE`. Left
/// in `target/tmp/execd_driver/book_rest_{fresh,stale}.jsonl`.
#[test]
fn a_quiet_rest_book_is_fresh_from_its_query_and_stale_past_it() {
    const BID: i64 = PRICE - 500;
    let rest = QuoteRow {
        ts_ns: sec(-600),
        occurred_at_ns: sec(-600),
        pit_available_at_ns: sec(9) + 200_000_000,
        ingested_at_ns: sec(9) + 200_000_000,
        source_id: stock_stream::tape::TAPE_SOURCE_ID.to_string(),
        ..book_row(9, (BID, 400), (PRICE, 400))
    };
    let run = |sell_at: i64, after: i64, name: &str| {
        let mut rig = Rig::new();
        commit_rows(&rig.lake, &s1_partition(INSTRUMENT), tape_through(90));
        commit_daily(&rig.lake, history(INSTRUMENT, 21));
        commit_book(&rig.lake, vec![rest.clone()]);
        let mut driver = booked_driver(&rig.lake);
        let reports = sell_on_the_book(&mut rig, &mut driver, Purpose::Exit, sell_at, after);
        artifact(name, &reports);
        rig
    };

    // Ticked three more seconds, all within 5 s of the query: the sell fills.
    let fresh = run(10, 3, "book_rest_fresh");
    let events = fresh.events("int-sell");
    assert!(
        events
            .iter()
            .all(|event| !event.contains("PreflightDenied")),
        "{events:?}"
    );
    assert_eq!(fresh.order_state("int-sell"), "FILLED");
    let fills = fresh.fills("int-sell");
    assert_eq!(
        (fills.len(), fills[0].1, fills[0].2),
        (1, SHARES, BID - 100),
        "the queried book's bid less its impact, not the print"
    );
    assert_eq!(fresh.realistic_precision("int-sell"), "QUOTE");

    let stale = run(70, 0, "book_rest_stale");
    assert_eq!(stale.order_state("int-sell"), "REJECTED");
    let events = stale.events("int-sell");
    assert!(
        events.iter().any(|event| event.contains("QUOTE_STALE")),
        "{events:?}"
    );
}

/// FIX-1029 Q (KR-PAPER-1 006280, 2026-10-28 09:01:26.4: `QUOTE_STALE` 36.4 s on the book of
/// its last traded second while the lake held one received 0.6 s before): the name stops
/// printing after second 9, so the tape's last point is 09:00:09.75 and its book 09:00:09.1 —
/// 60.4 s old at 09:01:09.5, past the venue's 60 s. The collector keeps committing the moving
/// book every second: preflight reads the newest one knowable at the order's instant (09:01:09.1,
/// 0.4 s), and the discretionary MARKET SELL passes check 13. With the book quiet since second 9
/// as well, the same sell is still refused `QUOTE_STALE` — the newest book is the old one. Left
/// in `target/tmp/execd_driver/book_{live_after_last_print,quiet_after_last_print}.jsonl`.
#[test]
fn preflight_reads_the_newest_book_not_the_last_prints() {
    const SELL_AT: i64 = 69;
    let run = |books: Vec<QuoteRow>, name: &str| {
        let mut rig = Rig::new();
        commit_rows(&rig.lake, &s1_partition(INSTRUMENT), tape_through(10));
        commit_daily(&rig.lake, history(INSTRUMENT, 21));
        commit_book(&rig.lake, books);
        let mut driver = booked_driver(&rig.lake);
        let reports = sell_on_the_book(&mut rig, &mut driver, Purpose::Exit, SELL_AT, 0);
        artifact(name, &reports);
        (rig, reports)
    };
    let books = |through: i64| -> Vec<QuoteRow> {
        (0..=through)
            .map(|second| book_row(second, (PRICE - 500, 400), (PRICE, 400)))
            .collect()
    };

    let (live, reports) = run(books(75), "book_live_after_last_print");
    let events = live.events("int-sell");
    assert!(
        events
            .iter()
            .all(|event| !event.contains("PreflightDenied")),
        "{events:?}"
    );
    assert_ne!(live.order_state("int-sell"), "REJECTED");
    let (_, sell) = reports.last().unwrap();
    assert_eq!(sell.feed.live_books, 1, "{:?}", sell.feed);

    let (quiet, _) = run(books(9), "book_quiet_after_last_print");
    assert_eq!(quiet.order_state("int-sell"), "REJECTED");
    let events = quiet.events("int-sell");
    assert!(
        events.iter().any(|event| event.contains("QUOTE_STALE")),
        "{events:?}"
    );
}

// ── execd's truth is its own (FIX-1025 A11) ─────────────────────────────────

/// Execd's committed truth frames, oldest first: `(kind, entries)`.
fn truth_frames(rig: &Rig) -> Vec<(String, usize)> {
    let db = rig.db(K::Execd);
    let mut stmt = db
        .prepare("SELECT frame FROM ipc_outbox WHERE channel='EXECUTION' ORDER BY seq")
        .unwrap();
    stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))
        .unwrap()
        .map(|frame| {
            let frame = frame.unwrap();
            let wire: serde_json::Value =
                serde_json::from_slice(&frame[stock_ipc::HEADER_BYTES..]).unwrap();
            let kind = wire["type"].as_str().unwrap().to_owned();
            let entries = wire["renewal"]["entries"].as_array().map_or(1, Vec::len);
            (kind, entries)
        })
        .filter(|(kind, _)| kind.starts_with("EXECUTION_TRUTH"))
        .collect()
}

/// FIX-1025 A11 (정민님 2026-10-25): execd answers every pair, first answer and
/// repeats alike, into its own truth and reconcile rows only — no
/// `EXECUTION_TRUTH` frame, renewal, receipt or outbox row (409,599 receipts
/// in six days), and the runtime holds no pair's truth from execd.
#[test]
fn execd_answers_its_pairs_into_its_own_truth_and_sends_no_truth_frame() {
    let mut rig = Rig::new();
    for instrument in [INSTRUMENT, OTHER] {
        commit_rows(
            &rig.lake,
            &s1_partition(instrument),
            (0..60).map(|second| flat(instrument, second)).collect(),
        );
    }
    let mut venue = driver(&rig.lake);
    for instrument in [INSTRUMENT, OTHER] {
        venue.watch(ACCOUNT, InstrumentId::new(instrument).unwrap());
    }
    for second in [2, 7, 12, 17, 22] {
        assert_eq!(rig.tick(&mut venue, sec(second)).reconciled.len(), 2);
    }
    let receipts: i64 = rig
        .db(K::Execd)
        .query_row(
            "SELECT count(*) FROM idempotency_keys WHERE outcome='EXECUTION_TRUTH'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!((truth_frames(&rig).len(), receipts), (0, 0));
    for instrument in [INSTRUMENT, OTHER] {
        assert_eq!(
            rig.truth(K::Execd, instrument).as_deref(),
            Some("MATCHED"),
            "{instrument}"
        );
        assert_eq!(rig.truth(K::Runtime, instrument), None, "{instrument}");
    }
    assert!(!rig.execd().snapshot().fenced);
}

// ── paper venues beside the Shadow venue ────────────────────────────────────

#[path = "support/paper.rs"]
mod paper;

const PAPER: &str = "KR-PAPER-1";

fn paper_kr() -> AccountKey {
    AccountKey::new(PAPER, MarketId::Kr).unwrap()
}

/// One LIMIT BUY of `SHARES` at `limit` on `account`.
fn entry_on(account: &AccountKey, intent_id: &str, limit: i64, revision: u64) -> ExecutionPlan {
    let mut plan = entry(intent_id, &instrument(), limit, revision);
    let intent = StrategyIntent::new(
        IntentId::new(intent_id).unwrap(),
        StrategyId::new("S04").unwrap(),
        pin("S04"),
        Some(LotId::new(format!("lot-{intent_id}")).unwrap()),
        account.clone(),
        instrument(),
        Side::Buy,
        qty(SHARES),
        Some(price(limit)),
        ordering(1),
    )
    .unwrap()
    .with_provenance(ActionProvenance {
        book: EconomicBook::Shadow,
        actor: ActionActor::Auto,
    });
    plan.intents = vec![intent];
    plan
}

/// A kill source holding exactly the accounts named engaged — what
/// `RuntimeKillReader` reads for a runtime whose rows engage them.
struct Killed(BTreeSet<&'static str>);

impl stock_host::execution::KillSource for Killed {
    fn kill(&self, account_id: &str) -> stock_host::execution::KillRead {
        if self.0.contains(account_id) {
            stock_host::execution::KillRead::Engaged
        } else {
            stock_host::execution::KillRead::Clear
        }
    }
}

/// The source of [`Killed`] over `accounts`.
fn killed(accounts: &[&'static str]) -> Arc<dyn stock_host::execution::KillSource> {
    Arc::new(Killed(accounts.iter().copied().collect()))
}

/// A kill source that does not read, for every account — what
/// `RuntimeKillReader` answers when the runtime database is locked past its
/// busy wait or does not open.
struct Unreadable;

impl stock_host::execution::KillSource for Unreadable {
    fn kill(&self, _account_id: &str) -> stock_host::execution::KillRead {
        stock_host::execution::KillRead::Unreadable("golden lock".to_owned())
    }

    fn unreadable(&self) -> Option<String> {
        Some("golden lock".to_owned())
    }
}

/// The `execution_events` of `intent` in execd's book, as stored.
fn events_of(rig: &Rig, intent: &str) -> Vec<String> {
    rig.db(K::Execd)
        .prepare("SELECT event_json FROM execution_events WHERE intent_id=?1")
        .unwrap()
        .query_map([intent], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn revision_of(rig: &Rig, account: &str) -> u64 {
    rig.db(K::Runtime)
        .query_row(
            "SELECT revision FROM execution_accounts WHERE account_id=?1",
            [account],
            |r| r.get::<_, i64>(0),
        )
        .map(|value| u64::try_from(value).unwrap())
        .unwrap()
}

fn truth_of(rig: &Rig, kind: K, account: &str) -> Option<String> {
    rig.db(kind)
        .query_row(
            "SELECT state FROM execution_truth WHERE account_id=?1 AND instrument_id=?2",
            [account, INSTRUMENT],
            |r| r.get(0),
        )
        .ok()
}

/// (g) A paper venue's outage is its own: with the paper broker unreachable
/// the Shadow venue still reconciles, its whole-book reconcile still agrees —
/// a paper order with a broker id in execd's book included — and the three
/// Shadow readiness statements stay met, while the paper venue reports
/// itself degraded.
#[test]
fn a_paper_venue_outage_never_takes_the_shadow_venues_readiness_down() {
    use paper::{FakeIo, paper_venue, universe};
    use stock_broker_kis::net::service::{NoticeStatus, SendAnswer};
    use stock_broker_kis::order::OrderOutcome;
    use stock_host::shadow_config::VenueReadiness;
    use stock_runtime::lifecycle::ConditionStatus;

    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let now = rig.step();
    rig.runtime()
        .initialize_execution_account(&paper_kr(), money(OPENING), now)
        .unwrap();
    let io = FakeIo::default();
    io.healthy(sec(1), 50_000_000, 0);
    let mut driver = driver(&rig.lake)
        .with_paper_venue(paper_venue(&io, PAPER, Ok(universe("005930"))))
        .unwrap();
    assert!(driver.watch(PAPER, instrument()));

    // Both pairs answered: the Shadow one by its venue, the paper one by the
    // broker's balance.
    let report = rig.tick(&mut driver, sec(2));
    let answered: BTreeSet<&str> = report
        .reconciled
        .iter()
        .map(|r| r.account_id.as_str())
        .collect();
    assert_eq!(answered, BTreeSet::from([ACCOUNT, PAPER]), "{report:?}");
    assert_eq!(truth_of(&rig, K::Execd, PAPER).as_deref(), Some("MATCHED"));

    // A paper entry goes to the broker and is accepted.
    io.push_answer(SendAnswer::Answered {
        request: 1,
        answer: Ok(OrderOutcome::Accepted {
            odno: "0000032341".to_string(),
            org_no: Some("00950".to_string()),
            ord_time: None,
            msg_cd: "40600000".to_string(),
        }),
    });
    let revision = revision_of(&rig, PAPER);
    let now = rig.step();
    rig.runtime()
        .submit_execution_plan(
            entry_on(&paper_kr(), "paper-1", LIMIT, revision),
            ExecutionMode::Paper,
            now,
            CrashPoint::None,
        )
        .unwrap();
    rig.pump();
    let report = rig.tick(&mut driver, sec(3));
    assert_eq!(rig.order_state("paper-1"), "ACK", "{report:?}");
    assert_eq!(io.state().sent.len(), 1);
    assert_eq!(report.paper.len(), 1);
    assert_eq!(report.paper[0].drives, 1);

    // The broker goes away: no answers, no notices.
    {
        let mut state = io.state();
        state.cache = Default::default();
        state.status = NoticeStatus::default();
    }
    let report = rig.tick(&mut driver, sec(9));
    assert!(
        report.reconciled.iter().any(|r| r.account_id == ACCOUNT),
        "the Shadow pair is still answered: {report:?}"
    );
    let status = driver.paper_status(rig.now());
    assert_eq!(status.len(), 1);
    assert!(!status[0].new_risk_ready, "{status:?}");
    assert!(!status[0].degraded.is_empty());

    let book = rig.execd().execution_book().unwrap();
    assert!(book.iter().any(
        |order| order.handoff.order.account_id() == PAPER && order.record.order_id().is_some()
    ));
    let judged = driver.reconcile_book(&book).unwrap();
    assert!(judged.matched(), "{:?}", judged.divergences);
    let mut readiness = VenueReadiness::new();
    // SB-48 D-6: the venue opened with its execution modes (`local.rs`).
    readiness.mode_loaded("SHADOW_VENUE_OPENED test");
    let now = rig.now();
    readiness.note(now, Ok(judged)).unwrap();
    for statement in readiness.statements(now).unwrap() {
        assert_eq!(
            statement.status(),
            ConditionStatus::Met,
            "{:?}",
            statement.condition()
        );
    }
}

/// (g2) `KIS_PAPER_SUBMIT=0` — the state a paper venue opens in before the
/// owner flips the switch: the one env value sets both the I/O's capability
/// and the venue's authority (`KisPaperOpener`). The venue is `ENABLED` and
/// reads the account, but states it cannot take orders: no order capability,
/// no new risk, its broker cash not `HEALTHY` (so the runner never opens a
/// paper ledger on it). A paper entry is refused at preflight and nothing
/// reaches the broker's I/O — no body, no attempt row — while the Shadow
/// pair is answered as before.
#[test]
fn a_paper_venue_with_submit_off_sends_nothing_and_shadow_runs_on() {
    use paper::{FakeIo, paper_venue_with, universe};

    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let now = rig.step();
    rig.runtime()
        .initialize_execution_account(&paper_kr(), money(OPENING), now)
        .unwrap();
    let io = FakeIo::default();
    io.healthy(sec(1), 50_000_000, 0);
    let mut driver = driver(&rig.lake)
        .with_paper_venue(paper_venue_with(&io, PAPER, Ok(universe("005930")), false))
        .unwrap();
    assert!(driver.watch(PAPER, instrument()));

    let report = rig.tick(&mut driver, sec(2));
    let answered: BTreeSet<&str> = report
        .reconciled
        .iter()
        .map(|r| r.account_id.as_str())
        .collect();
    assert_eq!(answered, BTreeSet::from([ACCOUNT, PAPER]), "{report:?}");
    let status = driver.paper_status(rig.now());
    assert_eq!(status.len(), 1);
    assert_eq!(status[0].state, "ENABLED");
    assert!(!status[0].order_capability, "{status:?}");
    assert!(!status[0].new_risk_ready, "{status:?}");
    assert!(
        status[0]
            .degraded
            .iter()
            .any(|reason| reason.contains("[[paper]] submit = false")),
        "the reason is stated: {status:?}"
    );
    let cash = status[0].broker_cash.as_ref().expect("cash published");
    assert_ne!(cash.quality, Quality::Healthy, "{cash:?}");
    assert!(
        cash.reason
            .as_deref()
            .is_some_and(|reason| reason.contains("[[paper]] submit = false")),
        "{cash:?}"
    );

    // A paper entry (its ledger opened by hand): refused before any send.
    let revision = revision_of(&rig, PAPER);
    let now = rig.step();
    rig.runtime()
        .submit_execution_plan(
            entry_on(&paper_kr(), "paper-off-1", LIMIT, revision),
            ExecutionMode::Paper,
            now,
            CrashPoint::None,
        )
        .unwrap();
    rig.pump();
    let report = rig.tick(&mut driver, sec(3));
    assert_eq!(rig.order_state("paper-off-1"), "REJECTED", "{report:?}");
    assert!(io.state().sent.is_empty(), "no order body reached the I/O");
    let attempts: i64 = rig
        .db(K::Execd)
        .query_row("SELECT count(*) FROM execution_broker_submits", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(attempts, 0, "no send attempt was recorded");
    let denied: Vec<String> = rig
        .db(K::Execd)
        .prepare("SELECT event_json FROM execution_events WHERE intent_id=?1")
        .unwrap()
        .query_map(["paper-off-1"], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    // The broker reads are fresh (FIX-1025 D2: check 2 judges them alone), so
    // the entry stops at check 5: the venue's authority cannot send.
    assert!(
        denied
            .iter()
            .any(|event| event.contains("PreflightDenied")
                && event.contains("PAPER_AUTHORITY_MISSING")),
        "{denied:?}"
    );

    // Later steps send nothing either, and Shadow is answered throughout.
    let report = rig.tick(&mut driver, sec(9));
    assert!(
        report.reconciled.iter().any(|r| r.account_id == ACCOUNT),
        "the Shadow pair is still answered: {report:?}"
    );
    assert!(io.state().sent.is_empty());
}

/// (g3) Check 1 is each account's own (`plan/LIVE.md` LIVE-13 kill path,
/// `ARCHITECTURE.md` §5-2): the runtime admitted both entries before one
/// account's kill came on, and execd re-reads the kill right before the send —
/// that account's entry is refused `KILL_ENGAGED` and never sent, the other
/// account's entry on the same tape goes on. Both ways round: the paper
/// account's kill holds only the paper entry, the Shadow account's only the
/// Shadow one.
#[test]
fn each_accounts_kill_refuses_only_its_own_new_risk_at_execd() {
    use paper::{FakeIo, paper_venue, universe};
    use stock_broker_kis::net::service::SendAnswer;
    use stock_broker_kis::order::OrderOutcome;

    for (engaged, tag) in [(PAPER, "kill-paper"), (ACCOUNT, "kill-shadow")] {
        let shadow = format!("{tag}-s");
        let paper = format!("{tag}-p");
        let mut rig = Rig::new();
        commit_rows(
            &rig.lake,
            &s1_partition(INSTRUMENT),
            through_tape(INSTRUMENT),
        );
        let now = rig.step();
        rig.runtime()
            .initialize_execution_account(&paper_kr(), money(OPENING), now)
            .unwrap();
        let io = FakeIo::default();
        io.healthy(sec(1), 50_000_000, 0);
        let mut driver = driver(&rig.lake)
            .with_paper_venue(paper_venue(&io, PAPER, Ok(universe("005930"))))
            .unwrap();
        assert!(driver.watch(PAPER, instrument()));
        driver.set_kill_source(&killed(&[engaged]));
        // Both pairs answered, so the runtime admits new risk on both.
        rig.tick(&mut driver, sec(2));
        assert_eq!(
            rig.enter(&instrument(), &[shadow.as_str()], LIMIT),
            vec![shadow.clone()]
        );
        io.push_answer(SendAnswer::Answered {
            request: 1,
            answer: Ok(OrderOutcome::Accepted {
                odno: "0000032371".to_string(),
                org_no: Some("00950".to_string()),
                ord_time: None,
                msg_cd: "40600000".to_string(),
            }),
        });
        let revision = revision_of(&rig, PAPER);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                entry_on(&paper_kr(), &paper, LIMIT, revision),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .unwrap();
        rig.pump();
        let report = rig.tick(&mut driver, sec(3));

        let (refused, went) = if engaged == PAPER {
            (&paper, &shadow)
        } else {
            (&shadow, &paper)
        };
        assert_eq!(rig.order_state(refused), "REJECTED", "{tag}: {report:?}");
        assert!(
            events_of(&rig, refused)
                .iter()
                .any(|event| event.contains("PreflightDenied") && event.contains("KILL_ENGAGED")),
            "{tag}: {:?}",
            events_of(&rig, refused)
        );
        assert_ne!(rig.order_state(went), "REJECTED", "{tag}: {report:?}");
        assert!(
            !events_of(&rig, went)
                .iter()
                .any(|event| event.contains("KILL_ENGAGED")),
            "{tag}: the other account's kill holds nothing of this one"
        );
        let sent = io.state().sent.len();
        if engaged == PAPER {
            assert_eq!(sent, 0, "{tag}: the paper entry never reached the broker");
        } else {
            assert_eq!(sent, 1, "{tag}: the paper entry went out");
            assert_eq!(rig.order_state(&paper), "ACK", "{tag}");
        }
    }
}

/// (g4) Execd's kill source in production reads the runtime's own rows
/// through, with the reader runtime admission uses: no rows is clear; a kill
/// row no receipt wrote does not read — fail-closed for new risk, yet said as
/// unreadable, not as a kill (safety-auditor 2026-10-11), and only for its own
/// account; a runtime database that does not open is unreadable too, and the
/// reason stays until a read answers again.
#[test]
fn the_runtime_kill_reader_reads_the_runtimes_rows_and_fails_closed() {
    use stock_host::execution::{KillRead, KillSource, RuntimeKillReader};
    use stock_position::KillState;

    let mut rig = Rig::new();
    let now = rig.step();
    rig.runtime()
        .initialize_execution_account(&paper_kr(), money(OPENING), now)
        .unwrap();
    let reader = RuntimeKillReader::new(rig.dir.0.join("runtime.sqlite"));
    assert_eq!(reader.kill(ACCOUNT), KillRead::Clear, "no rows: clear");
    assert_eq!(reader.kill(PAPER), KillRead::Clear);
    assert_eq!(reader.unreadable(), None);
    rig.db(K::Runtime)
        .execute(
            "INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor) \
             VALUES (?1, 1, 'golden', 0, 'golden')",
            [PAPER],
        )
        .unwrap();
    let read = reader.kill(PAPER);
    assert!(matches!(read, KillRead::Unreadable(_)), "{read:?}");
    assert!(
        read.for_order(true)
            .is_err_and(|held| held.starts_with("KILL_SOURCE_UNREADABLE")),
        "a new-risk order is held"
    );
    assert_eq!(
        read.for_order(false),
        Ok(KillState::Engaged),
        "a protective order passes as under a kill"
    );
    assert!(reader.unreadable().is_some(), "said while it does not read");
    assert_eq!(
        reader.kill(ACCOUNT),
        KillRead::Clear,
        "one account's row holds no other"
    );
    assert_eq!(reader.unreadable(), None, "a read that answered clears it");
    let absent = RuntimeKillReader::new(rig.dir.0.join("no-such-runtime.sqlite"));
    let read = absent.kill(ACCOUNT);
    assert!(
        matches!(&read, KillRead::Unreadable(why) if why.contains("does not open")),
        "{read:?}"
    );
    assert!(
        !rig.dir.0.join("no-such-runtime.sqlite").exists(),
        "never created"
    );
}

/// Lead 46 2026-10-13: the reader answers a scoped kill — the order's
/// strategy or instrument engaged under its account — as the account's kill
/// for that order alone; a released scope, another strategy or instrument, and
/// another account read clear.
#[test]
fn the_runtime_kill_reader_answers_a_scoped_kill_for_its_scope_only() {
    use stock_host::execution::{KillRead, KillSource, RuntimeKillReader};

    let mut rig = Rig::new();
    let now = rig.step();
    rig.runtime()
        .initialize_execution_account(&paper_kr(), money(OPENING), now)
        .unwrap();
    let reader = RuntimeKillReader::new(rig.dir.0.join("runtime.sqlite"));
    let scope = |kind: &str, id: &str, engaged: i64| {
        rig.db(K::Runtime)
            .execute(
                "INSERT INTO kill_scopes (account_id, scope_kind, scope_id, engaged, reason,                  engaged_at_unix_s, actor, updated_at_ns) VALUES (?1, ?2, ?3, ?4, 'golden', 0,                  'golden', 1)",
                rusqlite::params![PAPER, kind, id, engaged],
            )
            .unwrap();
    };
    scope("STRATEGY", "S04", 1);
    scope("INSTRUMENT", "005930", 1);
    scope("INSTRUMENT", "000660", 0);
    assert_eq!(
        reader.kill_scoped(PAPER, Some("S04"), "035420"),
        KillRead::Engaged
    );
    assert_eq!(
        reader.kill_scoped(PAPER, Some("S11"), "005930"),
        KillRead::Engaged
    );
    assert_eq!(
        reader.kill_scoped(PAPER, Some("S11"), "000660"),
        KillRead::Clear,
        "a released scope"
    );
    assert_eq!(reader.kill_scoped(PAPER, None, "035420"), KillRead::Clear);
    assert_eq!(
        reader.kill_scoped(ACCOUNT, Some("S04"), "005930"),
        KillRead::Clear,
        "another account"
    );
    assert_eq!(
        reader.kill(PAPER),
        KillRead::Clear,
        "the account itself is not killed"
    );
}

/// (h) An account no venue declares has no venue: it is not watched, a
/// demand naming it is dropped, its intent is refused before any venue is
/// asked, and a restarted driver refuses to seat its order into a Shadow book
/// rather than adopting it.
#[test]
fn an_account_no_venue_declares_is_refused_and_never_reaches_a_shadow_book() {
    const NOBODY: &str = "KR-NOBODY";
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let mut driver = driver(&rig.lake);
    assert!(!driver.watch(NOBODY, instrument()));
    assert_eq!(
        driver.set_demand(vec![(NOBODY.to_string(), instrument())]),
        0
    );
    rig.tick(&mut driver, sec(2));

    // The runtime admits it (it holds the account and a truth for it); execd
    // has no venue for it.
    let nobody = AccountKey::new(NOBODY, MarketId::Kr).unwrap();
    let now = rig.step();
    rig.runtime()
        .initialize_execution_account(&nobody, money(OPENING), now)
        .unwrap();
    let now = rig.step();
    rig.execd()
        .reconcile_execution(
            ReconcileObservation {
                observation_id: format!("by-hand:nobody:{}", now.unix_ns),
                account_id: NOBODY.to_string(),
                instrument_id: instrument(),
                observed_at_ns: now.unix_ns,
                valid_until_ns: now.unix_ns + RECONCILE_VALIDITY_NS,
                position_qty: Some(qty(0)),
                orders: Vec::new(),
                scope: ObservationScope::AllOrders,
            },
            now,
        )
        .unwrap();
    rig.pump();
    let revision = revision_of(&rig, NOBODY);
    let now = rig.step();
    rig.runtime()
        .submit_execution_plan(
            entry_on(&nobody, "nobody-1", LIMIT, revision),
            ExecutionMode::Shadow,
            now,
            CrashPoint::None,
        )
        .unwrap();
    rig.pump();
    let report = rig.tick(&mut driver, sec(3));
    assert!(
        report.refused.iter().any(|r| r.intent_id == "nobody-1"),
        "{report:?}"
    );
    assert_eq!(rig.order_state("nobody-1"), "INTENT");
    assert!(
        driver
            .venue()
            .booked_pairs()
            .iter()
            .all(|(account, _)| account != NOBODY)
    );
    assert!(driver.venue().account(NOBODY).is_err());

    // A restarted driver will not seat it into the Shadow book — and does not
    // stop either: the account is isolated, named in the report, and the
    // Shadow venue's own pair is still answered (F-4).
    let mut restarted = self::driver(&rig.lake);
    let report = rig.tick(&mut restarted, sec(4));
    assert!(
        report
            .isolated
            .iter()
            .any(|line| line.starts_with(NOBODY) && line.contains("no venue")),
        "{report:?}"
    );
    assert!(restarted.isolated().contains_key(NOBODY));
    assert!(
        report.reconciled.iter().any(|r| r.account_id == ACCOUNT),
        "the Shadow pair is still answered: {report:?}"
    );
    assert!(
        restarted
            .venue()
            .booked_pairs()
            .iter()
            .all(|(account, _)| account != NOBODY)
    );
    assert!(restarted.venue().account(NOBODY).is_err());
    assert_eq!(rig.order_state("nobody-1"), "INTENT");
}

/// T2.3 (lead 10-18): a declared paper account whose venue execd did not open
/// (`DISABLED`, here `PAPER_ENV_MISSING`) has its new order refused by that
/// code — `PreflightDenied` on the order, its reason the disabled code —
/// before anything could leave, never the silent contract error an account no
/// venue declares meets; the runtime's re-issue backoff then holds the next
/// one.
#[test]
fn a_disabled_paper_accounts_order_is_refused_by_its_disabled_code() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let mut driver = driver(&rig.lake);
    driver.note_paper_disabled(PAPER, "PAPER_ENV_MISSING", "paper-a.env is absent");
    rig.tick(&mut driver, sec(2));
    let now = rig.step();
    rig.runtime()
        .initialize_execution_account(&paper_kr(), money(OPENING), now)
        .unwrap();
    let now = rig.step();
    rig.execd()
        .reconcile_execution(
            ReconcileObservation {
                observation_id: format!("by-hand:paper:{}", now.unix_ns),
                account_id: PAPER.to_string(),
                instrument_id: instrument(),
                observed_at_ns: now.unix_ns,
                valid_until_ns: now.unix_ns + RECONCILE_VALIDITY_NS,
                position_qty: Some(qty(0)),
                orders: Vec::new(),
                scope: ObservationScope::AllOrders,
            },
            now,
        )
        .unwrap();
    rig.pump();
    let revision = revision_of(&rig, PAPER);
    let now = rig.step();
    rig.runtime()
        .submit_execution_plan(
            entry_on(&paper_kr(), "paper-dis-1", LIMIT, revision),
            ExecutionMode::Paper,
            now,
            CrashPoint::None,
        )
        .unwrap();
    rig.pump();
    let report = rig.tick(&mut driver, sec(3));
    let events = events_of(&rig, "paper-dis-1");
    assert!(
        events
            .iter()
            .any(|event| event.contains("PreflightDenied") && event.contains("PAPER_ENV_MISSING")),
        "{events:?} {report:?}"
    );
    assert!(
        report.refused.iter().all(|r| r.intent_id != "paper-dis-1"),
        "named on the order, not a silent refusal: {report:?}"
    );
    assert_ne!(rig.order_state("paper-dis-1"), "INTENT");
}

// ── paper venue audit (FX): what the driver does when the notices cannot say ─

/// The paper-venue audit findings, each pinned at the driver: a held fill,
/// a gap in the notice channel, a restart's lost branch number, a venue left
/// out of the deployment, a cancel before anything left, a `DAY` order past
/// its date, a refusal of an order held unknown, a send the I/O withdrew.
mod paper_audit {
    use super::*;
    use stock_broker_kis::net::service::{LateAnswer, SendAnswer, Stamped};
    use stock_broker_kis::order::OrderOutcome;
    use stock_host::execution::driver::{ISOLATED_WORKING, MAX_PAPER_SENDS_PER_TICK};
    use stock_host::execution::kis_venue::{
        ContestDefinition, ContestUniverse, KisPaperVenue, KisPaperVenueConfig, PaperCostSchedule,
    };

    /// The KST trade date of the session the goldens trade on.
    const DATE: &str = "20260915";

    fn accepted(odno: &str, branch: Option<&str>) -> SendAnswer {
        SendAnswer::Answered {
            request: 1,
            answer: Ok(OrderOutcome::Accepted {
                odno: odno.to_string(),
                org_no: branch.map(str::to_string),
                ord_time: None,
                msg_cd: "40600000".to_string(),
            }),
        }
    }

    /// A driver over the rig's lake with a paper venue over `io`.
    fn paper_driver(rig: &Rig, io: &paper::FakeIo) -> ExecdDriver {
        let mut driver = driver(&rig.lake)
            .with_paper_venue(paper::paper_venue(io, PAPER, Ok(paper::universe("005930"))))
            .unwrap();
        assert!(driver.watch(PAPER, instrument()));
        driver
    }

    /// The tape, the paper account, and a paper venue answered as of `sec(1)`.
    fn paper_world() -> (Rig, paper::FakeIo, ExecdDriver) {
        let mut rig = Rig::new();
        commit_rows(
            &rig.lake,
            &s1_partition(INSTRUMENT),
            through_tape(INSTRUMENT),
        );
        let now = rig.step();
        rig.runtime()
            .initialize_execution_account(&paper_kr(), money(OPENING), now)
            .unwrap();
        let io = paper::FakeIo::default();
        io.healthy(sec(1), 50_000_000, 0);
        let mut driver = paper_driver(&rig, &io);
        rig.tick(&mut driver, sec(2));
        (rig, io, driver)
    }

    /// Submits one PAPER BUY of `SHARES` at `LIMIT` named `intent`.
    fn submit(rig: &mut Rig, intent: &str) {
        let revision = revision_of(rig, PAPER);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                entry_on(&paper_kr(), intent, LIMIT, revision),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .unwrap();
        rig.pump();
    }

    /// A paper world with one PAPER BUY the broker accepted as `odno`
    /// (branch `branch`), `ACK` at `sec(3)`.
    fn acked(intent: &str, odno: &str, branch: Option<&str>) -> (Rig, paper::FakeIo, ExecdDriver) {
        let (mut rig, io, mut driver) = paper_world();
        io.push_answer(accepted(odno, branch));
        submit(&mut rig, intent);
        let report = rig.tick(&mut driver, sec(3));
        assert_eq!(rig.order_state(intent), "ACK", "{report:?}");
        (rig, io, driver)
    }

    /// The same broker after an execd restart: the order is held in
    /// `UNKNOWN_RECOVERY`, and a new driver and venue run over the broker.
    fn restarted(rig: &mut Rig, io: &paper::FakeIo, intent: &str) -> ExecdDriver {
        rig.restart_execd();
        rig.pump();
        assert_eq!(rig.order_state(intent), "UNKNOWN_RECOVERY");
        paper_driver(rig, io)
    }

    /// One daily-order row of the trade date.
    fn row(
        odno: &'static str,
        filled: &'static str,
        extra: &[(&'static str, &'static str)],
    ) -> Vec<(&'static str, &'static str)> {
        let mut fields = vec![
            ("odno", odno),
            ("orgn_odno", ""),
            ("pdno", "005930"),
            ("sll_buy_dvsn_cd", "02"),
            ("ord_qty", "10"),
            ("ord_tmd", "090003"),
            ("tot_ccld_qty", filled),
            ("cncl_yn", "N"),
            ("avg_prvs", "69900"),
        ];
        fields.extend_from_slice(extra);
        fields
    }

    /// The broker's daily-order answer, received at `at_ns`.
    fn rows_at(io: &paper::FakeIo, at_ns: i64, rows: Vec<Vec<(&'static str, &'static str)>>) {
        io.state().cache.daily_ccld = Some(Stamped {
            value: paper::daily_ccld(DATE, rows),
            at_ns,
        });
    }

    fn filled(rig: &Rig, intent: &str) -> i64 {
        rig.db(K::Execd)
            .query_row(
                "SELECT filled_qty_raw FROM orders WHERE order_id=?1",
                [intent],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// Ticks every half hour from the session into the late evening (the
    /// writers' leases are renewed on the way), up to 23:30 KST.
    fn through_the_evening(rig: &mut Rig, driver: &mut ExecdDriver) {
        for half_hour in 1..=29 {
            rig.tick(driver, sec(half_hour * 1_800));
        }
    }

    fn paper_reserved(rig: &Rig) -> i64 {
        rig.db(K::Runtime)
            .query_row(
                "SELECT reserved_raw FROM execution_accounts WHERE account_id=?1",
                [PAPER],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// LIVE-13 kill path at execd: under the paper account's kill (check 1,
    /// re-read right before the send) a new paper BUY the runtime admitted is
    /// refused `KILL_ENGAGED` and never sent, while the held lot's protective
    /// SELL still goes out, its permit carrying the kill's warning
    /// (`STRATEGY.md` §8: a kill holds new risk only; `AGENTS.md` §2: an entry
    /// block never blocks a protective exit).
    #[test]
    fn a_paper_kill_refuses_a_buy_and_still_sends_the_protective_sell() {
        let (mut rig, io, mut driver) = acked("paper-held-k", "0000032410", Some("00950"));
        io.push_notice(
            paper::fill_notice(
                "0000032410",
                u64::try_from(SHARES).unwrap(),
                "69900",
                "090010",
            ),
            sec(5),
        );
        rig.tick(&mut driver, sec(6));
        assert_eq!(rig.order_state("paper-held-k"), "FILLED");
        // The broker holds the lot: the pair reconciles, so the runtime admits
        // new risk again — the kill below is execd's re-check alone.
        io.healthy(sec(7), 50_000_000, u64::try_from(SHARES).unwrap());
        rig.tick(&mut driver, sec(8));
        driver.set_kill_source(&killed(&[PAPER]));

        submit(&mut rig, "paper-new-k");
        io.push_answer(accepted("0000032411", Some("00950")));
        let lot = "lot-paper-held-k";
        let revision = revision_of(&rig, PAPER);
        let position = rig.lot_revision_on(PAPER, lot);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                exit_on(
                    &paper_kr(),
                    "paper-exit-k",
                    lot,
                    SHARES,
                    None,
                    revision,
                    position,
                ),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .unwrap();
        rig.pump();
        rig.tick(&mut driver, sec(9));
        rig.tick(&mut driver, sec(10));

        assert_eq!(rig.order_state("paper-new-k"), "REJECTED");
        assert!(
            events_of(&rig, "paper-new-k")
                .iter()
                .any(|event| event.contains("KILL_ENGAGED")),
            "{:?}",
            events_of(&rig, "paper-new-k")
        );
        assert_eq!(rig.order_state("paper-exit-k"), "ACK");
        assert!(
            events_of(&rig, "paper-exit-k")
                .iter()
                .any(|event| event.contains("KILL_RISK_REDUCING_ONLY")),
            "the exit ran under the kill: {:?}",
            events_of(&rig, "paper-exit-k")
        );
        // The entry's send and the exit's: the refused BUY sent nothing.
        assert_eq!(io.state().sent.len(), 2);
    }

    /// safety-auditor 2026-10-11: a kill switch that does not read (the
    /// runtime database locked past the busy wait, or not opening) is not a
    /// kill. A new paper BUY is held unsent — the host refuses its drive and
    /// it stays queued, never `REJECTED` — while the held lot's protective
    /// SELL goes out as under a kill; the tick states why apart from a kill
    /// (`KILL_SOURCE_UNREADABLE`), and once the switch reads clear the switch
    /// holds the BUY no longer — it is judged on its own (here sent: no pair's
    /// broker truth refuses it while the exit works the instrument, FIX-1025
    /// D2).
    #[test]
    fn a_kill_switch_that_does_not_read_holds_the_buy_and_still_sends_the_exit() {
        let (mut rig, io, mut driver) = acked("paper-held-u", "0000032420", Some("00950"));
        io.push_notice(
            paper::fill_notice(
                "0000032420",
                u64::try_from(SHARES).unwrap(),
                "69900",
                "090010",
            ),
            sec(5),
        );
        rig.tick(&mut driver, sec(6));
        assert_eq!(rig.order_state("paper-held-u"), "FILLED");
        io.healthy(sec(7), 50_000_000, u64::try_from(SHARES).unwrap());
        rig.tick(&mut driver, sec(8));
        driver
            .set_kill_source(&(Arc::new(Unreadable) as Arc<dyn stock_host::execution::KillSource>));

        submit(&mut rig, "paper-new-u");
        rig.pump();
        // The BUY alone, the switch unreadable: its drive is refused and it
        // stays queued — held, never `REJECTED`, nothing sent.
        let held = rig.tick(&mut driver, sec(9));
        assert_eq!(
            rig.order_state("paper-new-u"),
            "INTENT",
            "held, not refused: {held:?}"
        );
        assert!(
            held.refused
                .iter()
                .any(|refusal| refusal.intent_id == "paper-new-u"),
            "{held:?}"
        );
        assert!(
            !events_of(&rig, "paper-new-u")
                .iter()
                .any(|event| event.contains("KILL_ENGAGED")),
            "an unreadable switch is not a kill"
        );

        // The held lot's protective SELL, the switch still unreadable: it goes
        // out as under a kill. The paper venue sends one intent a tick and
        // exits before new risk, so the held BUY waits behind it.
        let lot = "lot-paper-held-u";
        let revision = revision_of(&rig, PAPER);
        let position = rig.lot_revision_on(PAPER, lot);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                exit_on(
                    &paper_kr(),
                    "paper-exit-u",
                    lot,
                    SHARES,
                    None,
                    revision,
                    position,
                ),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .unwrap();
        rig.pump();
        io.push_answer(accepted("0000032421", Some("00950")));
        let exiting = rig.tick(&mut driver, sec(10));
        assert_eq!(rig.order_state("paper-exit-u"), "ACK", "{exiting:?}");
        assert!(
            events_of(&rig, "paper-exit-u")
                .iter()
                .any(|event| event.contains("KILL_RISK_REDUCING_ONLY")),
            "the exit ran as under a kill: {:?}",
            events_of(&rig, "paper-exit-u")
        );
        assert_eq!(rig.order_state("paper-new-u"), "INTENT");
        for report in [&held, &exiting] {
            assert!(
                report
                    .faults
                    .iter()
                    .any(|fault| fault == "KILL_SOURCE_UNREADABLE: golden lock"),
                "{:?}",
                report.faults
            );
        }
        // The entry's send and the exit's: the held BUY sent nothing.
        assert_eq!(io.state().sent.len(), 2);

        // The switch reads clear: it no longer holds the BUY, which is judged
        // on its own — and, the account's broker reads fresh, sent (FIX-1025
        // D2: no pair's broker truth refuses it while the held lot's exit
        // works the instrument), never refused for the switch.
        driver.set_kill_source(&killed(&[]));
        io.push_answer(accepted("0000032422", Some("00950")));
        let after = rig.tick(&mut driver, sec(11));
        assert!(
            !after
                .faults
                .iter()
                .any(|fault| fault.starts_with("KILL_SOURCE_UNREADABLE")),
            "{:?}",
            after.faults
        );
        let events = events_of(&rig, "paper-new-u");
        assert_eq!(rig.order_state("paper-new-u"), "ACK", "{events:?}");
        assert!(
            !events
                .iter()
                .any(|event| event.contains("OWNERSHIP_BLOCKED")),
            "{events:?}"
        );
        assert!(
            !events.iter().any(|event| event.contains("KILL")),
            "{events:?}"
        );
        assert_eq!(io.state().sent.len(), 3);
    }

    // ── LIVE-5 / LIVE-12 rows the 2026-10-11 audit found untested ──────────

    /// `execution_broker_submits` of `intent`: (outcome, msg_cd, msg).
    fn attempt(rig: &Rig, intent: &str) -> (String, Option<String>, Option<String>) {
        rig.db(K::Execd)
            .query_row(
                "SELECT outcome, msg_cd, msg FROM execution_broker_submits WHERE intent_id=?1",
                [intent],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
    }

    fn accepted_late(request: u64, odno: &str) -> LateAnswer {
        LateAnswer {
            request,
            answer: Ok(OrderOutcome::Accepted {
                odno: odno.to_string(),
                org_no: Some("00950".to_string()),
                ord_time: None,
                msg_cd: "40600000".to_string(),
            }),
        }
    }

    /// Rows 1–2 through the driver: a send whose answer outlived its wait is
    /// `UNKNOWN_RECOVERY` with its capital held and nothing sent again; the
    /// send's own late answer names the order and it works on, still one send.
    #[test]
    fn an_unanswered_send_waits_unknown_and_its_late_answer_names_it() {
        let (mut rig, io, mut driver) = paper_world();
        io.push_answer(SendAnswer::Unanswered { request: 7 });
        submit(&mut rig, "p-late-ok");
        rig.tick(&mut driver, sec(3));
        assert_eq!(rig.order_state("p-late-ok"), "UNKNOWN_RECOVERY");
        assert_eq!(attempt(&rig, "p-late-ok").0, "UNKNOWN");
        assert!(paper_reserved(&rig) > 0, "held while unknown");
        rig.tick(&mut driver, sec(4));
        assert_eq!(io.state().sent.len(), 1, "nothing sent again");

        io.state().late.push(accepted_late(7, "0000032370"));
        rig.tick(&mut driver, sec(5));
        rig.tick(&mut driver, sec(6));
        assert_eq!(rig.order_state("p-late-ok"), "ACK");
        assert_eq!(attempt(&rig, "p-late-ok").0, "ACCEPTED");
        assert_eq!(io.state().sent.len(), 1, "one send, never another");
    }

    /// FIX-1025 A8: a send whose answer was lost holds the next BUY of its
    /// account, instrument and side — not sent, not refused, driven again
    /// (`DUPLICATE_HOLD`) — until the broker names the first; then it goes.
    /// A broker row of a working order of the key that execd holds no
    /// identity for holds it the same way, until the row is gone.
    #[test]
    fn a_lost_answer_holds_the_next_buy_of_its_key_until_the_broker_names_it() {
        let (mut rig, io, mut driver) = paper_world();
        io.push_answer(SendAnswer::Unanswered { request: 7 });
        submit(&mut rig, "p-dup-1");
        rig.tick(&mut driver, sec(3));
        assert_eq!(rig.order_state("p-dup-1"), "UNKNOWN_RECOVERY");

        submit(&mut rig, "p-dup-2");
        let report = rig.tick(&mut driver, sec(4));
        assert_eq!(rig.order_state("p-dup-2"), "INTENT", "{report:?}");
        assert_eq!(io.state().sent.len(), 1, "the second is not sent");
        assert!(
            report
                .refused
                .iter()
                .any(|refusal| refusal.intent_id == "p-dup-2"
                    && refusal.reason.contains("DUPLICATE_HOLD")),
            "{report:?}"
        );

        // The broker names the first; the second's answer is scripted before
        // the tick that may send it (an unscripted send is withdrawn, and
        // counted).
        io.state().late.push(accepted_late(7, "0000032380"));
        io.push_answer(accepted("0000032381", Some("00950")));
        rig.tick(&mut driver, sec(5));
        rig.tick(&mut driver, sec(6));
        rig.tick(&mut driver, sec(7));
        assert_eq!(rig.order_state("p-dup-1"), "ACK");
        assert_eq!(rig.order_state("p-dup-2"), "ACK");
        assert_eq!(io.state().sent.len(), 2, "sent once the first is named");

        // A working BUY of the key on the broker's rows that execd does not hold.
        {
            let mut state = io.state();
            state.cache.today_orders = Some(Stamped {
                value: paper::daily_ccld(
                    DATE,
                    vec![
                        row("0000032380", "0", &[("rmn_qty", "10")]),
                        row("0000032381", "0", &[("rmn_qty", "10")]),
                        row("0000032399", "0", &[("rmn_qty", "10")]),
                    ],
                ),
                at_ns: sec(8),
            });
        }
        submit(&mut rig, "p-dup-3");
        let report = rig.tick(&mut driver, sec(9));
        assert_eq!(rig.order_state("p-dup-3"), "INTENT", "{report:?}");
        assert_eq!(io.state().sent.len(), 2);
        // The row is gone: it goes.
        {
            let mut state = io.state();
            state.cache.today_orders = Some(Stamped {
                value: paper::daily_ccld(
                    DATE,
                    vec![
                        row("0000032380", "0", &[("rmn_qty", "10")]),
                        row("0000032381", "0", &[("rmn_qty", "10")]),
                        row("0000032399", "0", &[("rmn_qty", "0")]),
                    ],
                ),
                at_ns: sec(10),
            });
        }
        io.push_answer(accepted("0000032382", Some("00950")));
        rig.tick(&mut driver, sec(11));
        assert_eq!(rig.order_state("p-dup-3"), "ACK");
        assert_eq!(io.state().sent.len(), 3);
    }

    /// IN-0024 at the venue: an ambiguous send the broker's receipt named is
    /// compared with its own late answer when that comes — another order
    /// number goes to an operator (a second order may be at the broker) and
    /// changes nothing by itself; nothing is sent again.
    #[test]
    fn a_late_answer_that_contradicts_the_named_order_goes_to_an_operator() {
        let (mut rig, io, mut driver) = paper_world();
        io.push_answer(SendAnswer::Unanswered { request: 7 });
        submit(&mut rig, "p-late-x");
        rig.tick(&mut driver, sec(3));
        assert_eq!(rig.order_state("p-late-x"), "UNKNOWN_RECOVERY");
        io.push_notice(
            paper::receipt_notice("0000032372", u64::try_from(SHARES).unwrap(), false),
            sec(4),
        );
        rig.tick(&mut driver, sec(5));
        rig.tick(&mut driver, sec(6));
        assert_eq!(
            rig.order_state("p-late-x"),
            "ACK",
            "named by the broker's receipt"
        );

        io.state().late.push(accepted_late(7, "0000032999"));
        rig.tick(&mut driver, sec(7));
        let status = driver.paper_status(rig.now()).remove(0);
        assert!(
            status.manual_intervention.contains(&"p-late-x".to_string()),
            "{status:?}"
        );
        assert_eq!(rig.order_state("p-late-x"), "ACK", "nothing changed by it");
        assert_eq!(io.state().sent.len(), 1, "nothing sent again");
    }

    /// Row 6: a cancel of a partly filled order asks the broker for the
    /// remainder only, is sent once, and the broker's confirmation of that
    /// remainder ends it `CANCELLED` with the fills kept.
    #[test]
    fn a_cancel_after_a_partial_fill_asks_for_the_remainder_and_keeps_the_fills() {
        let (mut rig, io, mut driver) = acked("paper-pc", "0000032390", Some("00950"));
        io.push_notice(
            paper::fill_notice("0000032390", 4, "69900", "090005"),
            sec(4),
        );
        rig.tick(&mut driver, sec(5));
        assert_eq!(rig.order_state("paper-pc"), "PARTIAL");
        rig.commit(
            Vec::new(),
            vec![CancelRequest {
                intent_id: "paper-pc".into(),
                reason: "exit".into(),
            }],
        );
        io.state()
            .rvse_answers
            .push_back(accepted("0000099100", None));
        rig.tick(&mut driver, sec(6));
        let sent = io.state().rvse_sent.clone();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(
            sent[0].contains("\"ORD_QTY\":\"6\""),
            "the remainder: {sent:?}"
        );
        io.push_notice(
            paper::cancel_confirmed("0000099100", "0000032390", 6),
            sec(7),
        );
        rig.tick(&mut driver, sec(8));
        rig.tick(&mut driver, sec(9));
        assert_eq!(rig.order_state("paper-pc"), "CANCELLED");
        assert_eq!(filled(&rig, "paper-pc"), 4, "the fills kept");
        assert_eq!(io.state().rvse_sent.len(), 1, "sent once");
    }

    /// Row 6: a cancel the broker refuses leaves the order working (`ACK`),
    /// and the refused cancel is not sent again by itself.
    #[test]
    fn a_refused_cancel_leaves_the_order_working_and_is_not_sent_again() {
        let (mut rig, io, mut driver) = acked("paper-cr", "0000032391", Some("00950"));
        rig.commit(
            Vec::new(),
            vec![CancelRequest {
                intent_id: "paper-cr".into(),
                reason: "exit".into(),
            }],
        );
        io.state().rvse_answers.push_back(SendAnswer::Answered {
            request: 1,
            answer: Ok(OrderOutcome::Rejected {
                http_status: 200,
                msg_cd: "40660000".to_string(),
                msg: "정정취소 불가".to_string(),
            }),
        });
        rig.tick(&mut driver, sec(5));
        rig.tick(&mut driver, sec(6));
        rig.tick(&mut driver, sec(7));
        assert_eq!(rig.order_state("paper-cr"), "ACK");
        assert_eq!(io.state().rvse_sent.len(), 1, "sent once");
    }

    /// FIX-1025 A7 (2026-10-24: 184 refusals of four US buys, one a second):
    /// once the broker refused an order's cancel, the runtime's next cancel
    /// of it goes only after an open-orders read newer than the refusal shows
    /// the order still working, and no sooner than the backoff after the last
    /// ask (1 s, 2 s, 4 s ... up to 60 s); a read that shows it filled whole
    /// sends nothing.
    #[test]
    fn a_refused_cancel_goes_again_only_on_a_newer_read_and_spaced_out() {
        let (mut rig, io, mut driver) = acked("paper-rb", "0000032392", Some("00950"));
        let refuse = |io: &paper::FakeIo| {
            io.state().rvse_answers.push_back(SendAnswer::Answered {
                request: 1,
                answer: Ok(OrderOutcome::Rejected {
                    http_status: 200,
                    msg_cd: "40660000".to_string(),
                    msg: "정정취소 불가".to_string(),
                }),
            });
        };
        let cancel = |rig: &mut Rig| {
            rig.commit(
                Vec::new(),
                vec![CancelRequest {
                    intent_id: "paper-rb".into(),
                    reason: "exit".into(),
                }],
            );
        };
        let asked = io.state().ccld_requests.len();
        cancel(&mut rig);
        refuse(&io);
        rig.tick(&mut driver, sec(5));
        rig.tick(&mut driver, sec(6));
        assert_eq!(rig.order_state("paper-rb"), "ACK");
        assert_eq!(io.state().rvse_sent.len(), 1);

        // Asked again, no read since the refusal: nothing sent, the rows asked for.
        cancel(&mut rig);
        rig.tick(&mut driver, sec(7));
        rig.tick(&mut driver, sec(8));
        assert_eq!(rig.order_state("paper-rb"), "PENDING_CANCEL");
        assert_eq!(
            io.state().rvse_sent.len(),
            1,
            "no read after the refusal yet"
        );
        assert!(
            io.state().ccld_requests.len() > asked,
            "the rows are asked for"
        );

        // A newer read shows it working: sent again, and refused again.
        rows_at(&io, sec(8) + 1, vec![row("0000032392", "0", &[])]);
        refuse(&io);
        rig.tick(&mut driver, sec(9));
        rig.tick(&mut driver, sec(10));
        assert_eq!(io.state().rvse_sent.len(), 2, "sent on the newer read");
        assert_eq!(rig.order_state("paper-rb"), "ACK");

        // Two refusals: the next cancel waits 2 s after the last ask (sec 9).
        cancel(&mut rig);
        rows_at(&io, sec(10) + 1, vec![row("0000032392", "0", &[])]);
        rig.tick(&mut driver, sec(10) + 500_000_000);
        assert_eq!(io.state().rvse_sent.len(), 2, "inside the backoff");
        // The read now shows it filled whole: nothing is sent.
        rows_at(&io, sec(11), vec![row("0000032392", "10", &[])]);
        rig.tick(&mut driver, sec(12));
        rig.tick(&mut driver, sec(13));
        assert_eq!(
            io.state().rvse_sent.len(),
            2,
            "the order is gone: no cancel"
        );
    }

    /// Row 8: a send the broker refused for its rate (`EGW00201`) is
    /// `REJECTED`, its capital released, and never sent again — across later
    /// steps and an execd restart.
    #[test]
    fn a_rate_limited_send_is_rejected_and_never_sent_again() {
        let (mut rig, io, mut driver) = paper_world();
        io.push_answer(SendAnswer::Answered {
            request: 1,
            answer: Ok(OrderOutcome::RateLimited { http_status: 200 }),
        });
        submit(&mut rig, "p-rate");
        rig.tick(&mut driver, sec(3));
        assert_eq!(rig.order_state("p-rate"), "REJECTED");
        let (outcome, _, msg) = attempt(&rig, "p-rate");
        assert_eq!(outcome, "REJECTED");
        assert!(
            msg.as_deref().is_some_and(|m| m.contains("RATE_LIMIT")),
            "{msg:?}"
        );
        for second in 4..7 {
            rig.tick(&mut driver, sec(second));
        }
        drop(driver);
        rig.restart_execd();
        rig.pump();
        let mut driver = paper_driver(&rig, &io);
        rig.tick(&mut driver, sec(10));
        assert_eq!(io.state().sent.len(), 1, "one send");
        assert_eq!(paper_reserved(&rig), 0, "released");
    }

    /// Row 8: a send withdrawn before it left goes again only inside its
    /// resend window; past it the attempt is `REJECTED` (nothing left the
    /// process, nothing is unknown) and its capital released.
    #[test]
    fn a_send_that_never_left_is_given_up_after_its_resend_window() {
        let (mut rig, io, mut driver) = paper_world();
        // No answer scripted: every hand-over is withdrawn before it starts.
        submit(&mut rig, "p-window");
        rig.tick(&mut driver, sec(3));
        // The account stays answered, so only the window decides.
        io.healthy(sec(3) + 30 * SECOND, 50_000_000, 0);
        rig.tick(&mut driver, sec(3) + 31 * SECOND);
        rig.tick(&mut driver, sec(3) + 32 * SECOND);
        assert_eq!(rig.order_state("p-window"), "REJECTED");
        assert_eq!(attempt(&rig, "p-window").0, "REJECTED");
        assert_eq!(paper_reserved(&rig), 0, "released");
    }

    /// FIX-1025 D2 (정민님 2026-10-25): the account's broker reads stale — the
    /// balance and the open orders last answered more than the venue's
    /// `cash_max_age_ns` (30 s) ago — refuse a new BUY at check 2
    /// (`BROKER_READ_STALE`, nothing sent), and never the protective SELL of
    /// the held lot (a stop touched): it goes to the broker, carrying
    /// `PROTECTIVE_OVERRIDE`.
    #[test]
    fn stale_broker_reads_refuse_a_buy_and_send_the_protective_sell() {
        let (mut rig, io, mut driver) = acked("p-stale-lot", "0000032430", Some("00950"));
        io.push_notice(
            paper::fill_notice(
                "0000032430",
                u64::try_from(SHARES).unwrap(),
                "69900",
                "090010",
            ),
            sec(5),
        );
        rig.tick(&mut driver, sec(6));
        assert_eq!(rig.order_state("p-stale-lot"), "FILLED");
        io.healthy(sec(7), 50_000_000, u64::try_from(SHARES).unwrap());
        rig.tick(&mut driver, sec(8));
        assert!(driver.paper_status(rig.now())[0].new_risk_ready);

        // No answer since sec(7): stale from sec(37) on.
        let stale = sec(7) + 31 * SECOND;
        rig.tick(&mut driver, stale);
        let status = driver.paper_status(rig.now()).remove(0);
        assert!(!status.new_risk_ready, "{status:?}");
        assert_eq!(status.account_truth, Some(Quality::Stale), "{status:?}");
        assert!(
            status
                .degraded
                .iter()
                .any(|reason| reason.starts_with("BROKER_READ_STALE: balance read 31000 ms ago")),
            "{status:?}"
        );
        let sent = io.state().sent.len();

        submit(&mut rig, "p-stale-buy");
        rig.tick(&mut driver, stale + SECOND);
        assert_eq!(rig.order_state("p-stale-buy"), "REJECTED");
        assert!(
            events_of(&rig, "p-stale-buy")
                .iter()
                .any(|event| event.contains("PreflightDenied")
                    && event.contains("BROKER_READ_STALE")),
            "{:?}",
            events_of(&rig, "p-stale-buy")
        );
        assert_eq!(io.state().sent.len(), sent, "the buy is not sent");

        // The stop is touched: the lot's protective SELL goes.
        io.push_answer(accepted("0000032431", Some("00950")));
        let lot = "lot-p-stale-lot";
        let revision = revision_of(&rig, PAPER);
        let position = rig.lot_revision_on(PAPER, lot);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                exit_on(
                    &paper_kr(),
                    "p-stale-exit",
                    lot,
                    SHARES,
                    None,
                    revision,
                    position,
                ),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .unwrap();
        rig.pump();
        rig.tick(&mut driver, stale + 2 * SECOND);
        assert_eq!(
            rig.order_state("p-stale-exit"),
            "ACK",
            "{:?}",
            events_of(&rig, "p-stale-exit")
        );
        assert_eq!(
            io.state().sent.len(),
            sent + 1,
            "the protective sell is sent"
        );
        assert!(
            rig.preflight_warnings("p-stale-exit")
                .contains(&"PROTECTIVE_OVERRIDE".to_string()),
            "{:?}",
            rig.preflight_warnings("p-stale-exit")
        );
    }

    /// Row 9: a refused access token stops new broker actions — the BUY it
    /// answered is `REJECTED` and a protective SELL is held at check 6
    /// (`ORDER_CAPABILITY_DOWN`, nothing sent) — until the broker answers the
    /// account again; then the protective SELL goes out.
    #[test]
    fn a_refused_token_holds_sends_until_the_broker_answers_again() {
        let (mut rig, io, mut driver) = acked("p-auth-lot", "0000032420", Some("00950"));
        io.push_notice(
            paper::fill_notice(
                "0000032420",
                u64::try_from(SHARES).unwrap(),
                "69900",
                "090010",
            ),
            sec(5),
        );
        rig.tick(&mut driver, sec(6));
        assert_eq!(rig.order_state("p-auth-lot"), "FILLED");
        io.healthy(sec(7), 50_000_000, u64::try_from(SHARES).unwrap());
        rig.tick(&mut driver, sec(8));

        io.push_answer(SendAnswer::Answered {
            request: 2,
            answer: Ok(OrderOutcome::AuthFailed {
                http_status: 500,
                msg_cd: Some("EGW00123".to_string()),
            }),
        });
        submit(&mut rig, "p-auth-buy");
        rig.tick(&mut driver, sec(9));
        assert_eq!(rig.order_state("p-auth-buy"), "REJECTED");
        let status = driver.paper_status(rig.now()).remove(0);
        assert!(!status.order_capability, "{status:?}");
        let sent = io.state().sent.len();

        let protect = |rig: &mut Rig, intent: &str| {
            let lot = "lot-p-auth-lot";
            let revision = revision_of(rig, PAPER);
            let position = rig.lot_revision_on(PAPER, lot);
            let now = rig.step();
            rig.runtime()
                .submit_execution_plan(
                    exit_on(&paper_kr(), intent, lot, SHARES, None, revision, position),
                    ExecutionMode::Paper,
                    now,
                    CrashPoint::None,
                )
                .unwrap();
            rig.pump();
        };
        protect(&mut rig, "p-auth-exit-1");
        rig.tick(&mut driver, sec(10));
        assert_eq!(rig.order_state("p-auth-exit-1"), "REJECTED");
        assert!(
            events_of(&rig, "p-auth-exit-1")
                .iter()
                .any(|event| event.contains("ORDER_CAPABILITY_DOWN")),
            "{:?}",
            events_of(&rig, "p-auth-exit-1")
        );
        assert_eq!(
            io.state().sent.len(),
            sent,
            "nothing sent under the refused token"
        );

        // The broker answers the account again: sends resume.
        io.healthy(sec(11), 50_000_000, u64::try_from(SHARES).unwrap());
        rig.tick(&mut driver, sec(12));
        io.push_answer(accepted("0000032421", Some("00950")));
        protect(&mut rig, "p-auth-exit-2");
        rig.tick(&mut driver, sec(13));
        assert_eq!(rig.order_state("p-auth-exit-2"), "ACK");
        assert_eq!(io.state().sent.len(), sent + 1);
    }

    /// Row 10: shares the broker holds that execd's book does not are never
    /// adopted: the pair diverges — and no longer holds new risk (FIX-1025
    /// D2: the account's fresh broker reads admit it, no pair's row refuses
    /// it): a new BUY is admitted and sent.
    #[test]
    fn broker_only_shares_diverge_and_no_longer_hold_new_risk() {
        let (mut rig, io, mut driver) = paper_world();
        io.healthy(sec(3), 50_000_000, 10);
        // The pair was reconciled at second 2 (`paper_world`): its next
        // reconcile is due a `RECONCILE_INTERVAL_NS` later.
        rig.tick(&mut driver, sec(8));
        rig.tick(&mut driver, sec(9));
        assert_ne!(
            truth_of(&rig, K::Execd, PAPER).as_deref(),
            Some("MATCHED"),
            "the broker's shares are not execd's"
        );
        let revision = revision_of(&rig, PAPER);
        let now = rig.step();
        let admitted = rig.runtime().submit_execution_plan(
            entry_on(&paper_kr(), "p-orphan-buy", LIMIT, revision),
            ExecutionMode::Paper,
            now,
            CrashPoint::None,
        );
        assert!(admitted.is_ok(), "{admitted:?}");
        rig.pump();
        rig.tick(&mut driver, sec(10));
        assert_eq!(
            io.state().sent.len(),
            1,
            "{:?}",
            events_of(&rig, "p-orphan-buy")
        );
    }

    /// KIS refused the notice subscribe (paper probe 2026-10-12: `OPSP0017`,
    /// a wrong HTS id): the venue says so by its code and message, in place of
    /// a bare "not connected" — and, the broker reads fresh, holds no new risk
    /// (FIX-1025 D2).
    #[test]
    fn a_refused_notice_subscribe_is_said_by_its_code() {
        use stock_broker_kis::net::service::NoticeRefusal;
        use stock_host::execution::kis_venue::NOTICE_SUBSCRIBE_REFUSED;

        let (mut rig, io, mut driver) = paper_world();
        {
            let mut state = io.state();
            state.status.connected = false;
            state.status.continuous_since_ns = None;
            state.status.refused = Some(Stamped {
                value: NoticeRefusal {
                    msg_cd: Some("OPSP0017".to_string()),
                    msg: Some("ERROR : htsid가잘못되었습니다".to_string()),
                },
                at_ns: sec(2),
            });
        }
        rig.tick(&mut driver, sec(3));
        let status = driver.paper_status(rig.now()).remove(0);
        assert_eq!(status.notices_connected, Some(false), "{status:?}");
        assert!(status.new_risk_ready, "{status:?}");
        let expected =
            format!("{NOTICE_SUBSCRIBE_REFUSED}(OPSP0017): ERROR : htsid가잘못되었습니다");
        assert!(
            status
                .degraded
                .iter()
                .any(|reason| reason.starts_with(&expected)),
            "{status:?}"
        );
        assert!(
            !status
                .degraded
                .iter()
                .any(|reason| reason.starts_with("execution notices not connected")),
            "one line for the channel, not two: {status:?}"
        );
    }

    /// Row 17 (FIX-1025 D2): with the broker reads fresh, a notice channel
    /// that is down is said in the status and holds no new risk — a new BUY is
    /// sent.
    #[test]
    fn a_notice_channel_down_alone_no_longer_holds_new_risk() {
        let (mut rig, io, mut driver) = paper_world();
        io.state().status.connected = false;
        rig.tick(&mut driver, sec(3));
        let status = driver.paper_status(rig.now()).remove(0);
        assert_eq!(status.notices_connected, Some(false), "{status:?}");
        assert!(
            status
                .degraded
                .iter()
                .any(|reason| reason.contains("execution notices not connected")),
            "{status:?}"
        );
        assert!(status.new_risk_ready, "{status:?}");
        submit(&mut rig, "p-deaf");
        rig.tick(&mut driver, sec(4));
        assert_ne!(
            rig.order_state("p-deaf"),
            "REJECTED",
            "{:?}",
            events_of(&rig, "p-deaf")
        );
        // The bare 'not connected' line: no refusal was stated.
        assert!(
            !status
                .degraded
                .iter()
                .any(|reason| reason.contains("NOTICE_SUBSCRIBE_REFUSED")),
            "{status:?}"
        );
        assert_eq!(io.state().sent.len(), 1);
    }

    /// F-1: a fill held over shares reconciliation counted without a name
    /// is never settled from the daily-order answer it came after — the venue
    /// asks again, and the broker's next, larger cumulative is restated.
    #[test]
    fn a_held_fill_asks_the_broker_again_and_its_next_cumulative_is_counted() {
        let (mut rig, io, driver) = acked("paper-held", "0000032341", Some("00950"));
        drop(driver);
        let mut driver = restarted(&mut rig, &io, "paper-held");
        rig.tick(&mut driver, sec(30));
        // 3 of 10 filled while execd was down: counted, unnamed.
        rows_at(&io, sec(30) + 1, vec![row("0000032341", "3", &[])]);
        rig.tick(&mut driver, sec(31));
        assert_eq!(rig.order_state("paper-held"), "PARTIAL");
        assert_eq!(filled(&rig, "paper-held"), 3);
        let asked = io.state().ccld_requests.len();

        // A fill notice of two shares: held over the three unnamed ones.
        io.push_notice(
            paper::fill_notice("0000032341", 2, "69900", "090040"),
            sec(40),
        );
        rig.tick(&mut driver, sec(41));
        assert_eq!(
            rig.order_state("paper-held"),
            "UNKNOWN_RECOVERY",
            "the held fill waits for the broker, not for the answer it came after"
        );
        assert!(
            io.state().ccld_requests.len() > asked,
            "the daily orders are asked for again"
        );

        // The broker's next answer counts them: 5 filled.
        rows_at(&io, sec(41) + 1, vec![row("0000032341", "5", &[])]);
        rig.tick(&mut driver, sec(47));
        assert_eq!(rig.order_state("paper-held"), "PARTIAL");
        assert_eq!(filled(&rig, "paper-held"), 5);
    }

    /// F-2: a break in the notice channel while an order worked is said in
    /// the status until the broker's row of the order — asked for after the
    /// break closed — restates what filled unheard. It holds no new risk
    /// (FIX-1025 D2: the broker reads are fresh).
    #[test]
    fn a_notice_gap_is_said_until_the_rows_restate_it() {
        let (mut rig, io, mut driver) = acked("paper-gap", "0000032342", Some("00950"));
        rig.tick(&mut driver, sec(6));
        assert!(driver.paper_status(rig.now())[0].new_risk_ready);
        // The channel breaks at sec(10) while it stays connected — a notice
        // line that would not decode (2026-10-21): what filled before was
        // not heard.
        {
            let mut state = io.state();
            state.status.continuous_since_ns = Some(sec(10));
            state.status.undecodable = 1;
            state.status.last_break = Some(Stamped {
                value: "an undecodable notice line: notice: 23 fields for 1 record(s) of 26"
                    .to_string(),
                at_ns: sec(10),
            });
        }
        rig.tick(&mut driver, sec(11));
        let status = driver.paper_status(rig.now()).remove(0);
        assert!(
            status.new_risk_ready
                && status
                    .degraded
                    .iter()
                    .any(|reason| reason.contains("notice channel")),
            "{status:?}"
        );
        // The status names the break's cause, its instant and the counts.
        let expected = format!(
            "a break in the notice channel (last break at {}: an undecodable notice line: \
             notice: 23 fields for 1 record(s) of 26; 1 undecodable and 0 foreign notice \
             line(s), 1 session(s) so far): working orders await their daily-order rows",
            sec(10)
        );
        assert!(status.degraded.contains(&expected), "{status:?}");
        assert!(!io.state().ccld_requests.is_empty());
        // The broker's row: 4 filled in the gap.
        rows_at(&io, sec(11) + 1, vec![row("0000032342", "4", &[])]);
        rig.tick(&mut driver, sec(16));
        assert_eq!(rig.order_state("paper-gap"), "PARTIAL");
        assert_eq!(filled(&rig, "paper-gap"), 4);
        let status = driver.paper_status(rig.now()).remove(0);
        assert!(
            status
                .degraded
                .iter()
                .all(|reason| !reason.contains("notice channel")),
            "{status:?}"
        );
    }

    // ── shares a broker row counted: their lots (lead D1–D5, 2026-10-21) ────
    //
    // 2026-10-21 KR-PAPER-1 bought 38 068270 that only the daily-order rows
    // counted (the notices broke continuity): the order sealed `FILLED` with
    // `unattributed_filled` 38 and no lot, so no protective sell could be
    // admitted and the pair's truth stayed `DIVERGED_UNKNOWN`. A row that
    // names our order attributes its cumulative to that order: the shares
    // enter its lots once, as an unnamed step, and a fill id that names them
    // later moves no lot.

    /// The runtime's lots of the paper account: `(position, qty, avg)`.
    fn paper_lots(rig: &Rig) -> Vec<(String, i64, i64)> {
        let db = rig.db(K::Runtime);
        let mut stmt = db
            .prepare(
                "SELECT position_id,qty_raw,avg_price_raw FROM open_positions \
                 WHERE account_id=?1 ORDER BY position_id",
            )
            .unwrap();
        stmt.query_map([PAPER], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// The lot journal of the paper account: `(fill id, price)` in order.
    fn paper_lot_events(rig: &Rig) -> Vec<(String, i64)> {
        let db = rig.db(K::Runtime);
        let mut stmt = db
            .prepare(
                "SELECT fill_id,price_raw FROM execution_lot_events \
                 WHERE account_id=?1 ORDER BY causal_seq",
            )
            .unwrap();
        stmt.query_map([PAPER], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// The broker order id execd holds for `intent`.
    fn broker_id(rig: &Rig, intent: &str) -> String {
        rig.db(K::Execd)
            .query_row(
                "SELECT broker_order_id FROM orders WHERE order_id=?1",
                [intent],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// `(unattributed, held)` shares of `intent`'s record on `kind`'s side.
    fn unnamed_and_held(rig: &Rig, kind: K, intent: &str) -> (i64, usize) {
        let record: String = rig
            .db(kind)
            .query_row(
                "SELECT record_json FROM execution_intents WHERE intent_id=?1",
                [intent],
                |r| r.get(0),
            )
            .unwrap();
        let record: serde_json::Value = serde_json::from_str(&record).unwrap();
        (
            record["unattributed_filled"]["raw"].as_i64().unwrap(),
            record["pending_attribution"].as_array().map_or(0, Vec::len),
        )
    }

    /// The paper pair's truth on `kind`'s side.
    fn paper_truth(rig: &Rig, kind: K) -> Option<String> {
        rig.db(kind)
            .query_row(
                "SELECT state FROM execution_truth WHERE account_id=?1 AND instrument_id=?2",
                [PAPER, INSTRUMENT],
                |r| r.get(0),
            )
            .ok()
    }

    /// A break in the notice channel at `sec(10)` while `intent` works, then
    /// the broker's row of it stating `filled` shares, received after the
    /// break closed — the 2026-10-21 path.
    fn restated_by_row(
        rig: &mut Rig,
        io: &paper::FakeIo,
        driver: &mut ExecdDriver,
        odno: &'static str,
        filled: &'static str,
    ) {
        io.state().status.continuous_since_ns = Some(sec(10));
        rig.tick(driver, sec(11));
        rows_at(io, sec(11) + 1, vec![row(odno, filled, &[])]);
        rig.tick(driver, sec(16));
    }

    /// Ticks until execd's truth of the paper pair is `MATCHED` (the
    /// broker holding `held` shares), at most a minute.
    fn until_matched(
        rig: &mut Rig,
        io: &paper::FakeIo,
        driver: &mut ExecdDriver,
        from: i64,
        held: u64,
    ) {
        for second in 0..60 {
            io.healthy(sec(from + second), 50_000_000, held);
            rig.tick(driver, sec(from + second) + 1);
            if paper_truth(rig, K::Execd).as_deref() == Some("MATCHED") {
                return;
            }
        }
        panic!(
            "the paper pair never matched: execd {:?}",
            paper_truth(rig, K::Execd)
        );
    }

    /// D1 + D5: a BUY only its broker row counted opens its lot at the row's
    /// average, under the step's deterministic id; the reservation is
    /// committed, the pair matches the broker, and the lot's protective
    /// stop is admitted.
    #[test]
    fn a_row_counted_buy_opens_its_lot_and_its_stop_is_admitted() {
        let (mut rig, io, mut driver) = acked("paper-row", "0000032601", Some("00950"));
        restated_by_row(&mut rig, &io, &mut driver, "0000032601", "10");
        assert_eq!(rig.order_state("paper-row"), "FILLED");
        assert!(rig.fills("paper-row").is_empty(), "no notice named a fill");
        assert_eq!(unnamed_and_held(&rig, K::Runtime, "paper-row"), (SHARES, 0));
        let step = format!("unnamed:{}:{SHARES}", broker_id(&rig, "paper-row"));
        assert_eq!(paper_lot_events(&rig), vec![(step, 69_900)]);
        assert_eq!(
            paper_lots(&rig),
            vec![(format!("{PAPER}:lot-paper-row"), SHARES, 69_900)]
        );
        assert_eq!(paper_reserved(&rig), 0, "every counted share is committed");
        until_matched(
            &mut rig,
            &io,
            &mut driver,
            20,
            u64::try_from(SHARES).unwrap(),
        );

        let lot = "lot-paper-row";
        let revision = revision_of(&rig, PAPER);
        let position = rig.lot_revision_on(PAPER, lot);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                exit_on(
                    &paper_kr(),
                    "paper-row-stop",
                    lot,
                    SHARES,
                    None,
                    revision,
                    position,
                ),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .expect("a protective stop on a row-counted lot is admitted");
        rig.pump();
        io.push_answer(accepted("0000032602", Some("00950")));
        rig.tick(&mut driver, sec(90));
        assert_eq!(
            rig.order_state("paper-row-stop"),
            "ACK",
            "{:?}",
            events_of(&rig, "paper-row-stop")
        );
    }

    /// An unnamed step has no broker fill row (IN-0053: no row may sit beside
    /// the named fill that later names its shares); its instant is the event
    /// that booked it — when execd observed the broker's row that counted the
    /// shares (the row states the order's time, never a fill time). The desk's
    /// day P&L reads it from the runtime's own events (`OBSERVED_AT`).
    #[test]
    fn an_unnamed_steps_instant_is_the_row_observation_that_booked_it() {
        let (mut rig, io, mut driver) = acked("paper-when", "0000032611", Some("00950"));
        restated_by_row(&mut rig, &io, &mut driver, "0000032611", "10");
        assert!(rig.fills("paper-when").is_empty(), "no notice named a fill");
        let step = format!("unnamed:{}:{SHARES}", broker_id(&rig, "paper-when"));
        let db = rig.db(K::Runtime);
        let resolved: i64 = db
            .query_row(
                "SELECT occurred_at_ns FROM execution_events \
                 WHERE intent_id=?1 AND event_id LIKE ?2",
                ["paper-when", "paper-when:broker-row-resolve:%"],
                |r| r.get(0),
            )
            .unwrap();
        let instants = stock_host::execution::unnamed_step_instants(&db, PAPER).unwrap();
        assert_eq!(instants, BTreeMap::from([(step, resolved)]));
        assert!(
            resolved > sec(11),
            "observed when the row was read, after the break: {resolved}"
        );
        // An account with no unnamed step has nothing to replay.
        assert!(
            stock_host::execution::unnamed_step_instants(&db, "NO-SUCH-ACCOUNT")
                .unwrap()
                .is_empty()
        );
    }

    /// A row's average over fills at several prices is off the price grid
    /// (`avg_prvs` 69933.3333); read exactly it was no average, and the
    /// runner's lot could not take the answer — it stayed `UNKNOWN_RECOVERY`
    /// with no shares and its candidate `ORDER_PENDING` while execd's lot held
    /// them (US-PAPER-1 TNL/KBR/MPC 2026-10-21). The venue states it on the
    /// grid against the account (a buy rounds up), and the step's lot carries it.
    #[test]
    fn an_off_grid_row_average_is_stated_rounded_against_the_account() {
        let (mut rig, io, mut driver) = acked("paper-avg", "0000032621", Some("00950"));
        io.state().status.continuous_since_ns = Some(sec(10));
        rig.tick(&mut driver, sec(11));
        rows_at(
            &io,
            sec(11) + 1,
            vec![row("0000032621", "10", &[("avg_prvs", "69933.3333")])],
        );
        rig.tick(&mut driver, sec(16));
        assert_eq!(rig.order_state("paper-avg"), "FILLED");
        let average: serde_json::Value = rig
            .db(K::Execd)
            .query_row(
                "SELECT json_extract(event_json,'$.event.ReconcileResolved.avg_fill_price') \
                 FROM execution_events WHERE intent_id=?1 AND event_id LIKE ?2",
                ["paper-avg", "paper-avg:broker-row-resolve:%"],
                |r| r.get::<_, String>(0),
            )
            .map(|text| serde_json::from_str(&text).unwrap())
            .unwrap();
        assert_eq!(average, serde_json::json!({"raw": 69_934, "scale": 0}));
        let step = format!("unnamed:{}:{SHARES}", broker_id(&rig, "paper-avg"));
        assert_eq!(paper_lot_events(&rig), vec![(step, 69_934)]);
    }

    /// The averages execd restated `intent` with (`<intent>:broker-average:<revision>`), as
    /// `kind`'s side holds them.
    fn restated_averages(rig: &Rig, kind: K, intent: &str) -> Vec<serde_json::Value> {
        let db = rig.db(kind);
        let mut stmt = db
            .prepare(
                "SELECT json_extract(event_json,'$.event.ReconcileResolved.avg_fill_price') \
                 FROM execution_events WHERE intent_id=?1 AND event_id LIKE ?2 \
                 ORDER BY causal_seq",
            )
            .unwrap();
        stmt.query_map([intent, &format!("{intent}:broker-average:%")], |r| {
            r.get::<_, String>(0)
        })
        .unwrap()
        .map(|text| serde_json::from_str(&text.unwrap()).unwrap())
        .collect()
    }

    /// A BUY sealed by a row that counted its shares with no average (the step booked at the
    /// order's bound, the runner's lot left unpriced): `odno`, sealed by `sec(16)`.
    fn sealed_without_average(
        odno: &'static str,
        intent: &str,
    ) -> (Rig, paper::FakeIo, ExecdDriver) {
        let (mut rig, io, mut driver) = acked(intent, odno, Some("00950"));
        io.state().status.continuous_since_ns = Some(sec(10));
        rig.tick(&mut driver, sec(11));
        rows_at(&io, sec(11) + 1, vec![row(odno, "10", &[("avg_prvs", "")])]);
        rig.tick(&mut driver, sec(16));
        assert_eq!(rig.order_state(intent), "FILLED");
        assert!(restated_averages(&rig, K::Execd, intent).is_empty());
        (rig, io, driver)
    }

    /// The recovery of a lot an unpriced answer left in `UNKNOWN_RECOVERY` (US-PAPER-1
    /// TNL/KBR/MPC/GFL 2026-10-21), KR account: on every pass execd asks the broker's row of
    /// the sealed BUY again, and the first answer stating an average restates the order with it
    /// — on both files, the order's own state and cumulative, no lot step added (the step stays
    /// the one booking of the shares) — once: the next pass finds nothing to ask.
    #[test]
    fn a_sealed_buys_missing_average_is_restated_from_its_row_once_and_books_nothing() {
        let (mut rig, io, mut driver) = sealed_without_average("0000032631", "paper-sealed");
        let booked = paper_lot_events(&rig);
        assert_eq!(booked.len(), 1, "{booked:?}");
        let counted = unnamed_and_held(&rig, K::Runtime, "paper-sealed");

        rows_at(
            &io,
            sec(30),
            vec![row("0000032631", "10", &[("avg_prvs", "69933.3333")])],
        );
        let report = rig.tick(&mut driver, sec(31));
        assert_eq!(report.paper[0].sealed_priced, 1, "{report:?}");
        let average = serde_json::json!({"raw": 69_934, "scale": 0});
        assert_eq!(
            restated_averages(&rig, K::Execd, "paper-sealed"),
            vec![average.clone()]
        );
        assert_eq!(
            restated_averages(&rig, K::Runtime, "paper-sealed"),
            vec![average],
            "the runtime holds the answer its lot is priced by"
        );
        assert_eq!(rig.order_state("paper-sealed"), "FILLED");
        assert_eq!(paper_lot_events(&rig), booked, "no second booking");
        // The runner's input (`manage.on_execution`, `runner::execution_fact`): the sealed
        // order's own answer with the average — `FILLED`, every share, nothing remaining — the
        // fact `starter_ladder`'s recovery tests feed the lot.
        let records = rig.runtime().execution_events_after(0, 1_024).unwrap();
        let restated: Vec<_> = records
            .iter()
            .filter(|record| record.event_id.contains(":broker-average:"))
            .collect();
        let [record] = restated.as_slice() else {
            panic!("one restatement reaches the runner: {restated:?}");
        };
        assert_eq!(record.intent_id, "paper-sealed");
        assert_eq!(record.state, stock_domain::execution::OrderState::Filled);
        assert_eq!(record.cumulative_filled.raw(), SHARES);
        assert_eq!(record.remaining.raw(), 0);
        let stock_execution::OrderEvent::ReconcileResolved {
            observed,
            cumulative_filled,
            avg_fill_price: Some(average),
            ..
        } = &record.event
        else {
            panic!("a priced answer: {:?}", record.event);
        };
        assert_eq!(*observed, stock_domain::execution::OrderState::Filled);
        assert_eq!(cumulative_filled.raw(), SHARES);
        assert_eq!((average.raw(), average.scale()), (69_934, 0));
        assert_eq!(unnamed_and_held(&rig, K::Runtime, "paper-sealed"), counted);

        let report = rig.tick(&mut driver, sec(45));
        assert_eq!(report.paper[0].sealed_priced, 0);
        assert_eq!(restated_averages(&rig, K::Execd, "paper-sealed").len(), 1);
    }

    /// The row states no average at all: the KR account's own balance (`VTTC8434R`) prices
    /// the sealed BUY by its `pchs_avg_pric` — only from an answer after the question, the
    /// order the pair's only holder of exactly the shares the balance holds.
    #[test]
    fn a_sealed_buy_with_no_row_average_is_priced_by_its_only_holding_on_the_balance() {
        let (mut rig, io, mut driver) = sealed_without_average("0000032641", "paper-held");
        let booked = paper_lot_events(&rig);
        let report = rig.tick(&mut driver, sec(25));
        assert_eq!(
            report.paper[0].sealed_priced, 0,
            "no balance after the question"
        );

        io.healthy(sec(30), 50_000_000, u64::try_from(SHARES).unwrap());
        io.state().cache.balance.as_mut().unwrap().value.holdings[0].pchs_avg_pric =
            Some(paper::decimal("69950"));
        let report = rig.tick(&mut driver, sec(31));
        assert_eq!(report.paper[0].sealed_priced, 1, "{report:?}");
        assert_eq!(
            restated_averages(&rig, K::Execd, "paper-held"),
            vec![serde_json::json!({"raw": 69_950, "scale": 0})]
        );
        assert_eq!(paper_lot_events(&rig), booked);
    }

    /// GPT-AUTO-CHECK-0007's 60 → 80 case at the venue: 4 named, the row
    /// counts 6 (2 unnamed, booked once), then the notice of those 2 arrives
    /// late. It is held, the next row names it, and the lots hold 6 — never 8.
    #[test]
    fn a_late_notice_of_row_counted_shares_moves_no_lot() {
        let (mut rig, io, mut driver) = acked("paper-late", "0000032611", Some("00950"));
        io.push_notice(
            paper::fill_notice("0000032611", 4, "69900", "090010"),
            sec(5),
        );
        rig.tick(&mut driver, sec(6));
        assert_eq!(filled(&rig, "paper-late"), 4);
        restated_by_row(&mut rig, &io, &mut driver, "0000032611", "6");
        assert_eq!(filled(&rig, "paper-late"), 6);
        assert_eq!(unnamed_and_held(&rig, K::Runtime, "paper-late"), (2, 0));
        assert_eq!(paper_lots(&rig)[0].1, 6);

        io.push_notice(
            paper::fill_notice("0000032611", 2, "69900", "090020"),
            sec(17),
        );
        rig.tick(&mut driver, sec(18));
        assert_eq!(rig.order_state("paper-late"), "UNKNOWN_RECOVERY");
        assert_eq!(unnamed_and_held(&rig, K::Runtime, "paper-late").1, 1);
        assert_eq!(paper_lots(&rig)[0].1, 6, "a held fill moves no lot");
        rig.tick(&mut driver, sec(19));
        rows_at(&io, sec(19) + 1, vec![row("0000032611", "6", &[])]);
        rig.tick(&mut driver, sec(25));
        assert_eq!(rig.order_state("paper-late"), "PARTIAL");
        assert_eq!(filled(&rig, "paper-late"), 6);
        assert_eq!(
            unnamed_and_held(&rig, K::Runtime, "paper-late"),
            (0, 0),
            "the row named the held fill: {:?}",
            events_of(&rig, "paper-late")
        );
        assert_eq!(paper_lots(&rig)[0].1, 6, "the lots hold 6, never 8");
        let journal = paper_lot_events(&rig);
        assert_eq!(
            journal.len(),
            2,
            "the named 4 and the unnamed 2: {journal:?}"
        );
        assert!(journal[1].0.starts_with("unnamed:"), "{journal:?}");
    }

    /// A row counts part of the order, a notice brings the rest: the notice
    /// arrives over unnamed shares, so it is held; the row that counts the
    /// whole order names it, and the lots hold the order once.
    #[test]
    fn a_partial_row_then_a_notice_for_the_rest_books_the_order_once() {
        let (mut rig, io, mut driver) = acked("paper-rest", "0000032621", Some("00950"));
        restated_by_row(&mut rig, &io, &mut driver, "0000032621", "4");
        assert_eq!(rig.order_state("paper-rest"), "PARTIAL");
        assert_eq!(paper_lots(&rig)[0].1, 4);

        io.push_notice(
            paper::fill_notice("0000032621", 6, "69900", "090030"),
            sec(17),
        );
        rig.tick(&mut driver, sec(18));
        assert_eq!(paper_lots(&rig)[0].1, 4, "a held fill moves no lot");
        rig.tick(&mut driver, sec(19));
        rows_at(&io, sec(19) + 1, vec![row("0000032621", "10", &[])]);
        rig.tick(&mut driver, sec(25));
        assert_eq!(rig.order_state("paper-rest"), "FILLED");
        assert_eq!(unnamed_and_held(&rig, K::Runtime, "paper-rest").1, 0);
        assert_eq!(paper_lots(&rig)[0].1, SHARES, "the order, once");
        let total: i64 = paper_lots(&rig).iter().map(|lot| lot.1).sum();
        assert_eq!(total, SHARES);
        assert_eq!(paper_reserved(&rig), 0);
        until_matched(
            &mut rig,
            &io,
            &mut driver,
            30,
            u64::try_from(SHARES).unwrap(),
        );
    }

    /// A notice that arrives after the row sealed the order `FILLED`: a
    /// sealed order's cumulative is final, so the notice is among the shares
    /// it counts — it is named at once (`attribute_sealed`) and moves no lot.
    #[test]
    fn a_notice_after_the_row_sealed_the_order_is_named_and_moves_no_lot() {
        let (mut rig, io, mut driver) = acked("paper-sealed", "0000032631", Some("00950"));
        restated_by_row(&mut rig, &io, &mut driver, "0000032631", "10");
        assert_eq!(rig.order_state("paper-sealed"), "FILLED");
        io.push_notice(
            paper::fill_notice("0000032631", 10, "69900", "090040"),
            sec(17),
        );
        rig.tick(&mut driver, sec(18));
        assert_eq!(rig.order_state("paper-sealed"), "FILLED");
        for kind in [K::Execd, K::Runtime] {
            assert_eq!(
                unnamed_and_held(&rig, kind, "paper-sealed"),
                (0, 0),
                "{kind:?}: {:?}",
                events_of(&rig, "paper-sealed")
            );
        }
        assert_eq!(paper_lots(&rig)[0].1, SHARES);
        assert_eq!(
            paper_lot_events(&rig).len(),
            1,
            "one step, no second booking"
        );
        until_matched(
            &mut rig,
            &io,
            &mut driver,
            20,
            u64::try_from(SHARES).unwrap(),
        );
    }

    /// Restart replay: the lots a row booked are the lot journal's, so a
    /// stack restart reads the same lots and books nothing again.
    #[test]
    fn a_restart_reads_the_row_counted_lots_and_books_nothing_again() {
        let (mut rig, io, mut driver) = acked("paper-replay", "0000032641", Some("00950"));
        restated_by_row(&mut rig, &io, &mut driver, "0000032641", "10");
        let lots = paper_lots(&rig);
        let journal = paper_lot_events(&rig);
        let capital = paper_reserved(&rig);
        drop(driver);
        rig.restart_stack(|_| {});
        rig.pump();
        assert_eq!(paper_lots(&rig), lots);
        assert_eq!(paper_lot_events(&rig), journal);
        assert_eq!(paper_reserved(&rig), capital);
    }

    /// The SELL side of the same path: a protective exit only its broker row
    /// counted (the notices broke while it worked) reduces its lot through the
    /// unnamed step — the shares leave the book once, and the lot is flat.
    #[test]
    fn a_row_counted_exit_reduces_its_lot_once() {
        let (mut rig, io, mut driver) = acked("paper-exit-row", "0000032661", Some("00950"));
        io.push_notice(
            paper::fill_notice(
                "0000032661",
                u64::try_from(SHARES).unwrap(),
                "69900",
                "090010",
            ),
            sec(5),
        );
        rig.tick(&mut driver, sec(6));
        assert_eq!(rig.order_state("paper-exit-row"), "FILLED");
        until_matched(
            &mut rig,
            &io,
            &mut driver,
            7,
            u64::try_from(SHARES).unwrap(),
        );
        let lot = "lot-paper-exit-row";
        let revision = revision_of(&rig, PAPER);
        let position = rig.lot_revision_on(PAPER, lot);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                exit_on(
                    &paper_kr(),
                    "paper-exit-row-stop",
                    lot,
                    SHARES,
                    None,
                    revision,
                    position,
                ),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .unwrap();
        rig.pump();
        io.push_answer(accepted("0000032662", Some("00950")));
        rig.tick(&mut driver, sec(80));
        assert_eq!(
            rig.order_state("paper-exit-row-stop"),
            "ACK",
            "{:?}",
            events_of(&rig, "paper-exit-row-stop")
        );
        io.state().status.continuous_since_ns = Some(sec(85));
        rig.tick(&mut driver, sec(86));
        rows_at(
            &io,
            sec(86) + 1,
            vec![
                row("0000032661", "10", &[]),
                row("0000032662", "10", &[("sll_buy_dvsn_cd", "01")]),
            ],
        );
        rig.tick(&mut driver, sec(92));
        assert_eq!(rig.order_state("paper-exit-row-stop"), "FILLED");
        let lots = paper_lots(&rig);
        assert_eq!(lots.len(), 1);
        assert_eq!(
            (lots[0].0.as_str(), lots[0].1),
            (format!("{PAPER}:{lot}").as_str(), 0)
        );
        let journal = paper_lot_events(&rig);
        assert_eq!(
            journal.len(),
            2,
            "the buy's fill and the exit's step: {journal:?}"
        );
        assert_eq!(
            journal[1].0,
            format!(
                "unnamed:{}:{SHARES}",
                broker_id(&rig, "paper-exit-row-stop")
            )
        );
    }

    /// D3: a record from before 2026-10-21 — shares a row counted, no lot, no
    /// unnamed step in its allocator — gets its lot at the next open, once:
    /// one step for its whole unnamed quantity at the price its notional
    /// holds, and a second open books nothing.
    #[test]
    fn a_runtime_open_books_the_lot_of_an_old_row_counted_order_once() {
        let (mut rig, io, mut driver) = acked("paper-old", "0000032651", Some("00950"));
        restated_by_row(&mut rig, &io, &mut driver, "0000032651", "10");
        let lots = paper_lots(&rig);
        let journal = paper_lot_events(&rig);
        drop(driver);
        // The shape the release before this one left: no lot journal row, no
        // open_positions row, no allocator.
        rig.restart_stack(|dir| {
            let db = Connection::open(dir.join("runtime.sqlite")).unwrap();
            db.execute_batch(
                "DELETE FROM execution_lot_events; DELETE FROM open_positions; \
                 DELETE FROM strategy_instance_ownership; \
                 UPDATE execution_intents SET allocator_json=NULL WHERE intent_id='paper-old';",
            )
            .unwrap();
            // The reservation as the old release held it (KR-PAPER-1 068270
            // on 2026-10-21): every unnamed share still locked in recovery.
            let held: String = db
                .query_row(
                    "SELECT reservation_json FROM execution_reservations WHERE intent_id='paper-old'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let mut held: serde_json::Value = serde_json::from_str(&held).unwrap();
            held["saga"] = "RECOVERY_LOCK".into();
            held["reserved_qty"]["raw"] = SHARES.into();
            held["committed_qty"]["raw"] = 0.into();
            let unit = held["unit_price"]["raw"].as_i64().unwrap();
            db.execute(
                "UPDATE execution_reservations SET reservation_json=?1,fee_reserved_raw=?2                  WHERE intent_id='paper-old'",
                rusqlite::params![held.to_string(), FEE_BUDGET],
            )
            .unwrap();
            db.execute(
                "UPDATE capital_reservations SET amount_raw=?1,state='RECOVERY_LOCK'                  WHERE reservation_id='paper-old'",
                [SHARES * unit + FEE_BUDGET],
            )
            .unwrap();
            let db = Connection::open(dir.join("execution.sqlite")).unwrap();
            db.execute_batch(
                "UPDATE execution_intents SET allocator_json=NULL WHERE intent_id='paper-old';",
            )
            .unwrap();
        });
        rig.pump();
        assert_eq!(paper_lots(&rig), lots, "the lot, as the live path books it");
        assert_eq!(paper_lot_events(&rig), journal);
        assert_eq!(
            paper_reserved(&rig),
            0,
            "the recovery lock is settled: committed"
        );
        let execd_allocator: String = rig
            .db(K::Execd)
            .query_row(
                "SELECT allocator_json FROM execution_intents WHERE intent_id='paper-old'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(execd_allocator.contains(&journal[0].0), "{execd_allocator}");
        rig.restart_stack(|_| {});
        rig.pump();
        assert_eq!(
            paper_lot_events(&rig),
            journal,
            "a second open books nothing"
        );

        // The 2026-10-21 position's way out: its stop is admitted and sent —
        // execd counts the step in the lot's revision as the runtime does.
        let mut driver = paper_driver(&rig, &io);
        until_matched(
            &mut rig,
            &io,
            &mut driver,
            20,
            u64::try_from(SHARES).unwrap(),
        );
        let lot = "lot-paper-old";
        let revision = revision_of(&rig, PAPER);
        let position = rig.lot_revision_on(PAPER, lot);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                exit_on(
                    &paper_kr(),
                    "paper-old-stop",
                    lot,
                    SHARES,
                    None,
                    revision,
                    position,
                ),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .expect("the backfilled lot's stop is admitted");
        rig.pump();
        io.push_answer(accepted("0000032652", Some("00950")));
        rig.tick(&mut driver, sec(90));
        assert_eq!(
            rig.order_state("paper-old-stop"),
            "ACK",
            "{:?}",
            events_of(&rig, "paper-old-stop")
        );
    }

    /// F-3: the branch the accepted answer stated is on file, so a restarted
    /// venue can still cancel the order.
    #[test]
    fn a_restarted_paper_venue_cancels_with_the_branch_on_file() {
        let (mut rig, io, driver) = acked("paper-branch", "0000032343", Some("00950"));
        drop(driver);
        let mut driver = restarted(&mut rig, &io, "paper-branch");
        rig.tick(&mut driver, sec(30));
        // The broker's row names the order, without its branch.
        rows_at(&io, sec(30) + 1, vec![row("0000032343", "0", &[])]);
        rig.tick(&mut driver, sec(31));
        assert_eq!(rig.order_state("paper-branch"), "ACK");
        rig.commit(
            Vec::new(),
            vec![CancelRequest {
                intent_id: "paper-branch".into(),
                reason: "exit".into(),
            }],
        );
        io.state()
            .rvse_answers
            .push_back(accepted("0000099001", None));
        rig.tick(&mut driver, sec(33));
        let sent = io.state().rvse_sent.clone();
        assert_eq!(sent.len(), 1, "the cancel left");
        assert!(
            sent[0].contains("\"KRX_FWDG_ORD_ORGNO\":\"00950\""),
            "{sent:?}"
        );
    }

    /// F-3: a cancel that cannot be sent (no branch anywhere) is not re-tried
    /// every second forever: past its limit an operator is told.
    #[test]
    fn a_cancel_that_cannot_leave_is_handed_to_an_operator_after_its_limit() {
        let (mut rig, io, mut driver) = acked("paper-nobranch", "0000032345", None);
        rig.commit(
            Vec::new(),
            vec![CancelRequest {
                intent_id: "paper-nobranch".into(),
                reason: "exit".into(),
            }],
        );
        for second in 0..12 {
            rig.tick(&mut driver, sec(10 + 2 * second));
        }
        assert!(io.state().rvse_sent.is_empty());
        assert_eq!(rig.order_state("paper-nobranch"), "PENDING_CANCEL");
        let status = driver.paper_status(rig.now()).remove(0);
        assert!(
            status
                .manual_intervention
                .contains(&"paper-nobranch".to_string()),
            "{status:?}"
        );
    }

    /// F-4: a paper venue left out of the deployment never stops execd: its
    /// account is isolated and reported, the Shadow pair is still answered,
    /// and the Shadow venues' whole-book reconcile is not taken down.
    #[test]
    fn a_paper_venue_left_out_isolates_its_account_and_the_shadow_tick_goes_on() {
        let (mut rig, _io, driver) = acked("paper-orphan", "0000032346", Some("00950"));
        drop(driver);
        let mut driver = self::driver(&rig.lake);
        let report = rig.tick(&mut driver, sec(30));
        assert!(
            report
                .isolated
                .iter()
                .any(|line| line == &format!("{PAPER}: {ISOLATED_WORKING}")),
            "{report:?}"
        );
        assert!(
            report.reconciled.iter().any(|r| r.account_id == ACCOUNT),
            "{report:?}"
        );
        let book = rig.execd().execution_book().unwrap();
        let judged = driver.reconcile_book(&book).unwrap();
        assert!(judged.matched(), "{:?}", judged.divergences);
        assert_eq!(rig.order_state("paper-orphan"), "ACK");
    }

    /// One LIMIT BUY of `SHARES` at `LIMIT` of `instrument` on the paper
    /// account.
    fn entry_of(intent_id: &str, instrument: &InstrumentId, revision: u64) -> ExecutionPlan {
        let mut plan = entry(intent_id, instrument, LIMIT, revision);
        let intent = StrategyIntent::new(
            IntentId::new(intent_id).unwrap(),
            StrategyId::new("S04").unwrap(),
            pin("S04"),
            Some(LotId::new(format!("lot-{intent_id}")).unwrap()),
            paper_kr(),
            instrument.clone(),
            Side::Buy,
            qty(SHARES),
            Some(price(LIMIT)),
            ordering(1),
        )
        .unwrap()
        .with_provenance(ActionProvenance {
            book: EconomicBook::Shadow,
            actor: ActionActor::Auto,
        });
        plan.intents = vec![intent];
        plan
    }

    const TWO_CODES: ContestDefinition = ContestDefinition {
        contest_id: "golden_two",
        base_date: "2026-09-21",
        indexes: &[("KOSPI200", 2)],
    };

    /// F-4: a tick sends at most one paper order, so a paper send holds the
    /// Shadow loop up by one submit wait at most; the next goes a tick later.
    #[test]
    fn one_paper_send_per_tick_and_the_next_goes_a_tick_later() {
        let mut rig = Rig::new();
        for code in [INSTRUMENT, OTHER] {
            commit_rows(&rig.lake, &s1_partition(code), through_tape(code));
        }
        let now = rig.step();
        rig.runtime()
            .initialize_execution_account(&paper_kr(), money(OPENING), now)
            .unwrap();
        let io = paper::FakeIo::default();
        io.healthy(sec(1), 50_000_000, 0);
        let config = KisPaperVenueConfig {
            account_id: PAPER.to_string(),
            market: stock_domain::market::MarketId::Kr,
            exchanges: std::collections::BTreeMap::new(),
            authority: stock_execution::PaperVenueAuthority::new(
                stock_execution::PaperVenue::KisPaper,
                PAPER,
                true,
                Some("owner"),
            ),
            lot_size: 1,
            money_scale: 0,
            submit_wait: std::time::Duration::from_secs(1),
            cash_max_age_ns: 30 * SECOND,
            cash_validity_ns: 60 * SECOND,
            unknown_escalate_after_ns: 600 * SECOND,
            costs: PaperCostSchedule::kis_contest_2026("2026-09-01").unwrap(),
        };
        let universe = ContestUniverse::from_codes(
            &TWO_CODES,
            1,
            &[(
                "KOSPI200".to_string(),
                vec!["005930".to_string(), "000660".to_string()],
            )]
            .into_iter()
            .collect(),
        )
        .unwrap();
        let mut venue =
            KisPaperVenue::new(config, Box::new(io.clone()), Some(Ok(universe))).unwrap();
        for (id, code) in [(INSTRUMENT, "005930"), (OTHER, "000660")] {
            venue
                .declare_symbol(
                    &InstrumentId::new(id).unwrap(),
                    VenueSymbol::new(MarketId::Kr, code, 0, None).unwrap(),
                )
                .unwrap();
        }
        let mut driver = driver(&rig.lake).with_paper_venue(venue).unwrap();
        assert!(driver.watch(PAPER, instrument()));
        assert!(driver.watch(PAPER, other()));
        rig.tick(&mut driver, sec(2));
        io.push_answer(accepted("0000032351", Some("00950")));
        io.push_answer(accepted("0000032352", Some("00950")));
        let revision = revision_of(&rig, PAPER);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                entry_of("paper-one", &instrument(), revision),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .unwrap();
        let revision = revision_of(&rig, PAPER);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                entry_of("paper-two", &other(), revision),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .unwrap();
        rig.pump();
        let report = rig.tick(&mut driver, sec(3));
        assert_eq!(MAX_PAPER_SENDS_PER_TICK, 1);
        assert_eq!(io.state().sent.len(), 1, "{report:?}");
        assert!(report.deferred >= 1, "{report:?}");
        rig.tick(&mut driver, sec(4));
        assert_eq!(io.state().sent.len(), 2);
        assert_eq!(rig.order_state("paper-one"), "ACK");
        assert_eq!(rig.order_state("paper-two"), "ACK");
    }

    /// O-30 (US-PAPER-1 11-03: LXP's exit, its tape without a point all night, refused at
    /// preflight first in rank every tick while GCT's and OMCL's stops and SHOP's exit were
    /// deferred to the 06:00 close): a paper order whose tape has no point and whose feed holds
    /// no book is refused by name, with the tape's own words, and stays queued — and, never
    /// having asked the broker, it leaves the tick's one send to the next order.
    #[test]
    fn a_paper_order_with_no_tape_point_holds_no_other_send() {
        let mut rig = Rig::new();
        // Only the second name prints: the first's tape never has a point.
        commit_rows(&rig.lake, &s1_partition(OTHER), through_tape(OTHER));
        let now = rig.step();
        rig.runtime()
            .initialize_execution_account(&paper_kr(), money(OPENING), now)
            .unwrap();
        let io = paper::FakeIo::default();
        io.healthy(sec(1), 50_000_000, 0);
        let config = KisPaperVenueConfig {
            account_id: PAPER.to_string(),
            market: stock_domain::market::MarketId::Kr,
            exchanges: std::collections::BTreeMap::new(),
            authority: stock_execution::PaperVenueAuthority::new(
                stock_execution::PaperVenue::KisPaper,
                PAPER,
                true,
                Some("owner"),
            ),
            lot_size: 1,
            money_scale: 0,
            submit_wait: std::time::Duration::from_secs(1),
            cash_max_age_ns: 30 * SECOND,
            cash_validity_ns: 60 * SECOND,
            unknown_escalate_after_ns: 600 * SECOND,
            costs: PaperCostSchedule::kis_contest_2026("2026-09-01").unwrap(),
        };
        let universe = ContestUniverse::from_codes(
            &TWO_CODES,
            1,
            &[(
                "KOSPI200".to_string(),
                vec!["005930".to_string(), "000660".to_string()],
            )]
            .into_iter()
            .collect(),
        )
        .unwrap();
        let mut venue =
            KisPaperVenue::new(config, Box::new(io.clone()), Some(Ok(universe))).unwrap();
        for (id, code) in [(INSTRUMENT, "005930"), (OTHER, "000660")] {
            venue
                .declare_symbol(
                    &InstrumentId::new(id).unwrap(),
                    VenueSymbol::new(MarketId::Kr, code, 0, None).unwrap(),
                )
                .unwrap();
        }
        let mut driver = driver(&rig.lake).with_paper_venue(venue).unwrap();
        assert!(driver.watch(PAPER, instrument()));
        assert!(driver.watch(PAPER, other()));
        rig.tick(&mut driver, sec(2));
        io.push_answer(accepted("0000032352", Some("00950")));
        let revision = revision_of(&rig, PAPER);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                entry_of("paper-one", &instrument(), revision),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .unwrap();
        let revision = revision_of(&rig, PAPER);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                entry_of("paper-two", &other(), revision),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .unwrap();
        rig.pump();
        let report = rig.tick(&mut driver, sec(3));
        assert_eq!(MAX_PAPER_SENDS_PER_TICK, 1);
        // The unobservable order first in rank, refused before the broker: the next one went.
        assert_eq!(io.state().sent.len(), 1, "{report:?}");
        assert_eq!(rig.order_state("paper-two"), "ACK", "{report:?}");
        assert_eq!(
            rig.order_state("paper-one"),
            "INTENT",
            "held, never REJECTED"
        );
        let refusal = report
            .refused
            .iter()
            .find(|refusal| refusal.intent_id == "paper-one")
            .unwrap_or_else(|| panic!("{report:?}"));
        assert!(
            refusal.reason.starts_with("PREFLIGHT_UNOBSERVED: ")
                && refusal.reason.contains("no observation at or before")
                && refusal.reason.contains("holds no book"),
            "{refusal:?}"
        );
        // New risk waits unescalated, however long.
        let later = rig.tick(&mut driver, sec(120));
        assert!(
            later
                .refused
                .iter()
                .any(|refusal| refusal.intent_id == "paper-one"),
            "{later:?}"
        );
        assert_eq!(io.state().sent.len(), 1);
        assert_eq!(
            later.exits_held, None,
            "an entry is no held exit: {later:?}"
        );
        assert!(
            driver.paper_status(rig.now())[0]
                .manual_intervention
                .is_empty(),
            "an entry waiting for its market is no operator's"
        );
    }

    /// F-5: an order execd holds a cancel request of before anything left is
    /// cancelled here — never sent, its reservation released.
    ///
    /// The runtime today asks to cancel only an order it holds as working
    /// (`SUBMITTED`/`ACK`/`PARTIAL`), so the request is put on execd's file
    /// by hand, as execd records a `Cancel` frame it took (`receive_cancel`
    /// gates attempts on their order, not on the order's state): what pins
    /// here is execd's own rule, whatever a runtime's view.
    #[test]
    fn a_paper_order_cancelled_before_it_left_is_never_sent() {
        let (mut rig, io, mut driver) = paper_world();
        io.push_answer(accepted("0000032347", Some("00950")));
        submit(&mut rig, "paper-early");
        assert!(paper_reserved(&rig) > 0);
        rig.db(K::Execd)
            .execute(
                "INSERT INTO idempotency_keys \
                   (idempotency_key, scope, request_hash, order_id, outcome, created_at_ns, \
                    settled_at_ns) \
                 VALUES ('stock-host.reconcile.v1:cancel:paper-early:1', \
                         'stock-host.reconcile.v1', 'hash', NULL, 'CANCEL_REQUESTED', ?1, NULL)",
                [rig.now().unix_ns],
            )
            .unwrap();
        rig.tick(&mut driver, sec(3));
        assert!(io.state().sent.is_empty(), "nothing left");
        assert_eq!(rig.order_state("paper-early"), "CANCELLED");
        assert_eq!(paper_reserved(&rig), 0);
        let attempts: i64 = rig
            .db(K::Execd)
            .query_row(
                "SELECT count(*) FROM execution_broker_submits WHERE intent_id='paper-early'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(attempts, 0, "no send attempt is recorded");
    }

    /// F-6: a `DAY` order still working when its trade date has ended is no
    /// longer working at the broker: its row's cumulative is its last and the
    /// remainder expired (`CANCELLED`, fills kept, reservation released).
    #[test]
    fn a_day_order_past_its_date_expires_from_its_row() {
        let (mut rig, io, mut driver) = acked("paper-day", "0000032348", Some("00950"));
        let before = paper_reserved(&rig);
        // The lease is renewed on the way through the evening.
        through_the_evening(&mut rig, &mut driver);
        assert_eq!(rig.order_state("paper-day"), "ACK");
        // 00:00:30 KST the next day.
        let next_day = open_ns() + 15 * 3_600 * SECOND + 30 * SECOND;
        rig.tick(&mut driver, next_day);
        assert_eq!(rig.order_state("paper-day"), "ACK", "no row yet: it waits");
        rows_at(&io, next_day + 1, vec![row("0000032348", "3", &[])]);
        rig.tick(&mut driver, next_day + 5 * SECOND);
        assert_eq!(rig.order_state("paper-day"), "CANCELLED");
        assert_eq!(filled(&rig, "paper-day"), 3);
        let order = rig.execd().execution_order("paper-day").unwrap().unwrap();
        assert_eq!(
            (
                order.record.cancelled().raw(),
                order.record.remaining().raw()
            ),
            (7, 0),
            "the remainder expired, the fills kept"
        );
        // The expired remainder's cash is released; the three counted shares
        // stay held until their fills are named.
        assert!(
            paper_reserved(&rig) < before,
            "{} {before}",
            paper_reserved(&rig)
        );
    }

    /// F-6 with the session calendar (`KisPaperVenue::with_calendar`, as
    /// execd builds every paper venue): a `DAY` order's end is the session's
    /// completion plus the after-close window, never before 16:00 KST — not
    /// the date's end. At 15:45 KST it may still fill and works on, whatever
    /// its row; from 16:00 KST a row asked after it ends it.
    #[test]
    fn a_day_order_on_the_session_calendar_ends_after_sixteen_hundred_kst() {
        let mut rig = Rig::new();
        commit_rows(
            &rig.lake,
            &s1_partition(INSTRUMENT),
            through_tape(INSTRUMENT),
        );
        let now = rig.step();
        rig.runtime()
            .initialize_execution_account(&paper_kr(), money(OPENING), now)
            .unwrap();
        let io = paper::FakeIo::default();
        io.healthy(sec(1), 50_000_000, 0);
        let venue = paper::paper_venue(&io, PAPER, Ok(paper::universe("005930")))
            .with_calendar(calendar())
            .unwrap();
        let sixteen = close_ns() + 30 * 60 * SECOND;
        assert_eq!(venue.day_end_ns(DATE), Some(sixteen), "16:00 KST");
        assert_eq!(
            venue.day_end_ns("20260919"),
            Some(sec(15 * 3_600) + 4 * 86_400 * SECOND),
            "a Saturday is no session: the date's end"
        );
        let mut driver = driver(&rig.lake).with_paper_venue(venue).unwrap();
        assert!(driver.watch(PAPER, instrument()));
        rig.tick(&mut driver, sec(2));
        io.push_answer(accepted("0000032360", Some("00950")));
        submit(&mut rig, "paper-cal");
        rig.tick(&mut driver, sec(3));
        assert_eq!(rig.order_state("paper-cal"), "ACK");
        for half_hour in 1..=13 {
            rig.tick(&mut driver, sec(half_hour * 1_800));
        }
        // 15:45 KST: past the regular close, inside the after-close window.
        let quarter_to = close_ns() + 15 * 60 * SECOND;
        rig.tick(&mut driver, quarter_to);
        rows_at(&io, quarter_to + 1, vec![row("0000032360", "0", &[])]);
        rig.tick(&mut driver, quarter_to + 5 * SECOND);
        assert_eq!(
            rig.order_state("paper-cal"),
            "ACK",
            "15:45 KST: it may still fill"
        );
        // 16:00:30 KST.
        let after = sixteen + 30 * SECOND;
        rig.tick(&mut driver, after);
        rows_at(&io, after + 1, vec![row("0000032360", "3", &[])]);
        rig.tick(&mut driver, after + 5 * SECOND);
        assert_eq!(rig.order_state("paper-cal"), "CANCELLED");
        assert_eq!(filled(&rig, "paper-cal"), 3, "the fills kept");
    }

    /// F-6: with no row of it, a `DAY` order past its date is never sealed
    /// unseen: held `UNKNOWN_RECOVERY`, an operator told.
    #[test]
    fn a_day_order_past_its_date_with_no_row_is_held_for_an_operator() {
        let (mut rig, _io, mut driver) = acked("paper-norow", "0000032349", Some("00950"));
        through_the_evening(&mut rig, &mut driver);
        let next_day = open_ns() + 15 * 3_600 * SECOND + 30 * SECOND;
        rig.tick(&mut driver, next_day);
        rig.tick(&mut driver, next_day + 601 * SECOND);
        assert_eq!(rig.order_state("paper-norow"), "UNKNOWN_RECOVERY");
        assert!(paper_reserved(&rig) > 0, "held, not released");
        let status = driver.paper_status(rig.now()).remove(0);
        assert!(
            status
                .manual_intervention
                .contains(&"paper-norow".to_string()),
            "{status:?}"
        );
    }

    /// F-7: the broker's refusal notice of an order held unknown seals it
    /// `REJECTED` through reconciliation instead of being dropped.
    #[test]
    fn a_refusal_notice_of_an_order_held_unknown_rejects_it() {
        let (mut rig, io, driver) = acked("paper-refused", "0000032350", Some("00950"));
        drop(driver);
        let mut driver = restarted(&mut rig, &io, "paper-refused");
        io.push_notice(paper::receipt_notice("0000032350", 10, true), sec(30));
        rig.tick(&mut driver, sec(31));
        assert_eq!(rig.order_state("paper-refused"), "REJECTED");
        assert_eq!(paper_reserved(&rig), 0);
    }

    /// F-7: a daily-order row that says the broker refused the order seals it
    /// `REJECTED`, never back to working.
    #[test]
    fn a_refused_row_of_an_order_held_unknown_rejects_it() {
        let (mut rig, io, driver) = acked("paper-rjct", "0000032353", Some("00950"));
        drop(driver);
        let mut driver = restarted(&mut rig, &io, "paper-rjct");
        rig.tick(&mut driver, sec(30));
        rows_at(
            &io,
            sec(30) + 1,
            vec![row("0000032353", "0", &[("rjct_qty", "10")])],
        );
        rig.tick(&mut driver, sec(31));
        assert_eq!(rig.order_state("paper-rjct"), "REJECTED");
        assert_eq!(paper_reserved(&rig), 0);
    }

    /// F-8: a send the I/O withdrew before it left is not a refusal: the
    /// order waits in `PREFLIGHT`, its attempt `PENDING`, and the next tick
    /// sends it — the one send that leaves.
    #[test]
    fn a_withdrawn_send_goes_again_next_tick() {
        let (mut rig, io, mut driver) = paper_world();
        io.push_answer(SendAnswer::Withdrawn { request: 1 });
        io.push_answer(accepted("0000032354", Some("00950")));
        submit(&mut rig, "paper-busy");
        rig.tick(&mut driver, sec(3));
        assert_eq!(rig.order_state("paper-busy"), "PREFLIGHT");
        let outcome: String = rig
            .db(K::Execd)
            .query_row(
                "SELECT outcome FROM execution_broker_submits WHERE intent_id='paper-busy'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(outcome, "PENDING");
        // The broker's next account answer restates the pair (nothing was
        // sent, so nothing moved): new risk is judged on fresh truth again.
        io.healthy(sec(3) + SECOND / 2, 50_000_000, 0);
        let report = rig.tick(&mut driver, sec(4));
        let events: Vec<String> = {
            let db = rig.db(K::Execd);
            let mut stmt = db
                .prepare("SELECT event_json FROM execution_events WHERE intent_id='paper-busy'")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert_eq!(
            rig.order_state("paper-busy"),
            "ACK",
            "{report:?} {events:?}"
        );
        let (outcome, branch): (String, Option<String>) = rig
            .db(K::Execd)
            .query_row(
                "SELECT outcome, broker_org_no FROM execution_broker_submits \
                 WHERE intent_id='paper-busy'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (outcome.as_str(), branch.as_deref()),
            ("ACCEPTED", Some("00950"))
        );
    }

    /// OVERHAUL-1103 R3 safety audit: a seating refusal is the refused venue's alone. The KR
    /// Shadow venue replaced by one whose book disagrees with execd's on when a Shadow buy was
    /// submitted cannot seat it: the tick goes on (until 2026-11-03 such a refusal failed every
    /// tick, holding every send), the refusal is said once among the faults, the Shadow intent
    /// waits queued — never refused on a book that is not whole — while the paper venue beside it
    /// sends its protective sell. Tried again after its wait, the same refusal is not said again;
    /// a venue that agrees, put in its place, seats and drives the waiting intent.
    #[test]
    fn a_venue_that_cannot_be_seated_waits_alone_and_the_paper_venue_sells() {
        use stock_host::execution::driver::VENUE_SEAT_REFUSED;
        let seat_faults = |report: &DriverReport| {
            report
                .faults
                .iter()
                .filter(|fault| fault.starts_with(VENUE_SEAT_REFUSED))
                .count()
        };
        let kr_feed = |rig: &Rig| {
            feed_over(
                &rig.lake,
                Box::new(LakeDailyHints::new(&rig.lake, MarketId::Kr)),
            )
        };
        let (mut rig, io, mut driver) = acked("paper-held-s", "0000032420", Some("00950"));
        io.push_notice(
            paper::fill_notice(
                "0000032420",
                u64::try_from(SHARES).unwrap(),
                "69900",
                "090010",
            ),
            sec(5),
        );
        rig.tick(&mut driver, sec(6));
        assert_eq!(rig.order_state("paper-held-s"), "FILLED");
        io.healthy(sec(7), 50_000_000, u64::try_from(SHARES).unwrap());
        // A Shadow buy, resting and then cancelled: a sealed order the KR Shadow venue books.
        rig.enter(&instrument(), &["shadow-rest"], LIMIT - 10_000);
        rig.tick(&mut driver, sec(8));
        assert_eq!(rig.order_state("shadow-rest"), "ACK");
        rig.commit(
            Vec::new(),
            vec![CancelRequest {
                intent_id: "shadow-rest".to_string(),
                reason: "golden cancel".to_string(),
            }],
        );
        rig.tick(&mut driver, sec(9));
        assert_eq!(rig.order_state("shadow-rest"), "CANCELLED");

        // A venue that holds the buy as submitted a nanosecond later than execd's book says.
        let mut wrong = rig
            .execd()
            .execution_book()
            .unwrap()
            .into_iter()
            .find(|order| order.record.intent().intent_id() == "shadow-rest")
            .expect("the buy is booked");
        wrong.submitted_at_ns = wrong.submitted_at_ns.map(|at| at + 1);
        let mut disagreeing = shadow_venue();
        disagreeing.restore_order(&wrong, sec(9)).unwrap();
        driver
            .replace_venue(disagreeing, kr_feed(&rig), &accounts())
            .unwrap();

        // A new Shadow buy, and the paper lot's protective sell.
        rig.enter(&instrument(), &["shadow-wait"], LIMIT - 10_000);
        io.push_answer(accepted("0000032421", Some("00950")));
        let lot = "lot-paper-held-s";
        let revision = revision_of(&rig, PAPER);
        let position = rig.lot_revision_on(PAPER, lot);
        let now = rig.step();
        rig.runtime()
            .submit_execution_plan(
                exit_on(
                    &paper_kr(),
                    "paper-exit-s",
                    lot,
                    SHARES,
                    None,
                    revision,
                    position,
                ),
                ExecutionMode::Paper,
                now,
                CrashPoint::None,
            )
            .unwrap();
        rig.pump();
        let refused = rig.tick(&mut driver, sec(10));
        assert_eq!(seat_faults(&refused), 1, "{:?}", refused.faults);
        assert!(
            refused
                .faults
                .iter()
                .any(|fault| fault.contains("shadow-rest")),
            "{:?}",
            refused.faults
        );
        assert!(refused.deferred >= 1, "{refused:?}");
        let again = rig.tick(&mut driver, sec(11));
        assert_eq!(seat_faults(&again), 0, "said once: {:?}", again.faults);
        assert_eq!(
            rig.order_state("shadow-wait"),
            "INTENT",
            "waits queued, never refused on a book that is not whole"
        );
        assert_ne!(
            rig.order_state("paper-exit-s"),
            "INTENT",
            "the paper venue's protective sell went out"
        );
        assert_ne!(rig.order_state("paper-exit-s"), "REJECTED");

        // Past its wait (5 s), tried again: the same refusal, not said again.
        let retried = rig.tick(&mut driver, sec(16));
        assert_eq!(seat_faults(&retried), 0, "{:?}", retried.faults);
        assert_eq!(rig.order_state("shadow-wait"), "INTENT");

        // A venue that agrees with execd's book, put in its place, seats and drives.
        driver
            .replace_venue(shadow_venue(), kr_feed(&rig), &accounts())
            .unwrap();
        let seated = rig.tick(&mut driver, sec(17));
        assert!(seated.restored_orders >= 1, "{seated:?}");
        assert_eq!(seat_faults(&seated), 0);
        assert_ne!(
            rig.order_state("shadow-wait"),
            "INTENT",
            "driven once its venue is seated"
        );
    }
}

/// (i) A declared paper venue whose account the runtime has not opened yet
/// (no `execution_accounts` row — the state a `[[paper]]` deployment boots
/// in before the runner opens paper accounts): a watched paper pair is still
/// reconciled from the broker's balance on both sides and the broker cash
/// frame is taken by the runtime — nothing faults either process.
#[test]
fn a_paper_venue_whose_account_the_runtime_has_not_opened_faults_nothing() {
    use paper::{FakeIo, paper_venue, universe};

    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        through_tape(INSTRUMENT),
    );
    let io = FakeIo::default();
    io.healthy(sec(1), 50_000_000, 0);
    let mut driver = driver(&rig.lake)
        .with_paper_venue(paper_venue(&io, PAPER, Ok(universe("005930"))))
        .unwrap();
    assert!(driver.watch(PAPER, instrument()));
    let report = rig.tick(&mut driver, sec(2));
    assert_eq!(report.paper.len(), 1, "{report:?}");
    assert!(report.paper[0].cash_published, "{report:?}");
    assert_eq!(truth_of(&rig, K::Execd, PAPER).as_deref(), Some("MATCHED"));
    let report = rig.tick(&mut driver, sec(9));
    assert!(
        report.reconciled.iter().any(|r| r.account_id == PAPER),
        "{report:?}"
    );
}

// ── the VI lane on the tape ─────────────────────────────────────────────────

mod vi_tape {
    use sha2::{Digest, Sha256};
    use stock_stream::config::SessionSpec;
    use stock_stream::vi::{ViRow, ViWriter, parse_kr_vi, vi_commit_units};

    use super::*;

    /// The poll's answer for `INSTRUMENT` received at `at`: `vi_cls_code`
    /// as given (`None`: the field absent, an unreadable answer).
    pub(super) fn answer(at: i64, code: Option<&str>) -> ViRow {
        let output = match code {
            Some(code) => serde_json::json!({"vi_cls_code": code, "ovtm_vi_cls_code": "N"}),
            None => serde_json::json!({"stck_prpr": "70000"}),
        };
        parse_kr_vi(
            &serde_json::json!({"rt_cd": "0", "output": output}),
            INSTRUMENT,
            at,
        )
        .unwrap()
    }

    /// Commits `rows` as the collector's VI poll does.
    pub(super) fn commit_vi(lake: &Path, rows: Vec<ViRow>) {
        let session = SessionSpec::resolve(MarketId::Kr, &day().to_string(), true, false).unwrap();
        let mut writer = ViWriter::new(lake, "execd-driver-vi");
        for unit in vi_commit_units(rows, &session, INTRADAY_DEFAULT_BUCKETS).unwrap() {
            writer.commit(&unit).unwrap();
        }
    }

    /// `vi_cls_code` answers every 10 s from second `from` through `to`.
    pub(super) fn every_10s(from: i64, to: i64, code: &str) -> Vec<ViRow> {
        (0..)
            .map(|k| from + k * 10)
            .take_while(|second| *second <= to)
            .map(|second| answer(sec(second), Some(code)))
            .collect()
    }

    /// `sha256` over the venue's tape of `INSTRUMENT`, every row two equally
    /// driven rigs agree on (orders, the three arms with their market path
    /// hash, fills, truth) and every tick's report with its lake reads
    /// dropped (a read pins a commit instant).
    fn witness(rig: &Rig, driver: &ExecdDriver, reports: &[(String, DriverReport)]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(driver.feed().tape_digest(&instrument()).unwrap());
        for row in rig.books() {
            hasher.update(row.len().to_string());
            hasher.update(row);
        }
        for (tick, report) in reports {
            let mut report = report.clone();
            report.feed.partitions.clear();
            // Added after the witness was taken (lead 46 2026-10-13 B): the
            // reconcile cadence's own figures, not the tape, arms or fills.
            report.revisits.clear();
            report.reconcile_deferred_outbox = 0;
            report.reconcile_out_of_session = 0;
            // Added after the witness was taken (FIX-1029 Q): how many tapes' newest book went to
            // the venue for preflight — a count, not the tape, arms or fills (serialized only
            // when non-zero, so the report reads as it did).
            report.feed.live_books = 0;
            let line = serde_json::json!({ "tick": tick, "report": report }).to_string();
            hasher.update(line.len().to_string());
            hasher.update(line);
        }
        hex::encode(hasher.finalize())
    }

    /// The witness of the booked market-sell scenario (a LIMIT entry filled on
    /// the second-8 print, then a discretionary MARKET SELL on the book),
    /// with the VI poll answering clear every 10 s from 08:59:50.
    /// Taken before the feed read VI (`76e51b63…` under `realistic_fill.v2`);
    /// the only change since is the fill rule id the arms carry
    /// (`realistic_fill.v3`, the VI single-price call), so the tape, arms and
    /// fills are otherwise byte for byte the pre-VI ones. FIX-1021 A3 then laid
    /// the opening auction one nanosecond before second 0 (`f98a99e4…`): the
    /// "open" tick's report counts it (`auctions`, `points_admitted`), and the
    /// entry, sent at second 2, never meets it — its arms and fills are the
    /// same. FIX-1025 A11 left the runtime no truth rows of execd's, and the
    /// rig's books read execd's alone (`3b3fa147…`): the same value on the
    /// tree before A11 (f3eb8d566) with only that read changed, so the tape,
    /// arms, fills, execd's truth and the reports are the pre-A11 ones. FIX-1025 B7 left execd no
    /// three-arm row: the arms are the driving process's (`Rig::arms`, each with its simulation
    /// instant and market path hash, no row's payload hash) and the report has no restored count
    /// (`01a05ea3…`): the same value on the tree before B7 (9117ce93a) with its stored rows read
    /// in that form and that count dropped, so the tape, arms, fills and reports are the pre-B7
    /// ones.
    const CLEAR_VI_WITNESS: &str =
        "01a05ea3222d9d01759ed26274d05af543d8f9557f7a046936fbb5bebb040ed1";

    /// A VI lane that states no VI leaves the venue's tape, the three arms,
    /// the fills and every report byte for byte what they were before the
    /// feed read VI at all: the witness was taken on the tree before the VI
    /// projection, on the same fixture.
    #[test]
    fn a_clear_vi_lane_leaves_the_tape_and_the_arms_byte_identical() {
        let mut rig = Rig::new();
        commit_rows(&rig.lake, &s1_partition(INSTRUMENT), tape_through(20));
        commit_daily(&rig.lake, history(INSTRUMENT, 21));
        commit_book(
            &rig.lake,
            (0..20)
                .map(|second| book_row(second, (PRICE - 500, 400), (PRICE, 400)))
                .collect(),
        );
        commit_vi(&rig.lake, every_10s(-10, 30, "N"));
        let mut driver = vi_driver(&rig.lake);
        let reports = sell_on_the_book(&mut rig, &mut driver, Purpose::Exit, 10, 3);
        assert_eq!(rig.order_state("int-sell"), "FILLED");
        assert_eq!(witness(&rig, &driver, &reports), CLEAR_VI_WITNESS);
    }

    /// The price a VI call matched at, and every print after it.
    const MATCH: i64 = PRICE - 1_000;

    /// Seconds 0..=19 as [`tape_through`] (the entry fills on second 8), no
    /// print through the call (20..=41: a call prints nothing), the call's
    /// match on second 42 — 8 shares, two a point — then seconds 43..=70 flat
    /// at the match price.
    fn call_tape() -> Vec<BarRow> {
        let mut rows = tape_through(20);
        rows.push(bar(INSTRUMENT, 42, (MATCH, MATCH, MATCH, MATCH), 8));
        rows.extend(
            (43..=70).map(|second| bar(INSTRUMENT, second, (MATCH, MATCH, MATCH, MATCH), 400)),
        );
        rows
    }

    /// The poll around the call: clear through 09:00:10, the call answered at
    /// 09:00:20, :30 and :40, clear again from 09:00:50 — so the seconds that
    /// printed after the match, 42..=49, are still called a call (the poll's
    /// 10 s grain).
    fn call_answers() -> Vec<ViRow> {
        let mut rows = every_10s(-10, 10, "N");
        rows.extend(every_10s(20, 40, "1"));
        rows.extend(every_10s(50, 120, "N"));
        rows
    }

    /// The lot of [`sell_on_the_book`] on [`call_tape`], with `answers` as the
    /// VI lane and no book, and a protective MARKET SELL of it committed at
    /// second `sell_at`: the rig and every tick's report.
    fn stop_loss_through_a_call(
        answers: Vec<ViRow>,
        sell_at: i64,
        after: i64,
    ) -> (Rig, Vec<(String, DriverReport)>) {
        let mut rig = Rig::new();
        commit_rows(&rig.lake, &s1_partition(INSTRUMENT), call_tape());
        commit_daily(&rig.lake, history(INSTRUMENT, 21));
        commit_vi(&rig.lake, answers);
        let mut driver = vi_driver(&rig.lake);
        let reports = sell_on_the_book(
            &mut rig,
            &mut driver,
            Purpose::ProtectiveExit,
            sell_at,
            after,
        );
        (rig, reports)
    }

    /// The first tick whose report booked a fill.
    fn first_fill(reports: &[(String, DriverReport)]) -> Option<&str> {
        reports
            .iter()
            .find(|(tick, report)| tick.starts_with("sell-") && report.fills > 0)
            .map(|(tick, _)| tick.as_str())
    }

    /// A stop-loss sent inside a VI call fills nothing while the call is in
    /// force and fills whole at the call's match: the first print after the
    /// call began (second 42, 9,000 won lower), less the impact of its ten
    /// shares onto the grid — in one fill, though the print showed two shares a
    /// point. The same tape with a lane that never saw the call fills it two
    /// shares a point, in five fills, the continuous book's way.
    #[test]
    fn a_stop_loss_sent_inside_a_vi_call_fills_whole_at_the_calls_match() {
        let (rig, reports) = stop_loss_through_a_call(call_answers(), 25, 20);
        let events = rig.events("int-sell");
        assert!(
            events
                .iter()
                .all(|event| !event.contains("PreflightDenied")),
            "{events:?}"
        );
        assert_eq!(rig.order_state("int-sell"), "FILLED");
        let fills = rig.fills("int-sell");
        assert_eq!(
            fills
                .iter()
                .map(|fill| (fill.1, fill.2))
                .collect::<Vec<_>>(),
            [(SHARES, MATCH - 100)],
            "one fill, the whole lot, at the call's price less its impact"
        );
        assert_eq!(
            first_fill(&reports),
            Some("sell-43"),
            "second 42 is knowable at 43.2"
        );
        assert!(
            reports
                .iter()
                .any(|(_, report)| report.feed.points_in_vi_call > 0)
        );
        assert_eq!(rig.realistic_precision("int-sell"), "BAR_ONLY");
        assert_eq!(rig.held(), 0);

        let (control, _) = stop_loss_through_a_call(every_10s(-10, 120, "N"), 25, 20);
        assert_eq!(control.order_state("int-sell"), "FILLED");
        assert_eq!(
            control.fills("int-sell").len(),
            5,
            "without the call the print's two shares a point fill it"
        );
    }

    /// A stop-loss sent after the call's match printed, while the poll still
    /// calls a call, passes preflight — the exchange takes orders in a call —
    /// missed the match, fills nothing on the seconds still called a call, and
    /// fills on the first continuous second, 50.
    #[test]
    fn a_stop_loss_sent_after_the_match_waits_for_the_continuous_book() {
        let (rig, reports) = stop_loss_through_a_call(call_answers(), 44, 8);
        let events = rig.events("int-sell");
        assert!(
            events
                .iter()
                .all(|event| !event.contains("PreflightDenied")),
            "{events:?}"
        );
        assert_eq!(rig.order_state("int-sell"), "FILLED");
        assert_eq!(
            rig.fills("int-sell")
                .iter()
                .map(|fill| (fill.1, fill.2))
                .collect::<Vec<_>>(),
            [(SHARES, MATCH - 100)]
        );
        assert_eq!(
            first_fill(&reports),
            Some("sell-51"),
            "second 50 is knowable at 51.2"
        );
    }

    /// A VI lane that is not known is neither a call nor a clear state: the
    /// points keep the calendar's phase, so a working order keeps trading,
    /// and their quality says so — `STALE` once the poll fell silent for more
    /// than 30 s, `MISSING` with no answer today. A protective exit passes
    /// (`PROTECTIVE_OVERRIDE`) and fills on the continuous print; a new-risk
    /// `LIMIT` entry is no longer held for the lane (FIX-1021 A2, 정민님
    /// 2026-10-21: VI is no entry check — preflight check 8 is not judged for
    /// a resting new-risk limit) and goes to the venue.
    #[test]
    fn an_unknown_vi_lane_holds_no_limit_entry_and_lets_a_stop_loss_trade() {
        let run = |answers: Vec<ViRow>| {
            let rig = Rig::new();
            commit_rows(&rig.lake, &s1_partition(INSTRUMENT), tape_through(60));
            commit_daily(&rig.lake, history(INSTRUMENT, 21));
            commit_vi(&rig.lake, answers);
            let driver = vi_driver(&rig.lake);
            (rig, driver)
        };

        // The poll answered through 09:00:10 and fell silent: from 40.75 on
        // the newest answer is older than 30 s.
        let (mut rig, mut driver) = run(every_10s(-10, 10, "N"));
        let reports = sell_on_the_book(&mut rig, &mut driver, Purpose::ProtectiveExit, 45, 2);
        assert!(
            reports
                .iter()
                .any(|(_, report)| report.feed.points_vi_unknown > 0)
        );
        assert_eq!(rig.order_state("int-sell"), "FILLED");
        assert_eq!(
            rig.preflight_warnings("int-sell"),
            ["PROTECTIVE_OVERRIDE", "QUOTE_ABSENT"],
            "the lane's STALE quality, and no book, passed by the protective exit"
        );
        assert_eq!(
            rig.fills("int-sell")
                .iter()
                .map(|fill| (fill.1, fill.2))
                .collect::<Vec<_>>(),
            [(SHARES, PRICE - 100)]
        );
        rig.enter(&instrument(), &["int-late"], LIMIT);
        rig.tick(&mut driver, sec(48) + 500_000_000);
        assert_eq!(rig.order_state("int-late"), "ACK");
        let events = rig.events("int-late");
        assert!(
            events.iter().all(|event| !event.contains("PreflightDenied")),
            "{events:?}"
        );

        // No answer today: the first entry goes to the venue all the same.
        let (mut rig, mut driver) = run(Vec::new());
        rig.tick(&mut driver, sec(2));
        rig.enter(&instrument(), &["int-lot"], LIMIT);
        rig.tick(&mut driver, sec(5) + 500_000_000);
        assert_ne!(rig.order_state("int-lot"), "REJECTED");
        let events = rig.events("int-lot");
        assert!(
            events.iter().all(|event| !event.contains("PreflightDenied")),
            "{events:?}"
        );
    }
}

/// A `D1` row the market-scale normalization refuses is its instrument's, not
/// its month's (`LakeDailyHints`, "A refused row"): the other instrument of
/// the same partitions reads its hint; the refused one has none while its
/// window reaches the refused session, said once with why; one whose
/// refused session lies before its window reads normally.
#[test]
fn a_refused_daily_row_withholds_only_its_instruments_hint() {
    let rig = Rig::new();
    let rows = history(INSTRUMENT, 30);
    let mut others = history(OTHER, 30);
    // Inside OTHER's last 21 sessions: finer than the KR scale and the
    // lake's finest.
    others[30 - 10].price_scale = 5;
    let mut all = rows.clone();
    all.extend(others);
    commit_daily(&rig.lake, all);
    let mut hints = LakeDailyHints::new(&rig.lake, MarketId::Kr);
    assert_eq!(
        hints.hint(&instrument(), open_ns()).unwrap(),
        Some(expected_hint(&rows[rows.len() - 21..])),
        "the other instrument of the month reads"
    );
    let said = hints
        .hint(&other(), open_ns())
        .expect_err("the refusal is said")
        .to_string();
    assert!(
        said.contains(OTHER)
            && said.contains("finer than the KR price scale 0")
            && said.contains("no impact hint while its window reaches the refused session"),
        "{said}"
    );
    assert_eq!(
        hints.hint(&other(), open_ns() + SECOND).unwrap(),
        None,
        "said once, then no hint"
    );

    // A refused session older than the window: the window reads whole.
    let rig = Rig::new();
    let mut others = history(OTHER, 30);
    others[2].price_scale = 5;
    commit_daily(&rig.lake, others.clone());
    let mut hints = LakeDailyHints::new(&rig.lake, MarketId::Kr);
    assert_eq!(
        hints.hint(&other(), open_ns()).unwrap(),
        Some(expected_hint(&others[others.len() - 21..]))
    );

    // A restated session inside the window — the unreadable revision 0 kept
    // beside its readable revision 1 — reads at revision 1.
    let rig = Rig::new();
    let others = history(OTHER, 30);
    let mut unreadable = others[30 - 10].clone();
    unreadable.price_scale = 5;
    let mut restated = others.clone();
    restated[30 - 10].revision = 1;
    let mut rows = restated.clone();
    rows.push(unreadable);
    commit_daily(&rig.lake, rows);
    let mut hints = LakeDailyHints::new(&rig.lake, MarketId::Kr);
    assert_eq!(
        hints.hint(&other(), open_ns()).unwrap(),
        Some(expected_hint(&restated[restated.len() - 21..]))
    );
}

/// 2026-10-20 10:37 and 12:04–12:19, 2026-10-21 11:08–11:23: execd fenced
/// `DURABLE_STATE_FAILED` (`InvalidField`, "logical request conflicts with
/// durable receipt") about once a minute in the KR session, and stockctl's
/// restart budget took the stack down both days. A KIS paper answer is named by
/// the balance answer's instant (`paper-reconcile:<account>:<instrument>:<at>`,
/// `reconcile_paper`), so a pair answered again before the next balance repeats
/// one observation. No frame or receipt is made of an answer since FIX-1025
/// A11: the answer on file again is that answer again — nothing moves, nothing
/// fences.
#[test]
fn an_answer_named_again_before_the_next_balance_changes_nothing() {
    let mut rig = Rig::new();
    let third = "KR:035420";
    let answer = |instrument: &str, at: i64| ReconcileObservation {
        observation_id: format!("paper-reconcile:{ACCOUNT}:{instrument}:{at}"),
        account_id: ACCOUNT.to_string(),
        instrument_id: InstrumentId::new(instrument).unwrap(),
        observed_at_ns: at,
        valid_until_ns: at + RECONCILE_VALIDITY_NS,
        position_qty: Some(qty(0)),
        orders: Vec::new(),
        scope: ObservationScope::OpenOrders,
    };
    let first = rig.step().unix_ns;
    for instrument in [INSTRUMENT, OTHER, third] {
        let now = rig.step();
        rig.execd()
            .reconcile_execution(answer(instrument, first), now)
            .unwrap();
    }
    rig.pump();
    // The next balance answer repeats every pair, and is asked again.
    let base = rig.step().unix_ns;
    let ms = 1_000_000_i64;
    for (instrument, offset) in [
        (INSTRUMENT, 1),
        (OTHER, 2),
        (third, 1_100),
        (INSTRUMENT, 1_200),
        (OTHER, 2_300),
    ] {
        let now = rig.to(base + offset * ms);
        rig.execd()
            .reconcile_execution(answer(instrument, base), now)
            .unwrap_or_else(|error| panic!("{instrument} at +{offset} ms: {error:?}"));
    }
    rig.pump();
    assert!(truth_frames(&rig).is_empty());
    assert!(!rig.execd().snapshot().fenced);
    for instrument in [INSTRUMENT, OTHER, third] {
        assert_eq!(
            rig.truth(K::Execd, instrument).as_deref(),
            Some("MATCHED"),
            "{instrument}"
        );
    }
}

// ── a market's next session (OVERHAUL-1103 R3) ──────────────────────────────

/// A US Shadow venue for a session ending at `end_ns` — its adapter knowing `US:AAPL`, a feed
/// over `lake` on the NYSE rule calendar, and the one US account it books.
fn us_session_venue(
    lake: &Path,
    end_ns: i64,
) -> (
    ShadowExecutionAdapter,
    ShadowMarketFeed,
    ShadowAccountConfig,
) {
    let fees = UsCostModel::default_2026().unwrap();
    let versions = ModelVersions::new(REALISTIC_FILL_RULE_ID, fees.version().as_str()).unwrap();
    let venue = ShadowVenue::new(
        FeeSchedule::Us(fees),
        StressProfile::new(
            Ppm::new(2_000_000).unwrap(),
            Ppm::new(2_000_000).unwrap(),
            Ppm::new(2_000_000).unwrap(),
            Ppm::new(1_000).unwrap(),
        )
        .unwrap(),
        versions,
        StaleThresholds::new(
            WARN_TIER_NS,
            ENTRY_BLOCK_TIER_NS,
            ESCALATE_TIER_NS,
            60 * SECOND,
        )
        .unwrap(),
        UsOrderRouting::new("SHADOW-BOOK", "01").unwrap(),
        0,
        0,
        end_ns,
        1,
    )
    .unwrap();
    let mut adapter = ShadowExecutionAdapter::new(venue);
    adapter
        .declare_symbol(
            &InstrumentId::new("US:AAPL").unwrap(),
            VenueSymbol::new(MarketId::Us, "AAPL", 0, None).unwrap(),
        )
        .unwrap();
    let calendar: Arc<dyn MarketCalendar + Send + Sync> =
        Arc::new(stock_data::calendar::UsRuleCalendar::nyse("execd-driver-golden").unwrap());
    let feed =
        ShadowMarketFeed::new(lake, MarketId::Us, calendar, Box::new(NoImpactHints)).unwrap();
    let accounts = ShadowAccountConfig::new()
        .with_account("US-ACCT-1", Money::new(1_500_000, 2).unwrap())
        .unwrap();
    (adapter, feed, accounts)
}

/// Everything of `market`'s Shadow venue a next session of another market must leave as it
/// was: what it books, the account's book, each KR order's submission and arms, and its tape —
/// what it registered, how far each instrument's tape reached and its digest, and every
/// partition generation it read.
fn venue_state(driver: &ExecdDriver, market: MarketId, account: &str) -> Vec<String> {
    let venue = driver.venue_of(market).unwrap();
    let feed = driver.feed_of(market).unwrap();
    let mut state = vec![
        format!("booked {:?}", venue.booked_pairs()),
        format!("account {:?}", venue.account(account)),
        format!("pins {:?}", feed.provenance()),
    ];
    for intent in ["int-held", "int-resting", "int-exit"] {
        state.push(format!(
            "{intent} {:?} {:?}",
            venue.submitted_at_ns(intent),
            venue.arms(intent)
        ));
    }
    for instrument in [instrument(), other(), InstrumentId::new("US:AAPL").unwrap()] {
        state.push(format!(
            "{} {} {:?} {:?}",
            instrument.as_str(),
            feed.is_registered(&instrument),
            feed.last_point_ns(&instrument),
            feed.tape_digest(&instrument)
        ));
    }
    state
}

/// OVERHAUL-1103 R3 (2026-11-03 14:00 KST: the US date roll rebuilt every market's venue, the KR
/// one replayed its whole day's tape and was seated again in one step — both execds held
/// 119–127 s inside the KR regular session, no sell going out): a market's next session
/// replaces that market's venue alone (`ExecdDriver::replace_venue`). With a KR lot bought and
/// a KR buy resting, the US venue replaced leaves the KR venue's book, orders and tape exactly
/// as they were; the next step replays none of the KR day's tape (only the seconds that became
/// knowable since), seats nothing again, and a KR protective sell committed meanwhile goes out
/// in that step. Then the KR venue replaced: the new one replays its own tape and seats every
/// KR order, and the US venue is left exactly as it was.
#[test]
fn a_markets_next_session_replaces_its_venue_alone() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..40).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    commit_rows(
        &rig.lake,
        &s1_partition(OTHER),
        (0..40).map(|s| flat(OTHER, s)).collect(),
    );
    // The sessions before today: the impact hints a MARKET sell is priced with.
    commit_daily(&rig.lake, history(INSTRUMENT, 21));
    let us_end = close_ns() + 12 * 3_600 * SECOND;
    let (us, us_feed, us_accounts) = us_session_venue(&rig.lake, us_end);
    let mut driver = driver(&rig.lake)
        .with_venue(us, us_feed, &us_accounts)
        .unwrap();
    assert_eq!(driver.markets(), [MarketId::Kr, MarketId::Us]);
    rig.tick(&mut driver, sec(2));
    // A KR lot bought on the tape (a limit above every print fills on the next print).
    rig.enter(&instrument(), &["int-held"], PRICE + 100);
    rig.tick(&mut driver, sec(5) + 500_000_000);
    rig.tick(&mut driver, sec(7) + 500_000_000);
    assert_eq!(rig.order_state("int-held"), "FILLED");
    // A KR buy resting under every print, on the other instrument.
    rig.reconcile_empty(&other());
    assert_eq!(
        rig.enter(&other(), &["int-resting"], PRICE - 1_000).len(),
        1
    );
    rig.tick(&mut driver, sec(8) + 500_000_000);
    rig.tick(&mut driver, sec(9) + 500_000_000);
    assert_eq!(rig.order_state("int-resting"), "ACK");
    let before = venue_state(&driver, MarketId::Kr, ACCOUNT);
    assert!(
        before.iter().any(|line| line.contains("int-held Some(")),
        "{before:?}"
    );

    // The US session rolls: its venue alone is replaced.
    let (us, us_feed, us_accounts) = us_session_venue(&rig.lake, us_end + 24 * 3_600 * SECOND);
    driver.replace_venue(us, us_feed, &us_accounts).unwrap();
    assert_eq!(
        venue_state(&driver, MarketId::Kr, ACCOUNT),
        before,
        "the KR venue — book, orders, tape — exactly as it was"
    );

    // A KR protective sell committed while the US venue rolled goes out at the next step,
    // which replays none of the KR tape and seats nothing again.
    let revision = rig.account_revision();
    let lot = rig.lot_revision("lot-int-held");
    rig.commit(
        vec![exit(
            "int-exit",
            "lot-int-held",
            SHARES,
            None,
            revision,
            lot,
        )],
        Vec::new(),
    );
    let after = rig.tick(&mut driver, sec(12) + 500_000_000);
    assert_eq!(
        after.restored_orders, 0,
        "no KR order seated again: {after:?}"
    );
    // Seconds 9, 10 and 11 of each KR instrument became knowable since 09:00:09.5 (a second
    // is knowable 1.2 s after it starts): six bars — a KR venue rebuilt would release all
    // twenty-four of seconds 0..=11 again.
    assert!(
        after.feed.bars_released <= 6,
        "only the seconds since the last step, not the day again: {}",
        after.feed.bars_released
    );
    assert_eq!(after.submissions, 1, "the protective sell went out");
    assert_ne!(rig.order_state("int-exit"), "INTENT");
    assert_eq!(rig.order_state("int-resting"), "ACK", "still resting");

    // The sell fills on the next print.
    for second in 13..=15 {
        rig.tick(&mut driver, sec(second) + 500_000_000);
    }
    assert_eq!(rig.order_state("int-exit"), "FILLED");
    let next_session = |rig: &Rig| {
        (
            shadow_venue_ending(close_ns() + 24 * 3_600 * SECOND),
            feed_over(
                &rig.lake,
                Box::new(LakeDailyHints::new(&rig.lake, MarketId::Kr)),
            ),
        )
    };

    // While the KR buy still rests, the KR venue is not replaced: refused by the venue's own
    // word on its open orders, the old venue kept.
    let kr_kept = venue_state(&driver, MarketId::Kr, ACCOUNT);
    let (venue, feed) = next_session(&rig);
    let refused = driver
        .replace_venue(venue, feed, &accounts())
        .expect_err("an open order holds the venue");
    assert!(
        refused.to_string().contains("not terminal") && refused.to_string().contains("int-resting"),
        "{refused}"
    );
    assert_eq!(venue_state(&driver, MarketId::Kr, ACCOUNT), kr_kept);

    // Cancelled — every KR order sealed — the KR session rolls: the next session's venue, its
    // tape not built yet, alone is replaced and seated again from execd's book, its account
    // book (cash, shares, lots) as the old venue's; US is left as it was.
    rig.commit(
        Vec::new(),
        vec![CancelRequest {
            intent_id: "int-resting".to_string(),
            reason: "the session ends".to_string(),
        }],
    );
    rig.tick(&mut driver, sec(16) + 500_000_000);
    assert_eq!(rig.order_state("int-resting"), "CANCELLED");
    let kr_book = |driver: &ExecdDriver| {
        let venue = driver.venue_of(MarketId::Kr).unwrap();
        (venue.booked_pairs(), venue.account(ACCOUNT).unwrap())
    };
    let kr_before = kr_book(&driver);
    let us_before = venue_state(&driver, MarketId::Us, "US-ACCT-1");
    let (venue, feed) = next_session(&rig);
    driver.replace_venue(venue, feed, &accounts()).unwrap();
    let reseated = rig.tick(&mut driver, sec(17) + 500_000_000);
    assert_eq!(
        kr_book(&driver),
        kr_before,
        "the sealed fills replayed: the same cash, shares and lots"
    );
    assert!(
        reseated.restored_orders >= 3,
        "every KR order seated into the new venue: {reseated:?}"
    );
    assert!(
        reseated.feed.bars_released > 6,
        "the new KR venue builds its own tape: {}",
        reseated.feed.bars_released
    );
    assert_eq!(venue_state(&driver, MarketId::Us, "US-ACCT-1"), us_before);
    assert!(
        driver
            .venue_of(MarketId::Kr)
            .unwrap()
            .submitted_at_ns("int-resting")
            .is_some(),
        "the cancelled buy is booked again, sealed"
    );

    // A next session books the same accounts: another account set is refused, the old venue
    // kept.
    let (us, us_feed, _) = us_session_venue(&rig.lake, us_end);
    let other_accounts = ShadowAccountConfig::new()
        .with_account("US-ACCT-2", Money::new(1_500_000, 2).unwrap())
        .unwrap();
    assert!(driver.replace_venue(us, us_feed, &other_accounts).is_err());
    assert_eq!(venue_state(&driver, MarketId::Us, "US-ACCT-1"), us_before);
}

/// OVERHAUL-1103 R3 safety audit: a market's next-session venue reads the kill source the driver
/// holds (`ExecdDriver::replace_venue` hands it over) — a killed Shadow account's new buy is
/// refused at the replaced venue's preflight (`KILL_ENGAGED`), as at the venue it replaced.
#[test]
fn a_replaced_venue_reads_the_kill_source() {
    let mut rig = Rig::new();
    commit_rows(
        &rig.lake,
        &s1_partition(INSTRUMENT),
        (0..10).map(|s| flat(INSTRUMENT, s)).collect(),
    );
    let mut driver = driver(&rig.lake);
    driver.set_kill_source(&killed(&[ACCOUNT]));
    rig.tick(&mut driver, sec(2));
    let feed = feed_over(
        &rig.lake,
        Box::new(LakeDailyHints::new(&rig.lake, MarketId::Kr)),
    );
    driver
        .replace_venue(
            shadow_venue_ending(close_ns() + 24 * 3_600 * SECOND),
            feed,
            &accounts(),
        )
        .unwrap();
    rig.tick(&mut driver, sec(3));
    rig.enter(&instrument(), &["int-killed"], PRICE);
    rig.tick(&mut driver, sec(4));
    rig.tick(&mut driver, sec(5));
    assert_eq!(rig.order_state("int-killed"), "REJECTED");
    assert!(
        events_of(&rig, "int-killed")
            .iter()
            .any(|event| event.contains("KILL_ENGAGED")),
        "{:?}",
        events_of(&rig, "int-killed")
    );
}
