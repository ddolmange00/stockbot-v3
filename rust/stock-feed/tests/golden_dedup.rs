//! Golden: event de-duplication (`plan/DAT.md`, IN-0053).
//!
//! Sequenced source, unsequenced source, event scope, late revision,
//! retransmit, correction notice, conflict evidence, replay equality, the TTL
//! boundary that only `evict_expired` may act on, and a corrupt snapshot that
//! refuses to become an empty store.

use std::collections::BTreeMap;

use stock_feed::IdScheme;
use stock_feed::dedup::{
    DedupKey, DedupStore, Disposition, EventRef, Identity, LEDGER_RETENTION_CLASSES,
    MAX_CONFLICT_RECORDS, RevisionOf, Verdict, default_ttl_by_class,
};
use stock_feed::error::FeedError;

const SECOND_NS: i64 = 1_000_000_000;

fn store() -> DedupStore {
    let mut ttl = default_ttl_by_class();
    ttl.insert("quote".to_string(), 60 * SECOND_NS);
    ttl.insert("disclosure".to_string(), 3_600 * SECOND_NS);
    DedupStore::new(ttl).expect("valid ttl table")
}

/// An event from a source that stamps its messages.
fn stamped<'a>(
    source_id: &'a str,
    event_id: &'a str,
    revision: Option<u32>,
    kind: &'a str,
    occurred_at_ns: i64,
    payload: &'a [u8],
) -> EventRef<'a> {
    EventRef {
        source_id,
        source_event_id: Some(event_id),
        revision,
        supersedes: None,
        semantic_kind: kind,
        instrument_id: Some("005930"),
        occurred_at_ns,
        payload_canonical: payload,
    }
}

/// An event from a source that stamps nothing.
fn unstamped<'a>(
    source_id: &'a str,
    kind: &'a str,
    instrument_id: &'a str,
    occurred_at_ns: i64,
    payload: &'a [u8],
) -> EventRef<'a> {
    EventRef {
        source_id,
        source_event_id: None,
        revision: None,
        supersedes: None,
        semantic_kind: kind,
        instrument_id: Some(instrument_id),
        occurred_at_ns,
        payload_canonical: payload,
    }
}

fn key(event: &EventRef<'_>) -> DedupKey {
    DedupKey::from_event(event).expect("well-formed event")
}

/// A stamped source: accept once, drop the retransmit, take the correction.
#[test]
fn stamped_source_accepts_once_and_takes_later_revisions() {
    let mut store = store();
    let first = key(&stamped(
        "dart",
        "20260921000123",
        Some(0),
        "disclosure",
        10 * SECOND_NS,
        b"{\"amount\":100}",
    ));

    assert_eq!(store.check(&first, 11 * SECOND_NS), Ok(Verdict::Accept));
    assert_eq!(store.check(&first, 12 * SECOND_NS), Ok(Verdict::Duplicate));

    let corrected = key(&stamped(
        "dart",
        "20260921000123",
        Some(1),
        "disclosure",
        10 * SECOND_NS,
        b"{\"amount\":120}",
    ));
    assert_eq!(
        store.check(&corrected, 13 * SECOND_NS),
        Ok(Verdict::Revision(RevisionOf::SameEvent {
            previous: 0,
            current: 1
        })),
        "a late revision is a correction, not a duplicate"
    );
    assert_eq!(store.len(), 1, "a correction shares the slot it corrects");

    // The superseded revision arriving late brings nothing new.
    assert_eq!(store.check(&first, 14 * SECOND_NS), Ok(Verdict::Duplicate));
    let entry = store.entry(&first).expect("known slot");
    assert_eq!(entry.max_revision, Some(1));
    assert_eq!(entry.first_seen_ns, 11 * SECOND_NS);
    assert_eq!(entry.last_seen_ns, 14 * SECOND_NS);
}

/// One event id reused for two instruments is two events.
#[test]
fn the_event_scope_is_part_of_the_identity() {
    let mut store = store();
    let samsung = EventRef {
        instrument_id: Some("005930"),
        ..stamped("kis_rest", "SEQ-1", Some(0), "quote", 10, b"71000|71100")
    };
    let hynix = EventRef {
        instrument_id: Some("000660"),
        ..samsung
    };

    assert_eq!(store.check(&key(&samsung), 1_000), Ok(Verdict::Accept));
    assert_eq!(
        store.check(&key(&hynix), 1_001),
        Ok(Verdict::Accept),
        "the same source_event_id on another instrument is another event"
    );
    assert_eq!(store.len(), 2);
    assert_eq!(key(&samsung).event_scope(), Some("005930"));
    assert_ne!(key(&samsung).fingerprint(), key(&hynix).fingerprint());
}

/// An unsequenced source is identified by its content fingerprint.
#[test]
fn unstamped_source_falls_back_to_a_content_fingerprint() {
    let mut store = store();
    let quote = unstamped(
        "kis_ws",
        "quote",
        "005930",
        30 * SECOND_NS,
        b"71000|71100|12|9",
    );
    let first = key(&quote);
    assert_eq!(first.identity(), &Identity::ContentFingerprint);
    assert_eq!(first.revision(), None);
    assert_eq!(first.fingerprint().len(), 64);

    assert_eq!(store.check(&first, 31 * SECOND_NS), Ok(Verdict::Accept));
    assert_eq!(
        store.check(&key(&quote), 32 * SECOND_NS),
        Ok(Verdict::Duplicate),
        "byte-identical payload from one source is the same event"
    );

    let moved = unstamped(
        "kis_ws",
        "quote",
        "005930",
        30 * SECOND_NS,
        b"71000|71200|12|9",
    );
    assert_eq!(
        store.check(&key(&moved), 33 * SECOND_NS),
        Ok(Verdict::Accept)
    );
    assert_eq!(store.len(), 2);
}

/// What the fingerprint must distinguish, and what it must ignore.
#[test]
fn the_fingerprint_covers_identity_and_event_time_but_never_ingest_time() {
    let mut store = store();

    // Two ticks with the same payload one second apart are two events. If
    // `occurred_at_ns` left the preimage, the second would vanish as a
    // duplicate — this assertion is what pins it there.
    let earlier = unstamped("kis_ws", "quote", "005930", 30 * SECOND_NS, b"71000|71100");
    let later = unstamped("kis_ws", "quote", "005930", 31 * SECOND_NS, b"71000|71100");
    assert_ne!(
        key(&earlier).fingerprint(),
        key(&later).fingerprint(),
        "occurred_at_ns is part of the fingerprint"
    );
    assert_eq!(store.check(&key(&earlier), 1_000), Ok(Verdict::Accept));
    assert_eq!(store.check(&key(&later), 1_001), Ok(Verdict::Accept));

    // Only the identifier differs.
    let other_instrument = unstamped("kis_ws", "quote", "000660", 30 * SECOND_NS, b"71000|71100");
    assert_ne!(
        key(&earlier).fingerprint(),
        key(&other_instrument).fingerprint()
    );
    assert_eq!(
        store.check(&key(&other_instrument), 1_002),
        Ok(Verdict::Accept)
    );

    // Two stamped events differing only in their source_event_id.
    let first = stamped("dart", "A", Some(0), "disclosure", 10, b"same bytes");
    let second = stamped("dart", "B", Some(0), "disclosure", 10, b"same bytes");
    assert_ne!(key(&first).fingerprint(), key(&second).fingerprint());
    assert_eq!(store.check(&key(&first), 1_003), Ok(Verdict::Accept));
    assert_eq!(store.check(&key(&second), 1_004), Ok(Verdict::Accept));

    // The same event re-ingested much later is still the same event.
    assert_eq!(
        store.check(&key(&earlier), 1_000 + 600 * SECOND_NS),
        Ok(Verdict::Duplicate),
        "ingest time is not an input to the key"
    );
}

/// A correction notice with its own id declares what it replaces.
#[test]
fn a_correction_notice_supersedes_the_original() {
    let mut store = store();
    let original = key(&stamped(
        "dart",
        "20260921000123",
        Some(0),
        "disclosure",
        10 * SECOND_NS,
        b"original",
    ));
    assert_eq!(store.check(&original, 11 * SECOND_NS), Ok(Verdict::Accept));

    let correction_event = EventRef {
        source_id: "dart",
        source_event_id: Some("20260922000456"),
        revision: Some(0),
        supersedes: Some("20260921000123"),
        semantic_kind: "disclosure",
        instrument_id: Some("005930"),
        occurred_at_ns: 20 * SECOND_NS,
        payload_canonical: b"corrected",
    };
    let correction = key(&correction_event);
    assert_eq!(
        store.check(&correction, 21 * SECOND_NS),
        Ok(Verdict::Revision(RevisionOf::Supersedes {
            superseded_event_id: "20260921000123".to_string()
        }))
    );

    let replaced = store.entry(&original).expect("known slot");
    assert_eq!(replaced.disposition, Disposition::Superseded);
    assert_eq!(
        replaced.superseded_by,
        Some("20260922000456".to_string()),
        "the correction chain is recorded on the event it replaces"
    );
    assert_eq!(
        store.check(&correction, 22 * SECOND_NS),
        Ok(Verdict::Duplicate),
        "the correction itself is de-duplicated like any other event"
    );
}

/// Same identity, different bytes, nothing to order them by: conflict, not drop.
#[test]
fn contradicting_payloads_under_one_identity_conflict() {
    let mut store = store();
    let first = key(&stamped(
        "dart",
        "20260921000123",
        Some(0),
        "disclosure",
        10 * SECOND_NS,
        b"{\"amount\":100}",
    ));
    let contradiction = key(&stamped(
        "dart",
        "20260921000123",
        Some(0),
        "disclosure",
        10 * SECOND_NS,
        b"{\"amount\":999}",
    ));
    assert_eq!(store.check(&first, 11 * SECOND_NS), Ok(Verdict::Accept));

    let verdict = store
        .check(&contradiction, 12 * SECOND_NS)
        .expect("classified");
    match &verdict {
        Verdict::Conflict {
            previous_fingerprint,
            current_fingerprint,
        } => {
            assert_eq!(previous_fingerprint, first.fingerprint());
            assert_eq!(current_fingerprint, contradiction.fingerprint());
            assert_ne!(previous_fingerprint, current_fingerprint);
        }
        other => panic!("expected a conflict, got {other:?}"),
    }
    assert_eq!(verdict.code(), "CONFLICT");

    // The same contradiction again merges into the record it already has.
    assert!(matches!(
        store.check(&contradiction, 13 * SECOND_NS),
        Ok(Verdict::Conflict { .. })
    ));

    let evidence = store.conflicts();
    assert_eq!(evidence.len(), 1, "one record per distinct contradiction");
    assert_eq!(evidence[0].count, 2);
    assert_eq!(evidence[0].first_observed_at_ns, 12 * SECOND_NS);
    assert_eq!(evidence[0].last_observed_at_ns, 13 * SECOND_NS);
    assert_eq!(evidence[0].previous_fingerprint, first.fingerprint());
    assert_eq!(evidence[0].current_fingerprint, contradiction.fingerprint());
    assert_eq!(
        store.entry(&first).expect("known slot").disposition,
        Disposition::Conflicted
    );
    assert_eq!(
        MAX_CONFLICT_RECORDS, 1_024,
        "the evidence log is bounded, and the bound is part of the contract"
    );
}

/// Replay must reach the live verdicts, event for event.
#[test]
fn replay_reproduces_the_live_verdicts() {
    let payload_a = b"{\"amount\":100}";
    let payload_b = b"{\"amount\":120}";
    let tape: Vec<(DedupKey, i64)> = vec![
        (
            key(&stamped("dart", "A", Some(0), "disclosure", 10, payload_a)),
            11,
        ),
        (
            key(&stamped("dart", "A", Some(0), "disclosure", 10, payload_a)),
            12,
        ),
        (
            key(&stamped("dart", "A", Some(1), "disclosure", 10, payload_b)),
            13,
        ),
        (
            key(&unstamped("kis_ws", "quote", "005930", 14, b"71000|71100")),
            15,
        ),
        (
            key(&unstamped("kis_ws", "quote", "005930", 14, b"71000|71100")),
            16,
        ),
    ];

    let run = |mut store: DedupStore| -> Vec<Verdict> {
        tape.iter()
            .map(|(dedup_key, at)| store.check(dedup_key, *at).expect("classified"))
            .collect()
    };

    let live = run(store());
    let replay = run(store());
    assert_eq!(live, replay, "one rule, no live/replay switch");
    assert_eq!(
        live,
        vec![
            Verdict::Accept,
            Verdict::Duplicate,
            Verdict::Revision(RevisionOf::SameEvent {
                previous: 0,
                current: 1
            }),
            Verdict::Accept,
            Verdict::Duplicate,
        ]
    );
}

/// Expiry is an explicit, counted operation; `check` never forgets by itself.
#[test]
fn entries_expire_only_through_evict_expired() {
    let mut store = store();
    let quote = key(&unstamped("kis_ws", "quote", "005930", 10, b"71000|71100"));
    let order = key(&stamped(
        "kis_rest",
        "ORD-1",
        Some(0),
        "order",
        10,
        b"filled",
    ));
    store.check(&quote, 1_000).expect("classified");
    store.check(&order, 1_000).expect("classified");

    // Long past the 60s quote TTL: the verdict is still Duplicate, because
    // nothing has evicted it.
    let much_later = 1_000 + 600 * SECOND_NS;
    assert_eq!(
        store.check(&quote, much_later),
        Ok(Verdict::Duplicate),
        "check must not quietly drop an expired entry"
    );
    assert_eq!(store.len(), 2);

    // The TTL is measured from the last sighting and the boundary is inclusive:
    // one nanosecond short keeps the entry, exactly the TTL expires it.
    assert_eq!(
        store
            .evict_expired(much_later + 60 * SECOND_NS - 1)
            .expect("swept"),
        0
    );
    assert_eq!(
        store
            .evict_expired(much_later + 60 * SECOND_NS)
            .expect("swept"),
        1
    );
    assert_eq!(store.len(), 1, "the ledger-class order entry never expires");
    assert!(store.contains_slot(&order));
    assert!(!store.contains_slot(&quote));

    // Once evicted, the same bytes are a new event again — which is exactly
    // why the TTL must outlast the replay window.
    assert_eq!(
        store.check(&quote, much_later + 60 * SECOND_NS),
        Ok(Verdict::Accept)
    );
}

/// Ledger-retention classes may not be given a finite TTL.
#[test]
fn ledger_classes_keep_infinite_retention() {
    for class in LEDGER_RETENTION_CLASSES {
        let mut ttl = default_ttl_by_class();
        ttl.insert(class.to_string(), SECOND_NS);
        assert!(matches!(
            DedupStore::new(ttl),
            Err(FeedError::LedgerClassTtlNotInfinite { .. })
        ));
    }
    assert!(matches!(
        DedupStore::new(BTreeMap::from([("quote".to_string(), -1_i64)])),
        Err(FeedError::NegativeTtl { .. })
    ));
}

/// An undeclared class is a registry gap, not a licence to pick a retention —
/// and it is refused before the store's clock moves.
#[test]
fn an_undeclared_semantic_class_is_refused() {
    let mut store = store();
    let known = key(&stamped("kis_ws", "E-1", Some(0), "quote", 10, b"x"));
    let unknown = key(&stamped("kis_ws", "E-2", Some(0), "halt_notice", 10, b"x"));

    store.check(&known, 5_000).expect("classified");
    assert_eq!(
        store.check(&unknown, 4_000),
        Err(FeedError::UnknownDedupClass("halt_notice".to_string())),
        "the class is validated before the clock is consulted"
    );
    assert_eq!(
        store.check(&known, 5_000),
        Ok(Verdict::Duplicate),
        "the refused event left the store untouched"
    );
}

/// Shapes that would silently lose information are refused at key construction.
#[test]
fn malformed_events_are_refused() {
    let base = stamped("dart", "A", Some(0), "disclosure", 10, b"x");

    assert!(matches!(
        DedupKey::from_event(&EventRef {
            source_id: "  ",
            ..base
        }),
        Err(FeedError::BlankField("EventRef::source_id"))
    ));
    assert!(matches!(
        DedupKey::from_event(&EventRef {
            semantic_kind: "",
            ..base
        }),
        Err(FeedError::BlankField("EventRef::semantic_kind"))
    ));
    assert!(matches!(
        DedupKey::from_event(&EventRef {
            instrument_id: Some(" "),
            ..base
        }),
        Err(FeedError::BlankField("EventRef::instrument_id"))
    ));
    assert!(matches!(
        DedupKey::from_event(&EventRef {
            source_event_id: None,
            ..base
        }),
        Err(FeedError::RevisionWithoutEventId { .. })
    ));
    assert!(matches!(
        DedupKey::from_event(&EventRef {
            source_event_id: None,
            revision: None,
            payload_canonical: b"",
            ..base
        }),
        Err(FeedError::EmptyFingerprintPayload { .. })
    ));
    assert!(matches!(
        DedupKey::from_event(&EventRef {
            source_event_id: None,
            revision: None,
            supersedes: Some("A"),
            ..base
        }),
        Err(FeedError::SupersedesWithoutEventId { .. })
    ));
    assert!(matches!(
        DedupKey::from_event(&EventRef {
            supersedes: Some("A"),
            ..base
        }),
        Err(FeedError::SelfSupersedingEvent { .. })
    ));

    let mut store = store();
    store.check(&key(&base), 1_000).expect("classified");
    assert!(matches!(
        store.check(&key(&base), 999),
        Err(FeedError::ClockWentBackward { .. })
    ));
}

/// A `DedupKey` may not be deserialized past its constructor.
#[test]
fn a_dedup_key_cannot_be_smuggled_in_through_serde() {
    let valid = key(&stamped("dart", "A", Some(0), "disclosure", 10, b"x"));
    let json = serde_json::to_string(&valid).expect("serializable");
    let round: DedupKey = serde_json::from_str(&json).expect("round trip");
    assert_eq!(round, valid);

    let blank_source = json.replace("\"dart\"", "\"  \"");
    assert!(
        serde_json::from_str::<DedupKey>(&blank_source).is_err(),
        "a blank source_id must not deserialize"
    );

    let bad_fingerprint = json.replace(valid.fingerprint(), "NOTAHASH");
    assert!(
        serde_json::from_str::<DedupKey>(&bad_fingerprint).is_err(),
        "a malformed fingerprint must not deserialize"
    );

    let unknown_field = json.replace("{\"source_id\"", "{\"surprise\":1,\"source_id\"");
    assert!(
        serde_json::from_str::<DedupKey>(&unknown_field).is_err(),
        "an unknown field means the writer and the reader disagree"
    );
}

/// A snapshot round trip keeps every verdict the store would have given.
#[test]
fn snapshot_round_trip_preserves_the_store() {
    let mut live = store();
    let disclosure = key(&stamped("dart", "A", Some(1), "disclosure", 10, b"x"));
    let quote = key(&unstamped("kis_ws", "quote", "005930", 10, b"71000|71100"));
    let contradiction = key(&stamped("dart", "A", Some(1), "disclosure", 10, b"y"));
    live.check(&disclosure, 1_000).expect("classified");
    live.check(&quote, 1_100).expect("classified");
    live.check(&contradiction, 1_200).expect("classified");

    let bytes = live.snapshot().expect("serializable");
    let mut restored = DedupStore::restore(&bytes).expect("round trip");

    assert_eq!(restored.len(), live.len());
    assert_eq!(restored.ttl_by_class(), live.ttl_by_class());
    assert_eq!(restored.conflicts(), live.conflicts());
    assert_eq!(restored.entry(&disclosure), live.entry(&disclosure));
    assert_eq!(
        restored.check(&disclosure, 2_000),
        Ok(Verdict::Duplicate),
        "a restored store still suppresses what it had already seen"
    );
    assert_eq!(
        restored.check(&quote, 2_100),
        Ok(Verdict::Duplicate),
        "content fingerprints survive the round trip"
    );
}

/// A snapshot that cannot be trusted is an error, never an empty store.
#[test]
fn restore_refuses_a_corrupt_snapshot() {
    let mut live = store();
    live.check(
        &key(&stamped("dart", "A", Some(0), "disclosure", 10, b"x")),
        1_000,
    )
    .expect("classified");
    let bytes = live.snapshot().expect("serializable");
    assert!(DedupStore::restore(&bytes).is_ok());

    let corrupt = |mutate: &dyn Fn(&mut serde_json::Value)| -> FeedError {
        let mut wire: serde_json::Value = serde_json::from_slice(&bytes).expect("valid json");
        mutate(&mut wire);
        DedupStore::restore(&serde_json::to_vec(&wire).expect("serializable"))
            .expect_err("must be refused")
    };

    assert!(matches!(
        DedupStore::restore(&bytes[..bytes.len() / 2]),
        Err(FeedError::DedupStoreCorrupt(_))
    ));
    assert!(matches!(
        corrupt(&|wire| wire["version"] = serde_json::json!(7)),
        FeedError::DedupStoreCorrupt(_)
    ));
    assert!(
        matches!(
            corrupt(&|wire| {
                let first = wire["entries"][0].clone();
                wire["entries"] = serde_json::json!([first.clone(), first]);
            }),
            FeedError::DedupStoreCorrupt(_)
        ),
        "one slot cannot hold two entries"
    );
    assert!(
        matches!(
            corrupt(&|wire| wire["entries"][0]["entry"]["max_revision"] = serde_json::Value::Null),
            FeedError::DedupStoreCorrupt(_)
        ),
        "a stamped slot without a revision contradicts itself"
    );
    assert!(matches!(
        corrupt(
            &|wire| wire["entries"][0]["entry"]["fingerprint_hex"] = serde_json::json!("NOTAHASH")
        ),
        FeedError::DedupStoreCorrupt(_)
    ));
    assert!(matches!(
        corrupt(&|wire| wire["ttl_by_class"] = serde_json::json!({ "order": 5_i64 })),
        FeedError::DedupStoreCorrupt(_)
    ));
    assert!(
        matches!(
            corrupt(&|wire| wire["clock_ns"] = serde_json::Value::Null),
            FeedError::DedupStoreCorrupt(_)
        ),
        "entries without the instant they were observed at cannot be aged"
    );
    assert!(
        matches!(
            corrupt(&|wire| wire["clock_ns"] = serde_json::json!(0)),
            FeedError::DedupStoreCorrupt(_)
        ),
        "a clock behind the state it describes cannot age it"
    );
    assert!(
        matches!(
            corrupt(&|wire| wire["unexpected"] = serde_json::json!(true)),
            FeedError::DedupStoreCorrupt(_)
        ),
        "an unknown field means the writer and the reader disagree"
    );
    assert!(
        matches!(
            corrupt(&|wire| wire["entries"][0]["entry"]["last_seen_ns"] = serde_json::json!(0)),
            FeedError::DedupStoreCorrupt(_)
        ),
        "an entry cannot have been last seen before it was first seen"
    );
}

/// Contract strings stay stable.
#[test]
fn contract_codes_are_stable() {
    assert_eq!(Verdict::Accept.code(), "ACCEPT");
    assert_eq!(Verdict::Duplicate.code(), "DUPLICATE");
    assert_eq!(
        Verdict::Revision(RevisionOf::SameEvent {
            previous: 0,
            current: 1
        })
        .code(),
        "REVISION"
    );
    assert_eq!(
        Disposition::ALL.map(Disposition::code),
        [
            "ACCEPTED",
            "DUPLICATE",
            "REVISED",
            "CONFLICTED",
            "SUPERSEDED"
        ]
    );
    assert_eq!(
        LEDGER_RETENTION_CLASSES,
        ["order", "fill", "corporate_action"]
    );
    assert_eq!(default_ttl_by_class().values().copied().max(), Some(0));
}

/// S8 E-5b: the store's slots are keyed by instrument id, so the snapshot says
/// which [`IdScheme`] it holds and a foreign one is refused.
///
/// Restoring across schemes has no loud failure of its own — the store would
/// simply start suppressing nothing and admitting everything it had already
/// seen, which reads as a healthy feed.
#[test]
fn snapshots_carry_their_id_scheme_and_refuse_the_other_one() {
    let mut ttl = default_ttl_by_class();
    ttl.insert("quote".to_string(), 60 * SECOND_NS);

    let mut raw = DedupStore::new(ttl.clone()).expect("valid ttl table");
    assert_eq!(raw.id_scheme(), IdScheme::Raw, "raw is today's default");
    let key = DedupKey::from_event(&stamped(
        "kis",
        "e1",
        Some(0),
        "quote",
        SECOND_NS,
        b"payload",
    ))
    .expect("key");
    assert_eq!(
        raw.check(&key, SECOND_NS).expect("accepts"),
        Verdict::Accept
    );
    let raw_bytes = raw.snapshot().expect("serializable");

    let canonical = DedupStore::with_id_scheme(ttl, IdScheme::Canonical).expect("valid ttl table");
    assert_eq!(canonical.id_scheme(), IdScheme::Canonical);
    let canonical_bytes = canonical.snapshot().expect("serializable");

    assert_eq!(
        DedupStore::restore(&raw_bytes)
            .expect("round trip")
            .id_scheme(),
        IdScheme::Raw
    );
    assert_eq!(
        DedupStore::restore_as(&canonical_bytes, IdScheme::Canonical)
            .expect("round trip")
            .id_scheme(),
        IdScheme::Canonical
    );

    for (bytes, expected) in [
        (&raw_bytes, IdScheme::Canonical),
        (&canonical_bytes, IdScheme::Raw),
    ] {
        let err =
            DedupStore::restore_as(bytes, expected).expect_err("a foreign id scheme is refused");
        match err {
            FeedError::DedupStoreCorrupt(detail) => assert!(detail.contains("id"), "{detail}"),
            other => panic!("{other:?}"),
        }
    }

    // The version moved with the field, and there is still no empty fallback.
    assert_eq!(stock_feed::dedup::SNAPSHOT_VERSION, 2);
    let mut wire: serde_json::Value = serde_json::from_slice(&raw_bytes).expect("valid json");
    wire["version"] = serde_json::json!(1);
    assert!(matches!(
        DedupStore::restore(&serde_json::to_vec(&wire).expect("serializable")),
        Err(FeedError::DedupStoreCorrupt(_))
    ));
}
