//! Golden: the six identity fixtures GPT-PROPOSAL-0003 §2 requires.
//!
//! | fixture | test |
//! |---|---|
//! | one KR security simultaneously KRX+NXT → one instrument, two listing records | [`krx_and_nxt_are_one_instrument_with_two_listings`] |
//! | US `FB → META`-style ticker rename → one instrument, two non-overlapping windows | [`us_ticker_rename_keeps_one_instrument_and_two_windows`] |
//! | ticker reused by a different security → different instrument ids | [`a_reused_ticker_resolves_to_a_different_instrument`] |
//! | delist then genuine same-security relist → same id; extinguished/reissued → new id | [`relist_keeps_the_id_and_a_reissue_takes_a_new_one`] |
//! | DART corp_code with multiple tradable classes → issuer mapping does not collapse classes | [`an_issuer_code_with_two_classes_does_not_collapse_them`] |
//! | same instrument before/after ticker rename → same `bars_partition_bucketed` bucket | [`a_rename_does_not_move_the_partition_bucket`] |
//!
//! Plus the verdict contract itself: Unknown and Ambiguous are answers, and
//! neither mints anything.

mod common;

use common::{Draft, ISSUER_PROVIDER, PROVIDER, day, id};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, bars_partition_bucketed};
use stock_domain::market::MarketId;
use stock_symbol::event::EventKind;
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::{IssuerScheme, Venue};

/// `(provider, venue, symbol, at)` → the id, or the verdict's code.
fn resolve(master: &SymbolMaster, venue: Venue, symbol: &str, at_ns: i64) -> Resolution {
    master.resolve(&ResolveQuery::at_venue(PROVIDER, venue, symbol, at_ns))
}

fn resolved_id(resolution: &Resolution) -> Option<String> {
    resolution
        .instrument()
        .map(|instrument| instrument.as_str().to_string())
}

/// Fixture 1. KRX and NXT print the same security; the id is one and the
/// listing records are two, simultaneously valid.
#[test]
fn krx_and_nxt_are_one_instrument_with_two_listings() {
    let samsung = id(MarketId::Kr, 1);
    let master = SymbolMaster::replay(vec![
        Draft::listed("krx", &samsung, Venue::Krx, "005930", day(0)).build(),
        Draft::listed("nxt", &samsung, Venue::Nxt, "005930", day(10))
            .kind(EventKind::VenueAdded)
            .ingested(day(10))
            .build(),
    ])
    .expect("replay");

    let krx = resolve(&master, Venue::Krx, "005930", day(20));
    let nxt = resolve(&master, Venue::Nxt, "005930", day(20));
    assert_eq!(resolved_id(&krx).as_deref(), Some("KR-000000001"));
    assert_eq!(resolved_id(&nxt).as_deref(), Some("KR-000000001"));
    assert_eq!(krx.instrument(), nxt.instrument(), "one security, one id");

    // Two records, and each names its own venue.
    let venues: Vec<Venue> = master
        .listings_of(&samsung)
        .iter()
        .filter_map(|listing| listing.venue())
        .collect();
    assert_eq!(venues, vec![Venue::Krx, Venue::Nxt]);

    // Before the NXT listing opened there is no NXT answer — the window is the
    // fact, not the instrument.
    assert_eq!(
        resolve(&master, Venue::Nxt, "005930", day(5)),
        Resolution::Unknown
    );

    // A feed that does not say which venue printed the symbol still gets one
    // id, because both windows name the same instrument.
    let any = master.resolve(&ResolveQuery::any_venue(PROVIDER, "005930", day(20)));
    assert!(
        matches!(&any, Resolution::Ambiguous(ids) if ids == &vec![samsung.clone()])
            || resolved_id(&any).as_deref() == Some("KR-000000001"),
        "{any:?}"
    );
}

/// Fixture 2. A rename is two windows of one id, and they do not overlap.
#[test]
fn us_ticker_rename_keeps_one_instrument_and_two_windows() {
    let meta = id(MarketId::Us, 1);
    let master = SymbolMaster::replay(vec![
        Draft::listed("fb", &meta, Venue::Nas, "FB", day(0))
            .until(day(30))
            .build(),
        Draft::listed("meta", &meta, Venue::Nas, "META", day(30))
            .kind(EventKind::Renamed)
            .ingested(day(30))
            .build(),
    ])
    .expect("replay");

    assert_eq!(
        resolved_id(&resolve(&master, Venue::Nas, "FB", day(10))).as_deref(),
        Some("US-000000001")
    );
    assert_eq!(
        resolved_id(&resolve(&master, Venue::Nas, "META", day(40))).as_deref(),
        Some("US-000000001")
    );
    // The old ticker stops resolving the instant the new one starts; the
    // boundary is exclusive on the closing side.
    assert_eq!(
        resolve(&master, Venue::Nas, "FB", day(30)),
        Resolution::Unknown
    );
    assert_eq!(
        resolve(&master, Venue::Nas, "META", day(29)),
        Resolution::Unknown
    );

    let windows: Vec<(String, i64, Option<i64>)> = master
        .listings_of(&meta)
        .iter()
        .map(|listing| {
            (
                listing.symbol().to_string(),
                listing.valid_from_ns(),
                listing.valid_to_ns(),
            )
        })
        .collect();
    assert_eq!(
        windows,
        vec![
            ("FB".to_string(), day(0), Some(day(30))),
            ("META".to_string(), day(30), None),
        ]
    );
}

/// Fixture 3. A ticker a different security later takes over is a different
/// id, and the lookup that tells them apart is `(symbol, instant)`.
#[test]
fn a_reused_ticker_resolves_to_a_different_instrument() {
    let first = id(MarketId::Us, 1);
    let second = id(MarketId::Us, 2);
    let master = SymbolMaster::replay(vec![
        Draft::listed("old", &first, Venue::Nas, "ZZZ", day(0))
            .until(day(100))
            .build(),
        Draft::listed("gone", &first, Venue::Nas, "ZZZ", day(0))
            .kind(EventKind::Extinguished)
            .revision(1)
            .until(day(100))
            .ingested(day(100))
            .build(),
        Draft::listed("new", &second, Venue::Nas, "ZZZ", day(200))
            .ingested(day(200))
            .build(),
    ])
    .expect("replay");

    assert_eq!(
        resolved_id(&resolve(&master, Venue::Nas, "ZZZ", day(50))).as_deref(),
        Some("US-000000001")
    );
    assert_eq!(
        resolved_id(&resolve(&master, Venue::Nas, "ZZZ", day(250))).as_deref(),
        Some("US-000000002")
    );
    // Between the two lives nobody owned the ticker, and that is not one of the
    // two ids.
    assert_eq!(
        resolve(&master, Venue::Nas, "ZZZ", day(150)),
        Resolution::Unknown
    );
    // The symbol alone identifies nothing.
    assert_ne!(
        resolved_id(&resolve(&master, Venue::Nas, "ZZZ", day(50))),
        resolved_id(&resolve(&master, Venue::Nas, "ZZZ", day(250)))
    );
}

/// Fixture 4. Continuity keeps the id; extinction does not.
#[test]
fn relist_keeps_the_id_and_a_reissue_takes_a_new_one() {
    let survivor = id(MarketId::Kr, 1);
    let extinguished = id(MarketId::Kr, 2);
    let reissued = id(MarketId::Kr, 3);

    let master = SymbolMaster::replay(vec![
        // Same security: delisted, then genuinely relisted.
        Draft::listed("s-list", &survivor, Venue::Krx, "111111", day(0))
            .until(day(50))
            .build(),
        Draft::listed("s-relist", &survivor, Venue::Krx, "111111", day(80))
            .kind(EventKind::Relisted)
            .ingested(day(80))
            .build(),
        // Different security, same ticker, after the first one ceased to exist.
        Draft::listed("x-list", &extinguished, Venue::Krx, "222222", day(0))
            .until(day(50))
            .build(),
        Draft::listed("x-gone", &extinguished, Venue::Krx, "222222", day(0))
            .kind(EventKind::Extinguished)
            .revision(1)
            .until(day(50))
            .ingested(day(50))
            .build(),
        Draft::listed("y-list", &reissued, Venue::Krx, "222222", day(80))
            .ingested(day(80))
            .build(),
    ])
    .expect("replay");

    // Same id on both sides of the gap.
    assert_eq!(
        resolved_id(&resolve(&master, Venue::Krx, "111111", day(10))),
        resolved_id(&resolve(&master, Venue::Krx, "111111", day(90)))
    );
    assert_eq!(
        resolved_id(&resolve(&master, Venue::Krx, "111111", day(90))).as_deref(),
        Some("KR-000000001")
    );
    // The gap itself resolves to nothing rather than to the old id.
    assert_eq!(
        resolve(&master, Venue::Krx, "111111", day(60)),
        Resolution::Unknown
    );
    // A new issue under the same ticker is a new id.
    assert_eq!(
        resolved_id(&resolve(&master, Venue::Krx, "222222", day(10))).as_deref(),
        Some("KR-000000002")
    );
    assert_eq!(
        resolved_id(&resolve(&master, Venue::Krx, "222222", day(90))).as_deref(),
        Some("KR-000000003")
    );
    // Two windows of the survivor, one id.
    assert_eq!(master.listings_of(&survivor).len(), 2);
}

/// Fixture 5. A filer is not a security: one `corp_code` covers a common and a
/// preferred share, and the mapping keeps both.
#[test]
fn an_issuer_code_with_two_classes_does_not_collapse_them() {
    let common = id(MarketId::Kr, 1);
    let preferred = id(MarketId::Kr, 2);
    let corp_code = "00126380";
    let master = SymbolMaster::replay(vec![
        Draft::listed("c-list", &common, Venue::Krx, "005930", day(0)).build(),
        Draft::listed("p-list", &preferred, Venue::Krx, "005935", day(0)).build(),
        Draft::issuer(
            "c-issuer",
            &common,
            IssuerScheme::DartCorpCode,
            corp_code,
            day(0),
        )
        .build(),
        Draft::issuer(
            "p-issuer",
            &preferred,
            IssuerScheme::DartCorpCode,
            corp_code,
            day(0),
        )
        .build(),
    ])
    .expect("replay");

    // The classes keep their own ids on the venue side.
    assert_eq!(
        resolved_id(&resolve(&master, Venue::Krx, "005930", day(10))).as_deref(),
        Some("KR-000000001")
    );
    assert_eq!(
        resolved_id(&resolve(&master, Venue::Krx, "005935", day(10))).as_deref(),
        Some("KR-000000002")
    );

    // The issuer mapping names both, sorted, and never one of them.
    let both = master.issuer_instruments(
        ISSUER_PROVIDER,
        IssuerScheme::DartCorpCode,
        corp_code,
        day(10),
    );
    assert_eq!(
        both.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
        vec!["KR-000000001", "KR-000000002"]
    );

    // Resolving the corp_code as if it were a ticker is Ambiguous, not a pick.
    let verdict = master.resolve(&ResolveQuery::any_venue(
        ISSUER_PROVIDER,
        corp_code,
        day(10),
    ));
    assert_eq!(
        verdict,
        Resolution::Unknown,
        "a corp_code is not a venue ticker"
    );
    let issuer_query = ResolveQuery {
        provider_id: ISSUER_PROVIDER,
        venue: None,
        symbol: corp_code,
        at_ns: day(10),
    };
    assert_eq!(master.resolve(&issuer_query).code(), "UNKNOWN");
}

/// Fixture 6. The partition bucket is `fnv1a64(instrument_id) % buckets`, so an
/// opaque id makes it stable for the life of the security — the whole point of
/// the identity change (GPT-PROPOSAL-0003 §1 "FNV bucket stability").
#[test]
fn a_rename_does_not_move_the_partition_bucket() {
    let meta = id(MarketId::Us, 1);
    let master = SymbolMaster::replay(vec![
        Draft::listed("fb", &meta, Venue::Nas, "FB", day(0))
            .until(day(30))
            .build(),
        Draft::listed("meta", &meta, Venue::Nas, "META", day(30))
            .kind(EventKind::Renamed)
            .ingested(day(30))
            .build(),
    ])
    .expect("replay");

    let bucket_of = |symbol: &str, at_ns: i64| -> String {
        let instrument = resolve(&master, Venue::Nas, symbol, at_ns)
            .instrument()
            .expect("resolves")
            .as_str()
            .to_string();
        bars_partition_bucketed(
            MarketId::Us,
            Timeframe::M1,
            "2026-09-21",
            &instrument,
            INTRADAY_DEFAULT_BUCKETS,
        )
        .expect("iso date")
    };
    let before = bucket_of("FB", day(10));
    let after = bucket_of("META", day(40));
    assert_eq!(before, after, "the bucket follows the id, not the ticker");

    // And the raw tickers themselves would *not* have shared a bucket, which is
    // the failure the opaque id removes.
    let raw = |symbol: &str| {
        bars_partition_bucketed(
            MarketId::Us,
            Timeframe::M1,
            "2026-09-21",
            symbol,
            INTRADAY_DEFAULT_BUCKETS,
        )
        .expect("iso date")
    };
    assert_ne!(raw("FB"), raw("META"));
}

/// Unknown and Ambiguous are verdicts the caller degrades on, and neither one
/// hands out an id.
#[test]
fn unknown_and_ambiguous_are_answers_not_mints() {
    let nas = id(MarketId::Us, 1);
    let nys = id(MarketId::Us, 2);
    let master = SymbolMaster::replay(vec![
        Draft::listed("a", &nas, Venue::Nas, "AAA", day(0)).build(),
        Draft::listed("b", &nys, Venue::Nys, "AAA", day(0)).build(),
    ])
    .expect("replay");

    // A feed that knows the venue gets one answer per venue.
    assert_eq!(
        resolved_id(&resolve(&master, Venue::Nas, "AAA", day(1))).as_deref(),
        Some("US-000000001")
    );
    assert_eq!(
        resolved_id(&resolve(&master, Venue::Nys, "AAA", day(1))).as_deref(),
        Some("US-000000002")
    );

    // A feed that does not know the venue must not pick one.
    let ambiguous = master.resolve(&ResolveQuery::any_venue(PROVIDER, "AAA", day(1)));
    match &ambiguous {
        Resolution::Ambiguous(ids) => assert_eq!(
            ids.iter().map(|id| id.as_str()).collect::<Vec<_>>(),
            vec!["US-000000001", "US-000000002"]
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(ambiguous.code(), "AMBIGUOUS");
    assert!(ambiguous.instrument().is_none());

    let unknown = resolve(&master, Venue::Nas, "BBB", day(1));
    assert_eq!(unknown, Resolution::Unknown);
    assert!(unknown.instrument().is_none());

    // The reasons name the query, not the ledger.
    let query = ResolveQuery::any_venue(PROVIDER, "AAA", day(1));
    assert!(ambiguous.reason(&query).contains("US-000000001"));
    assert!(unknown.reason(&query).contains("no mapping valid at"));

    // Nothing above minted anything.
    assert_eq!(master.mints().len(), 0);
}
