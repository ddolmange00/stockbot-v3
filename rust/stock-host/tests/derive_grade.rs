//! `composition::derive_grade`: the daily screen, the RS and sector
//! cross-sections behind the §3-3 grade of an S04 candidate, read from a
//! [`BarStore`] and the reference rows (`derive_reference.rs`) at a decision
//! instant — knowable completed daily bars and knowable snapshots only.

#[path = "support/kr_values.rs"]
mod kr_values;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use stock_analysis::price_basis::{self, BasisLineage, Ledger};
use stock_data::adjust::{Knowable, Ratio, RawAction};
use stock_data::calendar::{MarketCalendar, TradingDaySet};
use stock_data::quant::candidate_grade::Grade;
use stock_data::screen::rs_rating::RsMapMiss;
use stock_data::screen::trend_template::TrendTemplateGrade;
use stock_data::sector_rs::{SectorMemberReturn, SectorRsLookup, SectorRsParams};
use stock_domain::canonical::CorporateActionKind;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_host::composition::BarStore;
use stock_host::composition::derive_basis::PriceBasisBook;
use stock_host::composition::derive_grade::{GradeBook, KR_MIN_MARKET_CAP_KRW};
use stock_host::composition::derive_reference::{
    REFERENCE_ADMISSION_DELAY_NS, ReferenceBook, ReferenceFact, ReferenceSource, US_CAP_SOURCE,
    US_SECTOR_SOURCE,
};
use stock_host::composition::runner_facts::section_publication;
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::candidate_grade::{
    FactorReading, RsReading, SectorReading, ZoneReading, grade_candidate,
};
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_strategy::runner_facts::SectionBasis;
use stock_strategy::swing_ladder::StarterGrade;
use stock_stream::facts::NormalizedFact;

const NS: i64 = 1_000_000_000;
/// Raw KR tickers, as the deployment and the lake key them.
const LEADER: &str = "000001";
const MEMBERS: usize = 24;

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

fn close_of(day: NaiveDate) -> i64 {
    FixedOffset::east_opt(9 * 3600)
        .expect("KST")
        .from_local_datetime(&day.and_hms_opt(15, 30, 0).expect("15:30"))
        .single()
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("range")
}

fn calendar() -> Arc<dyn MarketCalendar + Send + Sync> {
    let (first, last) = (date("2025-01-02"), date("2026-03-31"));
    let mut open = BTreeSet::new();
    let mut day = first;
    while day <= last {
        if day.weekday().num_days_from_monday() < 5 {
            open.insert(day);
        }
        day = day.succ_opt().expect("next");
    }
    Arc::new(TradingDaySet::kr(open, (first, last), "grade-test-v1").expect("calendar"))
}

fn fact(instrument: &str, end_ns: i64, close: i64, volume: i64) -> NormalizedFact {
    let p = |raw: i64| Fixed::new(raw, 0).expect("price");
    NormalizedFact {
        provider: ProviderId::new("KIS_WS").expect("provider"),
        route: "kr-daily".into(),
        instrument: instrument.into(),
        market: MarketId::Kr,
        occurred_at_ns: end_ns,
        available_at_ns: end_ns,
        ingested_at_ns: end_ns + NS,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([
            ("open".into(), p(close)),
            ("high".into(), p(close + close / 100)),
            ("low".into(), p(close - close / 100)),
            ("close".into(), p(close)),
            ("volume".into(), Fixed::new(volume, 0).expect("count")),
        ]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

fn member(index: usize) -> String {
    format!("{index:06}")
}

/// Member `index`'s sector: four of six members each.
fn sector_of(index: usize) -> &'static str {
    ["Tech", "Bank", "Bio", "Auto"][index % 4]
}

/// Member `index`'s value-master market cap: from 5,000억, the last member
/// under the pool's 1,000억 floor.
fn cap_of(index: usize) -> f64 {
    if index == MEMBERS {
        KR_MIN_MARKET_CAP_KRW / 2.0
    } else {
        5e11 + index as f64 * 1e10
    }
}

/// Member `index`'s close of session `i` (`store`).
fn close_at(index: usize, i: i64) -> i64 {
    if member(index) == LEADER {
        10_000 + 60 * i - if i > 260 { 40 * (i - 260) } else { 0 }
    } else {
        10_000 + (index as i64 % 10 - 4) * 5 * i + (i % 3) * 7
    }
}

/// The local date of a KST instant.
fn kst_day(at_ns: i64) -> NaiveDate {
    chrono::DateTime::from_timestamp_nanos(at_ns)
        .with_timezone(&FixedOffset::east_opt(9 * 3600).expect("KST"))
        .date_naive()
}

/// The reference snapshots of session `day`, ingested `at` (knowable
/// [`REFERENCE_ADMISSION_DELAY_NS`] later): the KIS sector and value masters
/// and the KRX daily board (1 % above the value master) of every member, and
/// the NASDAQ screener of the same ids as US instruments.
fn references(day: NaiveDate, at: i64) -> ReferenceBook {
    let fact = |source, sector: Option<&str>, cap: Option<f64>| ReferenceFact {
        source,
        as_of: day,
        revision: 0,
        knowable_ns: at + REFERENCE_ADMISSION_DELAY_NS,
        sector: sector.map(Arc::from),
        sector_code: None,
        market_cap: cap,
        board: None,
    };
    let mut rows = Vec::new();
    for index in 1..=MEMBERS {
        let id = member(index);
        let (sector, cap) = (sector_of(index), cap_of(index));
        rows.push((
            MarketId::Kr,
            id.clone(),
            fact(ReferenceSource::KisSectorMaster, Some(sector), None),
        ));
        rows.push((
            MarketId::Kr,
            id.clone(),
            fact(ReferenceSource::KisValueMaster, None, Some(cap)),
        ));
        rows.push((
            MarketId::Kr,
            id.clone(),
            fact(ReferenceSource::KrxOpenapiDaily, None, Some(cap * 1.01)),
        ));
        // The US sector and cap sources (T4.12): one row when they are one source, else one each.
        if US_SECTOR_SOURCE == US_CAP_SOURCE {
            rows.push((
                MarketId::Us,
                id,
                fact(US_SECTOR_SOURCE, Some(sector), Some(cap)),
            ));
        } else {
            rows.push((
                MarketId::Us,
                id.clone(),
                fact(US_SECTOR_SOURCE, Some(sector), None),
            ));
            rows.push((MarketId::Us, id, fact(US_CAP_SOURCE, None, Some(cap))));
        }
    }
    ReferenceBook::from_rows(rows)
}

/// The sector map the legacy builds over `members` (id order): each one's
/// return over the 21 sessions to session 269, weighted by `cap`.
fn expected_sectors(members: &[usize], cap: impl Fn(usize) -> f64) -> SectorRsLookup {
    let rows: Vec<SectorMemberReturn> = members
        .iter()
        .map(|&index| SectorMemberReturn {
            symbol: member(index),
            sector: sector_of(index).into(),
            market_cap_krw: cap(index),
            return_pct: (close_at(index, 269) as f64 / close_at(index, 248) as f64 - 1.0) * 100.0,
        })
        .collect();
    SectorRsLookup::new(&rows, SectorRsParams::default())
}

/// `MEMBERS` instruments over 270 sessions: the leader climbs steadily with a
/// shallow late dip, the others drift from −20 to +25 won a session.
fn store() -> (BarStore, Vec<i64>) {
    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar())
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".into());
    let mut closes = Vec::new();
    let mut day = date("2025-01-02");
    while closes.len() < 270 {
        let end = close_of(day);
        if store
            .admit(&d1, &fact(LEADER, end, 10_000, 1), end + NS)
            .is_ok()
        {
            closes.push(end);
        }
        day = day.succ_opt().expect("next");
    }
    // Start over with the real series on the accepted sessions.
    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar())
        .expect("calendar");
    for index in 1..=MEMBERS {
        let id = member(index);
        for (i, end) in closes.iter().enumerate() {
            let i = i as i64;
            let close = close_at(index, i);
            let volume = 2_000_000 + 100 * index as i64 + if i == 269 { 3_000_000 } else { 0 };
            store
                .admit(&d1, &fact(&id, *end, close, volume), end + NS)
                .expect("admitted");
        }
    }
    (store, closes)
}

#[test]
fn the_leader_screens_rated_in_its_market_cross_section() {
    let (bars, closes) = store();
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let universe = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let now = closes[269] + 2 * NS + REFERENCE_ADMISSION_DELAY_NS;
    let mut book =
        GradeBook::default().with_references(references(kst_day(closes[269]), closes[269]));
    let screen = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, now)
        .expect("a knowable daily bar");
    assert_eq!(screen.close, (10_000 + 60 * 269 - 40 * 9) as f64);
    assert!(screen.screener_layer);
    assert_eq!(
        screen.trend_template.map(|t| t.grade),
        Some(TrendTemplateGrade::Pass)
    );
    let RsReading::Rated { rating, pool } = screen.rs else {
        panic!("rated: {:?}", screen.rs)
    };
    // The last member is under the 1,000억 market-cap floor: not in the pool.
    assert_eq!(pool, MEMBERS - 1);
    assert!(rating.is_leader && rating.rating == 99, "{rating:?}");
    assert_eq!(screen.context.market_cap, Some(cap_of(1)));
    assert_eq!(screen.reference.sector.as_deref(), Some(sector_of(1)));
    let low = member(MEMBERS);
    let screen_low = book
        .screen(&bars, &low, MarketId::Kr, &universe, None, now)
        .expect("screen");
    assert_eq!(screen_low.rs, RsReading::Unrated { pool: MEMBERS - 1 });
    // The scan bar: the as-of bar's volume against the 20 before it.
    let base = 2_000_000.0 + 100.0;
    assert_eq!(
        screen.scan.map(|s| s.rvol),
        Some((base + 3_000_000.0) / base)
    );
    // 270 sessions: the engine layer ran; the residual momentum needs ~401
    // sessions and no benchmark was named, so its map is open, not "unrated".
    let engines = screen.engines.as_ref().expect("engines");
    assert!(
        matches!(engines.support_zone, ZoneReading::Decided { .. }),
        "{engines:?}"
    );
    assert!(matches!(screen.residual, FactorReading::NoMap { .. }));

    // SEPA_STAGE2 (template PASS ∧ RS leader) with a strong playbook: A, and
    // a §5-2 source.
    let report = grade_candidate(&screen, Some(screen.close * 1.01), None);
    assert_eq!(report.grade, Grade::A, "{report:#?}");
    assert_eq!(report.starter_grade(), Some(StarterGrade::A));
    assert_eq!(report.source_eligible, Some(true));
    assert!(
        report
            .source_tags
            .contains(&"SCREENER_SEPA_STAGE2".to_owned())
    );

    // The same instant again is the cached answer.
    assert_eq!(
        book.screen(&bars, LEADER, MarketId::Kr, &universe, None, now),
        Some(screen)
    );
}

#[test]
fn a_bar_not_yet_knowable_is_not_read() {
    let (bars, closes) = store();
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let universe = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let mut book = GradeBook::default();
    // Before the last session's bar is available: the screen is as of the
    // session before it, and every member's latest knowable bar is that one.
    let before = closes[269] - NS;
    let screen = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, before)
        .expect("earlier bars");
    let last = bars
        .completed(LEADER, stock_domain::arrow_schema::Timeframe::D1)
        .map(|b| b.bar.ts_ns())
        .collect::<Vec<_>>();
    assert_eq!(screen.as_of_bar_ns, last[last.len() - 2]);
    // The members' latest bar is the unknowable one, so no member shares the
    // as-of session: no cross-section, never a fabricated rating.
    assert!(
        matches!(screen.rs, RsReading::NoMap { .. }),
        "{:?}",
        screen.rs
    );
    // Nothing knowable at all: no screen.
    assert_eq!(
        book.screen(&bars, LEADER, MarketId::Kr, &universe, None, closes[0] - NS),
        None
    );
}

#[test]
fn a_thin_market_has_no_map_and_us_has_the_same_layer() {
    let (bars, closes) = store();
    let few: Vec<String> = (1..=5).map(member).collect();
    let universe = || few.iter().map(String::as_str).collect::<Vec<_>>();
    let now = closes[269] + 2 * NS + REFERENCE_ADMISSION_DELAY_NS;
    let refs = || references(kst_day(closes[269]), closes[269]);
    let mut book = GradeBook::default().with_references(refs());
    let screen = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, now)
        .expect("screen");
    assert!(matches!(screen.rs, RsReading::NoMap { .. }));
    let report = grade_candidate(&screen, Some(screen.close), None);
    assert_ne!(report.grade, Grade::A);
    assert_eq!(
        report.starter_grade(),
        None,
        "the missing axes could lift it"
    );

    // US runs the same RS and screener layer (대표님 2026-09-26 "US 동일
    // 깊이"); its pool rule is the legacy US liquidity panel (close ≥ $1,
    // 20-session mean close × volume ≥ $10M), here every member.
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let all = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let us = GradeBook::default()
        .with_references(refs())
        .screen(&bars, LEADER, MarketId::Us, &all, None, now)
        .expect("screen");
    assert!(us.screener_layer);
    // The US sector map: every liquid member, its own 21-bar return, the
    // screener's sector and cap.
    let every: Vec<usize> = (1..=MEMBERS).collect();
    let expected = expected_sectors(&every, cap_of);
    let signal = expected.get_sector_rs(LEADER).expect("ranked");
    let SectorReading::Rated {
        rank,
        n_sectors,
        rs_pct,
        members,
        ..
    } = &us.sector
    else {
        panic!("rated: {:?}", us.sector)
    };
    assert_eq!(
        (*rank, *n_sectors, *rs_pct, *members),
        (signal.rank, signal.n_sectors, signal.rs_pct, MEMBERS)
    );
    let RsReading::Rated { rating, pool } = us.rs else {
        panic!("rated: {:?}", us.rs)
    };
    assert_eq!(pool, MEMBERS);
    assert!(rating.is_leader);
    // No KRX price limit: the limit-up tags are undecided, never absent.
    let engines = us.engines.as_ref().expect("engines");
    assert!(engines.undecided.iter().any(|t| t == "LIMIT_UP_FAR"));
    let report = grade_candidate(&us, Some(us.close * 1.01), None);
    assert!(
        report
            .source_tags
            .contains(&"SCREENER_SEPA_STAGE2".to_owned())
    );
}

/// The pool's 1,000억 floor and the sector map read snapshots knowable at the
/// decision: before the reference rows are knowable there is no pool and no
/// sector map — undecided, never a pool without the floor or a 0 score.
#[test]
fn the_pool_floor_and_the_sector_map_wait_for_a_knowable_snapshot() {
    let (bars, closes) = store();
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let universe = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let ingested = closes[269] + 10 * NS;
    let mut book = GradeBook::default().with_references(references(kst_day(closes[269]), ingested));

    let early = ingested + REFERENCE_ADMISSION_DELAY_NS - NS;
    let screen = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, early)
        .expect("screen");
    assert_eq!(
        screen.rs,
        RsReading::NoMap {
            miss: RsMapMiss::PoolInputMissing
        }
    );
    assert!(matches!(screen.dynamic, FactorReading::NoMap { .. }));
    assert!(matches!(screen.sector, SectorReading::NoMap { .. }));
    assert_eq!(screen.context.market_cap, None);
    assert_eq!(screen.reference.sector_as_of, None);
    let report = grade_candidate(&screen, Some(screen.close * 1.01), None);
    assert!(
        report
            .playbook
            .axes
            .iter()
            .any(|a| a.why.is_some_and(|w| w.contains("섹터"))),
        "{:?}",
        report.playbook.axes
    );

    // Knowable: the same session, the pool and the sector map built.
    let known = ingested + REFERENCE_ADMISSION_DELAY_NS;
    let screen = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, known)
        .expect("screen");
    assert!(
        matches!(screen.rs, RsReading::Rated { .. }),
        "{:?}",
        screen.rs
    );
    // KR: every classified member with both window ends, weighted by the KRX
    // daily cap of the as-of session (the value master's only without it).
    let every: Vec<usize> = (1..=MEMBERS).collect();
    let expected = expected_sectors(&every, |index| cap_of(index) * 1.01);
    let signal = expected.get_sector_rs(LEADER).expect("ranked");
    let SectorReading::Rated {
        sector,
        rank,
        n_sectors,
        rs_pct,
        pctile,
        is_leading,
        members,
        ..
    } = &screen.sector
    else {
        panic!("rated: {:?}", screen.sector)
    };
    assert_eq!(sector, sector_of(1));
    assert_eq!(
        (*rank, *n_sectors, *rs_pct, *is_leading, *members),
        (signal.rank, 4, signal.rs_pct, signal.is_leading, MEMBERS)
    );
    assert_eq!(*pctile, Some((4 - signal.rank) as f64 / 3.0 * 100.0));
}

// ── the price basis (DAT-13 consumer switch, `derive_basis.rs`) ─────────────

const SPLIT_MEMBER: usize = 7;
const SPLIT_SESSION: usize = 200;

/// [`store`]'s members, one of which split 2:1 at session [`SPLIT_SESSION`]:
/// its prints halve and its volume doubles from there on.
fn split_store() -> (BarStore, Vec<i64>) {
    let (_, closes) = store();
    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar())
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".into());
    for index in 1..=MEMBERS {
        let id = member(index);
        for (i, end) in closes.iter().enumerate() {
            let mut close = close_at(index, i as i64);
            let mut volume = 2_000_000 + 100 * index as i64 + if i == 269 { 3_000_000 } else { 0 };
            if index == SPLIT_MEMBER && i >= SPLIT_SESSION {
                close /= 2;
                volume *= 2;
            }
            store
                .admit(&d1, &fact(&id, *end, close, volume), end + NS)
                .expect("admitted");
        }
    }
    (store, closes)
}

/// The split, ex on the session that completed at `ex_close_ns`, as a
/// `corporate_actions` row of the member's canonical id, public and received
/// at `known_ns`; the book maps the member's ticker to that id and states every
/// one of its bars a raw print.
fn split_basis(bars: &BarStore, ex_close_ns: i64, known_ns: i64) -> PriceBasisBook {
    let ticker = member(SPLIT_MEMBER);
    let dates: Vec<i32> = bars
        .completed(&ticker, stock_domain::arrow_schema::Timeframe::D1)
        .map(|b| price_basis::bar_date(MarketId::Kr, b.bar.ts_ns()))
        .collect();
    let row = RawAction {
        action_row_id: "dart:split:7:r0".into(),
        action_id: "dart:split:7".into(),
        instrument_id: "KR-000000007".into(),
        kind: CorporateActionKind::Split,
        ex_date: Some(price_basis::bar_date(MarketId::Kr, ex_close_ns)),
        record_date: None,
        ratio: Some(Ratio::new(2, 1).expect("ratio")),
        cash: None,
        knowable: Knowable::At(known_ns),
        ingested_at_ns: known_ns,
        source_id: "dart_ds005".into(),
        source_revision: "dart_ds005:fixture".into(),
        revision: 0,
        supersedes: None,
        quality: Quality::Healthy,
    };
    let ledger = Ledger::from_parts(
        vec![row],
        vec![(ticker.clone(), "KR-000000007".into(), 0, None)],
    );
    let sources = HashMap::from([(
        ticker,
        dates
            .iter()
            .map(|d| (*d, "krx_openapi".to_string()))
            .collect::<BTreeMap<_, _>>(),
    )]);
    PriceBasisBook::from_parts(MarketId::Kr, ledger, BasisLineage::of([]), sources)
}

/// A split cuts the member's history while no factor is knowable (its RS is
/// undecided, its engines see only the stretch after the split); with a
/// knowable factor its lane is one back-adjusted series — rated, the engines
/// on the whole history — and a decision before the factor was knowable reads
/// the cut series again (PIT).
#[test]
fn a_split_with_a_knowable_factor_is_one_series() {
    let (bars, closes) = split_store();
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let universe = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let now = closes[269] + 2 * NS + REFERENCE_ADMISSION_DELAY_NS;
    let refs = || references(kst_day(closes[269]), closes[269]);
    let split = member(SPLIT_MEMBER);

    // No ledger: the MEA-16 cut.
    let mut plain = GradeBook::default().with_references(refs());
    let cut = plain
        .screen(&bars, &split, MarketId::Kr, &universe, None, now)
        .expect("screen");
    assert!(
        matches!(cut.rs, RsReading::Undecided { .. }),
        "{:?}",
        cut.rs
    );
    assert!(cut.engines.is_none(), "only the stretch after the split");

    // The factor is knowable: one series.
    let known = closes[150];
    let mut based = GradeBook::default()
        .with_references(refs())
        .with_price_basis(split_basis(&bars, closes[SPLIT_SESSION], known));
    let joined = based
        .screen(&bars, &split, MarketId::Kr, &universe, None, now)
        .expect("screen");
    assert!(
        matches!(joined.rs, RsReading::Rated { .. }),
        "{:?}",
        joined.rs
    );
    assert!(joined.engines.is_some(), "the whole adjusted lane");
    // The as-of close is the print itself (the view is on the last bar's basis).
    assert_eq!(joined.close, cut.close);
    // An unsplit member reads the same either way.
    let leader_plain = plain
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, now)
        .expect("screen");
    let leader_based = based
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, now)
        .expect("screen");
    assert_eq!(leader_plain.trend_template, leader_based.trend_template);
    assert_eq!(leader_plain.engines, leader_based.engines);

    // PIT: a book whose row was received after the decision reads the cut.
    let mut late = GradeBook::default()
        .with_references(refs())
        .with_price_basis(split_basis(&bars, closes[SPLIT_SESSION], now + NS));
    let early = late
        .screen(&bars, &split, MarketId::Kr, &universe, None, now)
        .expect("screen");
    assert_eq!(early, cut);
}

/// An empty basis book is no book: every screen is the one without it.
#[test]
fn an_empty_price_basis_reads_the_stored_lanes() {
    let (bars, closes) = split_store();
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let universe = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let now = closes[269] + 2 * NS + REFERENCE_ADMISSION_DELAY_NS;
    let refs = || references(kst_day(closes[269]), closes[269]);
    let empty = PriceBasisBook::from_parts(
        MarketId::Kr,
        Ledger::default(),
        BasisLineage::default(),
        HashMap::new(),
    );
    for index in 1..=MEMBERS {
        let id = member(index);
        let plain = GradeBook::default().with_references(refs()).screen(
            &bars,
            &id,
            MarketId::Kr,
            &universe,
            None,
            now,
        );
        let based = GradeBook::default()
            .with_references(refs())
            .with_price_basis(empty.clone())
            .screen(&bars, &id, MarketId::Kr, &universe, None, now);
        assert_eq!(plain, based, "{id}");
    }
}

// ── the section the runner publishes (GradeBook::sector_snapshot) ───────────

/// A benchmark lane beside the members, on the same sessions (no member of
/// the universe).
const BENCHMARK: &str = "KRX:BENCH";

fn store_with_benchmark() -> (BarStore, Vec<i64>) {
    let (mut bars, closes) = store();
    let d1 = CapabilityId("OHLCV.D1".into());
    for (i, end) in closes.iter().enumerate() {
        bars.admit(
            &d1,
            &fact(BENCHMARK, *end, 2_000 + i as i64, 9_000_000),
            end + NS,
        )
        .expect("admitted");
    }
    (bars, closes)
}

/// With a benchmark, the published section is the one a grade of the
/// benchmark's session reads at the instant (the lead's condition on the
/// display facts, primary path): the same session, the grade's own
/// computation instant, every member's sector reading the same from the
/// published row as from its grade — and an unchanged book read again later
/// keeps the computation instant.
#[test]
fn the_published_section_is_the_one_the_grade_reads_at_the_benchmark_session() {
    let (bars, closes) = store_with_benchmark();
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let universe = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let now = closes[269] + 2 * NS + REFERENCE_ADMISSION_DELAY_NS;
    let mut book =
        GradeBook::default().with_references(references(kst_day(closes[269]), closes[269]));
    let screen = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, Some(BENCHMARK), now)
        .expect("a knowable daily bar");
    let snapshot = book
        .sector_snapshot(&bars, MarketId::Kr, &universe, Some(BENCHMARK), now + NS)
        .expect("the benchmark names the session");
    assert_eq!(snapshot.basis, SectionBasis::BenchmarkSession);
    // A daily bar's timestamp labels its session (its UTC date, as the grade
    // reads it): the benchmark's last session.
    assert_eq!(
        chrono::DateTime::from_timestamp_nanos(snapshot.as_of_ns).date_naive(),
        kst_day(closes[269]),
        "the benchmark's last session"
    );
    assert_eq!(
        snapshot.as_of_ns, screen.as_of_bar_ns,
        "the grade's session"
    );
    assert_eq!(
        snapshot.computed_at_ns, now,
        "the grade's computation, not the read"
    );
    assert_eq!((snapshot.universe, snapshot.with_bar), (MEMBERS, MEMBERS));
    let publication = section_publication(MarketId::Kr, &snapshot, now + NS);
    publication.doc.validate().expect("the section validates");
    assert_eq!(publication.doc.basis, SectionBasis::BenchmarkSession);
    for index in 1..=MEMBERS {
        let id = member(index);
        let theirs = book
            .screen(&bars, &id, MarketId::Kr, &universe, Some(BENCHMARK), now)
            .expect("screen")
            .sector;
        let SectorReading::Rated { sector, .. } = &theirs else {
            panic!("{id}: {theirs:?}");
        };
        assert_eq!(
            publication.doc.reading(sector).as_ref(),
            Some(&theirs),
            "{id}: the published row reads as its grade's"
        );
    }
    let again = book
        .sector_snapshot(
            &bars,
            MarketId::Kr,
            &universe,
            Some(BENCHMARK),
            now + 60 * NS,
        )
        .expect("the same section");
    assert_eq!(again.computed_at_ns, now, "held, not recomputed");
}

/// Without a benchmark the published section is the latest the book holds —
/// what the grade last read, its own session and computation instant
/// (`GRADE_LAST_HELD`); with nothing held, there is none.
#[test]
fn without_a_benchmark_the_published_section_is_the_one_the_grade_last_read() {
    let (bars, closes) = store();
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let universe = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let now = closes[269] + 2 * NS + REFERENCE_ADMISSION_DELAY_NS;
    let mut book =
        GradeBook::default().with_references(references(kst_day(closes[269]), closes[269]));
    assert!(
        book.sector_snapshot(&bars, MarketId::Kr, &universe, None, now)
            .is_none(),
        "no benchmark and nothing held: no section"
    );
    let screen = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, now)
        .expect("a knowable daily bar");
    let later = now + 3_600 * NS;
    let snapshot = book
        .sector_snapshot(&bars, MarketId::Kr, &universe, None, later)
        .expect("the held section");
    assert_eq!(snapshot.basis, SectionBasis::GradeLastHeld);
    assert_eq!(snapshot.as_of_ns, screen.as_of_bar_ns, "its own session");
    assert_eq!(snapshot.computed_at_ns, now, "its own computation");
    let publication = section_publication(MarketId::Kr, &snapshot, later);
    publication.doc.validate().expect("the section validates");
    let SectorReading::Rated { sector, .. } = &screen.sector else {
        panic!("rated: {:?}", screen.sector);
    };
    assert_eq!(
        publication.doc.reading(sector).as_ref(),
        Some(&screen.sector)
    );
    assert!(
        book.sector_snapshot(&bars, MarketId::Us, &universe, None, later)
            .is_none(),
        "a market the book holds nothing for"
    );
}

// ── the official values observed beside the bars (KR `daily_values`) ─────────

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-derive-grade-{}-{}",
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

/// A KR as-of bar without its own traded value is valued with the official
/// one observed beside it once knowable (`daily_values.rs`) — the screeners'
/// turnover context and the RS pool's 50억 floor alike — and with
/// `close × volume` (`resolve_turnover_krw`'s proxy) before; the cached screen
/// and cross-section move when the value becomes knowable.
#[test]
fn a_kr_bar_without_its_traded_value_is_valued_with_the_official_one_beside_it() {
    let (bars, closes) = store();
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let universe = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let now = closes[269] + 2 * NS + REFERENCE_ADMISSION_DELAY_NS;
    let knowable = now + NS;
    let session = kst_day(closes[269]);
    let thin = member(5);
    let dir = Temp::new();
    let lake = dir.0.join("canonical");
    kr_values::commit(
        &lake,
        &[
            (LEADER, session, 9_000_000_000, knowable, 0),
            // Under the pool's 50억: out of the pool once knowable.
            (&thin, session, 1_000_000_000, knowable, 0),
        ],
        0,
    );
    let mut book = GradeBook::default()
        .with_references(references(session, closes[269]))
        .with_daily_values(kr_values::book(&lake));
    let pool = |screen: &stock_strategy::candidate_grade::ScreenFacts| match screen.rs {
        RsReading::Rated { pool, .. } | RsReading::Unrated { pool } => pool,
        ref other => panic!("a pool: {other:?}"),
    };

    let before = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, now)
        .expect("screen");
    let proxy = close_at(1, 269) as f64 * (2_000_000.0 + 100.0 + 3_000_000.0);
    assert_eq!(before.context.turnover, Some(proxy));
    assert_eq!(pool(&before), MEMBERS - 1);

    let after = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, knowable)
        .expect("screen");
    assert_eq!(after.context.turnover, Some(9e9));
    assert_eq!(pool(&after), MEMBERS - 2);
    let thin_screen = book
        .screen(&bars, &thin, MarketId::Kr, &universe, None, knowable)
        .expect("screen");
    assert_eq!(thin_screen.context.turnover, Some(1e9));
    assert_eq!(thin_screen.rs, RsReading::Unrated { pool: MEMBERS - 2 });

    // US reads no KR value: `close × volume`, as before.
    let us = GradeBook::default()
        .with_references(references(session, closes[269]))
        .with_daily_values(kr_values::book(&lake))
        .screen(&bars, LEADER, MarketId::Us, &universe, None, knowable)
        .expect("screen");
    assert_eq!(us.context.turnover, Some(proxy));
}
