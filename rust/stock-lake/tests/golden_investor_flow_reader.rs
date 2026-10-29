//! Golden: the point-in-time reader of `investor_flows.v1`
//! (`stock_lake::investor_flows`, `plan/DAT.md` DAT-29 ②).
//!
//! A ticker without a row of a session is `NoTrade` only where an acquisition
//! covers the session (≥ 100 tickers with a row of it from that acquisition,
//! knowable at the cutoff) and tracked the ticker in the session's month (a
//! row of it from that acquisition in the partition); else `Unknown`, never 0
//! — a code no collector asked is not a stock that did not trade. `Live` reads
//! every row from `ingested + 15 min`; `Research` places a `BACKFILL` row at
//! its session's settlement and says so. Of a session's revisions the highest
//! knowable is read.

mod common;

use chrono::NaiveDate;
use common::TempRoot;
use stock_domain::canonical::{
    FlowGroup, INVESTOR_FLOW_GROUPS, InvestorFlowRow, investor_flow_id, investor_flows_batch,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::investor_flows::{
    FlowCache, FlowCell, FlowReadMode, INVESTOR_FLOW_ADMISSION_DELAY_NS,
    INVESTOR_FLOW_SETTLEMENT_NS, read_recent, read_window,
};
use stock_lake::schema;

const PARTITION: &str = "market=KR/period=2026-09";
/// 2026-09-14 / 15 as days since the epoch.
const S1: i32 = 20_710;
const S2: i32 = 20_711;
/// 15:30 KST of S1 and S2.
const CLOSE1: i64 = 1_789_367_400_000_000_000;
const CLOSE2: i64 = CLOSE1 + 86_400_000_000_000;
/// The backfill import, weeks later.
const IMPORTED: i64 = CLOSE1 + 20 * 86_400_000_000_000;
const MILLION: i64 = 1_000_000;
const DAY: i64 = 86_400_000_000_000;
/// The month after `PARTITION`, its first session (2026-10-01) and that session's 15:30 KST.
const OCTOBER: &str = "market=KR/period=2026-10";
const O1: i32 = S1 + 17;
const CLOSE_O1: i64 = CLOSE1 + 17 * DAY;

fn day(days: i32) -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).unwrap() + chrono::Days::new(days as u64)
}

fn groups(foreign_sell: i64) -> [FlowGroup; 15] {
    let mut g = [FlowGroup::default(); 15];
    g[0] = FlowGroup {
        buy_qty: Some(10_000),
        sell_qty: Some(foreign_sell),
        buy_value: Some(52 * MILLION),
        sell_value: Some(31 * MILLION),
        net_value: Some(21 * MILLION),
    };
    g
}

struct Spec {
    ticker: String,
    session: i32,
    close: i64,
    acquisition: &'static str,
    ingested: i64,
    revision: u32,
    foreign_sell: i64,
}

fn commit(root: &std::path::Path, specs: &[Spec]) {
    commit_to(root, PARTITION, 0, specs);
}

/// Commits `specs` as the generation after `expected_prev` of `partition`.
fn commit_to(root: &std::path::Path, partition: &str, expected_prev: u64, specs: &[Spec]) {
    let ids: Vec<String> = specs
        .iter()
        .map(|s| {
            let iso = day(s.session).format("%Y-%m-%d").to_string();
            investor_flow_id("kis", "KR", &s.ticker, &iso, s.revision)
        })
        .collect();
    let rows: Vec<InvestorFlowRow<'_>> = specs
        .iter()
        .zip(&ids)
        .map(|(s, id)| InvestorFlowRow {
            flow_id: id,
            market: "KR",
            instrument_id: &s.ticker,
            id_scheme: "TICKER",
            permanent_id: None,
            session_date: s.session,
            source_id: "kis",
            source_request: "FHPTJ04160001",
            source_value_unit: "KRW_MILLION",
            acquisition: s.acquisition,
            source_revision: "kis:FHPTJ04160001:fixture",
            groups: groups(s.foreign_sell),
            occurred_at_ns: s.close,
            available_at_ns: s.ingested,
            ingested_at_ns: s.ingested,
            quality: "HEALTHY",
            revision: s.revision,
            supersedes: None,
        })
        .collect();
    // A revision > 0 names its predecessor.
    let rows: Vec<InvestorFlowRow<'_>> = rows
        .iter()
        .map(|r| {
            let mut r = r.clone();
            if r.revision > 0 {
                let prev = ids
                    .iter()
                    .find(|id| {
                        id.starts_with(&format!("kis:KR:{}:", r.instrument_id))
                            && id.ends_with(&format!(":{}", r.revision - 1))
                    })
                    .unwrap();
                r.supersedes = Some(prev);
            }
            r
        })
        .collect();
    let batch = investor_flows_batch(&rows).expect("valid rows");
    commit_partition(&CommitRequest {
        root,
        dataset: "investor_flows",
        partition,
        batches: &[batch],
        schema_version: schema::INVESTOR_FLOWS_V1,
        key_columns: &["flow_id"],
        expected_prev,
        writer_id: "golden",
        source_revisions: &[],
        heartbeat_rows: None,
    })
    .expect("commit");
}

fn spec(ticker: &str, session: i32, acquisition: &'static str, ingested: i64) -> Spec {
    Spec {
        ticker: ticker.to_owned(),
        session,
        close: if session == S1 { CLOSE1 } else { CLOSE2 },
        acquisition,
        ingested,
        revision: 0,
        foreign_sell: 6_000,
    }
}

/// 120 tickers with a DAILY row of S1 (covered), none of S2; `000777` has a
/// DAILY row of S2 only (tracked in the month, did not trade on S1); `000999`
/// was never written; `005930` was restated (revision 1, ingested later).
fn lake() -> TempRoot {
    let root = TempRoot::new("investor-flow-reader");
    commit(root.path(), &lake_specs());
    root
}

/// The rows of [`lake`].
fn lake_specs() -> Vec<Spec> {
    let daily_in = CLOSE1 + 190 * 60 * 1_000_000_000;
    let mut specs: Vec<Spec> = (1..=120)
        .map(|i| spec(&format!("{i:06}"), S1, "DAILY", daily_in))
        .collect();
    specs.push(spec("005930", S1, "DAILY", daily_in));
    specs.push(Spec {
        revision: 1,
        foreign_sell: 6_100,
        ..spec("005930", S1, "DAILY", daily_in + 86_400_000_000_000)
    });
    specs.push(spec("777777", S2, "BACKFILL", IMPORTED));
    specs.push(spec(
        "000777",
        S2,
        "DAILY",
        CLOSE2 + 190 * 60 * 1_000_000_000,
    ));
    specs
}

#[test]
fn a_covered_session_turns_a_missing_row_into_no_trade_an_uncovered_one_into_unknown() {
    let root = lake();
    let cutoff = CLOSE1 + 3 * 86_400_000_000_000;
    let w = read_window(
        root.path(),
        Some(&["000001", "000777", "000999"]),
        &[day(S1), day(S2)],
        cutoff,
        FlowReadMode::Live,
    )
    .expect("read");
    assert_eq!(w.covered, vec![true, false]);
    assert_eq!(w.complete_through(), Some(day(S1)));
    assert!(matches!(w.cells["000001"][0], FlowCell::Flow(_)));
    assert_eq!(
        w.cells["000777"][0],
        FlowCell::NoTrade,
        "covered, tracked in the month, no row: no trade"
    );
    assert_eq!(
        w.cells["000999"][0],
        FlowCell::Unknown,
        "covered but never written: nobody asked, not a 0"
    );
    assert_eq!(
        w.cells["000001"][1],
        FlowCell::Unknown,
        "not covered: unknown, never 0"
    );
    assert_eq!(w.partitions.len(), 1);
}

#[test]
fn the_highest_revision_knowable_at_the_cutoff_is_read() {
    let root = lake();
    let before = CLOSE1 + 190 * 60 * 1_000_000_000 + INVESTOR_FLOW_ADMISSION_DELAY_NS;
    let sell = |cutoff: i64| match &read_window(
        root.path(),
        Some(&["005930"]),
        &[day(S1)],
        cutoff,
        FlowReadMode::Live,
    )
    .expect("read")
    .cells["005930"][0]
    {
        FlowCell::Flow(f) => (f.revision, f.groups[0].sell_qty),
        other => panic!("{other:?}"),
    };
    assert_eq!(sell(before), (0, Some(6_000)));
    assert_eq!(sell(before + 2 * 86_400_000_000_000), (1, Some(6_100)));
    // One nanosecond before the grace ends nothing of S1 is knowable.
    let w = read_window(
        root.path(),
        Some(&["005930"]),
        &[day(S1)],
        before - 1,
        FlowReadMode::Live,
    )
    .expect("read");
    assert_eq!(w.cells["005930"][0], FlowCell::Unknown);
    assert_eq!(INVESTOR_FLOW_GROUPS[0], "foreign");
}

#[test]
fn research_places_a_backfill_row_at_settlement_and_says_so() {
    let root = lake();
    let at_settle = CLOSE2 + INVESTOR_FLOW_SETTLEMENT_NS;
    let live = read_window(
        root.path(),
        Some(&["777777"]),
        &[day(S2)],
        at_settle,
        FlowReadMode::Live,
    )
    .expect("read");
    assert_eq!(
        live.cells["777777"][0],
        FlowCell::Unknown,
        "live: imported weeks later"
    );
    assert!(!live.backfill_placed);
    let research = read_window(
        root.path(),
        Some(&["777777"]),
        &[day(S2)],
        at_settle,
        FlowReadMode::Research,
    )
    .expect("read");
    match &research.cells["777777"][0] {
        FlowCell::Flow(f) => assert!(f.backfill_placed && f.acquisition == "BACKFILL"),
        other => panic!("{other:?}"),
    }
    assert!(research.backfill_placed);
}

#[test]
fn a_session_covered_by_one_acquisition_is_no_trade_only_for_the_tickers_it_tracked() {
    // S1 is written by the commons backfill only; the daily job wrote S2 for a
    // preferred (`005935`) the backfill never asked and for `000555`, a common
    // of the backfill's list with no row of S1 (it did not trade).
    let root = TempRoot::new("investor-flow-reader-acquisitions");
    let mut specs: Vec<Spec> = (1..=120)
        .map(|i| spec(&format!("{i:06}"), S1, "BACKFILL", IMPORTED))
        .collect();
    specs.push(spec("000555", S2, "BACKFILL", IMPORTED));
    specs.push(spec(
        "005935",
        S2,
        "DAILY",
        CLOSE2 + 190 * 60 * 1_000_000_000,
    ));
    commit(root.path(), &specs);
    let w = read_window(
        root.path(),
        Some(&["000555", "005935"]),
        &[day(S1), day(S2)],
        IMPORTED + INVESTOR_FLOW_ADMISSION_DELAY_NS,
        FlowReadMode::Live,
    )
    .expect("read");
    assert_eq!(w.covered, vec![true, false]);
    assert_eq!(
        w.cells["000555"][0],
        FlowCell::NoTrade,
        "the backfill tracked it"
    );
    assert_eq!(
        w.cells["005935"][0],
        FlowCell::Unknown,
        "covered by the backfill, which never asked a preferred: unknown"
    );
    assert!(matches!(w.cells["005935"][1], FlowCell::Flow(_)));
    // Every ticker (None): the same cells.
    let all = read_window(
        root.path(),
        None,
        &[day(S1), day(S2)],
        IMPORTED + INVESTOR_FLOW_ADMISSION_DELAY_NS,
        FlowReadMode::Live,
    )
    .expect("read");
    assert_eq!(all.cells["005935"], w.cells["005935"]);
    assert_eq!(all.cells["000555"], w.cells["000555"]);
    assert_eq!(all.cells.len(), 122);
}

#[test]
fn the_newest_covered_sessions_come_from_the_partitions_on_disk() {
    let root = lake();
    let cutoff = CLOSE1 + 3 * 86_400_000_000_000;
    // S1 is covered, S2 is not (two rows): one session, the ticker's cell kept.
    let w = read_recent(root.path(), "000777", 30, cutoff, FlowReadMode::Live).expect("read");
    assert_eq!(w.sessions, vec![day(S1)]);
    assert_eq!(w.covered, vec![true]);
    assert_eq!(w.cells["000777"], vec![FlowCell::NoTrade]);
    assert_eq!(w.complete_through(), Some(day(S1)));
    // A cutoff before the partition's month reads nothing; so does a lake without the dataset.
    let before = read_recent(
        root.path(),
        "000777",
        30,
        CLOSE1 - 40 * 86_400_000_000_000,
        FlowReadMode::Live,
    )
    .expect("read");
    assert!(before.sessions.is_empty() && before.cells["000777"].is_empty());
    let bare = TempRoot::new("investor-flow-reader-bare");
    let none = read_recent(bare.path(), "000777", 30, cutoff, FlowReadMode::Live).expect("read");
    assert!(none.sessions.is_empty() && none.complete_through().is_none());
}

/// [`lake`] and an October: the 120 tickers and `005930` with a DAILY row of its first session.
fn two_months() -> TempRoot {
    let root = lake();
    let ingested = CLOSE_O1 + 190 * 60 * 1_000_000_000;
    let specs: Vec<Spec> = (1..=120)
        .map(|i| format!("{i:06}"))
        .chain(["005930".to_owned()])
        .map(|ticker| Spec {
            close: CLOSE_O1,
            ..spec(&ticker, O1, "DAILY", ingested)
        })
        .collect();
    commit_to(root.path(), OCTOBER, 0, &specs);
    root
}

/// The desk's cache answers every window as the scan does — before anything is knowable, between
/// two revisions, with the backfill, after everything; a ticker with rows, one that did not trade,
/// one never written — and reads each month generation once; a month whose `CURRENT` moves is
/// read once more and its new row is there.
#[test]
fn the_cache_answers_as_the_scan_and_reads_each_month_generation_once() {
    let root = two_months();
    let cache = FlowCache::new(6);
    let tickers = ["000001", "000777", "000888", "000999", "005930", "777777"];
    let admitted = CLOSE1 + 190 * 60 * 1_000_000_000 + INVESTOR_FLOW_ADMISSION_DELAY_NS;
    let cutoffs = [
        CLOSE1 - 40 * DAY,
        admitted - 1,
        admitted,
        admitted + 2 * DAY,
        IMPORTED + INVESTOR_FLOW_ADMISSION_DELAY_NS,
        CLOSE1 + 60 * DAY,
    ];
    let sessions = [day(S1), day(S2), day(O1)];
    let same_as_the_scan = || {
        for cutoff in cutoffs {
            for ticker in tickers {
                assert_eq!(
                    cache.recent(root.path(), ticker, 30, cutoff),
                    read_recent(root.path(), ticker, 30, cutoff, FlowReadMode::Live),
                    "{ticker} at {cutoff}"
                );
            }
            assert_eq!(
                cache.window(root.path(), &tickers, &sessions, cutoff),
                read_window(
                    root.path(),
                    Some(&tickers),
                    &sessions,
                    cutoff,
                    FlowReadMode::Live
                ),
                "the window at {cutoff}"
            );
        }
    };
    same_as_the_scan();
    assert_eq!(cache.partition_reads(), 2, "each month read once");
    same_as_the_scan();
    assert_eq!(
        cache.partition_reads(),
        2,
        "nothing read again while the generations stand"
    );
    // September's second generation adds `000888`.
    let daily_in = CLOSE1 + 190 * 60 * 1_000_000_000;
    let mut specs = lake_specs();
    specs.push(spec("000888", S1, "DAILY", daily_in));
    commit_to(root.path(), PARTITION, 1, &specs);
    same_as_the_scan();
    assert_eq!(
        cache.partition_reads(),
        3,
        "only the month whose CURRENT moved"
    );
    let after = cache
        .recent(root.path(), "000888", 30, CLOSE1 + 60 * DAY)
        .expect("read");
    assert!(matches!(after.cells["000888"][0], FlowCell::Flow(_)));
    assert!(after.partitions.contains(&(PARTITION.to_owned(), 2)));
}

/// Readers asking a cold cache together wait for one read of each month generation.
#[test]
fn concurrent_first_readers_read_a_month_generation_once() {
    let root = two_months();
    let cache = FlowCache::new(6);
    let start = std::sync::Barrier::new(8);
    let cutoff = CLOSE1 + 60 * DAY;
    let (start, cache, lake) = (&start, &cache, root.path());
    let windows: Vec<_> = std::thread::scope(|s| {
        let readers: Vec<_> = (0..8)
            .map(|_| {
                s.spawn(move || {
                    start.wait();
                    cache.recent(lake, "005930", 30, cutoff)
                })
            })
            .collect();
        readers
            .into_iter()
            .map(|r| r.join().expect("reader"))
            .collect()
    });
    assert_eq!(cache.partition_reads(), 2, "two months, each read once");
    let scan = read_recent(root.path(), "005930", 30, cutoff, FlowReadMode::Live);
    assert!(scan.is_ok());
    assert!(windows.iter().all(|w| *w == scan));
}
