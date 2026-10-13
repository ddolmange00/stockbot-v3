//! The sector index context (`composition/derive_sector.rs`, lead 46 2026-10-13, owner decision
//! 12): synthetic lanes on NYSE sessions before 2026-10-13 — the market basis `SPY` flat, three
//! sector indexes moving over the last session (`XLK` +10 %, `XLF` +5 %, `XLE` −5 %) and an
//! instrument +20 % — read as the two score rows and the recorded-only stamps, and every cause a
//! reading can carry instead of a value (never 0, never neutral).

use chrono::NaiveDate;
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, UsRuleCalendar};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_host::composition::derive_sector::{SectorContext, SectorInputs, sector_context};
use stock_host::composition::regime_basis::{LaneRead, SectorIndexPick};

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
        pick,
        own: &world.own,
        indexes: world
            .indexes
            .iter()
            .map(|(id, lane)| (id.as_str(), lane))
            .collect(),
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

fn code(
    reading: &Result<f64, stock_host::composition::score_inputs::Missing>,
) -> (&'static str, i64) {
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
