//! Golden: `symbol_master.v1` round trip and one lake generation.
//!
//! The ledger is not a private file format — it is a lake dataset, so it has to
//! survive the same commit / read-back / replay path every canonical dataset
//! does, and a reader has to rebuild the identical master from it.

mod common;

use arrow::datatypes::{DataType, Schema};
use common::{Draft, TempRoot, day, id};
use stock_domain::arrow_schema::symbol_master_schema;
use stock_domain::market::MarketId;
use stock_symbol::SymbolError;
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::event::{EventKind, ListingEvent};
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::{IssuerScheme, Venue};

fn snapshot(schema: &Schema) -> Vec<(String, DataType, bool)> {
    schema
        .fields()
        .iter()
        .map(|f| (f.name().to_string(), f.data_type().clone(), f.is_nullable()))
        .collect()
}

/// The five events every case here commits: two venues of one instrument, a
/// rename, an issuer mapping, and one closed window.
fn fixture_events() -> Vec<ListingEvent> {
    let samsung = id(MarketId::Kr, 1);
    let hynix = id(MarketId::Kr, 2);
    vec![
        Draft::listed("krx-005930", &samsung, Venue::Krx, "005930", day(0)).build(),
        Draft::listed("nxt-005930", &samsung, Venue::Nxt, "005930", day(10))
            .kind(EventKind::VenueAdded)
            .ingested(day(10))
            .build(),
        Draft::issuer(
            "dart-005930",
            &samsung,
            IssuerScheme::DartCorpCode,
            "00126380",
            day(0),
        )
        .build(),
        Draft::listed("krx-000660", &hynix, Venue::Krx, "000660", day(0))
            .until(day(50))
            .build(),
        Draft::listed("krx-000660-off", &hynix, Venue::Krx, "000660", day(0))
            .kind(EventKind::Delisted)
            .revision(1)
            .until(day(50))
            .ingested(day(50))
            .build(),
    ]
}

/// The columns are the contract, and only the two genuinely-absent facts are
/// nullable.
#[test]
fn symbol_master_v1_field_snapshot() {
    assert_eq!(
        snapshot(&symbol_master_schema()),
        vec![
            ("event_id".into(), DataType::Utf8, false),
            ("revision".into(), DataType::UInt32, false),
            ("kind".into(), DataType::Utf8, false),
            ("record_kind".into(), DataType::Utf8, false),
            ("instrument_id".into(), DataType::Utf8, false),
            ("provider_id".into(), DataType::Utf8, false),
            ("namespace".into(), DataType::Utf8, false),
            ("alias".into(), DataType::Utf8, false),
            ("valid_from_ns".into(), DataType::Int64, false),
            ("valid_to_ns".into(), DataType::Int64, true),
            ("source_id".into(), DataType::Utf8, false),
            ("source_revision".into(), DataType::Utf8, false),
            ("occurred_at_ns".into(), DataType::Int64, false),
            ("available_at_ns".into(), DataType::Int64, false),
            ("ingested_at_ns".into(), DataType::Int64, false),
            ("supersedes".into(), DataType::Utf8, true),
        ]
    );
    // The column list the writer uses is the same list, in the same order.
    let names: Vec<String> = symbol_master_schema()
        .fields()
        .iter()
        .map(|field| field.name().clone())
        .collect();
    assert_eq!(names, arrow_io::COLUMNS.to_vec());
    // There is no `market` column: the market is the id's namespace, and a
    // second copy of it could contradict the id.
    assert!(!names.contains(&"market".to_string()));
}

/// Arrow is a lossless carrier for the ledger, including the absent facts.
#[test]
fn events_round_trip_through_arrow() {
    let events = fixture_events();
    let batch = arrow_io::to_batch(&events).expect("batch builds");
    assert_eq!(batch.num_rows(), events.len());

    let back = arrow_io::from_batch(&batch).expect("batch decodes");
    assert_eq!(back, events);

    // A `NULL` `valid_to_ns` comes back as "still current", not as an instant.
    let still_open = back
        .iter()
        .find(|event| event.event_id() == "krx-005930")
        .expect("open window");
    assert_eq!(still_open.valid_to_ns(), None);
    assert_eq!(still_open.supersedes(), None);
    let closed = back
        .iter()
        .find(|event| event.event_id() == "krx-000660-off")
        .expect("closed window");
    assert_eq!(closed.valid_to_ns(), Some(day(50)));
}

/// The partition is `(market, year)` and only a four-digit year is a year.
#[test]
fn partitions_are_market_and_calendar_year() {
    assert_eq!(
        arrow_io::partition(MarketId::Kr, "2026").expect("year"),
        "market=KR/period=2026"
    );
    assert_eq!(
        arrow_io::partition(MarketId::Us, "2027").expect("year"),
        "market=US/period=2027"
    );
    for bad in ["26", "2026-09", "2026-09-21", "", "20260", "abcd"] {
        assert!(
            arrow_io::partition(MarketId::Kr, bad).is_err(),
            "{bad:?} must be refused"
        );
    }
}

/// Commit, read back, replay: the master a restart rebuilds is the master the
/// writer had.
#[test]
fn a_committed_generation_rebuilds_the_same_master() {
    let root = TempRoot::new("arrow-lake");
    let events = fixture_events();
    let revisions = vec![
        "symbol-master-fixture@universe-1".to_string(),
        stock_symbol::id_scheme_marker("canonical"),
    ];

    let manifest = arrow_io::commit(&CommitLedger {
        root: root.path(),
        market: MarketId::Kr,
        period: "2026",
        events: &events,
        writer_id: "golden-arrow",
        source_revisions: &revisions,
        expected_prev: 0,
    })
    .expect("first generation commits");
    assert_eq!(manifest.generation(), 1);
    assert_eq!(manifest.dataset(), "symbol_master");
    assert_eq!(manifest.schema_version(), "symbol_master.v1");
    assert_eq!(manifest.partition(), "market=KR/period=2026");
    assert_eq!(manifest.total_rows(), events.len() as u64);
    assert!(
        manifest
            .source_revisions()
            .contains(&"id-scheme:canonical".to_string()),
        "the generation states which id spelling it holds: {:?}",
        manifest.source_revisions()
    );

    let read = arrow_io::read(root.path(), MarketId::Kr, "2026").expect("reads back");
    assert!(read.quarantined.is_empty(), "{:?}", read.quarantined);
    assert_eq!(read.generation, 1);
    assert_eq!(read.events.len(), events.len());
    assert_eq!(read.source_revisions, revisions);

    let from_disk = SymbolMaster::replay(read.events).expect("replay");
    let in_memory = SymbolMaster::replay(events).expect("replay");
    let render = |master: &SymbolMaster| -> Vec<String> {
        master
            .records()
            .map(|record| {
                format!(
                    "{}|{}|{}|{}|{:?}|r{}",
                    record.instrument(),
                    record.alias().namespace(),
                    record.symbol(),
                    record.valid_from_ns(),
                    record.valid_to_ns(),
                    record.revision()
                )
            })
            .collect()
    };
    assert_eq!(render(&from_disk), render(&in_memory));

    // And the rebuilt master answers the same questions.
    let samsung = from_disk.resolve(&ResolveQuery::at_venue(
        common::PROVIDER,
        Venue::Nxt,
        "005930",
        day(20),
    ));
    assert_eq!(
        samsung.instrument().map(|id| id.as_str().to_string()),
        Some("KR-000000001".to_string())
    );
    assert_eq!(
        from_disk.resolve(&ResolveQuery::at_venue(
            common::PROVIDER,
            Venue::Krx,
            "000660",
            day(60)
        )),
        Resolution::Unknown,
        "a delisted window does not resolve after it closed"
    );

    // A second generation is a snapshot, not a delta: the whole ledger goes in.
    let mut grown = arrow_io::read(root.path(), MarketId::Kr, "2026")
        .expect("reads back")
        .events;
    grown.push(
        Draft::listed(
            "krx-035720",
            &id(MarketId::Kr, 3),
            Venue::Krx,
            "035720",
            day(60),
        )
        .ingested(day(60))
        .build(),
    );
    let manifest = arrow_io::commit(&CommitLedger {
        root: root.path(),
        market: MarketId::Kr,
        period: "2026",
        events: &grown,
        writer_id: "golden-arrow",
        source_revisions: &revisions,
        expected_prev: 1,
    })
    .expect("second generation commits");
    assert_eq!(manifest.generation(), 2);
    assert_eq!(manifest.total_rows(), grown.len() as u64);

    let master = arrow_io::load_master(root.path(), MarketId::Kr, &["2026".to_string()])
        .expect("loads the ledger");
    assert_eq!(master.events().len(), grown.len());
    assert_eq!(
        master
            .highest_issued(MarketId::Kr)
            .map(|id| id.as_str().to_string()),
        Some("KR-000000003".to_string()),
        "the reloaded ledger knows which ids are already permanent"
    );
}

// ── codex(astra) S1-e: the ledger commit enforces append-only ───────────────

/// A generation is the whole ledger, so a commit can quietly rewrite or drop a
/// committed event and the lake would not notice: the new generation is well
/// formed, `event_id` is still unique and the CAS still holds. The commit reads
/// the committed generation back and refuses unless it is a byte-identical
/// prefix.
/// The shared read (`load_committed_cached`): while every period's generation
/// is the one read, a call is served the same master without reading the lake;
/// a commit is read again, and the master it gives is the one `load_committed`
/// builds.
#[test]
fn a_cached_master_is_read_once_per_committed_generation() {
    let root = TempRoot::new("arrow-cache");
    let events = fixture_events();
    let revisions = vec![stock_symbol::id_scheme_marker("canonical")];
    let commit = |events: &[ListingEvent], prev: u64| {
        arrow_io::commit(&CommitLedger {
            root: root.path(),
            market: MarketId::Kr,
            period: "2026",
            events,
            writer_id: "golden-arrow",
            source_revisions: &revisions,
            expected_prev: prev,
        })
    };
    commit(&events, 0).expect("first generation commits");
    assert_eq!(arrow_io::cached_loads(root.path(), MarketId::Kr), 0);

    let first = arrow_io::load_committed_cached(root.path(), MarketId::Kr).expect("reads");
    let again = arrow_io::load_committed_cached(root.path(), MarketId::Kr).expect("reads");
    assert!(
        std::sync::Arc::ptr_eq(&first, &again),
        "the same master, not read again"
    );
    assert_eq!(arrow_io::cached_loads(root.path(), MarketId::Kr), 1);
    assert_eq!(
        first.events(),
        arrow_io::load_committed(root.path(), MarketId::Kr)
            .expect("reads")
            .events()
    );

    let mut grown = events.clone();
    grown.push(
        Draft::listed(
            "krx-035720",
            &id(MarketId::Kr, 3),
            Venue::Krx,
            "035720",
            day(60),
        )
        .ingested(day(60))
        .build(),
    );
    commit(&grown, 1).expect("appending commits");
    let after = arrow_io::load_committed_cached(root.path(), MarketId::Kr).expect("reads");
    assert!(
        !std::sync::Arc::ptr_eq(&first, &after),
        "a new generation is read again"
    );
    assert_eq!(arrow_io::cached_loads(root.path(), MarketId::Kr), 2);
    assert_eq!(after.events().len(), first.events().len() + 1);
    assert_eq!(
        after.events(),
        arrow_io::load_committed(root.path(), MarketId::Kr)
            .expect("reads")
            .events()
    );
}

#[test]
fn a_commit_that_rewrites_or_drops_a_committed_event_is_refused() {
    let root = TempRoot::new("append-only");
    let events = fixture_events();
    let revisions = vec![stock_symbol::id_scheme_marker("canonical")];
    let commit = |events: &[ListingEvent], expected_prev: u64| {
        arrow_io::commit(&CommitLedger {
            root: root.path(),
            market: MarketId::Kr,
            period: "2026",
            events,
            writer_id: "golden-append-only",
            source_revisions: &revisions,
            expected_prev,
        })
    };

    assert_eq!(
        arrow_io::current_generation(root.path(), MarketId::Kr, "2026").expect("readable"),
        None,
        "nothing is committed yet, so nothing constrains the first commit"
    );
    commit(&events, 0).expect("first generation commits");
    assert_eq!(
        arrow_io::current_generation(root.path(), MarketId::Kr, "2026").expect("readable"),
        Some(1)
    );

    // Growing the ledger is exactly what append means.
    let mut grown = events.clone();
    grown.push(
        Draft::listed(
            "krx-035720",
            &id(MarketId::Kr, 3),
            Venue::Krx,
            "035720",
            day(60),
        )
        .ingested(day(60))
        .build(),
    );
    commit(&grown, 1).expect("appending commits");

    // Dropping one is not.
    let mut shortened = grown.clone();
    shortened.retain(|event| event.event_id() != "krx-005930");
    let err = commit(&shortened, 2).expect_err("a dropped event is refused");
    assert!(
        matches!(&err, SymbolError::LedgerNotAppendOnly { .. }),
        "{err:?}"
    );
    assert_eq!(err.code(), "LEDGER_NOT_APPEND_ONLY");

    // Rewriting one is not.
    let mut rewritten = grown.clone();
    rewritten[0] = Draft::listed(
        "krx-005930",
        &id(MarketId::Kr, 1),
        Venue::Krx,
        "005931",
        day(0),
    )
    .build();
    let err = commit(&rewritten, 2).expect_err("a rewritten event is refused");
    match &err {
        SymbolError::LedgerNotAppendOnly { reason } => {
            assert!(reason.contains("krx-005930"), "{reason}");
            assert!(reason.contains("rewritten"), "{reason}");
        }
        other => panic!("{other:?}"),
    }

    // And neither is inserting an event *before* the committed ones: a real
    // late arrival has a later `ingested_at_ns` and sorts after them.
    let mut back_dated = grown.clone();
    back_dated.push(
        Draft::listed(
            "krx-000001",
            &id(MarketId::Kr, 4),
            Venue::Krx,
            "000001",
            day(-10),
        )
        .ingested(day(-10))
        .build(),
    );
    let err = commit(&back_dated, 2).expect_err("a back-dated insert is refused");
    assert!(
        matches!(&err, SymbolError::LedgerNotAppendOnly { .. }),
        "{err:?}"
    );

    // Every refusal left the committed generation exactly where it was.
    assert_eq!(
        arrow_io::current_generation(root.path(), MarketId::Kr, "2026").expect("readable"),
        Some(2)
    );
    let read = arrow_io::read(root.path(), MarketId::Kr, "2026").expect("reads back");
    assert_eq!(read.generation, 2);
    assert_eq!(read.events.len(), grown.len());
    assert!(
        read.events
            .iter()
            .any(|event| event.event_id() == "krx-005930")
    );
}
