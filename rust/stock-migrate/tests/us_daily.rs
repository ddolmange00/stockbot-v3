//! `symbols us-daily` (DAT-30 P4) on fixtures: the three 10-06 cases of 2026,
//! by filing evidence and by inference from the archive alone.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_migrate::us_daily::{
    Basis, Caps, Day, Evidence, Report, Withdrawal, derive, gates, kis_listed,
};
use stock_symbol::class::InstrumentClass;
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::id::CanonicalId;
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{ResolveQuery, Resolver};
use stock_symbol::venue::Venue;

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

/// 00:00 New York (EDT in October).
fn et(s: &str) -> i64 {
    d(s).and_hms_opt(4, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
}

/// Bootstrap 10-02: PSKY (NAS) 4507, QRVO (NAS) 4581, LUMN (NYS) 3355, AAPL (NAS) 1.
fn master() -> SymbolMaster {
    let at = et("2026-10-02") + 12 * 3_600_000_000_000;
    let rows = [
        ("PSKY", Venue::Nas, 4507),
        ("QRVO", Venue::Nas, 4581),
        ("LUMN", Venue::Nys, 3355),
        ("AAPL", Venue::Nas, 1),
    ];
    let events = rows
        .iter()
        .map(|(t, v, n)| {
            ListingEvent::new(NewListingEvent {
                event_id: format!("bootstrap:{t}"),
                revision: 0,
                kind: EventKind::Listed,
                instrument: CanonicalId::parse(format!("US-{n:09}")).unwrap(),
                provider_id: "kis".into(),
                alias: Alias::Venue {
                    venue: *v,
                    provider_symbol: (*t).into(),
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

/// 10-07's archive: SKYD on NYSE, LUMN on Nasdaq, AAPL, a new listing NEWCO; PSKY and QRVO gone.
fn day() -> Day {
    let listed: BTreeMap<String, (Venue, InstrumentClass)> = [
        ("SKYD", Venue::Nys),
        ("LUMN", Venue::Nas),
        ("AAPL", Venue::Nas),
        ("NEWCO", Venue::Nas),
    ]
    .into_iter()
    .map(|(t, v)| (t.to_string(), (v, InstrumentClass::Stock)))
    .collect();
    Day {
        date: d("2026-10-07"),
        previous: Some(d("2026-10-06")),
        listed,
        cik_before: [("PSKY", "0002041610"), ("QRVO", "0001604778")]
            .into_iter()
            .map(|(a, b)| (a.into(), b.into()))
            .collect(),
        cik_today: [("SKYD", "0002041610"), ("NEWCO", "0009999999")]
            .into_iter()
            .map(|(a, b)| (a.into(), b.into()))
            .collect(),
        delisted: [("PSKY", d("2026-10-06")), ("QRVO", d("2026-10-06"))]
            .into_iter()
            .map(|(a, b)| (a.into(), b))
            .collect(),
        ingested_at_ns: et("2026-10-08"),
        source_revision: "us_identity_archive@2026-10-07".into(),
        ..Day::default()
    }
}

fn who(m: &SymbolMaster, t: &str, at: i64) -> Option<String> {
    m.resolve(&ResolveQuery::any_venue("kis", t, at))
        .instrument()
        .map(|i| i.as_str().to_string())
}

fn venue_of(m: &SymbolMaster, t: &str, at: i64) -> Option<Venue> {
    m.resolve(&ResolveQuery::any_venue("kis", t, at))
        .listing()
        .and_then(|l| l.venue())
}

fn rebuilt(master: &SymbolMaster, events: &[ListingEvent]) -> SymbolMaster {
    let mut all = master.events().to_vec();
    all.extend(events.iter().cloned());
    SymbolMaster::replay(all).unwrap()
}

#[test]
fn the_three_10_06_cases_by_filing_evidence() {
    let mut day = day();
    day.evidence = vec![
        Evidence {
            kind: "RENAMED".into(),
            ticker: "PSKY".into(),
            new_ticker: Some("SKYD".into()),
            venue: Some(Venue::Nys),
            date: d("2026-10-06"),
            accession: "0001104659-26-113913".into(),
        },
        Evidence {
            kind: "DELISTED".into(),
            ticker: "QRVO".into(),
            new_ticker: None,
            venue: None,
            date: d("2026-10-05"),
            accession: "0000950103-26-015180".into(),
        },
        Evidence {
            kind: "VENUE_MOVED".into(),
            ticker: "LUMN".into(),
            new_ticker: None,
            venue: Some(Venue::Nas),
            date: d("2026-10-06"),
            accession: "0000947871-26-000891".into(),
        },
    ];
    let master = master();
    let (events, report) = derive(&day, &master).unwrap();
    let m = rebuilt(&master, &events);
    // PSKY → SKYD, same id, NYSE, from 10-06 00:00 ET.
    assert_eq!(
        who(&m, "PSKY", et("2026-10-06") - 1),
        Some("US-000004507".into())
    );
    assert_eq!(who(&m, "PSKY", et("2026-10-06")), None);
    assert_eq!(
        who(&m, "SKYD", et("2026-10-06")),
        Some("US-000004507".into())
    );
    assert_eq!(venue_of(&m, "SKYD", et("2026-10-06")), Some(Venue::Nys));
    // QRVO: the filing's 10-05, Massive's 10-06 recorded as disagreeing.
    assert_eq!(
        who(&m, "QRVO", et("2026-10-05") - 1),
        Some("US-000004581".into())
    );
    assert_eq!(who(&m, "QRVO", et("2026-10-05")), None);
    assert!(
        report
            .disagreements
            .iter()
            .any(|l| l.starts_with("QRVO") && l.contains("2026-10-06")),
        "{:?}",
        report.disagreements
    );
    // LUMN: NYSE until 10-06, Nasdaq from it, same id.
    assert_eq!(venue_of(&m, "LUMN", et("2026-10-06") - 1), Some(Venue::Nys));
    assert_eq!(venue_of(&m, "LUMN", et("2026-10-06")), Some(Venue::Nas));
    assert_eq!(
        who(&m, "LUMN", et("2026-10-06")),
        Some("US-000003355".into())
    );
    // Filing events carry the accession; untouched AAPL stays; NEWCO gets an id.
    assert!(
        events
            .iter()
            .filter(|e| e.source_id() == "sec-8k")
            .all(|e| e.source_revision().starts_with("sec-8k:000"))
    );
    assert_eq!(
        who(&m, "AAPL", et("2026-10-07")),
        Some("US-000000001".into())
    );
    assert!(who(&m, "NEWCO", et("2026-10-07")).is_some());
    // The committed bootstrap rows are restated, not replaced.
    assert!(
        events
            .iter()
            .all(|e| !e.event_id().starts_with("bootstrap:"))
    );
}

#[test]
fn without_evidence_the_archive_alone_infers_the_same_changes() {
    let master = master();
    let (events, report) = derive(&day(), &master).unwrap();
    let m = rebuilt(&master, &events);
    // CIK 0002041610: PSKY yesterday, SKYD today → the same id, dated by Massive's delisted row.
    assert_eq!(
        who(&m, "SKYD", et("2026-10-06")),
        Some("US-000004507".into())
    );
    // QRVO: Massive's 10-06 (no filing to correct it).
    assert_eq!(
        who(&m, "QRVO", et("2026-10-06") - 1),
        Some("US-000004581".into())
    );
    assert_eq!(who(&m, "QRVO", et("2026-10-06")), None);
    // LUMN: venue moved, dated by the archive day (10-06 was archived the weekday before).
    assert_eq!(venue_of(&m, "LUMN", et("2026-10-07")), Some(Venue::Nas));
    assert!(
        report
            .changes
            .iter()
            .any(|l| l.starts_with("VENUE") && l.contains("(day)"))
    );
    let a = derive(&day(), &master).unwrap().1.events_sha256;
    assert_eq!(a, report.events_sha256, "deterministic");
}

#[test]
fn a_roster_absence_still_in_the_exchange_directory_is_not_a_delisting() {
    // 10-06: the roster's filter moved and dropped names the bootstrap held; they still trade.
    let mut day = day();
    day.listed.remove("AAPL");
    day.directory = ["AAPL", "SKYD", "LUMN", "NEWCO"]
        .into_iter()
        .map(String::from)
        .collect();
    day.delisted.insert("AAPL".into(), d("2026-10-06"));
    let master = master();
    let (events, report) = derive(&day, &master).unwrap();
    let m = rebuilt(&master, &events);
    assert_eq!(
        who(&m, "AAPL", et("2026-10-07")),
        Some("US-000000001".into()),
        "kept open"
    );
    assert_eq!(report.still_listed, vec!["AAPL US-000000001".to_string()]);
    assert!(
        report.disagreements.iter().any(|l| l.starts_with("AAPL")),
        "{:?}",
        report.disagreements
    );
    // Gone from the directory too, with Massive's date → closed as before.
    assert_eq!(who(&m, "QRVO", et("2026-10-06")), None);
    assert_eq!(stock_migrate::us_daily::directory_key("brk/b"), "BRK.B");
}

#[test]
fn absence_alone_closes_only_on_the_second_archived_day() {
    // QRVO without a filing or a Massive date: gone from roster and directory.
    let mut day = day();
    day.delisted.remove("QRVO");
    day.directory = ["AAPL", "SKYD", "LUMN", "NEWCO"]
        .into_iter()
        .map(String::from)
        .collect();
    let master = master();
    // First archived day of absence: pending, open.
    let (events, report) = derive(&day, &master).unwrap();
    assert_eq!(
        report.pending_absence,
        vec!["QRVO US-000004581".to_string()]
    );
    let m = rebuilt(&master, &events);
    assert_eq!(
        who(&m, "QRVO", et("2026-10-07")),
        Some("US-000004581".into())
    );
    // Absent on the previous archived day too: closed at that day.
    day.previous_directory = day.directory.clone();
    let (events, report) = derive(&day, &master).unwrap();
    assert!(report.pending_absence.is_empty());
    let m = rebuilt(&master, &events);
    assert_eq!(
        who(&m, "QRVO", et("2026-10-06") - 1),
        Some("US-000004581".into())
    );
    assert_eq!(
        who(&m, "QRVO", et("2026-10-06")),
        None,
        "dated at the first absent day"
    );
    assert!(
        report
            .changes
            .iter()
            .any(|l| l.contains("QRVO") && l.contains("absent:2026-10-06+2026-10-07"))
    );
}

#[test]
fn the_previous_days_pending_absence_is_the_first_absent_day() {
    // The previous day's directory is gone with the one kept copy; its report remains.
    let mut day = day();
    day.delisted.remove("QRVO");
    day.directory = ["AAPL", "SKYD", "LUMN", "NEWCO"]
        .into_iter()
        .map(String::from)
        .collect();
    let master = master();
    // A report line for another instrument under the same ticker is not this window's absence.
    day.previous_pending = ["QRVO US-000009999".to_string()].into_iter().collect();
    let (_, report) = derive(&day, &master).unwrap();
    assert_eq!(
        report.pending_absence,
        vec!["QRVO US-000004581".to_string()]
    );
    day.previous_pending = ["QRVO US-000004581".to_string()].into_iter().collect();
    let (events, report) = derive(&day, &master).unwrap();
    assert!(report.pending_absence.is_empty());
    let m = rebuilt(&master, &events);
    assert_eq!(
        who(&m, "QRVO", et("2026-10-06")),
        None,
        "dated at the first absent day"
    );
    assert!(
        report
            .changes
            .iter()
            .any(|l| l.contains("QRVO") && l.contains("absent:2026-10-06+2026-10-07"))
    );
}

#[test]
fn the_ingestion_floor_is_after_everything_the_ledger_holds() {
    let master = master();
    let newest = master
        .events()
        .iter()
        .map(|e| e.pit().ingested_at_ns())
        .max()
        .unwrap();
    assert_eq!(
        stock_migrate::us_daily::ingestion_floor(&master),
        newest + 1
    );
    assert_eq!(
        stock_migrate::us_daily::ingestion_floor(&SymbolMaster::new()),
        0
    );
}

#[test]
fn a_cik_with_two_new_tickers_is_not_paired() {
    let mut day = day();
    day.cik_today.insert("SKYA".into(), "0002041610".into());
    day.listed
        .insert("SKYA".into(), (Venue::Nys, InstrumentClass::Stock));
    let master = master();
    let (events, report) = derive(&day, &master).unwrap();
    assert_eq!(report.unresolved.len(), 1, "{:?}", report.unresolved);
    let m = rebuilt(&master, &events);
    assert_ne!(
        who(&m, "SKYD", et("2026-10-07")),
        Some("US-000004507".into())
    );
    assert_eq!(
        who(&m, "PSKY", et("2026-10-06")),
        None,
        "closed, not left open"
    );
}

/// T4.12 — Massive is stopped: a listing gone from the roster and the directory closes on its first
/// absent day when a withdrawal filing of its CIK (accepted by the judging instant) or the KIS master's
/// absence says so; with neither, one absent census day stays pending.
#[test]
fn an_sec_withdrawal_or_the_kis_masters_absence_is_positive_evidence_for_a_gone_listing() {
    let base = || {
        let mut day = day();
        day.delisted.clear();
        day.directory = ["SKYD", "LUMN", "AAPL", "NEWCO"]
            .into_iter()
            .map(String::from)
            .collect();
        day
    };
    let qrvo = |report: &Report| {
        report
            .items
            .iter()
            .find(|i| i.ticker == "QRVO")
            .map(|i| (i.basis, i.evidence.clone(), i.effective.clone()))
    };
    let (_, report) = derive(&base(), &master()).unwrap();
    assert_eq!(qrvo(&report), None);
    assert!(
        report
            .pending_absence
            .iter()
            .any(|l| l.starts_with("QRVO ")),
        "{:?}",
        report.pending_absence
    );

    let mut day = base();
    day.sec_withdrawn.insert(
        "0001604778".into(),
        Withdrawal {
            form: "25-NSE".into(),
            accession: "0001193125-26-400001".into(),
            filed: d("2026-10-06"),
            knowable_ns: et("2026-10-06") + 3_600_000_000_000,
        },
    );
    let (_, report) = derive(&day, &master()).unwrap();
    assert_eq!(
        qrvo(&report),
        Some((
            Basis::Filing,
            "sec:25-NSE:0001193125-26-400001".to_string(),
            "2026-10-07".to_string()
        ))
    );

    let mut day = base();
    day.kis_listed = Some(
        ["SKYD", "LUMN", "AAPL", "NEWCO", "PSKY"]
            .into_iter()
            .map(String::from)
            .collect(),
    );
    let (_, report) = derive(&day, &master()).unwrap();
    assert_eq!(
        qrvo(&report),
        Some((
            Basis::KisAbsent,
            "kis-absent:2026-10-07".to_string(),
            "2026-10-07".to_string()
        ))
    );
}

/// A KIS master read counts for the judged day only when it was read by then, within a day and a half.
#[test]
fn the_kis_master_read_counts_only_for_its_own_day() {
    let dir = std::env::temp_dir().join(format!("us-daily-kis-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("symbol_dictionary.json");
    std::fs::write(
        &path,
        r#"{"markets": {"US": {"status": "OK", "fetched_at_utc": "2026-10-07T22:40:01Z", "rows": {"BRK/B": [], "AAPL": []}}}}"#,
    )
    .unwrap();
    let listed = kis_listed(&path, et("2026-10-08")).unwrap();
    assert!(listed.contains("BRK.B") && listed.contains("AAPL"));
    assert!(kis_listed(&path, et("2026-10-07")).is_err());
    assert!(kis_listed(&path, et("2026-10-10")).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Gate 5 (T4.12): with Massive stopped, a runner-universe name closed on two absent days alone
/// holds the day; the same close with a Form 25 of its CIK releases the gate, the filing its cause.
#[test]
fn a_form_25_releases_gate_5_for_a_delisted_universe_name() {
    let caps = Caps {
        max_events: 50,
        max_closes: 20,
    };
    let members: std::collections::BTreeSet<String> =
        ["QRVO", "AAPL"].into_iter().map(String::from).collect();
    let absent_twice = || {
        let mut day = day();
        day.delisted.clear();
        day.directory = ["SKYD", "LUMN", "AAPL", "NEWCO"]
            .into_iter()
            .map(String::from)
            .collect();
        day.previous_pending = ["QRVO US-000004581".to_string()].into_iter().collect();
        day
    };
    let gate5 = |day: &Day| {
        let (_, report) = derive(day, &master()).unwrap();
        gates(&report, day, &caps, Some(&members))
            .into_iter()
            .find(|g| g.id == 5)
            .unwrap()
    };
    let held = gate5(&absent_twice());
    assert!(
        !held.ok && held.detail.contains("QRVO DELISTED (Absent2d)"),
        "{held:?}"
    );

    let mut day = absent_twice();
    day.sec_withdrawn.insert(
        "0001604778".into(),
        Withdrawal {
            form: "25".into(),
            accession: "0001604778-26-000031".into(),
            filed: d("2026-10-05"),
            knowable_ns: et("2026-10-05") + 15 * 3_600_000_000_000,
        },
    );
    let released = gate5(&day);
    assert!(
        released.ok
            && released
                .detail
                .contains("QRVO DELISTED sec:25:0001604778-26-000031"),
        "{released:?}"
    );
}
