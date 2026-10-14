//! The sector index context (`stock_features::sector_context`, FEAT-SCORE-READINGS ③ — the
//! host's `derive_sector.rs` and `sector_index.rs` goldens moved with them, expectations
//! unchanged; the host's lake-reading and poll-list goldens stay the host's).
//!
//! Synthetic lanes on NYSE sessions before 2026-10-13 — the market basis `SPY` flat, three sector
//! indexes moving over the last session (`XLK` +10 %, `XLF` +5 %, `XLE` −5 %) and an instrument
//! +20 % — read as the two score rows and the recorded-only stamps, and every cause a reading can
//! carry instead of a value (never 0, never neutral); then the weight-0 record rows of a sector
//! index's row today and `sector_return_today_pct` on the index by the session phase.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_data::bar::Bar;
use stock_data::calendar::UsRuleCalendar;
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_features::score_inputs::{Missing, Reading};
use stock_features::sector_context::{
    SECTOR_INDEX_INTRADAY_ADVANCE_PCT, SECTOR_INDEX_INTRADAY_AGE_S, SECTOR_INDEX_INTRADAY_LIMIT_UP,
    SECTOR_INDEX_INTRADAY_PCT, SECTOR_INDEX_INTRADAY_VS_MARKET_PP, SECTOR_INDEX_RECORD_ROWS,
    SectorContext, SectorInputs, TodayPhase, intraday_readings, market_index_of, sector_context,
    sector_today_reading,
};
use stock_features::{
    IndexLane as LaneRead, SectorIndexBook, SectorIndexRow, SectorIndexState,
    SectorPick as SectorIndexPick,
};

const SESSIONS: usize = 260;

fn today() -> NaiveDate {
    "2026-10-13".parse().expect("date")
}

/// The last `n` NYSE sessions before `today`, oldest first, as their D1 bar instants.
fn sessions(calendar: &UsRuleCalendar, today: NaiveDate, n: usize) -> Vec<i64> {
    let mut out = Vec::new();
    let mut day = today;
    while out.len() < n {
        day = day.pred_opt().expect("a day");
        if calendar.is_trading_day(day).expect("verdict") {
            out.push(
                session_interval(Timeframe::D1, calendar, day)
                    .expect("verdict")
                    .expect("session")
                    .start_ns,
            );
        }
    }
    out.reverse();
    out
}

/// A lane flat at 100 whose last bar closes at `last`.
fn lane(ts: &[i64], last: i64) -> Vec<Bar> {
    ts.iter()
        .enumerate()
        .map(|(i, at)| {
            let close = if i + 1 == ts.len() { last } else { 100 };
            let p = |x: i64| Price::new(x, 0).expect("price");
            Bar::new(*at, p(close), p(close + 1), p(close - 1), p(close), 1_000).expect("bar")
        })
        .collect()
}

fn read(bars: Vec<Bar>) -> LaneRead {
    LaneRead {
        bars,
        refused: None,
    }
}

struct World {
    calendar: UsRuleCalendar,
    own: Vec<Bar>,
    indexes: Vec<(String, LaneRead)>,
    basis: LaneRead,
}

fn world() -> World {
    let calendar = UsRuleCalendar::nyse("derive-sector-golden").expect("rule");
    let ts = sessions(&calendar, today(), SESSIONS);
    World {
        own: lane(&ts, 120),
        indexes: vec![
            ("XLE".to_owned(), read(lane(&ts, 95))),
            ("XLF".to_owned(), read(lane(&ts, 105))),
            ("XLK".to_owned(), read(lane(&ts, 110))),
        ],
        basis: read(lane(&ts, 100)),
        calendar,
    }
}

fn context(world: &World, pick: Option<SectorIndexPick>, today: NaiveDate) -> SectorContext {
    sector_context(&SectorInputs {
        market: MarketId::Us,
        pick: pick.as_ref(),
        own: &world.own,
        indexes: &world.indexes,
        basis: ("SPY", &world.basis),
        today,
        calendar: &world.calendar,
    })
}

fn stamp(context: &SectorContext, label: &str) -> Option<i128> {
    context
        .stamps
        .iter()
        .find(|(name, _, _)| name == label)
        .map(|(_, value, _)| *value)
}

fn code(reading: &Result<f64, Missing>) -> (&'static str, i64) {
    let missing = reading.as_ref().expect_err("a cause");
    (missing.code, missing.value)
}

/// Technology → XLK: the instrument +20 % over XLK's +10 % = +10 %p; XLK the strongest of three
/// indexes over SPY = 1, XLE the weakest = −1; the index's regime stamps beside them.
#[test]
fn the_rows_read_the_sector_index_and_its_rank_among_the_markets_indexes() {
    let world = world();
    let tech = context(&world, Some(SectorIndexPick::Index("XLK".into())), today());
    assert_eq!(tech.index.as_deref(), Some("XLK"));
    let rs = tech.rs_3m_vs_sector_pp.clone().expect("rs");
    assert!((rs - 10.0).abs() < 1e-9, "{rs}");
    assert_eq!(tech.sector_rs_strength, Ok(1.0));
    assert_eq!(stamp(&tech, "sector_index_xlk"), Some(1));
    // XLK +10 % over a flat SPY, %p in ppm; its close over its 200-close mean.
    assert_eq!(stamp(&tech, "sector_vs_market_pp"), Some(10_000_000));
    let mean = (199.0 * 100.0 + 110.0) / 200.0;
    #[allow(clippy::cast_possible_truncation)]
    let expected = ((110.0 / mean - 1.0) * 100.0 * 1_000_000.0_f64).round() as i128;
    assert_eq!(stamp(&tech, "sector_index_vs_sma200_pct"), Some(expected));
    assert!(
        tech.stamps
            .iter()
            .any(|(name, _, _)| name.starts_with("sector_trend_")),
        "{:?}",
        tech.stamps
    );

    let energy = context(&world, Some(SectorIndexPick::Index("XLE".into())), today());
    assert_eq!(energy.sector_rs_strength, Ok(-1.0));
    let middle = context(&world, Some(SectorIndexPick::Index("XLF".into())), today());
    assert_eq!(middle.sector_rs_strength, Ok(0.0));
}

/// Every pick that is not an index is its cause on both rows and the stamp — never a value.
#[test]
fn a_pick_without_an_index_is_its_cause() {
    let world = world();
    for (pick, expected) in [
        (None, "SECTOR_UNMAPPED"),
        (
            Some(SectorIndexPick::NotDeclared),
            "SECTOR_BASIS_NOT_DECLARED",
        ),
        (
            Some(SectorIndexPick::NotApproved),
            "SECTOR_BASIS_NOT_APPROVED",
        ),
        (
            Some(SectorIndexPick::Unnamed("Miscellaneous".into())),
            "SECTOR_BASIS_UNNAMED",
        ),
    ] {
        let read = context(&world, pick, today());
        assert_eq!(read.index, None);
        assert_eq!(code(&read.rs_3m_vs_sector_pp), (expected, 1));
        assert_eq!(code(&read.sector_rs_strength), (expected, 1));
        assert_eq!(
            stamp(&read, &format!("sector_index_missing__{expected}")),
            Some(1)
        );
    }
}

/// A lane the book refused, one too short, too few indexes to rank, a stale market basis.
#[test]
fn a_lane_that_cannot_be_read_says_why() {
    let mut world = world();
    let xlk = Some(SectorIndexPick::Index("XLK".into()));

    let refused_session: NaiveDate = "2026-09-01".parse().expect("date");
    world.indexes[2].1.refused = Some((refused_session, "price scale 6".into()));
    let refused = context(&world, xlk.clone(), today());
    assert_eq!(code(&refused.rs_3m_vs_sector_pp).0, "SECTOR_BASIS_REFUSED");
    assert_eq!(code(&refused.sector_rs_strength).0, "SECTOR_BASIS_REFUSED");
    assert_eq!(
        stamp(&refused, "sector_trend_missing__SECTOR_BASIS_REFUSED"),
        Some(1)
    );

    let mut world = self::world();
    let short = world.indexes[2].1.bars.split_off(SESSIONS - 30);
    world.indexes[2].1.bars = short;
    let thin = context(&world, xlk.clone(), today());
    assert_eq!(code(&thin.rs_3m_vs_sector_pp), ("SECTOR_BASIS_SHORT", 30));
    assert_eq!(
        stamp(
            &thin,
            "sector_index_vs_sma200_pct_missing__SECTOR_BASIS_SHORT"
        ),
        Some(30)
    );

    let mut world = self::world();
    world.indexes.retain(|(id, _)| id != "XLE");
    let two = context(&world, xlk.clone(), today());
    assert_eq!(
        code(&two.sector_rs_strength),
        ("SECTOR_RS_TOO_FEW_SECTORS", 2)
    );
    assert!(two.rs_3m_vs_sector_pp.is_ok(), "the RS row needs one index");

    // Three weeks on with no newer bar: the market basis is stale, the strength not read; the
    // instrument's own lane ends there too, so its RS window still meets the index.
    let world = self::world();
    let later: NaiveDate = "2026-11-03".parse().expect("date");
    let stale = context(&world, xlk, later);
    assert_eq!(code(&stale.sector_rs_strength).0, "MARKET_BASIS_STALE");
    let window = i128::try_from(stale_window(&world, later)).expect("small");
    assert_eq!(window, 260, "every session lies inside the 420 days");
    assert_eq!(
        stamp(&stale, "sector_trend_missing__SECTOR_BASIS_STALE"),
        Some(window)
    );
}

/// The bars of the 420-day window ending at `today` (the trend stamp's number when stale).
fn stale_window(world: &World, today: NaiveDate) -> usize {
    let earliest = today - chrono::Duration::days(420);
    world
        .basis
        .bars
        .iter()
        .filter(|bar| {
            let day = stock_data::calendar::local_datetime(
                bar.ts_ns(),
                stock_data::calendar::market_tz(MarketId::Us),
            )
            .date_naive();
            day >= earliest && day < today
        })
        .count()
}

const SECOND: i64 = 1_000_000_000;
/// 2026-09-28 10:00:00 KST.
const T0: i64 = 1_790_557_200 * SECOND;

/// A KR industry index's row as the host's book hands it (`parse_index_answer` of the host's
/// golden: 30 down, 4 unchanged, 2 at the upper limit).
fn row(code: &str, change: &str, up: &str, at: i64) -> (String, SectorIndexRow) {
    let board = if code.starts_with('1') {
        "KOSDAQ"
    } else {
        "KOSPI"
    };
    (
        format!("KRIDX{code}"),
        SectorIndexRow {
            ts_ns: at,
            board: board.to_owned(),
            day_change_pct: Some(change.to_owned()),
            advancers: Some(up.to_owned()),
            decliners: Some("30".to_owned()),
            unchanged: Some("4".to_owned()),
            limit_up: Some("2".to_owned()),
        },
    )
}

/// A US index ETF's row (`parse_us_index_answer`: no member breadth).
fn us_row(ticker: &str, rate: &str, at: i64) -> (String, SectorIndexRow) {
    (
        ticker.to_owned(),
        SectorIndexRow {
            ts_ns: at,
            board: "US".to_owned(),
            day_change_pct: Some(rate.to_owned()),
            advancers: None,
            decliners: None,
            unchanged: None,
            limit_up: None,
        },
    )
}

/// Today's partition read, holding `rows`.
fn book(rows: Vec<(String, SectorIndexRow)>) -> SectorIndexBook {
    SectorIndexBook {
        state: SectorIndexState::Read,
        rows: rows.into_iter().collect::<BTreeMap<_, _>>(),
    }
}

fn value(readings: &[(&'static str, Reading)], id: &str) -> Result<f64, (&'static str, i64)> {
    readings
        .iter()
        .find(|(reading, _)| *reading == id)
        .expect("stated")
        .1
        .clone()
        .map_err(|missing| (missing.code, missing.value))
}

/// KOSDAQ 전기·전자 (1028) −1.25 % against KOSDAQ (1001) −0.50 %: −0.75 %p; 16 of 50 members up.
#[test]
fn the_record_rows_read_the_sector_index_against_its_board() {
    let book = book(vec![
        row("1028", "-1.25", "16", T0),
        row("1001", "-0.50", "400", T0),
        row("0001", "0.30", "500", T0),
    ]);
    let now = T0 + 30 * SECOND;
    let readings = intraday_readings(Ok("KRIDX1028"), &book, now);
    assert_eq!(
        readings.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        SECTOR_INDEX_RECORD_ROWS
    );
    assert_eq!(value(&readings, SECTOR_INDEX_INTRADAY_PCT), Ok(-1.25));
    let vs = value(&readings, SECTOR_INDEX_INTRADAY_VS_MARKET_PP).expect("vs");
    assert!((vs + 0.75).abs() < 1e-12, "{vs}");
    assert_eq!(value(&readings, SECTOR_INDEX_INTRADAY_AGE_S), Ok(30.0));
    assert_eq!(
        value(&readings, SECTOR_INDEX_INTRADAY_ADVANCE_PCT),
        Ok(32.0)
    );
    assert_eq!(value(&readings, SECTOR_INDEX_INTRADAY_LIMIT_UP), Ok(2.0));
    assert_eq!(market_index_of("KRIDX0013"), "KRIDX0001");
    assert_eq!(market_index_of("XLK"), "SPY");
}

/// US (lead 46 2026-10-13): XLK +1.20 % against SPY +0.40 % = +0.80 %p; an ETF states no member
/// breadth — its cause, never a 0.
#[test]
fn a_us_sector_reads_its_spdr_against_spy() {
    let book = book(vec![us_row("XLK", "+1.20", T0), us_row("SPY", "0.40", T0)]);
    let readings = intraday_readings(Ok("XLK"), &book, T0 + SECOND);
    assert_eq!(value(&readings, SECTOR_INDEX_INTRADAY_PCT), Ok(1.2));
    let vs = value(&readings, SECTOR_INDEX_INTRADAY_VS_MARKET_PP).expect("vs");
    assert!((vs - 0.8).abs() < 1e-12, "{vs}");
    assert_eq!(
        value(&readings, SECTOR_INDEX_INTRADAY_ADVANCE_PCT),
        Err(("SECTOR_INDEX_NO_BREADTH", 1))
    );
    assert_eq!(
        value(&readings, SECTOR_INDEX_INTRADAY_LIMIT_UP),
        Err(("SECTOR_INDEX_NO_BREADTH", 1))
    );
}

fn pick_cause(code: &'static str) -> Missing {
    Missing {
        code,
        value: 1,
        detail: String::new(),
    }
}

#[test]
fn every_gap_is_its_cause() {
    let fresh = book(vec![row("0013", "1.0", "10", T0)]);
    let cause = |readings: &[(&'static str, Reading)]| value(readings, SECTOR_INDEX_INTRADAY_PCT);
    // The sector context's pick, carried as is.
    for code in [
        "SECTOR_UNMAPPED",
        "SECTOR_BASIS_NOT_APPROVED",
        "SECTOR_BASIS_UNNAMED",
    ] {
        assert_eq!(
            cause(&intraday_readings(Err(pick_cause(code)), &fresh, T0)),
            Err((code, 1))
        );
    }
    let no_source = SectorIndexBook {
        state: SectorIndexState::NoSource,
        rows: BTreeMap::new(),
    };
    assert_eq!(
        cause(&intraday_readings(Ok("KRIDX0013"), &no_source, T0)),
        Err(("SECTOR_INDEX_NO_SOURCE", 1))
    );
    assert_eq!(
        cause(&intraday_readings(Ok("KRIDX0014"), &fresh, T0)),
        Err(("SECTOR_INDEX_MISSING", 1))
    );
    // Three minutes on, no newer row: stale, its age still stated.
    let later = T0 + 180 * SECOND;
    let stale = intraday_readings(Ok("KRIDX0013"), &fresh, later);
    assert_eq!(cause(&stale), Err(("SECTOR_INDEX_STALE", 180)));
    assert_eq!(value(&stale, SECTOR_INDEX_INTRADAY_AGE_S), Ok(180.0));
    // The board composite is not there: the sector reads, the comparison says why not.
    let alone = intraday_readings(Ok("KRIDX0013"), &fresh, T0);
    assert_eq!(value(&alone, SECTOR_INDEX_INTRADAY_PCT), Ok(1.0));
    assert_eq!(
        value(&alone, SECTOR_INDEX_INTRADAY_VS_MARKET_PP),
        Err(("MARKET_INDEX_MISSING", 1))
    );
    // An answer without the change.
    let (id, mut blank) = row("0013", "1.0", "10", T0);
    blank.day_change_pct = None;
    let valueless = book(vec![(id, blank)]);
    assert_eq!(
        cause(&intraday_readings(Ok("KRIDX0013"), &valueless, T0)),
        Err(("SECTOR_INDEX_VALUELESS", 1))
    );
}

/// The sector heat's today on the index (lead 46 2026-10-13): in the session the intraday row
/// (stale is its cause, never the members); after the close today's last row whatever its age;
/// before the open the latest session's daily return.
#[test]
fn the_sector_today_reads_the_index_by_the_session_phase() {
    let book_of = book(vec![row("0013", "1.5", "10", T0)]);
    let id = "KRIDX0013";
    assert_eq!(
        sector_today_reading(id, &book_of, TodayPhase::InSession, Some(0.7), T0 + SECOND),
        Ok(1.5)
    );
    assert_eq!(
        sector_today_reading(
            id,
            &book_of,
            TodayPhase::InSession,
            Some(0.7),
            T0 + 600 * SECOND
        )
        .map_err(|missing| missing.code),
        Err("SECTOR_INDEX_STALE")
    );
    assert_eq!(
        sector_today_reading(
            id,
            &book_of,
            TodayPhase::AfterClose,
            Some(0.7),
            T0 + 3_600 * SECOND
        ),
        Ok(1.5),
        "the closing value"
    );
    let empty = book(Vec::new());
    assert_eq!(
        sector_today_reading(id, &empty, TodayPhase::BeforeOpen, Some(0.7), T0),
        Ok(0.7)
    );
    assert_eq!(
        sector_today_reading(id, &empty, TodayPhase::AfterClose, None, T0)
            .map_err(|missing| missing.code),
        Err("SECTOR_BASIS_SHORT")
    );
}
