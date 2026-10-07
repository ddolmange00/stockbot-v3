//! `symbols us-history` derivation rules (DAT-30 P3) on small fixtures.
//!
//! Snapshots are the first of each month 2024-01..2024-06; the bootstrap
//! opens its windows at 2024-06-15 (one instant, like 10-02 for the real ledger).

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_domain::market::MarketId;
use stock_migrate::us_history::{DelistedRow, Input, Observation, TickerChange, derive};
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{ResolveQuery, Resolver};
use stock_symbol::venue::{SecurityScheme, Venue};

const NS: i64 = 1_000_000_000;

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

/// 00:00 New York on `s` (EST/EDT handled by the fixture's dates: Jan–Mar EST, Apr–Jun EDT).
fn et(s: &str) -> i64 {
    let date = d(s);
    let offset = if date.format("%m").to_string().as_str() < "03" || s < "2024-03-10" {
        5
    } else {
        4
    };
    date.and_hms_opt(offset, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
}

fn snaps() -> Vec<NaiveDate> {
    [
        "2024-01-01",
        "2024-02-01",
        "2024-03-01",
        "2024-04-01",
        "2024-05-01",
        "2024-06-01",
    ]
    .iter()
    .map(|s| d(s))
    .collect()
}

fn obs(as_of: &str, ticker: &str, exchange: &str, figi: Option<&str>, cik: &str) -> Observation {
    Observation {
        as_of: d(as_of),
        ticker: ticker.into(),
        exchange: exchange.into(),
        kind: Some("CS".into()),
        cik: Some(cik.into()),
        composite: figi.map(|f| format!("C{f}")),
        share_class: figi.map(|f| format!("S{f}")),
    }
}

fn months(
    ticker: &str,
    exchange: &str,
    figi: Option<&str>,
    cik: &str,
    from: usize,
    to: usize,
) -> Vec<Observation> {
    snaps()[from..=to]
        .iter()
        .map(|s| obs(&s.to_string(), ticker, exchange, figi, cik))
        .collect()
}

/// The bootstrap: one open LISTED window per ticker at 2024-06-15.
fn bootstrap(tickers: &[(&str, Venue)]) -> SymbolMaster {
    let at = et("2024-06-15");
    let events = tickers
        .iter()
        .enumerate()
        .map(|(n, (ticker, venue))| {
            ListingEvent::new(NewListingEvent {
                event_id: format!("bootstrap:{ticker}"),
                revision: 0,
                kind: EventKind::Listed,
                instrument: stock_symbol::id::CanonicalId::parse(format!("US-{n:09}")).unwrap(),
                provider_id: "kis".into(),
                alias: Alias::Venue {
                    venue: *venue,
                    provider_symbol: (*ticker).into(),
                },
                valid_from_ns: at,
                valid_to_ns: None,
                source_id: "universe-bootstrap".into(),
                source_revision: "fixture".into(),
                occurred_at_ns: at,
                available_at_ns: at,
                ingested_at_ns: at,
                supersedes: None,
            })
            .unwrap()
        })
        .collect();
    SymbolMaster::replay(events).unwrap()
}

fn input(observations: Vec<Observation>) -> Input {
    Input {
        snapshots: snaps(),
        observations,
        ingested_at_ns: et("2024-06-20"),
        source_revision: "massive:us_identity@fixture".into(),
        ..Input::default()
    }
}

fn rebuilt(master: &SymbolMaster, events: &[ListingEvent]) -> SymbolMaster {
    let mut all = master.events().to_vec();
    all.extend(events.iter().cloned());
    SymbolMaster::replay(all).unwrap()
}

fn who(m: &SymbolMaster, ticker: &str, at: i64) -> Option<String> {
    m.resolve(&ResolveQuery::any_venue("kis", ticker, at))
        .instrument()
        .map(|i| i.as_str().to_string())
}

#[test]
fn a_rename_with_its_event_attaches_both_tickers_to_the_bootstrapped_id() {
    let master = bootstrap(&[("XYZ", Venue::Nys)]);
    let mut i = input(
        [
            months("SQ", "XNYS", Some("BLK"), "1", 0, 2),
            months("XYZ", "XNYS", Some("BLK"), "1", 3, 5),
        ]
        .concat(),
    );
    i.changes = vec![
        TickerChange {
            composite: "CBLK".into(),
            date: d("2024-03-21"),
            ticker: "XYZ".into(),
        },
        TickerChange {
            composite: "CBLK".into(),
            date: d("2015-11-18"),
            ticker: "SQ".into(),
        },
    ];
    let out = derive(&i, &master).unwrap();
    let m = rebuilt(&master, &out.events);
    let id = Some("US-000000000".to_string());
    assert_eq!(
        who(&m, "SQ", et("2015-11-18")),
        id,
        "exact listing date from the event"
    );
    assert_eq!(who(&m, "SQ", et("2024-03-21") - 1), id);
    assert_eq!(
        who(&m, "SQ", et("2024-03-21")),
        None,
        "renamed away on the event date"
    );
    assert_eq!(who(&m, "XYZ", et("2024-03-21")), id);
    assert_eq!(
        who(&m, "XYZ", et("2024-06-15")),
        id,
        "the bootstrap window continues"
    );
    assert_eq!(out.report.counts["minted"], 0);
    // The FIGI and the CIK are attached to the same id, open (it is current).
    let figi = m.security_instruments(
        "openfigi",
        SecurityScheme::FigiShareClass,
        "SBLK",
        et("2024-06-20"),
    );
    assert_eq!(figi.len(), 1);
    assert_eq!(out.report.counts["start_exact"], 2);
    // Committed rows unchanged: the bootstrap event is still the one window from 06-15.
    assert!(out.events.iter().all(|e| e.event_id() != "bootstrap:XYZ"));
}

#[test]
fn a_rename_without_an_event_leaves_an_unknown_gap() {
    let master = bootstrap(&[("XYZ", Venue::Nys)]);
    let i = input(
        [
            months("SQ", "XNYS", Some("BLK"), "1", 0, 2),
            months("XYZ", "XNYS", Some("BLK"), "1", 3, 5),
        ]
        .concat(),
    );
    let m = rebuilt(&master, &derive(&i, &master).unwrap().events);
    assert_eq!(
        who(&m, "SQ", et("2024-03-01") + NS),
        Some("US-000000000".into())
    );
    assert_eq!(
        who(&m, "SQ", et("2024-03-20")),
        None,
        "after the last snapshot day: unknown"
    );
    assert_eq!(
        who(&m, "XYZ", et("2024-03-20")),
        None,
        "before the first snapshot that lists it: unknown"
    );
    assert_eq!(
        who(&m, "XYZ", et("2024-04-01")),
        Some("US-000000000".into())
    );
}

#[test]
fn a_delisted_security_is_minted_and_its_reused_ticker_is_a_gap_not_a_handover() {
    // AAA: identity OLD until 2024-02 (delisted 2024-02-14), then identity NEW from 2024-04 (bootstrapped).
    let master = bootstrap(&[("AAA", Venue::Nas)]);
    let mut i = input(
        [
            months("AAA", "XNAS", Some("OLD"), "7", 0, 1),
            months("AAA", "XNAS", Some("NEW"), "8", 3, 5),
        ]
        .concat(),
    );
    i.delisted = vec![DelistedRow {
        ticker: "AAA".into(),
        cik: Some("7".into()),
        composite: Some("COLD".into()),
        share_class: Some("SOLD".into()),
        delisted: Some(d("2024-02-14")),
    }];
    let out = derive(&i, &master).unwrap();
    assert_eq!(out.report.counts["minted"], 1);
    assert_eq!(out.report.counts["end_delisted"], 1);
    assert_eq!(
        out.report.reuse_gaps.len(),
        1,
        "{:?}",
        out.report.reuse_gaps
    );
    let m = rebuilt(&master, &out.events);
    let old = who(&m, "AAA", et("2024-02-13")).expect("the old holder");
    assert_ne!(old, "US-000000000");
    assert_eq!(
        who(&m, "AAA", et("2024-02-14")),
        None,
        "delisted date = first day not traded"
    );
    assert_eq!(
        who(&m, "AAA", et("2024-03-15")),
        None,
        "the gap between holders is nobody's"
    );
    assert_eq!(
        who(&m, "AAA", et("2024-04-02")),
        Some("US-000000000".into())
    );
    assert!(out.events.iter().any(|e| e.kind() == EventKind::Delisted));
    assert!(
        out.events.iter().any(|e| e.kind() == EventKind::Classified),
        "a minted id states its class"
    );
    // A lane holding AAA's bars across the hand-over is two securities in one lane: reported.
    let mut straddle = i.clone();
    straddle.lane.insert("AAA".into(), d("2024-06-20"));
    straddle.lane_first.insert("AAA".into(), d("2024-01-02"));
    let report = derive(&straddle, &master).unwrap().report;
    assert_eq!(
        report.lane_straddles.len(),
        1,
        "{:?}",
        report.lane_straddles
    );
    assert!(report.lane_straddles[0].starts_with("AAA 2024-01-02..2024-06-20"));
    // A lane that starts after the hand-over is one holder.
    let mut clean = i.clone();
    clean.lane.insert("AAA".into(), d("2024-06-20"));
    clean.lane_first.insert("AAA".into(), d("2024-04-02"));
    assert!(
        derive(&clean, &master)
            .unwrap()
            .report
            .lane_straddles
            .is_empty()
    );
}

#[test]
fn a_vanished_security_without_a_date_ends_the_day_after_its_last_snapshot() {
    let master = bootstrap(&[]);
    let i = input(months("GONE", "XNAS", Some("G"), "9", 1, 2));
    let out = derive(&i, &master).unwrap();
    let m = rebuilt(&master, &out.events);
    assert!(who(&m, "GONE", et("2024-03-01") + NS).is_some());
    assert_eq!(who(&m, "GONE", et("2024-03-02")), None);
    assert_eq!(out.report.counts["start_approx"], 1);
    assert_eq!(out.report.counts["end_last_seen"], 1);
}

#[test]
fn overlapping_holders_of_one_ticker_are_dropped_not_picked() {
    let master = bootstrap(&[]);
    // Two identities list BBB in the same months (source contradiction).
    let i = input(
        [
            months("BBB", "XNAS", Some("X1"), "1", 0, 1),
            months("BBB", "XNYS", Some("X2"), "2", 1, 2),
        ]
        .concat(),
    );
    let out = derive(&i, &master).unwrap();
    assert!(!out.report.overlaps_dropped.is_empty());
    let m = rebuilt(&master, &out.events);
    assert_eq!(who(&m, "BBB", et("2024-02-01") + NS), None);
}

#[test]
fn a_venue_move_stays_one_id_and_a_censored_start_is_marked() {
    let master = bootstrap(&[("MOV", Venue::Nys)]);
    let i = input(
        [
            months("MOV", "XNAS", Some("M"), "3", 0, 2),
            months("MOV", "XNYS", Some("M"), "3", 3, 5),
        ]
        .concat(),
    );
    let out = derive(&i, &master).unwrap();
    assert_eq!(out.report.counts["start_censored"], 1);
    assert_eq!(out.report.counts["end_venue_move"], 1);
    let m = rebuilt(&master, &out.events);
    for at in [
        et("2024-01-01"),
        et("2024-03-15"),
        et("2024-04-15"),
        et("2024-06-20"),
    ] {
        assert_eq!(who(&m, "MOV", at), Some("US-000000000".into()));
    }
    assert!(
        out.events
            .iter()
            .all(|e| !e.source_revision().contains("start=exact"))
    );
}

#[test]
fn rows_without_a_figi_next_to_a_figi_run_are_the_same_security() {
    let master = bootstrap(&[("NOF", Venue::Nas)]);
    let i = input(
        [
            months("NOF", "XNAS", None, "4", 0, 1),
            months("NOF", "XNAS", Some("N"), "4", 2, 5),
        ]
        .concat(),
    );
    let out = derive(&i, &master).unwrap();
    assert_eq!(out.report.counts["no_figi_runs_joined_to_figi"], 1);
    assert_eq!(out.report.counts["minted"], 0);
    let m = rebuilt(&master, &out.events);
    assert_eq!(
        who(&m, "NOF", et("2024-01-15")),
        Some("US-000000000".into())
    );
}

#[test]
fn a_delisted_ticker_pairs_with_its_cik_successor_only_when_unique() {
    // OLDT (no FIGI, CIK 5) delisted 02-15; CIK 5 lists NEWT from 03-01 only → paired.
    let master = bootstrap(&[("NEWT", Venue::Nas)]);
    let mut i = input(
        [
            months("OLDT", "XNAS", None, "5", 0, 1),
            months("NEWT", "XNAS", Some("Q"), "5", 2, 5),
        ]
        .concat(),
    );
    i.delisted = vec![DelistedRow {
        ticker: "OLDT".into(),
        cik: Some("5".into()),
        composite: None,
        share_class: None,
        delisted: Some(d("2024-02-15")),
    }];
    let out = derive(&i, &master).unwrap();
    assert_eq!(out.report.paired_by_cik.len(), 1);
    let m = rebuilt(&master, &out.events);
    assert_eq!(
        who(&m, "OLDT", et("2024-01-15")),
        Some("US-000000000".into())
    );
    // Two successors of the CIK at once → refused.
    let master2 = bootstrap(&[("NEWT", Venue::Nas), ("NEWU", Venue::Nas)]);
    let mut j = input(
        [
            months("OLDT", "XNAS", None, "5", 0, 1),
            months("NEWT", "XNAS", Some("Q"), "5", 2, 5),
            months("NEWU", "XNAS", Some("R"), "5", 2, 5),
        ]
        .concat(),
    );
    j.delisted = i.delisted.clone();
    let out2 = derive(&j, &master2).unwrap();
    assert!(out2.report.paired_by_cik.is_empty());
    assert_eq!(out2.report.unresolved_pairings.len(), 1);
}

#[test]
fn excluded_rows_are_counted_and_the_output_is_deterministic() {
    let master = bootstrap(&[("AAA", Venue::Nas)]);
    let mut rows = months("AAA", "XNAS", Some("A"), "1", 0, 5);
    rows.push(obs("2024-01-01", "AAAAW", "XNAS", None, "1"));
    rows.last_mut().unwrap().kind = None; // untyped 5-letter W: a warrant
    rows.push(obs("2024-01-01", "IDX", "XNAS", None, "1"));
    rows.last_mut().unwrap().kind = Some("INDEX".into());
    rows.push(obs("2024-01-01", "OTCX", "OTC", None, "1"));
    rows.push(obs("2024-01-01", "BRK.B", "XNYS", Some("B"), "2"));
    let i = input(rows);
    let a = derive(&i, &master).unwrap();
    let b = derive(&i, &master).unwrap();
    assert_eq!(a.report.events_sha256, b.report.events_sha256);
    assert_eq!(a.report.excluded.get("variant_suffix"), Some(&1));
    assert_eq!(a.report.excluded.get("type"), Some(&1));
    assert_eq!(a.report.excluded.get("exchange"), Some(&1));
    assert_eq!(
        a.report.counts.get("class_share_windows"),
        Some(&1),
        "{:#?}",
        a.report
    );
    let _ = BTreeMap::<u8, u8>::new();
    let _ = MarketId::Us;
}

#[test]
fn a_chain_of_cik_successions_lands_in_one_id() {
    // T1 (no FIGI) → T2 (no FIGI) → T3 (bootstrapped): one CIK, one listing at a time.
    let master = bootstrap(&[("T3", Venue::Nas)]);
    let mut i = input(
        [
            months("T1", "XNAS", None, "6", 0, 1),
            months("T2", "XNAS", None, "6", 2, 3),
            months("T3", "XNAS", Some("T"), "6", 4, 5),
        ]
        .concat(),
    );
    let gone = |t: &str, day: &str| DelistedRow {
        ticker: t.into(),
        cik: Some("6".into()),
        composite: None,
        share_class: None,
        delisted: Some(d(day)),
    };
    i.delisted = vec![gone("T1", "2024-02-15"), gone("T2", "2024-04-15")];
    let out = derive(&i, &master).unwrap();
    assert_eq!(
        out.report.paired_by_cik.len(),
        2,
        "{:?}",
        out.report.paired_by_cik
    );
    let m = rebuilt(&master, &out.events);
    for (t, day) in [
        ("T1", "2024-01-15"),
        ("T2", "2024-03-15"),
        ("T3", "2024-05-15"),
    ] {
        assert_eq!(who(&m, t, et(day)), Some("US-000000000".into()), "{t}");
    }
}

#[test]
fn a_rename_without_an_event_is_dated_by_the_old_tickers_delisted_row_of_the_same_figi() {
    let master = bootstrap(&[("VAI", Venue::Nas)]);
    let mut i = input(
        [
            months("AIHS", "XNAS", Some("V"), "1", 0, 2),
            months("VAI", "XNAS", Some("V"), "1", 3, 5),
        ]
        .concat(),
    );
    i.delisted = vec![DelistedRow {
        ticker: "AIHS".into(),
        cik: Some("1".into()),
        composite: Some("CV".into()),
        share_class: Some("SV".into()),
        delisted: Some(d("2024-03-21")),
    }];
    let out = derive(&i, &master).unwrap();
    assert_eq!(out.report.counts["rename_dated_by_delisted_row"], 1);
    let m = rebuilt(&master, &out.events);
    assert_eq!(
        who(&m, "AIHS", et("2024-03-21") - 1),
        Some("US-000000000".into())
    );
    assert_eq!(who(&m, "AIHS", et("2024-03-21")), None);
    assert_eq!(
        who(&m, "VAI", et("2024-03-21")),
        Some("US-000000000".into())
    );
}

#[test]
fn a_security_delisted_between_the_last_snapshot_and_the_bootstrap_is_minted_with_its_date() {
    let master = bootstrap(&[]);
    let mut i = input(months("COLA", "XNAS", Some("K"), "1", 3, 5));
    i.delisted = vec![DelistedRow {
        ticker: "COLA".into(),
        cik: Some("1".into()),
        composite: Some("CK".into()),
        share_class: Some("SK".into()),
        delisted: Some(d("2024-06-10")),
    }];
    let out = derive(&i, &master).unwrap();
    assert_eq!(out.report.counts["minted"], 1);
    assert!(out.report.active_not_in_master.is_empty());
    let m = rebuilt(&master, &out.events);
    assert!(who(&m, "COLA", et("2024-06-07")).is_some());
    assert_eq!(who(&m, "COLA", et("2024-06-10")), None);
}
