//! Golden: the `SECURITY` record family (a FIGI attached to an instrument,
//! `plan/DAT.md` DAT-30) and the committed US ledger reading as it did.
//!
//! A FIGI is an alias with its own window, never the id: the instrument keeps
//! its id when its FIGI is learned later, a ticker query never answers with a
//! FIGI record, and two instruments claiming one FIGI at one instant come back
//! as two (a contradiction the caller reports), not a winner.

mod common;

use common::{DAY, Draft, PROVIDER, day, id};
use stock_domain::market::MarketId;
use stock_symbol::InstrumentClass;
use stock_symbol::arrow_io;
use stock_symbol::event::{Alias, EventKind, ListingEvent, RecordKind};
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::{SecurityScheme, Venue};

fn figi(event_id: &'static str, instrument: u32, code: &str, from: i64) -> Draft {
    let mut draft = Draft::listed(
        event_id,
        &id(MarketId::Us, instrument),
        Venue::Nas,
        "SQ",
        from,
    );
    draft = draft.kind(EventKind::SecurityMapped);
    draft.alias = Alias::Security {
        scheme: SecurityScheme::FigiShareClass,
        security_code: code.to_string(),
    };
    draft
}

#[test]
fn a_figi_record_round_trips_and_is_found_by_its_code_only() {
    let block = id(MarketId::Us, 7);
    let events: Vec<ListingEvent> = vec![
        Draft::listed("sq", &block, Venue::Nys, "SQ", day(0))
            .kind(EventKind::Listed)
            .until(day(100))
            .build(),
        Draft::listed("xyz", &block, Venue::Nys, "XYZ", day(100)).build(),
        // The FIGI is learned later than the first listing: same id, no split.
        figi("figi", 7, "BBG001TFLWL5", day(30)).build(),
    ];
    let batch = arrow_io::to_batch(&events).expect("to_batch");
    let back = arrow_io::from_batch(&batch).expect("from_batch");
    assert_eq!(back, events, "the wire round trip is exact");
    let wire = back[2].to_wire();
    assert_eq!(
        (
            wire.record_kind,
            wire.namespace.as_str(),
            wire.alias.as_str()
        ),
        (RecordKind::Security, "FIGI_SHARE_CLASS", "BBG001TFLWL5")
    );

    let master = SymbolMaster::replay(events).expect("replay");
    let found = |at: i64| {
        master.security_instruments(PROVIDER, SecurityScheme::FigiShareClass, "BBG001TFLWL5", at)
    };
    assert_eq!(found(day(150)), vec![block.clone()]);
    assert!(
        found(day(10)).is_empty(),
        "before the FIGI window: unknown, not guessed"
    );
    assert!(
        master
            .security_instruments(
                PROVIDER,
                SecurityScheme::FigiComposite,
                "BBG001TFLWL5",
                day(150)
            )
            .is_empty(),
        "another scheme is another namespace"
    );
    // A ticker query never answers with the FIGI record.
    assert_eq!(
        master.resolve(&ResolveQuery::any_venue(PROVIDER, "BBG001TFLWL5", day(150))),
        Resolution::Unknown
    );
    // The rename keeps the id.
    let at = |s: &str, t: i64| {
        master
            .resolve(&ResolveQuery::any_venue(PROVIDER, s, t))
            .instrument()
            .cloned()
    };
    assert_eq!(at("SQ", day(50)), Some(block.clone()));
    assert_eq!(at("XYZ", day(150)), Some(block));
    assert_eq!(at("SQ", day(150)), None);
}

#[test]
fn a_figi_record_is_validated_like_every_other_alias() {
    // SECURITY_MAPPED on a ticker alias, and an issuer kind on a FIGI alias: refused.
    let wrong_alias = Draft::listed("x", &id(MarketId::Us, 1), Venue::Nas, "SQ", day(0))
        .kind(EventKind::SecurityMapped)
        .try_build();
    assert!(wrong_alias.is_err());
    let wrong_kind = figi("y", 1, "BBG000000001", day(0))
        .kind(EventKind::IssuerMapped)
        .try_build();
    assert!(wrong_kind.is_err());
    // Unmapping closes a window, so it has to end.
    let open_unmap = figi("z", 1, "BBG000000001", day(0))
        .kind(EventKind::SecurityUnmapped)
        .try_build();
    assert!(open_unmap.is_err());
    assert!(
        figi("z", 1, "BBG000000001", day(0))
            .kind(EventKind::SecurityUnmapped)
            .until(day(0) + DAY)
            .try_build()
            .is_ok()
    );
    // An unknown scheme on the wire is refused, not stored.
    assert!(Alias::from_wire(RecordKind::Security, "CUSIP", "123456789").is_err());
}

#[test]
fn two_instruments_claiming_one_figi_at_one_instant_are_both_reported() {
    let events = vec![
        figi("a", 1, "BBG000000009", day(0)).build(),
        figi("b", 2, "BBG000000009", day(0)).build(),
    ];
    let master = SymbolMaster::replay(events).expect("replay");
    assert_eq!(
        master.security_instruments(
            PROVIDER,
            SecurityScheme::FigiShareClass,
            "BBG000000009",
            day(1)
        ),
        vec![id(MarketId::Us, 1), id(MarketId::Us, 2)]
    );
}

/// Every way an event of `events` must resolve in their replay, as violations
/// (empty = the ledger reads as written): a listing at its window start, a class
/// on its instrument, a FIGI to exactly its instrument. A superseded event
/// (a `MAPPING_CORRECTED` moved its window, e.g. a same-issuer link onto the
/// surviving id) must resolve to the instrument of the event that replaced it —
/// so a correction that did not land is caught too.
fn reconcile(events: &[ListingEvent]) -> (usize, Vec<String>) {
    let master = SymbolMaster::replay(events.to_vec()).expect("replay");
    assert_eq!(master.events().len(), events.len());
    let by_supersedes: std::collections::HashMap<&str, &ListingEvent> = events
        .iter()
        .filter_map(|e| e.supersedes().map(|target| (target, e)))
        .collect();
    let owner = |event: &ListingEvent| {
        let mut at = event;
        while master.is_superseded(at.event_id()) {
            match by_supersedes.get(at.event_id()) {
                Some(next) => at = next,
                None => break,
            }
        }
        at.instrument().clone()
    };
    let mut listings = 0;
    let mut violations = Vec::new();
    for event in events {
        let want = owner(event);
        let from = event.valid_from_ns();
        if let Some(venue) = event.alias().venue() {
            listings += 1;
            let query =
                ResolveQuery::at_venue(event.provider_id(), venue, event.alias().value(), from);
            let got = master.resolve(&query).instrument().cloned();
            if got.as_ref() != Some(&want) {
                violations.push(format!(
                    "{} resolves to {got:?}, not {want}",
                    event.event_id()
                ));
            }
        } else if let Some(class) = event.alias().class() {
            let got = master.instrument_classes(event.provider_id(), &want, from);
            if got != vec![class] {
                violations.push(format!("{}: {want} classes {got:?}", event.event_id()));
            }
        } else if let Alias::Security {
            scheme,
            security_code,
        } = event.alias()
        {
            let got =
                master.security_instruments(event.provider_id(), *scheme, security_code, from);
            if got != vec![want.clone()] {
                violations.push(format!(
                    "{}: {security_code} names {got:?}, not {want}",
                    event.event_id()
                ));
            }
        }
    }
    (listings, violations)
}

/// The ACY case without the lake (2026-10-10): a dead id's ticker history moved
/// onto the surviving id by `MAPPING_CORRECTED` events (same alias, same
/// `valid_from`). The old check — every listing resolves to its **own**
/// instrument — fails on it; [`reconcile`] passes, and reports a correction that
/// does not restate the window it replaces.
#[test]
fn a_linked_history_resolves_to_the_surviving_id() {
    let dead = id(MarketId::Us, 1);
    let survivor = id(MarketId::Us, 2);
    let originals = vec![
        Draft::listed("acy", &dead, Venue::Ams, "ACY", day(0))
            .until(day(10))
            .build(),
        Draft::class("acy-class", &dead, InstrumentClass::Stock, day(0)).build(),
        figi("acy-figi", 1, "BBG000000077", day(0))
            .until(day(20))
            .build(),
        Draft::listed("mpu", &survivor, Venue::Ams, "MPU", day(30)).build(),
    ];
    let link = |target: &'static str, e: &ListingEvent, event_id: &'static str| {
        let mut draft = Draft::listed(event_id, &survivor, Venue::Ams, "ACY", e.valid_from_ns())
            .kind(EventKind::MappingCorrected)
            .revision(1)
            .ingested(day(40))
            .supersedes(target);
        draft.alias = e.alias().clone();
        if let Some(to) = e.valid_to_ns() {
            draft = draft.until(to);
        }
        draft.build()
    };
    let corrections = [
        link("acy", &originals[0], "link-acy"),
        link("acy-class", &originals[1], "link-class"),
        link("acy-figi", &originals[2], "link-figi"),
    ];
    let mut events = originals.clone();
    events.extend(corrections.iter().cloned());

    // The pre-2026-10-10 loop: ACY at its start no longer resolves to the dead id.
    let master = SymbolMaster::replay(events.clone()).expect("replay");
    let acy = ResolveQuery::at_venue(PROVIDER, Venue::Ams, "ACY", day(0));
    assert_eq!(master.resolve(&acy).instrument(), Some(&survivor));
    assert_ne!(
        master.resolve(&acy).instrument(),
        Some(originals[0].instrument())
    );

    let (listings, violations) = reconcile(&events);
    assert_eq!(listings, 3);
    assert!(violations.is_empty(), "{violations:#?}");

    // A correction that does not restate the window it replaces (here it starts a day
    // late) leaves ACY's start resolving to nothing: reported, not passed.
    let mut late = originals;
    let shifted = Draft::listed("link-acy", &survivor, Venue::Ams, "ACY", day(1))
        .kind(EventKind::MappingCorrected)
        .revision(1)
        .ingested(day(40))
        .supersedes("acy")
        .until(day(10))
        .build();
    late.extend([shifted, corrections[1].clone(), corrections[2].clone()]);
    let (_, violations) = reconcile(&late);
    assert_eq!(violations.len(), 1, "{violations:#?}");
    assert!(
        violations[0].starts_with("acy resolves to None"),
        "{violations:#?}"
    );
}

/// The committed US ledger (`data/lake/canonical/symbol_master/market=US`, the
/// CURRENT generation — us-history, us-link and the daily applies included):
/// every row survives the wire round trip unchanged, the replay holds every
/// event, the `SECURITY` family is there, and [`reconcile`] finds nothing.
/// Skipped (and says so) where the repository has no lake — the release gate's
/// worktree has none, so [`a_linked_history_resolves_to_the_surviving_id`]
/// carries the case there.
#[test]
fn the_committed_us_ledger_reads_as_written() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/lake/canonical");
    let periods = match arrow_io::committed_periods(&root, MarketId::Us) {
        Ok(periods) if !periods.is_empty() => periods,
        _ => {
            eprintln!(
                "skip: no committed US symbol master under {}",
                root.display()
            );
            return;
        }
    };
    let mut events = Vec::new();
    for period in &periods {
        let read = arrow_io::read(&root, MarketId::Us, period).expect("read");
        assert!(read.quarantined.is_empty(), "{period}: quarantined files");
        events.extend(read.events);
    }
    assert!(
        events
            .iter()
            .any(|e| e.alias().record_kind() == RecordKind::Security),
        "the committed ledger carries the SECURITY family since the us-history promotion"
    );
    let batch = arrow_io::to_batch(&events).expect("to_batch");
    assert_eq!(arrow_io::from_batch(&batch).expect("from_batch"), events);

    let (listings, violations) = reconcile(&events);
    assert!(listings > 0);
    assert!(
        violations.is_empty(),
        "{} violations, first {:#?}",
        violations.len(),
        &violations[..violations.len().min(10)]
    );
    eprintln!(
        "US ledger: {} events, {listings} listings resolve to their owner",
        events.len()
    );
}
