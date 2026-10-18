//! The regime basis (`composition/regime_basis.rs`, 대표님 2026-10-06): the
//! repository's table (`python/stockbot_io/universe/regime_basis.v1.json`)
//! as data — KR reads `KOSPI` (target not measured yet: no default, never the
//! legacy 12), US Technology and Telecommunications read `QQQ`, every other
//! sector and no sector read `SPY`, `SPY`'s vol target 12.4, `QQQ`'s 16.2 —
//! the basis reading as the KOSPI regime's labeler step for step (the legacy
//! parity fixture of `tests/forecast_inputs.rs`), and the book over a lake:
//! the bases' committed `D1` rows read at an instant, too few or stale bars
//! not ready.
//!
//! A `GENERATION_COMMIT` daily bar is knowable from its commit instant — the
//! wall clock when the fixture is written — so the lake fixture's sessions
//! are laid out before today.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_data::calendar::{TradingDaySet, UsRuleCalendar, local_datetime, market_tz};
use stock_data::regime::TrendState;
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_host::composition::forecast_inputs::{WindowRefusal, basis_regime_of, regime_of};
use stock_host::composition::plan::{BasisNotReady, BasisSector};
use stock_host::composition::regime_basis::{
    RegimeBasisBook, RegimeBasisTable, SECTOR_READ_LAG_NS, SectorIndexPick,
};
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter};

const NS: i64 = 1_000_000_000;
const TABLE: &[u8] = include_bytes!("../../../python/stockbot_io/universe/regime_basis.v1.json");
const PARITY: &str = include_str!("fixtures/forecast_inputs/parity.json");
const SHA: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn table() -> RegimeBasisTable {
    RegimeBasisTable::parse(TABLE).expect("the repository's table loads")
}

#[test]
fn the_repository_table_maps_sectors_to_their_basis() {
    let table = table();
    assert_eq!(table.version(), "1.5.0");
    assert_eq!(table.sha256().len(), 64);
    assert_eq!(
        table.bases(),
        BTreeSet::from(["KOSDAQ", "KOSPI", "QQQ", "SPY"])
    );
    assert_eq!(table.us_bases(), BTreeSet::from(["QQQ", "SPY"]));
    // Owner decision 2026-10-06 (국장도 같은 원칙): KR reads KOSPI at its
    // long-run median (14.0, measured 2010-2026) — never the legacy 12.
    assert_eq!(table.kr_basis(), "KOSPI");
    assert_eq!(table.vol_target_annual_pct("KOSPI"), Some(14.0));
    // SB-56 (lead 6e 2026-10-14): a KR name reads its listing board's index — KOSPI names the
    // KOSPI benchmark, KOSDAQ names the KOSDAQ composite, its target not measured yet (the lake
    // holds no KOSDAQ D1 row): its vol axis not ready, never KOSPI's target in its place.
    assert_eq!(table.kr_board_basis("KOSPI"), Some("KOSPI"));
    assert_eq!(table.kr_board_basis("KOSDAQ"), Some("KOSDAQ"));
    assert_eq!(table.kr_board_basis("KONEX"), None);
    assert!(table.is_kr_basis("KOSDAQ") && table.is_kr_basis("KOSPI"));
    assert!(!table.is_kr_basis("SPY"));
    assert_eq!(table.vol_target_annual_pct("KOSDAQ"), None);
    assert!(!table.us_bases().contains("KOSDAQ"));
    // Owner decision 2026-10-06 (가'): Technology · Telecommunications → QQQ.
    assert_eq!(
        table.basis_of(Some("Technology")),
        ("QQQ", BasisSector::Mapped)
    );
    assert_eq!(
        table.basis_of(Some("Telecommunications")),
        ("QQQ", BasisSector::Mapped)
    );
    // The other nine and Miscellaneous → SPY.
    for sector in [
        "Consumer Discretionary",
        "Finance",
        "Health Care",
        "Industrials",
        "Energy",
        "Consumer Staples",
        "Utilities",
        "Real Estate",
        "Basic Materials",
        "Miscellaneous",
    ] {
        assert_eq!(
            table.basis_of(Some(sector)),
            ("SPY", BasisSector::Mapped),
            "{sector}"
        );
    }
    // No sector, or one the table does not name: the default, said so.
    assert_eq!(table.basis_of(None), ("SPY", BasisSector::Absent));
    assert_eq!(
        table.basis_of(Some("Widgets")),
        ("SPY", BasisSector::Unmapped)
    );
    // Per-basis long-run median, each measured over 2010-01-04..2026-10-05.
    assert_eq!(table.vol_target_annual_pct("SPY"), Some(12.4));
    assert_eq!(table.vol_target_annual_pct("QQQ"), Some(16.2));

    // Owner decision 12 (2026-10-13 17:0x): the sector index tables, approved — US the eleven
    // Select Sector SPDRs by NASDAQ sector (Miscellaneous none), KR the 46 KIS 업종 indexes by
    // the instrument's own board's code. Context only: never a regime basis.
    assert!(table.sector_indexes_approved());
    assert_eq!(table.sector_indexes(MarketId::Us).len(), 11);
    assert_eq!(table.sector_indexes(MarketId::Kr).len(), 46);
    assert_eq!(
        table.bases(),
        BTreeSet::from(["KOSDAQ", "KOSPI", "QQQ", "SPY"])
    );
    assert_eq!(table.market_basis(MarketId::Us), "SPY");
    assert_eq!(table.market_basis(MarketId::Kr), "KOSPI");
    let pick = |market, key| table.sector_index_of(market, key);
    assert_eq!(
        pick(MarketId::Us, "Technology"),
        SectorIndexPick::Index("XLK".into())
    );
    assert_eq!(
        pick(MarketId::Us, "Real Estate"),
        SectorIndexPick::Index("XLRE".into())
    );
    assert_eq!(
        pick(MarketId::Us, "Miscellaneous"),
        SectorIndexPick::Unnamed("Miscellaneous".into())
    );
    // KOSPI 전기·전자 and KOSDAQ 전기·전자 are two indexes.
    assert_eq!(
        pick(MarketId::Kr, "0013"),
        SectorIndexPick::Index("KRIDX0013".into())
    );
    assert_eq!(
        pick(MarketId::Kr, "1028"),
        SectorIndexPick::Index("KRIDX1028".into())
    );
    assert_eq!(
        pick(MarketId::Kr, "0001"),
        SectorIndexPick::Unnamed("0001".into())
    );
}

/// The approval is the switch: off, a declared table picks nothing; no table declared, the
/// market says so.
#[test]
fn the_sector_indexes_are_read_only_while_approved() {
    let mut value: Value = serde_json::from_slice(TABLE).expect("json");
    value["sector_indexes_approved"] = json!(false);
    let off = RegimeBasisTable::from_value(&value, SHA).expect("table");
    assert_eq!(
        off.sector_index_of(MarketId::Us, "Technology"),
        SectorIndexPick::NotApproved
    );
    value
        .as_object_mut()
        .expect("object")
        .remove("sector_indexes_approved");
    let absent = RegimeBasisTable::from_value(&value, SHA).expect("absent = not approved");
    assert!(!absent.sector_indexes_approved());
    value["markets"]["KR"]
        .as_object_mut()
        .expect("object")
        .remove("sector_indexes");
    let undeclared = RegimeBasisTable::from_value(&value, SHA).expect("table");
    assert_eq!(
        undeclared.sector_index_of(MarketId::Kr, "0013"),
        SectorIndexPick::NotDeclared
    );
}

#[test]
fn a_table_it_cannot_read_is_refused() {
    let base: Value = serde_json::from_slice(TABLE).expect("json");
    let refused = |edit: &dyn Fn(&mut Value)| {
        let mut value = base.clone();
        edit(&mut value);
        RegimeBasisTable::from_value(&value, SHA).expect_err("refused")
    };
    assert!(RegimeBasisTable::from_value(&base, SHA).is_ok());
    // `null` is a statement: not measured.
    let mut unmeasured = base.clone();
    unmeasured["bases"]["QQQ"]["vol_target_annual_pct"] = Value::Null;
    let unmeasured = RegimeBasisTable::from_value(&unmeasured, SHA).expect("null is stated");
    assert_eq!(unmeasured.vol_target_annual_pct("QQQ"), None);
    // A target is stated, `null` included — never left out.
    refused(&|value| {
        value["bases"]["QQQ"]
            .as_object_mut()
            .expect("object")
            .remove("vol_target_annual_pct");
    });
    refused(&|value| value["bases"]["SPY"]["vol_target_annual_pct"] = json!(0.0));
    refused(&|value| value["markets"]["US"]["sectors"]["Technology"] = json!("IWM"));
    refused(&|value| value["markets"]["US"]["default_basis"] = json!("DIA"));
    // The sector keys are the labels of the runner's US sector source (T4.12): a table naming
    // another source is refused with the source it names.
    let other = refused(&|value| value["markets"]["US"]["sector_source"] = json!("other.sector"));
    assert!(other.contains("other.sector"), "{other}");
    refused(&|value| value["markets"]["KR"]["basis"] = json!("KOSPI200"));
    // A KR board names a basis of the table, and a board is named.
    refused(&|value| value["markets"]["KR"]["boards"]["KOSDAQ"] = json!("KOSDAQ150"));
    refused(&|value| value["markets"]["KR"]["boards"][" "] = json!("KOSDAQ"));
    refused(&|value| {
        value["markets"]
            .as_object_mut()
            .expect("object")
            .remove("KR");
    });
    refused(&|value| value["schema"] = json!("stockbot_us_regime_basis.v1"));
    refused(&|value| value["market"] = json!("US"));
    refused(&|value| value["weights"] = json!({}));
    refused(&|value| value["bases"] = json!({}));
    refused(&|value| value["bases"]["qqq"] = json!({"vol_target_annual_pct": null}));
    // `regime_basis_bars` is a label of its own on the capital link.
    refused(&|value| value["bases"]["BARS"] = json!({"vol_target_annual_pct": null}));
    // A sector index is context: not a regime basis, an id of A-Z0-9, a KR key a KIS code.
    refused(&|value| value["markets"]["US"]["sector_indexes"]["Technology"] = json!("QQQ"));
    refused(&|value| value["markets"]["US"]["sector_indexes"]["Technology"] = json!("xlk"));
    refused(&|value| value["markets"]["KR"]["sector_indexes"]["13"] = json!("KRIDX13"));
    refused(&|value| value["markets"]["KR"]["sector_indexes"][""] = json!("KRIDX0000"));
    let error = RegimeBasisTable::from_value(&base, "not-a-digest").expect_err("sha");
    assert!(error.contains("sha256"), "{error}");
}

// ── the reading: the KOSPI labeler, step for step ───────────────────────────

fn date(text: &str) -> NaiveDate {
    text.parse().expect("fixture date")
}

/// The parity fixture's calendar (`tests/forecast_inputs.rs`).
fn parity_calendar(known: (NaiveDate, NaiveDate), holidays: &BTreeSet<NaiveDate>) -> TradingDaySet {
    let open = known
        .0
        .iter_days()
        .take_while(|day| *day <= known.1)
        .filter(|day| day.weekday().num_days_from_monday() < 5 && !holidays.contains(day))
        .collect();
    TradingDaySet::new(
        MarketId::Kr,
        open,
        BTreeSet::new(),
        BTreeSet::new(),
        known,
        "regime-basis-fixture",
    )
    .expect("calendar")
}

/// Over every legacy parity case: a basis reads exactly what the KR regime
/// reads — the window, the floor, the stale rule, the trend label and the
/// realized volatility bit for bit — and a case with no regime is refused
/// with why.
#[test]
fn a_basis_reads_the_benchmark_labeler_step_for_step() {
    let fixture: Value = serde_json::from_str(PARITY).expect("fixture");
    let holidays: BTreeSet<NaiveDate> = fixture["holidays"]
        .as_array()
        .expect("holidays")
        .iter()
        .map(|day| date(day.as_str().expect("date")))
        .collect();
    let (mut read, mut refused) = (0, 0);
    for case in fixture["regime"].as_array().expect("cases") {
        let name = case["name"].as_str().expect("name");
        let known = case["calendar_known"].as_array().expect("known");
        let calendar = parity_calendar(
            (
                date(known[0].as_str().expect("from")),
                date(known[1].as_str().expect("to")),
            ),
            &holidays,
        );
        let index = |raw: &Value| Price::new(raw.as_i64().expect("raw"), 2).expect("price");
        let bars: Vec<(NaiveDate, Bar)> = case["bars"]
            .as_array()
            .expect("bars")
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let row = row.as_array().expect("row");
                let bar = Bar::new(
                    i64::try_from(at).expect("ts"),
                    index(&row[1]),
                    index(&row[2]),
                    index(&row[3]),
                    index(&row[4]),
                    0,
                )
                .expect("bar");
                (date(row[0].as_str().expect("date")), bar)
            })
            .collect();
        let today = date(case["today"].as_str().expect("today"));
        match (
            regime_of(&bars, today, &calendar),
            basis_regime_of(&bars, today, &calendar),
        ) {
            (Some(kr), Ok(basis)) => {
                read += 1;
                assert_eq!(basis.trend, kr.trend, "{name} trend");
                assert_eq!(
                    basis.realized_vol_annual_pct.map(f64::to_bits),
                    kr.realized_vol_annual_pct.map(f64::to_bits),
                    "{name} realized vol"
                );
                assert!(basis.as_of < today, "{name}: today's bar is never read");
            }
            (None, Err(WindowRefusal::Insufficient { bars })) => {
                refused += 1;
                assert!(bars < 21, "{name}: {bars}");
            }
            (None, Err(WindowRefusal::Stale { newest, .. })) => {
                refused += 1;
                assert!(newest < today, "{name}");
            }
            (kr, basis) => panic!("{name}: KR {kr:?}, basis {basis:?}"),
        }
    }
    assert!(read > 0 && refused > 0, "read {read}, refused {refused}");
}

// ── the book over a lake ─────────────────────────────────────────────────────

/// A directory of its own under the system temp directory, removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-host-regime-basis-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).expect("temp dir");
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wall_ns() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after the epoch")
            .as_nanos(),
    )
    .expect("in range")
}

/// The last `sessions` NYSE sessions before `today`, oldest first.
fn sessions_before(calendar: &UsRuleCalendar, today: NaiveDate, sessions: usize) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut day = today;
    while out.len() < sessions {
        day = day.pred_opt().expect("a day");
        if calendar.is_trading_day(day).expect("verdict") {
            out.push(day);
        }
    }
    out.reverse();
    out
}

/// `id`'s daily rows on `days`, a steady rise (a bull trend), labelled at the
/// regular open and received 35 minutes after the close — by month partition.
fn rows(calendar: &UsRuleCalendar, id: &str, days: &[NaiveDate]) -> BTreeMap<String, Vec<BarRow>> {
    let mut months: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
    for (n, day) in days.iter().enumerate() {
        let session = session_interval(Timeframe::D1, calendar, *day)
            .expect("a verdict")
            .expect("a session");
        let close = 1_000_000 + 1_000 * i64::try_from(n).expect("small");
        let received = session.end_ns + 35 * 60 * NS;
        months
            .entry(format!(
                "market=US/tf=D1/period={:04}-{:02}",
                day.year(),
                day.month()
            ))
            .or_default()
            .push(BarRow {
                instrument_id: id.to_owned(),
                market: "US".to_owned(),
                ts_ns: session.start_ns,
                open: close - 500,
                high: close + 2_000,
                low: close - 2_000,
                close,
                price_scale: 4,
                volume: 1_000_000,
                turnover: None,
                pit_available_at_ns: received,
                quality: "HEALTHY".to_owned(),
                source_id: "regime-basis-golden".to_owned(),
                revision: 0,
                ingested_at_ns: Some(received + NS),
            });
    }
    months
}

/// SPY with a full window (270 sessions, a bull label), QQQ with 40 (a
/// realized volatility, no label) and XLK beside them, committed now.
#[test]
fn the_book_reads_each_sector_its_basis_from_the_lake() {
    let root = Temp::new();
    let lake = root.0.join("lake");
    std::fs::create_dir(&lake).expect("lake dir");
    let calendar = UsRuleCalendar::nyse("regime-basis-golden").expect("rule");
    let before = wall_ns();
    let today = local_datetime(before, market_tz(MarketId::Us)).date_naive();
    let spy_days = sessions_before(&calendar, today, 270);
    let qqq_days = sessions_before(&calendar, today, 40);
    let mut partitions: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
    for (id, days) in [("SPY", &spy_days), ("QQQ", &qqq_days), ("XLK", &qqq_days)] {
        for (partition, mut rows) in rows(&calendar, id, days) {
            partitions.entry(partition).or_default().append(&mut rows);
        }
    }
    let mut writer = LakeWriter::new(lake.clone(), "regime-basis-golden");
    for (partition, mut rows) in partitions {
        rows.sort_by(|a, b| (&a.instrument_id, a.ts_ns).cmp(&(&b.instrument_id, b.ts_ns)));
        writer
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .expect("committed");
    }
    let now = wall_ns() + NS;

    // No table: nothing is read, nothing stated.
    let mut none = RegimeBasisBook::new(Some(lake.clone()), None);
    assert_eq!(none.refresh(&calendar, now), Ok(0));
    assert!(none.read(Some("Finance"), &calendar, now).is_none());

    let mut book = RegimeBasisBook::new(Some(lake.clone()), Some(table()));
    let partitions = book.refresh(&calendar, now).expect("read");
    assert!(partitions > 0);
    assert_eq!(book.refresh(&calendar, now), Ok(0), "nothing moved");

    // The sector lane (owner decision 12): XLK is read 15 min after its commit, not before.
    assert!(book.lane(MarketId::Us, "XLK", now).bars.is_empty());
    let settled = now + SECTOR_READ_LAG_NS;
    let xlk = book.lane(MarketId::Us, "XLK", settled);
    assert_eq!(xlk.bars.len(), 40);
    assert_eq!(xlk.refused, None);
    assert_eq!(book.lane(MarketId::Us, "SPY", settled).bars.len(), 270);
    // Built once per span (lead 46: no judging latency): the same lanes until a bar becomes
    // knowable — XLK's, 15 min after the commit — then built again.
    let early = book.sector_lanes(MarketId::Us, now).expect("a table");
    assert_eq!(early.len(), 12, "eleven SPDRs and SPY");
    assert!(early["XLK"].bars.is_empty());
    let again = book.sector_lanes(MarketId::Us, now + NS).expect("a table");
    assert!(
        std::sync::Arc::ptr_eq(&early, &again),
        "nothing became knowable"
    );
    let built = book.sector_lanes(MarketId::Us, settled).expect("a table");
    assert!(!std::sync::Arc::ptr_eq(&early, &built));
    assert_eq!(built["XLK"].bars.len(), 40);
    assert_eq!(
        built["XLF"].bars.len(),
        0,
        "a lane the lake holds nothing of"
    );
    // Not approved: the book reads no sector lane.
    let mut value: Value = serde_json::from_slice(TABLE).expect("json");
    value["sector_indexes_approved"] = json!(false);
    let off = RegimeBasisTable::from_value(&value, SHA).expect("table");
    let mut unapproved = RegimeBasisBook::new(Some(lake.clone()), Some(off));
    unapproved.refresh(&calendar, now).expect("read");
    assert!(
        unapproved
            .lane(MarketId::Us, "XLK", settled)
            .bars
            .is_empty()
    );

    // Finance → SPY: the full window, a label and a vol against 12.4.
    let finance = book.read(Some("Finance"), &calendar, now).expect("a table");
    assert_eq!(finance.evidence.basis, "SPY");
    assert_eq!(finance.evidence.sector, BasisSector::Mapped);
    assert_eq!(finance.evidence.bars, 270);
    assert_eq!(finance.evidence.as_of, spy_days.last().copied());
    assert_eq!(finance.evidence.not_ready, None);
    assert_eq!(finance.regime, Some(TrendState::Bull));
    assert!(finance.realized_vol_annual_pct.is_some());
    assert_eq!(
        finance
            .evidence
            .vol_target_annual_pct
            .map(|target| target.0),
        Some(12.4)
    );

    // No sector → SPY, said so.
    let unknown = book.read(None, &calendar, now).expect("a table");
    assert_eq!(unknown.evidence.basis, "SPY");
    assert_eq!(unknown.evidence.sector, BasisSector::Absent);
    assert_eq!(unknown.regime, Some(TrendState::Bull));

    // Technology → QQQ: 40 bars — a realized volatility, no 264-bar label —
    // against QQQ's own target.
    let tech = book
        .read(Some("Technology"), &calendar, now)
        .expect("a table");
    assert_eq!(tech.evidence.basis, "QQQ");
    assert_eq!(tech.evidence.bars, 40);
    assert_eq!(tech.evidence.not_ready, None);
    assert_eq!(tech.regime, None);
    assert!(tech.realized_vol_annual_pct.is_some());
    assert_eq!(
        tech.evidence.vol_target_annual_pct.map(|target| target.0),
        Some(16.2)
    );

    // Before the generation was committed nothing of it is knowable.
    let early = book
        .read(Some("Finance"), &calendar, before - 3_600 * NS)
        .expect("a table");
    assert_eq!(early.evidence.bars, 0);
    assert_eq!(early.evidence.as_of, None);
    assert_eq!(early.evidence.not_ready, Some(BasisNotReady::Insufficient));
    assert_eq!((early.regime, early.realized_vol_annual_pct), (None, None));

    // Three weeks on, with no newer bar: stale — neither axis is read.
    let later = now + 21 * 86_400 * NS;
    let stale = book
        .read(Some("Finance"), &calendar, later)
        .expect("a table");
    assert_eq!(stale.evidence.not_ready, Some(BasisNotReady::Stale));
    assert_eq!(stale.evidence.as_of, spy_days.last().copied());
    assert_eq!((stale.regime, stale.realized_vol_annual_pct), (None, None));

    // A basis the lake holds no bar of: insufficient, nothing read.
    let absent = RegimeBasisTable::from_value(
        &json!({
            "schema": "stockbot_regime_basis.v1", "version": "test",
            "markets": {"KR": {"basis": "IWM"},
                        "US": {"default_basis": "IWM", "sectors": {}}},
            "bases": {"IWM": {"vol_target_annual_pct": 20.0}}
        }),
        SHA,
    )
    .expect("table");
    let mut thin = RegimeBasisBook::new(Some(lake), Some(absent));
    thin.refresh(&calendar, now).expect("read");
    let none_held = thin.read(Some("Finance"), &calendar, now).expect("a table");
    assert_eq!(none_held.evidence.basis, "IWM");
    assert_eq!(none_held.evidence.sector, BasisSector::Unmapped);
    assert_eq!(none_held.evidence.bars, 0);
    assert_eq!(
        none_held.evidence.not_ready,
        Some(BasisNotReady::Insufficient)
    );
}

/// A basis row the conversion refuses is that basis's session, not the
/// partition's (`regime_basis.rs`, "A refused row"): QQQ's row of a session
/// inside the 420-day window and SPY's of one before it are at price scale 6
/// — finer than the US scale and the lake's finest — in the partitions they
/// share. The refresh is no error; each refusal is said once, with the basis,
/// the session and why. QQQ, whose window reaches its refused session, is
/// `NOT_READY` (`Refused`), neither axis read; SPY, whose window lies after
/// its own, reads normally — the window whole.
#[test]
fn a_refused_basis_row_is_not_ready_for_the_windows_that_reach_it() {
    let root = Temp::new();
    let lake = root.0.join("lake");
    std::fs::create_dir(&lake).expect("lake dir");
    let calendar = UsRuleCalendar::nyse("regime-basis-golden").expect("rule");
    let before = wall_ns();
    let today = local_datetime(before, market_tz(MarketId::Us)).date_naive();
    let days = sessions_before(&calendar, today, 330);
    let earliest = today - chrono::Duration::days(420);
    // SPY's the last session before the window, QQQ's well inside it.
    let spy_refused = *days
        .iter()
        .rfind(|day| **day < earliest)
        .expect("sessions before the window");
    let qqq_refused = days[300];
    // A restated SPY session inside the window: the original row refused,
    // its readable price the next revision beside it
    // (`restate_tiingo_float32.py`) — no refusal.
    let spy_restated = days[310];
    assert!(qqq_refused >= earliest, "the fixture");
    let mut partitions: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
    for (id, refused) in [("SPY", spy_refused), ("QQQ", qqq_refused)] {
        for (partition, mut rows) in rows(&calendar, id, &days) {
            let mut restatements = Vec::new();
            for row in &mut rows {
                let session = local_datetime(row.ts_ns, market_tz(MarketId::Us)).date_naive();
                if session == refused {
                    row.price_scale = 6;
                }
                if id == "SPY" && session == spy_restated {
                    let mut restated = row.clone();
                    restated.revision = 1;
                    restatements.push(restated);
                    row.price_scale = 6;
                }
            }
            rows.append(&mut restatements);
            partitions.entry(partition).or_default().append(&mut rows);
        }
    }
    let mut writer = LakeWriter::new(lake.clone(), "regime-basis-golden");
    for (partition, mut rows) in partitions {
        rows.sort_by(|a, b| {
            (&a.instrument_id, a.ts_ns, a.revision).cmp(&(&b.instrument_id, b.ts_ns, b.revision))
        });
        writer
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .expect("committed");
    }
    let now = wall_ns() + NS;

    let mut book = RegimeBasisBook::new(Some(lake), Some(table()));
    let read = book
        .refresh(&calendar, now)
        .expect("a refused row does not fail its partition");
    assert!(read > 0);
    // Each refusal of a month read, said with the basis, the session and why
    // (SPY's only when its month is one of the window's).
    let said = book.take_refused();
    assert!(
        said.iter()
            .any(|line| line.starts_with(&format!("QQQ {qqq_refused} "))),
        "{said:?}"
    );
    assert!(
        said.iter()
            .all(|line| (line.starts_with(&format!("QQQ {qqq_refused} "))
                || line.starts_with(&format!("SPY {spy_refused} ")))
                && line.contains("finer than the US price scale 4")),
        "{said:?}"
    );
    assert!(book.take_refused().is_empty(), "said once");

    // QQQ: its window reaches the refused session — not read, said why.
    let tech = book
        .read(Some("Technology"), &calendar, now)
        .expect("a table");
    assert_eq!(tech.evidence.basis, "QQQ");
    assert_eq!(tech.evidence.not_ready, Some(BasisNotReady::Refused));
    assert_eq!((tech.regime, tech.realized_vol_annual_pct), (None, None));
    assert_eq!(tech.evidence.as_of, days.last().copied());
    let in_window = days.iter().filter(|day| **day >= earliest).count();
    assert_eq!(
        tech.evidence.bars,
        in_window - 1,
        "the refused session is no bar"
    );

    // SPY: its refused session lies before its window and its restated one
    // reads at the newer revision — the window reads whole and normally,
    // beside QQQ's refusal in the same partitions.
    let finance = book.read(Some("Finance"), &calendar, now).expect("a table");
    assert_eq!(finance.evidence.basis, "SPY");
    assert_eq!(finance.evidence.not_ready, None);
    assert_eq!(finance.evidence.bars, in_window);
    assert_eq!(finance.regime, Some(TrendState::Bull));
    assert!(finance.realized_vol_annual_pct.is_some());
}
