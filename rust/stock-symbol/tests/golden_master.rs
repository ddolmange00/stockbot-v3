//! Golden: event validation, append-only, replay determinism, minting.
//!
//! The resolver fixtures of GPT-PROPOSAL-0003 §2 live in `golden_resolver.rs`;
//! this file is about the ledger itself — what it refuses, what it never
//! rewrites, and the one place canonical ids come from.

mod common;

use common::{Draft, ISSUER_PROVIDER, PROVIDER, day, id};
use stock_domain::error::DomainError;
use stock_domain::market::MarketId;
use stock_symbol::error::SymbolError;
use stock_symbol::event::{Alias, EventKind, ListingEvent, RecordKind};
use stock_symbol::id::{CANONICAL_SHAPE, CanonicalId, MAX_SEQUENCE};
use stock_symbol::master::SymbolMaster;
use stock_symbol::venue::{IssuerScheme, Venue};

/// The canonical shape is the whole of the id contract: two-letter namespace,
/// a separator, nine digits. Everything else — a raw KRX code, a `KRX:` prefix,
/// a lower-case namespace, ten digits — is refused, because the point of an
/// opaque id is that nothing else can pass as one.
#[test]
fn canonical_ids_accept_only_the_declared_shape() {
    assert_eq!(CANONICAL_SHAPE, "^(KR|US)-[0-9]{9}$");
    for good in ["KR-000000000", "KR-000000123", "US-999999999"] {
        let parsed = CanonicalId::parse(good).expect("canonical shape");
        assert_eq!(parsed.as_str(), good);
        assert_eq!(parsed.to_instrument_id().as_str(), good);
    }
    assert_eq!(
        CanonicalId::parse("KR-000000123").expect("ok").sequence(),
        123
    );
    assert_eq!(
        CanonicalId::parse("US-000000001").expect("ok").market(),
        MarketId::Us
    );

    for bad in [
        "",
        "005930",
        "KRX:005930",
        "KR-00000012",
        "KR-0000001234",
        "kr-000000123",
        "JP-000000123",
        "KR_000000123",
        "KR-00000012a",
        "KR-000000123 ",
        " KR-000000123",
    ] {
        assert!(
            matches!(
                CanonicalId::parse(bad),
                Err(SymbolError::InvalidCanonicalId { .. })
            ),
            "{bad:?} must be refused"
        );
    }
    // The sequence ceiling is enforced where the number is chosen — inside the
    // master, because the numeric constructor is not public.
    assert_eq!(MAX_SEQUENCE, 999_999_999);
}

/// A raw provider symbol must not deserialize as a canonical id
/// (GPT-PROPOSAL-0003 §5-2). `deny_unknown_fields` and `try_from` are what make
/// the wire shape as strict as the constructor.
#[test]
fn wire_events_are_validated_and_closed() {
    let json = |instrument: &str, extra: &str| {
        format!(
            r#"{{"event_id":"e1","revision":0,"kind":"LISTED","record_kind":"LISTING",
                 "instrument_id":"{instrument}","provider_id":"kis","namespace":"KRX",
                 "alias":"005930","valid_from_ns":1,"valid_to_ns":null,
                 "source_id":"krx","source_revision":"r1","occurred_at_ns":1,
                 "available_at_ns":1,"ingested_at_ns":1,"supersedes":null{extra}}}"#
        )
    };
    let event: ListingEvent =
        serde_json::from_str(&json("KR-000000007", "")).expect("valid wire event");
    assert_eq!(event.instrument().as_str(), "KR-000000007");
    assert_eq!(event.record_kind(), RecordKind::Listing);
    assert_eq!(event.alias().namespace(), "KRX");
    assert_eq!(event.alias().value(), "005930");
    assert_eq!(event.lineage(), "krx@r1");

    // The raw symbol is exactly what must not pass.
    assert!(serde_json::from_str::<ListingEvent>(&json("005930", "")).is_err());
    // An unknown field means the producer changed the contract.
    assert!(serde_json::from_str::<ListingEvent>(&json("KR-000000007", r#","extra":1"#)).is_err());
    // And a round trip through the wire keeps the event identical.
    let text = serde_json::to_string(&event).expect("serializes");
    let back: ListingEvent = serde_json::from_str(&text).expect("round trips");
    assert_eq!(back, event);
}

/// Every refusal `ListingEvent::new` owns, each with the field it names.
#[test]
fn events_refuse_contradictions() {
    let kr = id(MarketId::Kr, 1);
    let us = id(MarketId::Us, 1);

    // Reversed and empty windows.
    for to in [day(0), day(-1)] {
        let err = Draft::listed("e", &kr, Venue::Krx, "005930", day(0))
            .until(to)
            .try_build()
            .expect_err("a window that does not move forward is refused");
        assert!(matches!(err, SymbolError::InvalidField { field, .. } if field == "valid_to_ns"));
    }
    // A blank symbol.
    let err = Draft::listed("e", &kr, Venue::Krx, "   ", day(0))
        .try_build()
        .expect_err("a blank alias is refused");
    assert!(matches!(err, SymbolError::InvalidField { field, .. } if field == "alias"));
    // A venue from the other market.
    let err = Draft::listed("e", &us, Venue::Krx, "005930", day(0))
        .try_build()
        .expect_err("a KRX listing of a US instrument is refused");
    assert!(matches!(err, SymbolError::InvalidField { field, .. } if field == "namespace"));
    // A closing kind with an open window.
    let err = Draft::listed("e", &kr, Venue::Krx, "005930", day(0))
        .kind(EventKind::Delisted)
        .try_build()
        .expect_err("DELISTED has to end the window");
    assert!(matches!(err, SymbolError::InvalidField { field, .. } if field == "valid_to_ns"));
    // A listing kind over an issuer alias.
    let err = Draft::issuer("e", &kr, IssuerScheme::DartCorpCode, "00126380", day(0))
        .kind(EventKind::Listed)
        .try_build()
        .expect_err("LISTED is not a statement about an issuer code");
    assert!(matches!(err, SymbolError::InvalidField { field, .. } if field == "kind"));
    // Self-supersede.
    let err = Draft::listed("e", &kr, Venue::Krx, "005930", day(0))
        .supersedes("e")
        .try_build()
        .expect_err("an event cannot supersede itself");
    assert!(matches!(err, SymbolError::InvalidField { field, .. } if field == "supersedes"));
    // PIT look-ahead: available before occurred.
    let mut draft = Draft::listed("e", &kr, Venue::Krx, "005930", day(0));
    draft.occurred_at_ns = day(5);
    let err = draft
        .ingested(day(1))
        .try_build()
        .expect_err("ingested before occurred is look-ahead");
    assert!(matches!(
        err,
        SymbolError::Domain(DomainError::PitOrderViolation)
    ));
    // An unknown venue never becomes a default one.
    assert!(matches!(
        Alias::from_wire(RecordKind::Listing, "TSE", "7203"),
        Err(SymbolError::InvalidField { field, .. }) if field == "namespace"
    ));
    assert!(matches!(
        Venue::from_universe_code("XETRA"),
        Err(SymbolError::InvalidField { .. })
    ));
    assert_eq!(
        Venue::from_universe_code("NASDAQ").expect("known"),
        Venue::Nas
    );
    assert_eq!(
        Venue::from_universe_code("KOSDAQ").expect("known"),
        Venue::Krx
    );
    // The Texas Stock Exchange (otherlisted `F`, 2026-10-05 NYSE→TXSE moves) is a US venue of its
    // own, wire code `TXSE` — not folded into NYSE or AMEX.
    let txse = Venue::from_universe_code("TXSE").expect("known");
    assert_eq!(
        (txse, txse.code(), txse.market()),
        (Venue::Txse, "TXSE", MarketId::Us)
    );
    assert_eq!(Venue::from_code("TXSE").expect("wire"), Venue::Txse);
}

/// The ledger is append-only: a repeated id, a supersede of something absent,
/// a second supersede of the same event, and a restatement that does not raise
/// the revision are all refused.
#[test]
fn the_ledger_is_append_only() {
    let kr = id(MarketId::Kr, 1);
    let mut master = SymbolMaster::new();
    master
        .append(Draft::listed("e1", &kr, Venue::Krx, "005930", day(0)).build())
        .expect("first event");

    let err = master
        .append(Draft::listed("e1", &kr, Venue::Krx, "005930", day(0)).build())
        .expect_err("a repeated event id would rewrite history");
    assert!(matches!(err, SymbolError::DuplicateEvent { .. }));

    let err = master
        .append(
            Draft::listed("e9", &kr, Venue::Krx, "005930", day(0))
                .kind(EventKind::MappingCorrected)
                .supersedes("missing")
                .build(),
        )
        .expect_err("superseding an absent event is refused");
    assert!(matches!(err, SymbolError::BadSupersedes { reason, .. } if reason.contains("ledger")));

    // Restating the same record key needs a higher revision.
    let err = master
        .append(
            Draft::listed("e2", &kr, Venue::Krx, "005930", day(0))
                .kind(EventKind::Delisted)
                .until(day(10))
                .build(),
        )
        .expect_err("revision 0 does not supersede revision 0");
    assert!(matches!(
        err,
        SymbolError::StaleRevision { committed: 0, .. }
    ));

    master
        .append(
            Draft::listed("e3", &kr, Venue::Krx, "005930", day(0))
                .kind(EventKind::Delisted)
                .revision(1)
                .until(day(10))
                .ingested(day(10))
                .build(),
        )
        .expect("a higher revision closes the window");

    // The superseded event stays in the ledger; only its derived window goes.
    master
        .append(
            Draft::listed("e4", &kr, Venue::Krx, "005931", day(0))
                .kind(EventKind::MappingCorrected)
                .revision(2)
                .ingested(day(11))
                .supersedes("e3")
                .build(),
        )
        .expect("a correction supersedes");
    let err = master
        .append(
            Draft::listed("e5", &kr, Venue::Krx, "005932", day(0))
                .kind(EventKind::MappingCorrected)
                .revision(3)
                .ingested(day(12))
                .supersedes("e3")
                .build(),
        )
        .expect_err("an event is superseded once");
    assert!(matches!(err, SymbolError::BadSupersedes { reason, .. } if reason.contains("already")));

    assert!(master.is_superseded("e3"));
    assert!(!master.is_superseded("e1"));
    let ids: Vec<&str> = master
        .events()
        .iter()
        .map(stock_symbol::event::ListingEvent::event_id)
        .collect();
    assert_eq!(ids, vec!["e1", "e3", "e4"], "refused events never landed");
}

/// A correction moves the mapping instead of leaving the wrong one behind.
#[test]
fn a_correction_removes_the_window_it_supersedes() {
    let kr = id(MarketId::Kr, 1);
    let mut master = SymbolMaster::new();
    master
        .append(Draft::listed("wrong", &kr, Venue::Krx, "005931", day(0)).build())
        .expect("the wrong mapping");
    assert_eq!(master.records().count(), 1);

    master
        .append(
            Draft::listed("fix", &kr, Venue::Krx, "005930", day(0))
                .kind(EventKind::MappingCorrected)
                .revision(1)
                .ingested(day(1))
                .supersedes("wrong")
                .build(),
        )
        .expect("the correction");

    let live: Vec<&str> = master.records().map(|record| record.symbol()).collect();
    assert_eq!(live, vec!["005930"], "the wrong alias no longer resolves");
    assert_eq!(master.listings_of(&kr).len(), 1);
}

/// Replay is a pure fold over the ledger order, so the file order a generation
/// happened to be read in cannot change the result.
#[test]
fn replay_is_deterministic_whatever_order_the_events_arrive_in() {
    let kr = id(MarketId::Kr, 1);
    let us = id(MarketId::Us, 1);
    let events = vec![
        Draft::listed("a", &kr, Venue::Krx, "005930", day(0)).build(),
        Draft::listed("b", &kr, Venue::Nxt, "005930", day(1))
            .kind(EventKind::VenueAdded)
            .ingested(day(1))
            .build(),
        Draft::listed("c", &us, Venue::Nas, "FB", day(0)).build(),
        Draft::listed("d", &us, Venue::Nas, "META", day(30))
            .kind(EventKind::Renamed)
            .ingested(day(30))
            .build(),
        Draft::issuer("e", &kr, IssuerScheme::DartCorpCode, "00126380", day(0)).build(),
    ];

    let straight = SymbolMaster::replay(events.clone()).expect("replay");
    let mut shuffled = events;
    shuffled.reverse();
    shuffled.swap(0, 2);
    let reversed = SymbolMaster::replay(shuffled).expect("replay");

    let render = |master: &SymbolMaster| -> Vec<String> {
        master
            .records()
            .map(|record| {
                format!(
                    "{}|{}|{}|{}|{:?}",
                    record.instrument(),
                    record.alias().namespace(),
                    record.symbol(),
                    record.valid_from_ns(),
                    record.valid_to_ns()
                )
            })
            .collect()
    };
    assert_eq!(render(&straight), render(&reversed));
    let event_ids = |master: &SymbolMaster| -> Vec<String> {
        master
            .events()
            .iter()
            .map(|event| event.event_id().to_string())
            .collect()
    };
    assert_eq!(event_ids(&straight), event_ids(&reversed));
    assert_eq!(event_ids(&straight), vec!["a", "c", "e", "b", "d"]);
}

/// Minting is the master's monopoly: per market, monotonic, never reused, and
/// never colliding with an id a previous process already put in the ledger.
#[test]
fn minting_is_monotonic_per_market_and_never_reuses() {
    let mut master = SymbolMaster::new();
    assert_eq!(
        master.highest_issued(MarketId::Kr),
        None,
        "a market that has issued nothing has no highest id"
    );

    let first = master
        .mint(MarketId::Kr, "new KR listing", "universe-1")
        .expect("mint");
    let second = master
        .mint(MarketId::Kr, "new KR listing", "universe-1")
        .expect("mint");
    let us_first = master
        .mint(MarketId::Us, "new US listing", "universe-1")
        .expect("mint");
    assert_eq!(first.as_str(), "KR-000000000");
    assert_eq!(second.as_str(), "KR-000000001");
    assert_eq!(
        us_first.as_str(),
        "US-000000000",
        "the two namespaces count independently"
    );

    // Every reason is kept: an opaque id is unreadable without it.
    let mints: Vec<(&str, &str)> = master
        .mints()
        .iter()
        .map(|mint| (mint.instrument.as_str(), mint.reason.as_str()))
        .collect();
    assert_eq!(
        mints,
        vec![
            ("KR-000000000", "new KR listing"),
            ("KR-000000001", "new KR listing"),
            ("US-000000000", "new US listing"),
        ]
    );

    // An id that arrives from a committed generation pushes the counter past it,
    // so a restart cannot hand the same number to a second security.
    let mut restarted = SymbolMaster::new();
    restarted
        .append(Draft::listed("seed", &id(MarketId::Kr, 41), Venue::Krx, "005930", day(0)).build())
        .expect("seed event");
    assert_eq!(
        restarted
            .highest_issued(MarketId::Kr)
            .map(|id| id.as_str().to_string()),
        Some("KR-000000041".to_string())
    );
    let minted = restarted
        .mint(MarketId::Kr, "next", "universe-2")
        .expect("mint");
    assert_eq!(minted.as_str(), "KR-000000042");
    assert_eq!(restarted.highest_issued(MarketId::Us), None);
}

/// The reverse lookup a HOT subscription needs: which ticker did this
/// instrument print under, on this venue, at this instant.
#[test]
fn venue_symbol_is_the_reverse_direction_and_refuses_to_guess() {
    let us = id(MarketId::Us, 1);
    let master = SymbolMaster::replay(vec![
        Draft::listed("fb", &us, Venue::Nas, "FB", day(0))
            .until(day(30))
            .build(),
        Draft::listed("meta", &us, Venue::Nas, "META", day(30))
            .kind(EventKind::Renamed)
            .ingested(day(30))
            .build(),
    ])
    .expect("replay");

    assert_eq!(
        master.venue_symbol_at(PROVIDER, Venue::Nas, &us, day(10)),
        Some("FB".to_string())
    );
    assert_eq!(
        master.venue_symbol_at(PROVIDER, Venue::Nas, &us, day(40)),
        Some("META".to_string())
    );
    // Before the first window, on another venue, and under another provider
    // there is no answer — and "no answer" is not an empty ticker.
    assert_eq!(
        master.venue_symbol_at(PROVIDER, Venue::Nas, &us, day(-1)),
        None
    );
    assert_eq!(
        master.venue_symbol_at(PROVIDER, Venue::Nys, &us, day(10)),
        None
    );
    assert_eq!(
        master.venue_symbol_at(ISSUER_PROVIDER, Venue::Nas, &us, day(10)),
        None
    );
}

// ── codex(astra) S1-d / S2-f / S2-g ─────────────────────────────────────────

/// A correction that shares its target's ingestion instant and sorts **before**
/// it must still replay. The ledger order is a total order over `(ingested_at,
/// revision, event_id)`, and `event_id` is arbitrary with respect to meaning —
/// so the supersede links are resolved in a second pass, after every event is
/// loaded. A one-pass fold refused this ledger.
#[test]
fn a_correction_replays_even_when_it_sorts_before_its_own_target() {
    let kr = id(MarketId::Kr, 1);
    let same_instant = day(0);
    // "a" supersedes "z" and both arrived at the same instant, so "a" sorts first.
    let target = Draft::listed("z", &kr, Venue::Krx, "005931", day(0))
        .ingested(same_instant)
        .build();
    // The correction moves the mapping to a different alias, so it installs a
    // *different* record key and needs no higher revision — which is what lets
    // its id decide the order and puts it in front of its own target.
    let correction = Draft::listed("a", &kr, Venue::Krx, "005930", day(0))
        .kind(EventKind::MappingCorrected)
        .ingested(same_instant)
        .supersedes("z")
        .build();
    assert!(
        correction.ledger_key() < target.ledger_key(),
        "the fixture only tests what it claims if the correction really sorts first"
    );

    // Two passes: load everything, then resolve the links.
    let master = SymbolMaster::replay(vec![correction.clone(), target.clone()])
        .expect("a well-formed ledger replays whatever the ids sort like");
    assert!(master.is_superseded("z"));
    let live: Vec<&str> = master.records().map(|record| record.symbol()).collect();
    assert_eq!(
        live,
        vec!["005930"],
        "the corrected mapping is the only one live"
    );
    // Input order still does not matter.
    let other_way = SymbolMaster::replay(vec![target, correction]).expect("replays");
    assert_eq!(
        other_way
            .records()
            .map(|r| r.symbol().to_string())
            .collect::<Vec<_>>(),
        vec!["005930".to_string()]
    );

    // The incremental path keeps the strict rule: a live writer that names a
    // target it has not seen is out of order, and that is an error.
    let mut incremental = SymbolMaster::new();
    let err = incremental
        .append(
            Draft::listed("a2", &kr, Venue::Krx, "005930", day(0))
                .kind(EventKind::MappingCorrected)
                .supersedes("not-yet")
                .build(),
        )
        .expect_err("append is strict");
    assert!(matches!(err, SymbolError::BadSupersedes { .. }));
}

/// The ledger key orders revisions inside one instant, so a correction never
/// installs before the record it restates.
#[test]
fn equal_instants_order_by_revision_before_id() {
    let kr = id(MarketId::Kr, 1);
    let instant = day(0);
    // Same record key (same alias, same valid_from); the correction is revision 1
    // and its id sorts first.
    let original = Draft::listed("zz", &kr, Venue::Krx, "005930", day(0))
        .ingested(instant)
        .build();
    let restated = Draft::listed("aa", &kr, Venue::Krx, "005930", day(0))
        .kind(EventKind::Delisted)
        .revision(1)
        .until(day(10))
        .ingested(instant)
        .build();
    assert!(original.ledger_key() < restated.ledger_key());

    let master = SymbolMaster::replay(vec![restated, original]).expect("replays");
    let window: Vec<Option<i64>> = master.records().map(|r| r.valid_to_ns()).collect();
    assert_eq!(
        window,
        vec![Some(day(10))],
        "the revision-1 window is the live one"
    );
}

/// Padding is refused, never trimmed: a trimmed value is not the value the
/// producer sent, and the Arrow round trip would stop being a round trip.
#[test]
fn padded_contract_strings_are_refused_not_normalised() {
    let kr = id(MarketId::Kr, 1);
    for padded in [" 005930", "005930 ", "\t005930", "005930\n"] {
        let err = Draft::listed("e", &kr, Venue::Krx, padded, day(0))
            .try_build()
            .expect_err("a padded alias is refused");
        assert!(
            matches!(&err, SymbolError::InvalidField { field, reason }
                if *field == "alias" && reason.contains("padded")),
            "{padded:?}: {err:?}"
        );
    }
    // Whitespace-only is blank, and blank is its own refusal.
    for blank in ["", "   ", "\t"] {
        assert!(
            Draft::listed("e", &kr, Venue::Krx, blank, day(0))
                .try_build()
                .is_err(),
            "{blank:?} must be refused"
        );
    }
    // The wire path refuses the same way rather than silently trimming.
    assert!(matches!(
        Alias::from_wire(RecordKind::Listing, "KRX", " 005930 "),
        Err(SymbolError::InvalidField { field, .. }) if field == "alias"
    ));
    // And the same rule covers every contract string on the event.
    let ok = Draft::listed("e", &kr, Venue::Krx, "005930", day(0));
    assert!(ok.try_build().is_ok());
    let padded_id = Draft::listed(" e ", &kr, Venue::Krx, "005930", day(0));
    assert!(matches!(
        padded_id.try_build(),
        Err(SymbolError::InvalidField { field, .. }) if field == "event_id"
    ));
    let padded_supersedes = Draft::listed("e", &kr, Venue::Krx, "005930", day(0))
        .kind(EventKind::MappingCorrected)
        .supersedes(" other ");
    assert!(matches!(
        padded_supersedes.try_build(),
        Err(SymbolError::InvalidField { field, .. }) if field == "supersedes"
    ));
}

/// A correction has to name what it corrects. Without `supersedes` it installs
/// its own window and leaves the wrong one beside it — two live records for one
/// ticker, which the resolver then reports as `AMBIGUOUS`.
#[test]
fn a_correction_without_a_target_is_refused() {
    let kr = id(MarketId::Kr, 1);
    assert!(EventKind::MappingCorrected.requires_supersedes());
    let err = Draft::listed("fix", &kr, Venue::Krx, "005930", day(0))
        .kind(EventKind::MappingCorrected)
        .try_build()
        .expect_err("a correction with no target is refused");
    assert!(
        matches!(&err, SymbolError::InvalidField { field, reason }
            if *field == "supersedes" && reason.contains("MAPPING_CORRECTED")),
        "{err:?}"
    );
    // With a target it builds, and no other kind is forced to carry one.
    assert!(
        Draft::listed("fix", &kr, Venue::Krx, "005930", day(0))
            .kind(EventKind::MappingCorrected)
            .supersedes("old")
            .try_build()
            .is_ok()
    );
    for kind in EventKind::ALL {
        if kind == EventKind::MappingCorrected {
            continue;
        }
        assert!(!kind.requires_supersedes(), "{}", kind.code());
    }
}
