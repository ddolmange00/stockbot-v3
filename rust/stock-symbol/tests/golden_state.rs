//! Golden: the listing state as known at an instant (`state.rs`, T4.6 2026-10-18).
//!
//! Every fixture mirrors a shape the committed US/KR masters hold (read
//! 2026-10-18, generation 14 / 5): a closing restatement from a filing (QRVO,
//! CCO), a rename that continues the id under a new ticker (PSKY → SKYD), a
//! venue move (DDS NYS → TXSE), a history window imported with its end
//! (`massive-reference … end=bootstrap`), the bootstrap hand-over, the KR
//! board-appearance delisting, a correction of a wrong closing, and a ticker the
//! ledger never named.

mod common;

use common::{DAY, day, id};
use stock_domain::market::MarketId;
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::id::CanonicalId;
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{ResolveQuery, Resolver};
use stock_symbol::state::{ListingState, Successor, ends_listing};
use stock_symbol::venue::Venue;

const PROVIDER: &str = "kis";
/// A session's regular open, 13.5 h after the day's 00:00 edge.
const OPEN: i64 = 13 * 3_600 * 1_000_000_000 + 1_800 * 1_000_000_000;
/// Known long after every fixture event.
const LATER: i64 = i64::MAX / 2;

/// One listing event with every clock explicit: occurred = available = `at`, ingested = `seen`.
#[allow(clippy::too_many_arguments)]
fn event(
    event_id: &str,
    revision: u32,
    kind: EventKind,
    instrument: &CanonicalId,
    venue: Venue,
    symbol: &str,
    window: (i64, Option<i64>),
    clocks: (i64, i64),
    source: (&str, &str),
    supersedes: Option<&str>,
) -> ListingEvent {
    ListingEvent::new(NewListingEvent {
        event_id: event_id.to_string(),
        revision,
        kind,
        instrument: instrument.clone(),
        provider_id: PROVIDER.to_string(),
        alias: Alias::Venue {
            venue,
            provider_symbol: symbol.to_string(),
        },
        valid_from_ns: window.0,
        valid_to_ns: window.1,
        source_id: source.0.to_string(),
        source_revision: source.1.to_string(),
        occurred_at_ns: clocks.0,
        available_at_ns: clocks.0,
        ingested_at_ns: clocks.1,
        supersedes: supersedes.map(str::to_string),
    })
    .expect("fixture event is valid")
}

/// The bootstrap window of `symbol` on `venue`, open from `day(0)`.
fn bootstrap(event_id: &str, instrument: &CanonicalId, venue: Venue, symbol: &str) -> ListingEvent {
    event(
        event_id,
        0,
        EventKind::Listed,
        instrument,
        venue,
        symbol,
        (day(0), None),
        (day(0), day(0)),
        (
            "universe-bootstrap",
            "nasdaqtrader_symbol_directory@20261002",
        ),
        None,
    )
}

/// The restatement that closes a bootstrap window at `to` (revision 1, same record key).
#[allow(clippy::too_many_arguments)]
fn closing(
    event_id: &str,
    kind: EventKind,
    instrument: &CanonicalId,
    venue: Venue,
    symbol: &str,
    to: i64,
    seen: i64,
    source: (&str, &str),
) -> ListingEvent {
    event(
        event_id,
        1,
        kind,
        instrument,
        venue,
        symbol,
        (day(0), Some(to)),
        (to, seen),
        source,
        None,
    )
}

fn us_master() -> SymbolMaster {
    let qrvo = id(MarketId::Us, 1);
    let psky = id(MarketId::Us, 2);
    let dds = id(MarketId::Us, 3);
    let gone = id(MarketId::Us, 4);
    let handed = id(MarketId::Us, 5);
    let renamed_import = id(MarketId::Us, 6);
    let twice_a = id(MarketId::Us, 7);
    let twice_b = id(MarketId::Us, 8);
    let wrong = id(MarketId::Us, 9);
    SymbolMaster::replay(vec![
        // QRVO: closed by an 8-K at day 30, ingested the next day.
        bootstrap("qrvo-0", &qrvo, Venue::Nas, "QRVO"),
        closing(
            "qrvo-1",
            EventKind::Delisted,
            &qrvo,
            Venue::Nas,
            "QRVO",
            day(30),
            day(31),
            ("sec-8k", "sec-8k:0000950103-26-015180"),
        ),
        // PSKY: renamed to SKYD on NYS at day 20; one id across both tickers.
        bootstrap("psky-0", &psky, Venue::Nas, "PSKY"),
        closing(
            "psky-1",
            EventKind::Renamed,
            &psky,
            Venue::Nas,
            "PSKY",
            day(20),
            day(21),
            ("sec-8k", "sec-8k:0001104659-26-113913"),
        ),
        event(
            "skyd-0",
            0,
            EventKind::Renamed,
            &psky,
            Venue::Nys,
            "SKYD",
            (day(20), None),
            (day(20), day(21)),
            ("sec-8k", "sec-8k:0001104659-26-113913"),
            None,
        ),
        // DDS: moved NYS → TXSE at day 20, the ticker kept.
        bootstrap("dds-0", &dds, Venue::Nys, "DDS"),
        closing(
            "dds-1",
            EventKind::VenueRemoved,
            &dds,
            Venue::Nys,
            "DDS",
            day(20),
            day(22),
            ("sec-8k", "sec-8k:0001104659-26-108945"),
        ),
        event(
            "dds-txse",
            0,
            EventKind::VenueAdded,
            &dds,
            Venue::Txse,
            "DDS",
            (day(20), None),
            (day(20), day(22)),
            ("sec-8k", "sec-8k:0001104659-26-108945"),
            None,
        ),
        // GONE: a history window imported with its end at the bootstrap, no bootstrap window
        // (outside the roster's filter) — the end is the import's cut, not a closing.
        event(
            "gone-h",
            0,
            EventKind::Listed,
            &gone,
            Venue::Nas,
            "GONE",
            (day(-100), Some(day(0))),
            (day(-100), day(0)),
            (
                "massive-reference",
                "massive:us_identity#start=censored;end=bootstrap",
            ),
            None,
        ),
        // HAND: the same history cut, then the bootstrap window — listed.
        event(
            "hand-h",
            0,
            EventKind::Listed,
            &handed,
            Venue::Nas,
            "HAND",
            (day(-100), Some(day(0))),
            (day(-100), day(0)),
            (
                "massive-reference",
                "massive:us_identity#start=censored;end=bootstrap",
            ),
            None,
        ),
        bootstrap("hand-0", &handed, Venue::Nas, "HAND"),
        // RNMD: a RENAMED window imported with its end (`end=lastseen`) — how it began, not why
        // it ended.
        event(
            "rnmd-h",
            0,
            EventKind::Renamed,
            &renamed_import,
            Venue::Nas,
            "RNMD",
            (day(-50), Some(day(-5))),
            (day(-50), day(0)),
            (
                "massive-reference",
                "massive:us_identity#start=approx;end=lastseen",
            ),
            None,
        ),
        // TWO: one ticker on two venues for two instruments at once — a contradiction.
        bootstrap("two-a", &twice_a, Venue::Nas, "TWO"),
        bootstrap("two-b", &twice_b, Venue::Nys, "TWO"),
        // WRNG: closed at day 30 by mistake (ingested day 31), the closing corrected at day 35.
        bootstrap("wrng-0", &wrong, Venue::Nas, "WRNG"),
        closing(
            "wrng-1",
            EventKind::Delisted,
            &wrong,
            Venue::Nas,
            "WRNG",
            day(30),
            day(31),
            (
                "us-identity-archive",
                "us_identity_archive@d30#delisted=absent",
            ),
        ),
        event(
            "wrng-fix",
            2,
            EventKind::MappingCorrected,
            &wrong,
            Venue::Nas,
            "WRNG",
            (day(0), None),
            (day(35), day(35)),
            ("us-identity-archive", "correction"),
            Some("wrng-1"),
        ),
    ])
    .expect("the fixture ledger replays")
}

#[test]
fn a_filing_closed_listing_is_closed_with_its_evidence_and_open_before() {
    let master = us_master();
    let known = master.listings_known_at(PROVIDER, LATER);
    assert!(matches!(
        known.state("QRVO", day(29) + OPEN),
        ListingState::Open { .. }
    ));
    let state = known.state("QRVO", day(30) + OPEN);
    let ListingState::Closed { window, closing } = &state else {
        panic!("{state:?}");
    };
    assert_eq!(window.valid_to_ns, Some(day(30)));
    assert_eq!(window.venue, "NAS");
    assert_eq!(closing.kind, EventKind::Delisted);
    assert_eq!(closing.source_id, "sec-8k");
    assert_eq!(closing.source_revision, "sec-8k:0000950103-26-015180");
    assert_eq!(closing.available_at_ns, day(30));
    assert_eq!(closing.ingested_at_ns, day(31));
    assert!(state.is_closed());
    assert_eq!(state.code(), "CLOSED");
    assert!(
        state
            .reason(PROVIDER, "QRVO", day(30) + OPEN)
            .contains("sec-8k:0000950103-26-015180")
    );
}

#[test]
fn a_closing_not_known_yet_leaves_the_listing_open() {
    // Asked on day 30 evening, before the closing was ingested on day 31: the window the ledger
    // held then was the open bootstrap window — the closing is never read back into that answer.
    let master = us_master();
    let before = master.listings_known_at(PROVIDER, day(30) + 20 * 3_600 * 1_000_000_000);
    let state = before.state("QRVO", day(30) + OPEN);
    assert!(matches!(state, ListingState::Open { .. }), "{state:?}");
    let after = master.listings_known_at(PROVIDER, day(31));
    assert!(after.state("QRVO", day(30) + OPEN).is_closed());
}

#[test]
fn a_rename_continues_the_id_under_the_new_ticker() {
    let master = us_master();
    let known = master.listings_known_at(PROVIDER, LATER);
    let state = known.state("PSKY", day(25) + OPEN);
    let ListingState::Continued {
        window,
        closing,
        successors,
    } = &state
    else {
        panic!("{state:?}");
    };
    assert_eq!(window.symbol, "PSKY");
    assert_eq!(closing.kind, EventKind::Renamed);
    assert_eq!(
        successors,
        &vec![Successor {
            symbol: "SKYD".to_string(),
            venue: "NYS".to_string(),
            valid_from_ns: day(20),
        }]
    );
    assert!(state.is_closed());
    assert!(matches!(
        known.state("SKYD", day(25) + OPEN),
        ListingState::Open { .. }
    ));
    // Before the rename PSKY is open and SKYD is not a ticker yet.
    assert!(matches!(
        known.state("PSKY", day(19) + OPEN),
        ListingState::Open { .. }
    ));
    assert_eq!(known.state("SKYD", day(19) + OPEN), ListingState::Unknown);
}

#[test]
fn a_venue_move_keeps_the_ticker_open_on_the_new_venue() {
    let master = us_master();
    let known = master.listings_known_at(PROVIDER, LATER);
    let state = known.state("DDS", day(25) + OPEN);
    let ListingState::Open { window } = &state else {
        panic!("{state:?}");
    };
    assert_eq!(window.venue, "TXSE");
    assert!(!state.is_closed());
}

#[test]
fn an_end_carried_by_an_import_is_not_a_closing() {
    let master = us_master();
    let known = master.listings_known_at(PROVIDER, LATER);
    for symbol in ["GONE", "RNMD"] {
        let state = known.state(symbol, day(10) + OPEN);
        assert!(
            matches!(state, ListingState::EndedUnstated { .. }),
            "{symbol}: {state:?}"
        );
        assert!(!state.is_closed(), "{symbol}");
    }
    // The bootstrap hand-over: the history window ends where the bootstrap window begins.
    assert!(matches!(
        known.state("HAND", day(10) + OPEN),
        ListingState::Open { .. }
    ));
    assert!(!ends_listing(EventKind::Renamed, false));
    assert!(ends_listing(EventKind::Renamed, true));
    assert!(ends_listing(EventKind::Delisted, false));
    assert!(!ends_listing(EventKind::Listed, true));
}

#[test]
fn a_ticker_never_named_or_not_listed_yet_is_unknown() {
    let master = us_master();
    let known = master.listings_known_at(PROVIDER, LATER);
    assert_eq!(known.state("ZZZZ", day(10)), ListingState::Unknown);
    assert_eq!(known.state("SKYD", day(-1)), ListingState::Unknown);
    // Another provider's naming is not this reader's.
    let other = master.listings_known_at("massive", LATER);
    assert_eq!(other.state("QRVO", day(30) + OPEN), ListingState::Unknown);
}

#[test]
fn two_instruments_on_one_ticker_are_reported_not_picked() {
    let master = us_master();
    let known = master.listings_known_at(PROVIDER, LATER);
    let state = known.state("TWO", day(10));
    let ListingState::Ambiguous { instruments } = &state else {
        panic!("{state:?}");
    };
    assert_eq!(instruments.len(), 2);
    assert!(!state.is_closed());
}

#[test]
fn a_corrected_closing_is_read_as_the_ledger_stood_at_each_instant() {
    let master = us_master();
    // Between the wrong closing (ingested day 31) and its correction (day 35): closed.
    let between = master.listings_known_at(PROVIDER, day(33));
    assert!(between.state("WRNG", day(32) + OPEN).is_closed());
    // After the correction: open, as the replay says.
    let after = master.listings_known_at(PROVIDER, LATER);
    assert!(matches!(
        after.state("WRNG", day(32) + OPEN),
        ListingState::Open { .. }
    ));
}

#[test]
fn open_agrees_with_the_resolver_on_the_whole_ledger() {
    let master = us_master();
    let known = master.listings_known_at(PROVIDER, LATER);
    for symbol in [
        "QRVO", "PSKY", "SKYD", "DDS", "GONE", "HAND", "RNMD", "TWO", "WRNG", "ZZZZ",
    ] {
        for at in [
            day(-1),
            day(10),
            day(19) + OPEN,
            day(25) + OPEN,
            day(32) + OPEN,
        ] {
            let state = known.state(symbol, at);
            let resolved = master.resolve(&ResolveQuery::any_venue(PROVIDER, symbol, at));
            assert_eq!(
                matches!(state, ListingState::Open { .. }),
                resolved.code() == "RESOLVED",
                "{symbol} at {at}: {state:?} vs {resolved:?}"
            );
            if let (ListingState::Open { window }, Some(instrument)) =
                (&state, resolved.instrument())
            {
                assert_eq!(&window.instrument, instrument);
            }
        }
    }
}

#[test]
fn a_kr_board_appearance_delisting_is_closed() {
    let name = id(MarketId::Kr, 1);
    let master = SymbolMaster::replay(vec![
        event(
            "kr-0",
            0,
            EventKind::Listed,
            &name,
            Venue::Krx,
            "196490",
            (day(-300), None),
            (day(0), day(0)),
            ("universe-bootstrap", "kis_sector_master@20261003"),
            None,
        ),
        event(
            "kr-1",
            1,
            EventKind::Delisted,
            &name,
            Venue::Krx,
            "196490",
            (day(-300), Some(day(6))),
            (day(6), day(40)),
            ("krx-board-appearance", "board:2026-11-02"),
            None,
        ),
    ])
    .expect("replay");
    let known = master.listings_known_at(PROVIDER, LATER);
    assert!(
        known
            .state("196490", day(6) + 9 * 3_600 * 1_000_000_000)
            .is_closed()
    );
    // Known only from day 40: a run on day 7 still reads it listed.
    let early = master.listings_known_at(PROVIDER, day(7));
    assert!(matches!(
        early.state("196490", day(6) + DAY / 2),
        ListingState::Open { .. }
    ));
}
