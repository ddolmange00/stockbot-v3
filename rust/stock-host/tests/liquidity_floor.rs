//! `composition::liquidity_floor`: the inputs of the `STRATEGY.md` §2 KR
//! liquidity floor as the runner reads them — the anchor (the first session
//! of the latest completed session's month), the cross-section of a session
//! (the `D1` bar's own traded value — else the official one observed beside
//! it, `daily_values` — the cap as of the session with the KRX daily board
//! before the KIS value master) and the cutoff. The estimator is
//! `stock_strategy::universe`'s (its golden holds it to the legacy Python);
//! the expected floors here are that estimator over the cross-sections this
//! file builds, so what is tested is what reaches it.

#[path = "support/kr_values.rs"]
mod kr_values;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use stock_data::calendar::{MarketCalendar, TradingDaySet};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_host::composition::BarStore;
use stock_host::composition::daily_values::DailyValueBook;
use stock_host::composition::derive_reference::{
    REFERENCE_ADMISSION_DELAY_NS, ReferenceBook, ReferenceFact, ReferenceSource,
};
use stock_host::composition::forecast_inputs::indicator_adv;
use stock_host::composition::liquidity_floor::{
    kr_floor, month_anchor, previous_session, session_cutoff,
};
use stock_host::composition::runner_inputs::LakeInputs;
use stock_host::composition::universe_gate::{GateInputs, UniverseGate};
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_strategy::universe::{
    CrossRow, FIXED_FLOOR_KRW, FloorBasis, LiquidityFloor, collect_samples, compute_liquidity_floor,
};
use stock_stream::facts::NormalizedFact;

const NS: i64 = 1_000_000_000;
/// Instruments: 600, so a session's cross-section clears the 500-row floor.
const WIDE: usize = 600;

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

fn kst(day: NaiveDate, hour: u32, minute: u32) -> i64 {
    FixedOffset::east_opt(9 * 3600)
        .expect("KST")
        .from_local_datetime(&day.and_hms_opt(hour, minute, 0).expect("time"))
        .single()
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("range")
}

fn calendar() -> Arc<dyn MarketCalendar + Send + Sync> {
    let (first, last) = (date("2026-06-01"), date("2026-12-31"));
    let mut open = BTreeSet::new();
    let mut day = first;
    while day <= last {
        if day.weekday().num_days_from_monday() < 5 {
            open.insert(day);
        }
        day = day.succ_opt().expect("next");
    }
    Arc::new(TradingDaySet::kr(open, (first, last), "floor-test-v1").expect("calendar"))
}

/// The sessions 2026-07-01 … 2026-10-02 the calendar holds, oldest first,
/// with their regular close (a special day's hours are the calendar's).
fn sessions_with_close() -> Vec<(NaiveDate, i64)> {
    let calendar = calendar();
    let mut out = Vec::new();
    let mut day = date("2026-07-01");
    while day <= date("2026-10-02") {
        if let Some(interval) =
            session_interval(Timeframe::D1, calendar.as_ref(), day).expect("calendar")
        {
            out.push((day, interval.end_ns));
        }
        day = day.succ_opt().expect("next");
    }
    out
}

/// [`sessions_with_close`]'s days.
fn sessions() -> Vec<NaiveDate> {
    sessions_with_close()
        .into_iter()
        .map(|(day, _)| day)
        .collect()
}

/// A raw KR ticker, as the deployment and the lake key them.
fn member(j: usize) -> String {
    format!("{j:06}")
}

/// Instrument `j`'s traded value on session `i`: (j + 1) × 1,000만 won,
/// 0.1 % more each session — the cap-eligible cohort's 0.6513 quantile sits
/// near 39억, inside the clamp.
fn turnover(j: usize, i: usize) -> i64 {
    (j as i64 + 1) * 10_000_000 * (1_000 + i as i64) / 1_000
}

/// The KRX daily board's cap: 500억 (under the 1,000억 floor) for `j % 3 ==
/// 0`, 2,000억 otherwise.
fn board_cap(j: usize) -> f64 {
    if j.is_multiple_of(3) { 5e10 } else { 2e11 }
}

/// A completed `D1` bar of `instrument` on `day`, its traded value
/// `turnover` (none = the provider reported none).
fn bar(instrument: &str, end: i64, turnover: Option<i64>) -> NormalizedFact {
    let p = |raw: i64| Fixed::new(raw, 0).expect("price");
    let mut values = BTreeMap::from([
        ("open".into(), p(10_000)),
        ("high".into(), p(10_100)),
        ("low".into(), p(9_900)),
        ("close".into(), p(10_000)),
        ("volume".into(), p(1_000)),
    ]);
    if let Some(turnover) = turnover {
        values.insert("turnover".into(), p(turnover));
    }
    NormalizedFact {
        provider: ProviderId::new("KRX_DAILY").expect("provider"),
        route: "kr-daily".into(),
        instrument: instrument.into(),
        market: MarketId::Kr,
        occurred_at_ns: end,
        available_at_ns: end,
        ingested_at_ns: end + NS,
        revision: 0,
        quality: Quality::Healthy,
        values,
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// `WIDE` instruments over [`sessions`]; instruments in `untraded` report no
/// traded value.
fn store(untraded: &BTreeSet<usize>) -> BarStore {
    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar())
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".into());
    let all = sessions_with_close();
    for j in 0..WIDE {
        let id = member(j);
        for (i, (_, end)) in all.iter().enumerate() {
            let value = (!untraded.contains(&j)).then(|| turnover(j, i));
            let fact = bar(&id, *end, value);
            let at = fact.ingested_at_ns;
            store.admit(&d1, &fact, at).expect("admitted");
        }
    }
    store
}

/// The KRX daily board's cap of every instrument on every session (knowable
/// at its close plus the admission delay), and one KIS value master snapshot
/// that says 2,000억 for everyone — read only where the board has no row.
fn references() -> ReferenceBook {
    let closes: BTreeMap<NaiveDate, i64> = sessions_with_close().into_iter().collect();
    let fact = |source, as_of: NaiveDate, cap: f64| ReferenceFact {
        source,
        as_of,
        revision: 0,
        knowable_ns: closes[&as_of] + REFERENCE_ADMISSION_DELAY_NS,
        sector: None,
        sector_code: None,
        market_cap: Some(cap),
        board: None,
    };
    let mut rows = Vec::new();
    let all = sessions();
    for j in 0..WIDE {
        rows.push((
            MarketId::Kr,
            member(j),
            fact(ReferenceSource::KisValueMaster, all[0], 2e11),
        ));
        for day in &all {
            rows.push((
                MarketId::Kr,
                member(j),
                fact(ReferenceSource::KrxOpenapiDaily, *day, board_cap(j)),
            ));
        }
    }
    ReferenceBook::from_rows(rows)
}

/// The estimator over the cross-sections this file builds, sessions newest
/// first from `anchor`, of the instruments in `universe` (`untraded` without
/// a traded value), each session's rows present when `present(day)`.
fn expected(
    anchor: NaiveDate,
    universe: usize,
    untraded: &BTreeSet<usize>,
    present: impl Fn(NaiveDate) -> bool,
) -> LiquidityFloor {
    let all = sessions();
    let calendar = calendar();
    let mut newest_first = Vec::new();
    let mut day = Some(anchor);
    while let Some(current) = day {
        if newest_first.len() == 60 {
            break;
        }
        let rows: Vec<CrossRow> = match all.iter().position(|d| *d == current) {
            Some(i) if present(current) => (0..universe)
                .map(|j| CrossRow {
                    turnover: (!untraded.contains(&j)).then(|| turnover(j, i) as f64),
                    market_cap: Some(board_cap(j)),
                })
                .collect(),
            _ => Vec::new(),
        };
        newest_first.push((current, rows));
        day = previous_session(calendar.as_ref(), current);
    }
    let (samples, skipped) = collect_samples(newest_first);
    compute_liquidity_floor(&samples, skipped)
}

fn ids(n: usize) -> Vec<String> {
    (0..n).map(member).collect()
}

#[test]
fn the_anchor_is_the_first_session_of_the_latest_sessions_month() {
    let calendar = calendar();
    let calendar = calendar.as_ref();
    assert_eq!(
        month_anchor(calendar, date("2026-10-02")),
        Some(date("2026-10-01"))
    );
    assert_eq!(
        month_anchor(calendar, date("2026-10-01")),
        Some(date("2026-10-01"))
    );
    assert_eq!(
        month_anchor(calendar, date("2026-09-30")),
        Some(date("2026-09-01"))
    );
    // 2026-11-01 is a Sunday: the month's first session is Monday the 2nd.
    assert_eq!(
        month_anchor(calendar, date("2026-11-03")),
        Some(date("2026-11-02"))
    );
    // A day the calendar does not know.
    assert_eq!(month_anchor(calendar, date("2027-01-05")), None);
    assert_eq!(
        previous_session(calendar, date("2026-10-05")),
        Some(date("2026-10-02"))
    );
    assert_eq!(
        session_cutoff(calendar, date("2026-10-05")),
        Some(kst(date("2026-10-05"), 9, 0))
    );
    assert_eq!(session_cutoff(calendar, date("2026-10-03")), None);
}

/// The floor of a session read after its month's first session is the
/// estimator over the twenty usable sessions ending there; its cohort is the
/// board's cap-eligible instruments — the value master's 2,000억 for the
/// others is not read while the board states a cap.
#[test]
fn the_floor_reads_the_month_anchors_window_and_the_boards_caps_first() {
    let bars = store(&BTreeSet::new());
    let refs = references();
    let calendar = calendar();
    let universe = ids(WIDE);
    let universe: Vec<&str> = universe.iter().map(String::as_str).collect();
    let late = kst(date("2026-12-01"), 9, 0);

    let october = kr_floor(
        &bars,
        &refs,
        &DailyValueBook::default(),
        calendar.as_ref(),
        &universe,
        date("2026-10-02"),
        late,
    );
    let want = expected(date("2026-10-01"), WIDE, &BTreeSet::new(), |_| true);
    assert_eq!(october.anchor, Some(date("2026-10-01")));
    assert_eq!(october.latest, date("2026-10-02"));
    assert_eq!(october.cutoff_ns, late);
    assert_eq!(october.instruments, WIDE);
    assert_eq!(
        october.rule,
        "kr_liquidity_floor.owner-fixed-10eok.2026-10-12"
    );
    assert_eq!(october.floor, want);
    // Owner decision 2026-10-12: the applied floor is 10억; the recalibration is the record.
    assert_eq!(october.floor.basis, FloorBasis::OwnerFixed);
    assert_eq!(october.floor.sample_sessions, 20);
    assert_eq!(october.floor.sample_last, Some(date("2026-10-01")));
    // 400 of the 600: the board's cap-eligible ones.
    assert_eq!(october.floor.cohort_median, Some(400.0));
    assert_eq!(october.floor.value_krw, 1e9);
    assert!(
        october
            .floor
            .raw_quantile_krw
            .is_some_and(|raw| raw > 1e9 && raw < FIXED_FLOOR_KRW)
    );

    // The last session of September reads September's anchor.
    let september = kr_floor(
        &bars,
        &refs,
        &DailyValueBook::default(),
        calendar.as_ref(),
        &universe,
        date("2026-09-30"),
        late,
    );
    assert_eq!(september.anchor, Some(date("2026-09-01")));
    assert_eq!(
        september.floor,
        expected(date("2026-09-01"), WIDE, &BTreeSet::new(), |_| true)
    );
    assert_eq!(september.floor.sample_last, Some(date("2026-09-01")));
    // Both months apply the owner's fixed 10억; the recalibration on record moves with the anchor.
    assert_eq!(september.floor.value_krw, october.floor.value_krw);
    assert!(september.floor.raw_quantile_krw.is_some());
    assert_ne!(
        september.floor.raw_quantile_krw,
        october.floor.raw_quantile_krw
    );
}

/// A bar without its own traded value is out of the cohort — never
/// `close × volume`.
#[test]
fn a_bar_without_its_traded_value_is_not_in_the_cohort() {
    let untraded: BTreeSet<usize> = (500..WIDE).collect();
    let bars = store(&untraded);
    let refs = references();
    let calendar = calendar();
    let universe = ids(WIDE);
    let universe: Vec<&str> = universe.iter().map(String::as_str).collect();
    let reading = kr_floor(
        &bars,
        &refs,
        &DailyValueBook::default(),
        calendar.as_ref(),
        &universe,
        date("2026-10-02"),
        kst(date("2026-12-01"), 9, 0),
    );
    assert_eq!(
        reading.floor,
        expected(date("2026-10-01"), WIDE, &untraded, |_| true)
    );
    // 400 eligible less the 67 of 500..600 (j % 3 != 0).
    assert_eq!(reading.floor.cohort_median, Some(333.0));
}

/// Only what is knowable at the cutoff: read before the anchor session's
/// bars, the anchor session has no cross-section and is skipped — the window
/// ends the session before.
#[test]
fn the_cutoff_keeps_what_was_knowable() {
    let bars = store(&BTreeSet::new());
    let refs = references();
    let calendar = calendar();
    let universe = ids(WIDE);
    let universe: Vec<&str> = universe.iter().map(String::as_str).collect();
    let before_close = kst(date("2026-10-01"), 15, 0);
    let reading = kr_floor(
        &bars,
        &refs,
        &DailyValueBook::default(),
        calendar.as_ref(),
        &universe,
        date("2026-10-02"),
        before_close,
    );
    let want = expected(date("2026-10-01"), WIDE, &BTreeSet::new(), |day| {
        day != date("2026-10-01")
    });
    assert_eq!(reading.floor, want);
    assert_eq!(reading.floor.skipped_sessions, 1);
    assert_eq!(reading.floor.sample_last, Some(date("2026-09-30")));
}

/// Fewer than 500 instruments a session: every session is skipped, and the
/// floor is the fixed 50억, saying so.
#[test]
fn a_narrow_universe_is_the_fixed_fallback() {
    let bars = store(&BTreeSet::new());
    let refs = references();
    let calendar = calendar();
    let universe = ids(400);
    let universe: Vec<&str> = universe.iter().map(String::as_str).collect();
    let reading = kr_floor(
        &bars,
        &refs,
        &DailyValueBook::default(),
        calendar.as_ref(),
        &universe,
        date("2026-10-02"),
        kst(date("2026-12-01"), 9, 0),
    );
    assert_eq!(reading.instruments, 400);
    assert_eq!(reading.floor.basis, FloorBasis::OwnerFixed);
    assert_eq!(reading.floor.value_krw, 1e9);
    assert_eq!(reading.floor.sample_sessions, 0);
    assert_eq!(reading.floor.skipped_sessions, 60);
    assert_eq!(reading.floor.raw_quantile_krw, None);
}

// ── the official values observed beside the bars (KR `daily_values`) ─────────

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-liquidity-floor-{}-{}",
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

/// When the board's values below become knowable: the Saturday after the
/// last session, its bars long completed.
fn values_knowable() -> i64 {
    kst(date("2026-10-03"), 12, 0)
}

/// The instruments whose bars carry no traded value in [`with_values`].
fn untraded() -> BTreeSet<usize> {
    (500..WIDE).collect()
}

/// The canonical lake beside [`store`]`(&`[`untraded`]`())`: the KRX board's
/// value of every session of every untraded instrument — what its bar would
/// have carried — and, for instrument 1, whose bars carry their own, ten
/// times its own (never read: the bar's statement wins).
fn with_values(dir: &Temp) -> DailyValueBook {
    let lake = dir.0.join("canonical");
    let tickers: Vec<(usize, String)> = untraded()
        .into_iter()
        .chain([1])
        .map(|j| (j, member(j)))
        .collect();
    let mut observed = Vec::new();
    for (i, day) in sessions().into_iter().enumerate() {
        for (j, ticker) in &tickers {
            let krw = if *j == 1 {
                turnover(*j, i) * 10
            } else {
                turnover(*j, i)
            };
            observed.push((ticker.as_str(), day, krw, values_knowable(), 0));
        }
    }
    kr_values::commit(&lake, &observed, 0);
    kr_values::book(&lake)
}

/// A KR bar of a trade without its own traded value enters the cohort with
/// the official value observed beside it (KRX `ACC_TRDVAL`, `KRX_ONLY`) once
/// that is knowable at the cutoff — the floor is then the one of a market
/// whose bars all carried theirs; before it, the bar stays out (never
/// `close × volume`). A bar's own value stands whatever the book says.
#[test]
fn a_bar_without_its_traded_value_enters_the_cohort_with_the_official_one_beside_it() {
    let dir = Temp::new();
    let values = with_values(&dir);
    let bars = store(&untraded());
    let refs = references();
    let calendar = calendar();
    let universe = ids(WIDE);
    let universe: Vec<&str> = universe.iter().map(String::as_str).collect();
    let read = |cutoff: i64| {
        kr_floor(
            &bars,
            &refs,
            &values,
            calendar.as_ref(),
            &universe,
            date("2026-10-02"),
            cutoff,
        )
    };
    let all_traded = expected(date("2026-10-01"), WIDE, &BTreeSet::new(), |_| true);
    let late = kst(date("2026-12-01"), 9, 0);
    assert_eq!(read(late).floor, all_traded);
    assert_eq!(read(values_knowable()).floor, all_traded);
    assert_eq!(
        read(values_knowable() - 1).floor,
        expected(date("2026-10-01"), WIDE, &untraded(), |_| true),
        "a value not yet knowable is not read"
    );
}

/// The §2 gate's floor is a cache: it is computed again when a value beside a
/// bar becomes knowable (`DailyValueBook::stamp`), not only when a reference
/// row does.
#[test]
fn the_gates_floor_moves_when_an_official_value_becomes_knowable() {
    let dir = Temp::new();
    let values = with_values(&dir);
    let bars = store(&untraded());
    let refs = references();
    let calendar = calendar();
    let universe = ids(WIDE);
    let universe: Vec<&str> = universe.iter().map(String::as_str).collect();
    let lake = LakeInputs::default();
    let inputs = GateInputs {
        bars: &bars,
        refs: &refs,
        lake: &lake,
        values: &values,
        calendar: calendar.as_ref(),
        universe: &universe,
    };
    let mut gate = UniverseGate::default();
    let session = date("2026-10-02");
    let floors = |gate: &mut UniverseGate, at: i64| {
        // No designation is read here (no features lake): every reading is
        // NOT_READY, and the floor it read is reported all the same.
        let (code, _) = gate
            .judge(&inputs, &member(550), session, at)
            .expect_err("no designation");
        assert_eq!(code, "NOT_READY");
        gate.take_computed()
            .into_iter()
            .map(|reading| reading.floor)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        floors(&mut gate, values_knowable() - 1),
        [expected(date("2026-10-01"), WIDE, &untraded(), |_| true)]
    );
    assert_eq!(
        floors(&mut gate, values_knowable() - 1),
        [],
        "nothing moved"
    );
    assert_eq!(
        floors(&mut gate, values_knowable()),
        [expected(date("2026-10-01"), WIDE, &BTreeSet::new(), |_| {
            true
        })]
    );
}

/// The `STRATEGY.md` §6 participation ADV of a KR instrument reads the same
/// value (`forecast_inputs::indicator_adv` through `daily_values::filled`):
/// the official one beside a bar without its own once knowable — before it,
/// `close × volume` stands in, as without a book; a bar's own stands.
#[test]
fn the_kr_participation_adv_takes_the_official_value_beside_a_bar_without_one() {
    let dir = Temp::new();
    let values = with_values(&dir);
    let bars = store(&untraded());
    let all = sessions();
    let last20 = all.len() - 20..all.len();
    let now = kst(date("2026-10-05"), 9, 0);
    let adv = |values: &DailyValueBook, j: usize, at: i64| {
        indicator_adv(&bars, values, &member(j), MarketId::Kr, 0, at)
    };
    let official = |j: usize| last20.clone().map(|i| turnover(j, i) as f64).sum::<f64>() / 20.0;
    // 10,000 won × 1,000 shares.
    assert_eq!(adv(&DailyValueBook::default(), 550, now), Some(1e7));
    assert_eq!(
        adv(&values, 550, values_knowable() - 1),
        Some(1e7),
        "a value not yet knowable is not read"
    );
    assert_eq!(adv(&values, 550, now), Some(official(550)));
    assert_eq!(adv(&values, 1, now), Some(official(1)));
    assert_eq!(adv(&DailyValueBook::default(), 1, now), Some(official(1)));
}

/// The runner's window (`daily_values.rs`, "The runner's window", lead 46
/// 2026-10-13 after SB-70's measurement): the book holds each market's
/// sessions from `runner_values_since` on — `RUNNER_VALUE_SESSIONS` open days
/// before the local today — and a read of an earlier session is no value,
/// counted, never a silent miss; the whole book reads it again.
#[test]
fn the_runners_daily_values_window_counts_a_read_before_it() {
    use stock_data::calendar::TradingDayVerdict;
    use stock_host::composition::daily_values::{RUNNER_VALUE_SESSIONS, runner_values_since};
    let calendar = calendar();
    let today = date("2026-12-15");
    let since = runner_values_since(calendar.as_ref(), today).expect("on the calendar");
    // The calendar's sessions: its weekdays less the KR closures `TradingDaySet::kr` keeps
    // closed whatever the table says (holidays, ad hoc closures).
    let session_before = |day: NaiveDate| {
        let mut day = day.pred_opt().expect("a day");
        while calendar.is_open_day(day) != Some(true) {
            day = day.pred_opt().expect("a day");
        }
        day
    };
    let mut expected = today;
    for _ in 0..RUNNER_VALUE_SESSIONS {
        expected = session_before(expected);
    }
    assert_eq!(since, expected);
    assert!(
        runner_values_since(calendar.as_ref(), date("2026-07-01")).is_none(),
        "a window before the calendar: every session held"
    );
    let earlier = session_before(since);
    let dir = Temp::new();
    let lake = dir.0.join("canonical");
    let knowable = kst(today, 9, 0);
    kr_values::commit(
        &lake,
        &[
            ("000001", earlier, 1_000, knowable, 0),
            ("000001", since, 2_000, knowable, 0),
        ],
        0,
    );
    let at = kst(today, 10, 0);
    let mut book = DailyValueBook::from_lake(Some(lake));
    book.refresh_since(&[MarketId::Kr], |_| Some(since))
        .expect("read");
    assert_eq!(book.since(MarketId::Kr), Some(since));
    assert_eq!(
        book.value(MarketId::Kr, "000001", since, at)
            .map(|value| value.value_raw),
        Some(2_000)
    );
    assert_eq!(book.before_window_reads(), 0);
    assert_eq!(book.value(MarketId::Kr, "000001", earlier, at), None);
    assert_eq!(book.before_window_reads(), 1, "counted, not a silent miss");
    book.refresh(&[MarketId::Kr]).expect("read");
    assert_eq!(book.since(MarketId::Kr), None);
    assert_eq!(
        book.value(MarketId::Kr, "000001", earlier, at)
            .map(|value| value.value_raw),
        Some(1_000),
        "the whole book reads it again"
    );
}
