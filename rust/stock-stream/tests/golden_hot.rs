//! Golden: HOT demand -> subscription diff (S8 E-4a §4).
//!
//! The scarcity rules themselves are `stock-feed`'s goldens. What is pinned
//! here is the wiring: that an allocated instrument becomes the right KIS
//! feeds, that the diff is a diff, that the wire-unit ceiling is never exceeded,
//! and that a capacity breach or a bad demand reaches the caller instead of
//! being absorbed.

use std::collections::BTreeMap;

use stock_domain::instrument::InstrumentId;
use stock_feed::alloc::{Demand, DemandReason, KIS_WS_SUBSCRIPTION_CAP_DEFAULT};
use stock_stream::hot::{
    BookFeed, HotConfig, HotSet, TR_KRX_QUOTE, TR_KRX_TRADE, TR_NXT_TRADE, TR_OVERSEAS_QUOTE,
    TR_OVERSEAS_TRADE, UsVenue,
};
use stock_stream::session::Subscription;

const SECOND: i64 = 1_000_000_000;

fn instrument(id: &str) -> InstrumentId {
    InstrumentId::new(id).expect("non-blank instrument id")
}

/// `weight` is deliberately left at 1: [`HotSet::apply`] overwrites it with the
/// feed count of its own config, which is the point of the wire-unit contract.
fn demand(id: &str, reason: DemandReason, at_ns: i64) -> Demand {
    Demand {
        instrument_id: instrument(id),
        reason,
        strategy_id: None,
        requested_at_ns: at_ns,
        weight: 1,
        urgency: stock_feed::alloc::NO_URGENCY,
        socket: true,
    }
}

fn feeds(targets: &[Subscription]) -> Vec<String> {
    targets
        .iter()
        .map(|target| format!("{}:{}", target.tr_id, target.tr_key))
        .collect()
}

fn with_book() -> HotConfig {
    HotConfig {
        book: BookFeed::Every,
        ..HotConfig::kr()
    }
}

#[test]
fn kr_instrument_becomes_the_two_trade_feeds() {
    let mut hot = HotSet::new(HotConfig::kr(), 8, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[demand("005930", DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect("allocation succeeds");

    assert_eq!(
        feeds(&update.targets),
        vec![
            format!("{TR_NXT_TRADE}:005930"),
            format!("{TR_KRX_TRADE}:005930"),
        ],
        "the book is opt-in, so the default is the two trade tapes, sorted by tr_id"
    );
    assert_eq!(update.added.len(), 2);
    assert!(update.removed.is_empty());
    assert!(update.capacity_breach.is_none());
    assert!(update.unsupported.is_empty());
}

/// `--quotes` adds the book and with it a third of the instrument's wire cost.
#[test]
fn the_book_is_opt_in_and_costs_a_third_slot() {
    let mut hot = HotSet::new(with_book(), 8, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[demand("005930", DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect("allocation succeeds");

    assert_eq!(
        feeds(&update.targets),
        vec![
            format!("{TR_NXT_TRADE}:005930"),
            format!("{TR_KRX_QUOTE}:005930"),
            format!("{TR_KRX_TRADE}:005930"),
        ]
    );
    assert_eq!(update.allocation.subscribed[0].weight, 3);
}

#[test]
fn trade_only_config_drops_the_book_and_nxt() {
    let config = HotConfig {
        include_nxt: false,
        ..HotConfig::kr()
    };
    let mut hot = HotSet::new(config, 8, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[demand("000660", DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect("allocation succeeds");
    assert_eq!(
        feeds(&update.targets),
        vec![format!("{TR_KRX_TRADE}:000660")]
    );
}

#[test]
fn demand_change_produces_added_and_removed_only() {
    let mut hot = HotSet::new(HotConfig::kr(), 8, 0).expect("allocator builds");
    hot.apply(
        &[
            demand("005930", DemandReason::OpenPosition, SECOND),
            demand("000660", DemandReason::PendingOrder, SECOND),
        ],
        SECOND,
    )
    .expect("first cycle");

    // 000660 keeps its claim, 005930 is gone, 035720 is new.
    let update = hot
        .apply(
            &[
                demand("000660", DemandReason::PendingOrder, SECOND),
                demand("035720", DemandReason::EntryNearCandidate, 2 * SECOND),
            ],
            2 * SECOND,
        )
        .expect("second cycle");

    assert_eq!(
        feeds(&update.added),
        vec![
            format!("{TR_NXT_TRADE}:035720"),
            format!("{TR_KRX_TRADE}:035720"),
        ]
    );
    assert_eq!(
        feeds(&update.removed),
        vec![
            format!("{TR_NXT_TRADE}:005930"),
            format!("{TR_KRX_TRADE}:005930"),
        ]
    );
    assert!(
        feeds(&update.targets).contains(&format!("{TR_KRX_TRADE}:000660")),
        "an unchanged instrument is neither re-subscribed nor dropped"
    );
}

#[test]
fn idempotent_cycle_changes_nothing() {
    let mut hot = HotSet::new(HotConfig::kr(), 8, 0).expect("allocator builds");
    let demands = [demand("005930", DemandReason::OpenPosition, SECOND)];
    hot.apply(&demands, SECOND).expect("first cycle");
    let update = hot.apply(&demands, 2 * SECOND).expect("second cycle");
    assert!(update.added.is_empty());
    assert!(update.removed.is_empty());
    assert_eq!(update.targets.len(), 2);
}

/// One wire unit cannot carry a two-feed KR instrument. Counting instruments
/// would have opened two subscriptions against a one-subscription cap and found
/// out from KIS (GPT-AUTO-CHECK-0002 P0).
#[test]
fn a_one_unit_limit_carries_no_kr_instrument_and_breaches() {
    let mut hot = HotSet::new(HotConfig::kr(), 1, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[
                demand("005930", DemandReason::OpenPosition, SECOND),
                demand("000660", DemandReason::OpenPosition, SECOND),
            ],
            SECOND,
        )
        .expect("allocation succeeds");

    assert!(update.targets.is_empty(), "{:?}", update.targets);
    let breach = update
        .capacity_breach
        .as_ref()
        .expect("capital at risk without a feed is a breach, not an eviction");
    assert_eq!(breach.limit, 1);
    assert_eq!(breach.needed, 4, "two KR instruments cost four wire units");
    assert_eq!(breach.unsubscribed.len(), 2);
}

/// Two units is exactly one KR instrument; the second one breaches.
#[test]
fn a_two_unit_limit_carries_exactly_one_kr_instrument() {
    let mut hot = HotSet::new(HotConfig::kr(), 2, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[
                demand("000660", DemandReason::OpenPosition, SECOND),
                demand("005930", DemandReason::OpenPosition, 2 * SECOND),
            ],
            2 * SECOND,
        )
        .expect("allocation succeeds");

    assert_eq!(update.targets.len(), 2);
    assert!(
        feeds(&update.targets)
            .iter()
            .all(|feed| feed.ends_with("000660"))
    );
    assert_eq!(update.capacity_breach.as_ref().map(|b| b.needed), Some(4));
}

/// Without the book, the KIS default cap of 40 subscriptions holds 20 KR
/// instruments exactly.
#[test]
fn the_default_cap_holds_twenty_kr_instruments_without_the_book() {
    let limit = KIS_WS_SUBSCRIPTION_CAP_DEFAULT;
    let mut hot = HotSet::new(HotConfig::kr(), limit, 0).expect("allocator builds");
    let demands: Vec<Demand> = (0..25)
        .map(|index| {
            demand(
                &format!("{:06}", index * 10),
                DemandReason::EntryNearCandidate,
                SECOND,
            )
        })
        .collect();

    let update = hot.apply(&demands, SECOND).expect("allocation succeeds");
    assert_eq!(update.allocation.subscribed.len(), 20, "2 feeds x 20 = 40");
    assert_eq!(update.targets.len(), 40);
    assert!(
        update.targets.len() <= limit,
        "the target set may never exceed the provider cap"
    );
}

/// With the book on, the same cap holds 13 instruments and leaves one unit.
#[test]
fn the_default_cap_holds_thirteen_kr_instruments_with_the_book() {
    let limit = KIS_WS_SUBSCRIPTION_CAP_DEFAULT;
    let mut hot = HotSet::new(with_book(), limit, 0).expect("allocator builds");
    let demands: Vec<Demand> = (0..20)
        .map(|index| {
            demand(
                &format!("{:06}", index * 10),
                DemandReason::EntryNearCandidate,
                SECOND,
            )
        })
        .collect();

    let update = hot.apply(&demands, SECOND).expect("allocation succeeds");
    assert_eq!(update.allocation.subscribed.len(), 13, "3 feeds x 13 = 39");
    assert_eq!(update.targets.len(), 39);
    assert!(update.targets.len() <= limit);
}

#[test]
fn ui_demand_never_takes_a_slot_from_a_position() {
    // Two units: exactly one KR instrument fits, and it is the position.
    let mut hot = HotSet::new(HotConfig::kr(), 2, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[
                demand("005930", DemandReason::OpenPosition, 2 * SECOND),
                demand("000660", DemandReason::OnDemandUi, SECOND),
            ],
            2 * SECOND,
        )
        .expect("allocation succeeds");

    let targets = feeds(&update.targets);
    assert!(
        targets.iter().all(|feed| feed.ends_with("005930")),
        "{targets:?}"
    );
    assert_eq!(
        update.allocation.rejected.len(),
        1,
        "the UI claim is refused, not silently granted"
    );
}

/// The weight is the config's, not the caller's: a demand claiming one unit for
/// a two-feed instrument is re-priced before it reaches the allocator.
#[test]
fn the_caller_cannot_understate_the_wire_cost() {
    let mut hot = HotSet::new(HotConfig::kr(), 3, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[
                demand("005930", DemandReason::OpenPosition, SECOND),
                demand("000660", DemandReason::OpenPosition, SECOND),
            ],
            SECOND,
        )
        .expect("allocation succeeds");

    assert_eq!(
        update.allocation.subscribed.len(),
        1,
        "three units cannot carry two two-feed instruments, whatever the demand said"
    );
    assert_eq!(update.allocation.subscribed[0].weight, 2);
    assert_eq!(update.targets.len(), 2);
}

/// KRX issues alphanumeric short codes to new listings (`0009K0`, `28513K`);
/// they are six-character tr_keys like any other and get their feeds. A code
/// of another shape (five characters, a lower-case or leading letter, a
/// seventh character) is still no KRX code.
#[test]
fn an_alphanumeric_krx_short_code_is_subscribed() {
    let config = HotConfig {
        include_nxt: false,
        book: BookFeed::Every,
        ..HotConfig::kr()
    };
    let mut hot = HotSet::new(config, 40, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[
                demand("28513K", DemandReason::EntryNearCandidate, SECOND),
                demand("0009K0", DemandReason::EntryNearCandidate, SECOND),
                demand("00279k", DemandReason::EntryNearCandidate, SECOND),
                demand("K28513", DemandReason::EntryNearCandidate, SECOND),
                demand("2851K", DemandReason::EntryNearCandidate, SECOND),
                demand("28513K0", DemandReason::EntryNearCandidate, SECOND),
            ],
            SECOND,
        )
        .expect("allocation succeeds");

    assert_eq!(
        feeds(&update.targets),
        vec![
            format!("{TR_KRX_QUOTE}:0009K0"),
            format!("{TR_KRX_QUOTE}:00279K"),
            format!("{TR_KRX_QUOTE}:28513K"),
            format!("{TR_KRX_TRADE}:0009K0"),
            format!("{TR_KRX_TRADE}:00279K"),
            format!("{TR_KRX_TRADE}:28513K"),
        ],
        "a lower-case code is the same code, keyed upper-case on the wire"
    );
    let mut refused: Vec<&str> = update
        .unsupported
        .iter()
        .map(|refusal| refusal.instrument_id.as_str())
        .collect();
    refused.sort_unstable();
    assert_eq!(refused, vec!["28513K0", "2851K", "K28513"]);
}

/// One demand this config cannot map must not cost every other instrument its
/// feed (adversarial review S2).
#[test]
fn an_unmappable_demand_is_isolated_not_fatal() {
    let mut hot = HotSet::new(HotConfig::kr(), 8, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[
                demand("005930", DemandReason::OpenPosition, SECOND),
                demand("NOT-A-KRX-CODE", DemandReason::OpenPosition, SECOND),
                demand("000660", DemandReason::PendingOrder, SECOND),
            ],
            SECOND,
        )
        .expect("the cycle proceeds around the bad demand");

    assert_eq!(update.allocation.subscribed.len(), 2);
    assert_eq!(update.targets.len(), 4);
    assert_eq!(update.unsupported.len(), 1);
    assert_eq!(
        update.unsupported[0].instrument_id.as_str(),
        "NOT-A-KRX-CODE"
    );
    assert!(
        feeds(&update.targets)
            .iter()
            .any(|feed| feed.ends_with("005930")),
        "the open position keeps its feed"
    );
}

/// A refused subscription leaves the live set, so the next cycle does not
/// believe a dead feed is held.
#[test]
fn a_provider_rejection_drops_the_target() {
    let mut hot = HotSet::new(HotConfig::kr(), 8, 0).expect("allocator builds");
    hot.apply(
        &[demand("005930", DemandReason::OpenPosition, SECOND)],
        SECOND,
    )
    .expect("allocation succeeds");
    let refused = Subscription::new(TR_NXT_TRADE, "005930").expect("subscription");

    assert_eq!(hot.note_subscribe_rejected(&refused), Some(refused.clone()));
    assert_eq!(
        feeds(&hot.targets()),
        vec![format!("{TR_KRX_TRADE}:005930")]
    );
    assert_eq!(
        hot.note_subscribe_rejected(&refused),
        None,
        "a refusal for a feed we do not hold changes nothing"
    );
}

#[test]
fn us_instrument_becomes_the_two_overseas_feeds() {
    let config = HotConfig::us(BTreeMap::from([("AAPL".to_string(), UsVenue::Nas)]));
    let mut hot = HotSet::new(config, 8, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[demand("AAPL", DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect("allocation succeeds");
    assert_eq!(
        feeds(&update.targets),
        vec![
            format!("{TR_OVERSEAS_TRADE}:DNASAAPL"),
            format!("{TR_OVERSEAS_TRADE}:RBAQAAPL"),
        ]
    );
}

/// KIS keys a class share the way it spells it: `BRK.B` is `DNYSBRK/B` and
/// `RBAYBRK/B` on the wire (`stock_provider::kis::symbols`, the 2026-10-05
/// probe), while the instrument stays `BRK.B`.
#[test]
fn a_us_class_share_is_keyed_as_kis_spells_it() {
    let config = HotConfig::us(BTreeMap::from([("BRK.B".to_string(), UsVenue::Nys)]));
    let mut hot = HotSet::new(config, 8, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[demand("BRK.B", DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect("allocation succeeds");
    assert_eq!(
        feeds(&update.targets),
        vec![
            format!("{TR_OVERSEAS_TRADE}:DNYSBRK/B"),
            format!("{TR_OVERSEAS_TRADE}:RBAYBRK/B"),
        ]
    );
}

/// A US instrument costs two feeds, so the same cap holds twenty.
#[test]
fn the_default_cap_holds_twenty_us_instruments() {
    let limit = KIS_WS_SUBSCRIPTION_CAP_DEFAULT;
    let config = HotConfig::us(
        (0..25)
            .map(|index| (format!("SYM{index:03}"), UsVenue::Nas))
            .collect(),
    );
    let mut hot = HotSet::new(config, limit, 0).expect("allocator builds");
    let demands: Vec<Demand> = (0..25)
        .map(|index| {
            demand(
                &format!("SYM{index:03}"),
                DemandReason::EntryNearCandidate,
                SECOND,
            )
        })
        .collect();

    let update = hot.apply(&demands, SECOND).expect("allocation succeeds");
    assert_eq!(update.allocation.subscribed.len(), 20);
    assert_eq!(update.targets.len(), 40);
    assert!(update.targets.len() <= limit);
}

#[test]
fn unknown_identity_is_reported_not_guessed() {
    let mut kr = HotSet::new(HotConfig::kr(), 8, 0).expect("allocator builds");
    let update = kr
        .apply(
            &[demand("AAPL", DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect("the cycle completes");
    assert!(update.targets.is_empty(), "a US ticker is not a KRX code");
    assert_eq!(update.unsupported.len(), 1);

    let mut us = HotSet::new(HotConfig::us(BTreeMap::new()), 8, 0).expect("allocator builds");
    let update = us
        .apply(
            &[demand("AAPL", DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect("the cycle completes");
    assert!(update.targets.is_empty());
    assert!(
        update.unsupported[0].reason.contains("no known venue"),
        "{:?}",
        update.unsupported
    );

    // The identity mapper itself still refuses rather than guesses.
    let error = HotConfig::kr()
        .subscriptions_for(&instrument("AAPL"), false, SECOND)
        .expect_err("a US ticker is not a KRX code");
    assert_eq!(error.code(), "UNSUPPORTED_TARGET");
}

#[test]
fn venue_codes_match_the_kis_spelling() {
    assert_eq!(UsVenue::parse("NASDAQ").expect("known"), UsVenue::Nas);
    assert_eq!(UsVenue::parse("nyse").expect("known"), UsVenue::Nys);
    assert_eq!(UsVenue::parse("AMEX").expect("known"), UsVenue::Ams);
    assert_eq!(UsVenue::Nas.realtime_code(), "NAS");
    assert_eq!(UsVenue::Nas.day_code(), "BAQ");
    assert_eq!(UsVenue::Nys.day_code(), "BAY");
    assert_eq!(UsVenue::Ams.day_code(), "BAA");
    assert!(UsVenue::parse("LSE").is_err());
}

/// A feed KIS refused holds its instrument out of the set: the capacity goes
/// to the next claim, the instrument is reported with the refusal instead of
/// being silently absent, and it is not asked for again until the hold ends —
/// a permanently refused key must not be re-requested every cycle.
#[test]
fn a_refused_feed_holds_its_instrument_out_and_says_why() {
    // Cap 2 = one KR instrument (two trade feeds).
    let mut hot = HotSet::new(HotConfig::kr(), 2, 0).expect("allocator builds");
    let demands = [
        demand("005930", DemandReason::EntryNearCandidate, SECOND),
        demand("000660", DemandReason::EntryNearCandidate, 2 * SECOND),
    ];
    let update = hot.apply(&demands, 3 * SECOND).expect("allocation");
    assert_eq!(
        feeds(&update.targets),
        ["H0NXCNT0:005930", "H0STCNT0:005930"]
    );

    let refused = Subscription::new(TR_KRX_TRADE, "005930").expect("feed");
    assert_eq!(
        hot.hold_refused(&refused, 100 * SECOND),
        Some(instrument("005930"))
    );
    // A feed nobody was granted names no instrument.
    let stranger = Subscription::new(TR_KRX_TRADE, "035720").expect("feed");
    assert_eq!(hot.hold_refused(&stranger, 100 * SECOND), None);

    let held_out = hot.apply(&demands, 4 * SECOND).expect("allocation");
    assert_eq!(
        feeds(&held_out.targets),
        ["H0NXCNT0:000660", "H0STCNT0:000660"],
        "the slot goes to the next claim"
    );
    assert_eq!(held_out.unsupported.len(), 1);
    assert_eq!(held_out.unsupported[0].instrument_id, instrument("005930"));
    assert!(
        held_out.unsupported[0].reason.contains("H0STCNT0/005930"),
        "{}",
        held_out.unsupported[0].reason
    );

    // After the hold, it competes again.
    let back = hot.apply(&demands, 100 * SECOND).expect("allocation");
    assert!(back.unsupported.is_empty(), "{:?}", back.unsupported);
}

/// A US venue named by the demand is learned; the same ticker named under
/// another venue later is refused, never moved to another listing.
#[test]
fn a_us_venue_is_learned_once_and_never_moved() {
    let mut hot = HotSet::new(HotConfig::us(BTreeMap::new()), 8, 0).expect("allocator builds");
    hot.declare_us_venue("aapl", UsVenue::Nas).expect("learned");
    hot.declare_us_venue("AAPL", UsVenue::Nas)
        .expect("same venue again");
    assert!(hot.declare_us_venue("AAPL", UsVenue::Nys).is_err());
    let update = hot
        .apply(
            &[demand("AAPL", DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect("allocation");
    assert_eq!(
        feeds(&update.targets),
        [
            format!("{TR_OVERSEAS_TRADE}:DNASAAPL"),
            format!("{TR_OVERSEAS_TRADE}:RBAQAAPL")
        ]
    );
}

// ── S8 E-5b: canonical demands still have to reach a KIS tr_key ─────────────

/// A master that issues one id and opens the windows given for it.
///
/// The id comes out of the master, never out of a number: `stock-symbol` keeps
/// the numeric constructor crate-private so the single issuer stays single
/// (GPT-PROPOSAL-0003 §1), and the fixture follows the same path a producer
/// would.
fn issued_with_windows(
    windows: &[(&str, stock_symbol::Venue, i64, Option<i64>)],
) -> (stock_symbol::SymbolMaster, stock_symbol::CanonicalId) {
    let mut master = stock_symbol::SymbolMaster::new();
    let instrument = master
        .mint(
            stock_domain::market::MarketId::Kr,
            "golden fixture listing",
            "universe-1",
        )
        .expect("the master issues");
    for (index, (symbol, venue, from, to)) in windows.iter().enumerate() {
        master
            .append(listing(
                &format!("w{index}"),
                &instrument,
                *venue,
                symbol,
                *from,
                *to,
            ))
            .expect("the listing appends");
    }
    (master, instrument)
}

/// One `LISTED` window under the KIS provider id.
fn listing(
    event_id: &str,
    instrument: &stock_symbol::CanonicalId,
    venue: stock_symbol::Venue,
    symbol: &str,
    from: i64,
    to: Option<i64>,
) -> stock_symbol::ListingEvent {
    stock_symbol::ListingEvent::new(stock_symbol::NewListingEvent {
        event_id: event_id.to_string(),
        revision: 0,
        kind: stock_symbol::EventKind::Listed,
        instrument: instrument.clone(),
        provider_id: stock_stream::pipeline::PROVIDER_ID.to_string(),
        alias: stock_symbol::Alias::Venue {
            venue,
            provider_symbol: symbol.to_string(),
        },
        valid_from_ns: from,
        valid_to_ns: to,
        source_id: "golden-hot".to_string(),
        source_revision: "universe-1".to_string(),
        occurred_at_ns: from,
        available_at_ns: from,
        ingested_at_ns: from,
        supersedes: None,
    })
    .expect("fixture event is valid")
}

/// A canonical-id demand is subscribed under the **ticker the master says it
/// printed as at that instant** — an opaque id is not a KIS tr_key.
#[test]
fn a_canonical_demand_subscribes_under_its_provider_ticker() {
    // A ticker change: after 10s the same security prints as 005931.
    let (master, samsung) = issued_with_windows(&[
        ("005930", stock_symbol::Venue::Krx, 0, Some(10 * SECOND)),
        ("005931", stock_symbol::Venue::Krx, 10 * SECOND, None),
    ]);
    let demand_id = samsung.as_str().to_string();

    let config = HotConfig {
        resolver: Some(std::sync::Arc::new(master) as std::sync::Arc<dyn stock_symbol::Resolver>),
        ..HotConfig::kr()
    };
    assert_eq!(config.id_scheme(), stock_feed::IdScheme::Canonical);

    let mut hot = HotSet::new(config, 8, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[demand(&demand_id, DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect("the cycle completes");
    assert!(update.unsupported.is_empty(), "{:?}", update.unsupported);
    let keys: Vec<&str> = update
        .targets
        .iter()
        .map(|target| target.tr_key.as_str())
        .collect();
    assert_eq!(keys, vec!["005930", "005930"], "KRX + NXT under one ticker");

    // After the rename the same id subscribes under the new ticker, and the old
    // subscription is dropped rather than left dangling.
    let update = hot
        .apply(
            &[demand(&demand_id, DemandReason::OpenPosition, 20 * SECOND)],
            20 * SECOND,
        )
        .expect("the cycle completes");
    let keys: Vec<&str> = update
        .targets
        .iter()
        .map(|target| target.tr_key.as_str())
        .collect();
    assert_eq!(keys, vec!["005931", "005931"]);
    assert_eq!(update.removed.len(), 2, "the old ticker is unsubscribed");
}

/// An instrument the master cannot name is isolated, not guessed: a wrong
/// tr_key subscribes to another security while the position goes unwatched.
#[test]
fn an_unnameable_canonical_demand_is_unsupported_not_guessed() {
    let (mut master, mapped) =
        issued_with_windows(&[("005930", stock_symbol::Venue::Krx, 0, None)]);
    // A second id the master issued but never gave a window to: it is a real
    // canonical id, and the HOT set still cannot name it on the wire.
    let unmapped = master
        .mint(
            stock_domain::market::MarketId::Kr,
            "issued, not yet listed",
            "universe-1",
        )
        .expect("the master issues");
    let mapped_id = mapped.as_str().to_string();
    let unmapped_id = unmapped.as_str().to_string();
    let config = HotConfig {
        resolver: Some(std::sync::Arc::new(master) as std::sync::Arc<dyn stock_symbol::Resolver>),
        ..HotConfig::kr()
    };
    let mut hot = HotSet::new(config, 8, 0).expect("allocator builds");

    let update = hot
        .apply(
            &[
                demand(&mapped_id, DemandReason::OpenPosition, SECOND),
                demand(&unmapped_id, DemandReason::OpenPosition, SECOND),
                // A raw ticker under a canonical HOT set is a scheme mix-up, and
                // it is refused rather than passed through as a tr_key.
                demand("005930", DemandReason::EntryNearCandidate, SECOND),
            ],
            SECOND,
        )
        .expect("the cycle completes");

    let keys: Vec<&str> = update
        .targets
        .iter()
        .map(|target| target.tr_key.as_str())
        .collect();
    assert_eq!(
        keys,
        vec!["005930", "005930"],
        "only the mapped id reaches the wire"
    );

    let unsupported: Vec<(&str, bool)> = update
        .unsupported
        .iter()
        .map(|entry| {
            (
                entry.instrument_id.as_str(),
                entry.reason.contains("symbol master") || entry.reason.contains("canonical id"),
            )
        })
        .collect();
    assert_eq!(
        unsupported,
        vec![("005930", true), (unmapped_id.as_str(), true)],
        "{:?}",
        update.unsupported
    );
}

/// Without a resolver the HOT set is exactly what it was: the demand's id is
/// the tr_key, and the allocator snapshot says `raw`.
#[test]
fn without_a_resolver_the_hot_set_is_unchanged() {
    let config = HotConfig::kr();
    assert_eq!(config.id_scheme(), stock_feed::IdScheme::Raw);
    let mut hot = HotSet::new(config, 8, 0).expect("allocator builds");
    assert_eq!(hot.id_scheme(), stock_feed::IdScheme::Raw);
    let update = hot
        .apply(
            &[demand("005930", DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect("the cycle completes");
    let keys: Vec<&str> = update
        .targets
        .iter()
        .map(|target| target.tr_key.as_str())
        .collect();
    assert_eq!(keys, vec!["005930", "005930"]);
}

/// The operating case of 2026-09-28: more candidates than the socket holds,
/// every one raised at the same instant. Without precedence the lowest codes
/// took the 40 wire units; with the runner's urgency the nearest triggers do,
/// an incumbent keeps its slot through a small reshuffle, and a clearly
/// nearer challenger swaps in.
#[test]
fn urgency_picks_the_nearest_triggers_and_hysteresis_limits_the_swaps() {
    let kr = HotConfig {
        include_nxt: false,
        book: BookFeed::Every,
        ..HotConfig::kr()
    };
    let code = |index: u64| format!("{:06}", 100 + index);
    // 25 candidates at 2 wire units each (trade + book): 20 fit under 40.
    // Distance falls with the index, except the challenger's (index 4).
    let cycle = |challenger: u64| -> Vec<Demand> {
        (0..25_u64)
            .map(|index| {
                let distance = if index == 4 {
                    challenger
                } else {
                    1_000 - index * 10
                };
                Demand {
                    urgency: (2_u64 << 32) | distance,
                    ..demand(&code(index), DemandReason::EntryNearCandidate, SECOND)
                }
            })
            .collect()
    };
    let held = |update: &stock_stream::hot::HotUpdate| -> Vec<String> {
        update
            .allocation
            .subscribed
            .iter()
            .map(|s| s.instrument_id.to_string())
            .collect()
    };
    let mut hot = HotSet::new(kr.clone(), KIS_WS_SUBSCRIPTION_CAP_DEFAULT, 30 * SECOND)
        .expect("allocator builds")
        .with_hysteresis(50);
    let first = hot.apply(&cycle(960), 2 * SECOND).expect("allocation");
    let first_held = held(&first);
    assert_eq!(first_held.len(), 20);
    assert!(
        first_held.iter().all(|id| id.as_str() >= "000105"),
        "{first_held:?}"
    );
    assert!(first.wire_units() <= KIS_WS_SUBSCRIPTION_CAP_DEFAULT);

    // The challenger comes 30 bp nearer than the farthest incumbent (000105,
    // 950): inside the 50 bp margin, nothing moves.
    let still = hot.apply(&cycle(920), 3 * SECOND).expect("allocation");
    assert!(still.added.is_empty() && still.removed.is_empty());

    // 100 bp nearer: it swaps in, the farthest incumbent out.
    let swapped = hot.apply(&cycle(850), 4 * SECOND).expect("allocation");
    let now_held = held(&swapped);
    assert!(now_held.contains(&code(4)), "{now_held:?}");
    assert!(!now_held.contains(&code(5)), "{now_held:?}");
    assert_eq!((swapped.added.len(), swapped.removed.len()), (2, 2));

    // Without stated urgency the old order is untouched: lowest codes first.
    let mut plain = HotSet::new(kr, KIS_WS_SUBSCRIPTION_CAP_DEFAULT, 30 * SECOND)
        .expect("allocator builds")
        .with_hysteresis(50);
    let fifo = plain
        .apply(
            &(0..25_u64)
                .map(|index| demand(&code(index), DemandReason::EntryNearCandidate, SECOND))
                .collect::<Vec<_>>(),
            2 * SECOND,
        )
        .expect("allocation");
    let fifo_held = held(&fifo);
    assert_eq!(
        (fifo_held[0].as_str(), fifo_held[19].as_str()),
        ("000100", "000119")
    );
}

/// The runner's collector: no `R` day-market feed, the book on — two feeds per US instrument,
/// so the default cap holds twenty (with `R` it held thirteen, 2026-09-28 23:15 WBD·ZS refused).
#[test]
fn us_without_the_day_market_is_the_regular_feed_and_its_book() {
    let config = HotConfig {
        book: BookFeed::Every,
        include_day_market: false,
        ..HotConfig::us(
            (0..25)
                .map(|index| (format!("SYM{index:03}"), UsVenue::Nas))
                .collect(),
        )
    };
    let mut hot =
        HotSet::new(config, KIS_WS_SUBSCRIPTION_CAP_DEFAULT, 0).expect("allocator builds");
    let demands: Vec<_> = (0..25)
        .map(|index| {
            demand(
                &format!("SYM{index:03}"),
                DemandReason::OpenPosition,
                SECOND,
            )
        })
        .collect();
    let update = hot.apply(&demands, SECOND).expect("allocation succeeds");
    let feeds = feeds(&update.targets);
    assert_eq!(feeds.len(), 40);
    assert!(feeds.iter().all(|f| !f.contains(":RBAQ")), "{feeds:?}");
    assert!(feeds.contains(&format!("{TR_OVERSEAS_TRADE}:DNASSYM000")));
    assert!(feeds.contains(&format!("{TR_OVERSEAS_QUOTE}:DNASSYM000")));
}

// --- the HOT targets over two keys' sessions (SB-42) -------------------------

fn kr_feeds(ticker: &str) -> Vec<Subscription> {
    ["H0STCNT0", "H0NXCNT0", "H0STASP0"]
        .into_iter()
        .map(|tr_id| Subscription::new(tr_id, ticker).expect("feed"))
        .collect()
}

fn tickers(n: usize, from: usize) -> Vec<String> {
    (from..from + n)
        .map(|i| format!("{:06}", 100_000 + i))
        .collect()
}

/// Two keys, a KR window: the allocator grants 26 instruments (78 feeds), and the two sockets carry
/// 13 each, every instrument's three feeds on one socket, none over the cap.
#[test]
fn two_keys_carry_twice_the_instruments_each_whole_on_one_socket() {
    let all: Vec<Subscription> = tickers(26, 0).iter().flat_map(|t| kr_feeds(t)).collect();
    let (groups, unplaced) =
        stock_stream::hot::split_targets(&all, 2, KIS_WS_SUBSCRIPTION_CAP_DEFAULT, &[]);
    assert!(unplaced.is_empty(), "{unplaced:?}");
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].len() + groups[1].len(), 78);
    for group in &groups {
        assert!(group.len() <= KIS_WS_SUBSCRIPTION_CAP_DEFAULT);
        let keys: std::collections::BTreeSet<&str> =
            group.iter().map(|s| s.tr_key.as_str()).collect();
        for key in keys {
            assert_eq!(
                group.iter().filter(|s| s.tr_key == key).count(),
                3,
                "{key} whole"
            );
        }
    }
}

/// One key: the one socket carries the targets as before.
#[test]
fn one_key_carries_everything_on_its_socket() {
    let all: Vec<Subscription> = tickers(13, 0).iter().flat_map(|t| kr_feeds(t)).collect();
    let (groups, unplaced) =
        stock_stream::hot::split_targets(&all, 1, KIS_WS_SUBSCRIPTION_CAP_DEFAULT, &[]);
    assert!(unplaced.is_empty());
    let mut sorted = all.clone();
    sorted.sort();
    assert_eq!(groups, vec![sorted]);
}

/// A cycle that adds and drops an instrument moves no other instrument between sockets.
#[test]
fn instruments_stay_on_their_socket_across_cycles() {
    let first: Vec<Subscription> = tickers(20, 0).iter().flat_map(|t| kr_feeds(t)).collect();
    let (before, _) =
        stock_stream::hot::split_targets(&first, 2, KIS_WS_SUBSCRIPTION_CAP_DEFAULT, &[]);
    // Drop the first instrument, add a new one.
    let mut next: Vec<Subscription> = tickers(19, 1).iter().flat_map(|t| kr_feeds(t)).collect();
    next.extend(kr_feeds("200000"));
    let (after, unplaced) =
        stock_stream::hot::split_targets(&next, 2, KIS_WS_SUBSCRIPTION_CAP_DEFAULT, &before);
    assert!(unplaced.is_empty());
    for (index, held) in before.iter().enumerate() {
        for s in held
            .iter()
            .filter(|s| s.tr_key != format!("{:06}", 100_000))
        {
            assert!(after[index].contains(s), "{s:?} stayed on socket {index}");
        }
    }
}

/// Uneven feeds can leave room nowhere: what does not fit is returned, never sent over the cap.
#[test]
fn what_no_socket_has_room_for_is_returned_not_sent() {
    // 41 one-feed instruments on one socket of cap 40.
    let all: Vec<Subscription> = (0..41)
        .map(|i| Subscription::new("HDFSCNT0", format!("DNAS{i:04}")).expect("feed"))
        .collect();
    let (groups, unplaced) = stock_stream::hot::split_targets(&all, 1, 40, &[]);
    assert_eq!(groups[0].len(), 40);
    assert_eq!(unplaced.len(), 1);
}

/// FIX-1021 §2-5: under `BookFeed::Held` only a held instrument (an `OPEN_POSITION` claim) takes
/// the book; a working order and a candidate ride the trade feed alone — one unit each — and the
/// set names the book's instruments for the pipeline. A lot that closes gives its book back.
#[test]
fn the_book_feed_is_only_for_held_instruments() {
    let kr = HotConfig {
        include_nxt: false,
        book: BookFeed::Held,
        ..HotConfig::kr()
    };
    let mut hot = HotSet::new(kr, 80, 0).expect("hot set");
    let update = hot
        .apply(
            &[
                demand("005930", DemandReason::OpenPosition, SECOND),
                demand("005930", DemandReason::EntryNearCandidate, SECOND),
                demand("035420", DemandReason::PendingOrder, SECOND),
                demand("000660", DemandReason::EntryNearCandidate, SECOND),
            ],
            SECOND,
        )
        .expect("allocation");
    assert_eq!(
        feeds(&update.targets),
        [
            "H0STASP0:005930",
            "H0STCNT0:000660",
            "H0STCNT0:005930",
            "H0STCNT0:035420",
        ]
    );
    let weights: BTreeMap<String, u16> = update
        .allocation
        .subscribed
        .iter()
        .map(|s| (s.instrument_id.to_string(), s.weight))
        .collect();
    assert_eq!(
        weights,
        [("000660", 1), ("005930", 2), ("035420", 1)]
            .map(|(id, w)| (id.to_string(), w))
            .into()
    );
    assert_eq!(
        hot.book_symbols().iter().collect::<Vec<_>>(),
        ["005930"],
        "the pipeline's one book source"
    );

    // The lot closes; its candidate stays: the book is given back, the trade feed kept.
    let update = hot
        .apply(
            &[
                demand("005930", DemandReason::EntryNearCandidate, SECOND),
                demand("000660", DemandReason::EntryNearCandidate, SECOND),
            ],
            2 * SECOND,
        )
        .expect("allocation");
    assert_eq!(feeds(&update.removed), ["H0STASP0:005930", "H0STCNT0:035420"]);
    assert!(update.added.is_empty());
    assert!(hot.book_symbols().is_empty());

    // The US alike: the level-1 book for the held name only.
    let us = HotConfig {
        include_day_market: false,
        book: BookFeed::Held,
        ..HotConfig::us(
            [("AAPL", UsVenue::Nas), ("MSFT", UsVenue::Nas)]
                .map(|(s, v)| (s.to_string(), v))
                .into(),
        )
    };
    let mut hot = HotSet::new(us, 80, 0).expect("hot set");
    let update = hot
        .apply(
            &[
                demand("AAPL", DemandReason::OpenPosition, SECOND),
                demand("MSFT", DemandReason::EntryNearCandidate, SECOND),
            ],
            SECOND,
        )
        .expect("allocation");
    assert_eq!(
        feeds(&update.targets),
        ["HDFSASP0:DNASAAPL", "HDFSCNT0:DNASAAPL", "HDFSCNT0:DNASMSFT"]
    );
    assert_eq!(hot.book_symbols().iter().collect::<Vec<_>>(), ["AAPL"]);
}

/// FIX-1021 A7 end to end over the runner's document and the HOT set, two keys × 40 = 80 units:
/// 5 held names and 400 candidates of which 60 are within one ATR of `E` → the socket carries the
/// 5 held names on book + trade and the 60 on trade only (70 units); none beyond one ATR takes a
/// unit — those 340 are REST only, neither refused nor degraded.
#[test]
fn eighty_units_carry_the_held_names_and_the_candidates_within_one_atr() {
    use stock_domain::market::MarketId;
    use stock_stream::hot_demand::{HotDemandDocument, HotDemandEntry, PRIORITY_SCENARIO_READY};

    let entry = |id: String, reason: DemandReason, milli: Option<u32>| HotDemandEntry {
        market: MarketId::Kr,
        instrument_id: id,
        reason,
        strategy_id: Some("S03S".to_string()),
        requested_at_ns: SECOND,
        priority: (reason == DemandReason::EntryNearCandidate).then_some(PRIORITY_SCENARIO_READY),
        distance_bp: None,
        band: None,
        setup_rank: None,
        distance_atr_milli: milli,
        proximity_cause: None,
        watch_source: None,
    };
    let mut entries: Vec<HotDemandEntry> = (0..5)
        .map(|i| entry(format!("{:06}", 900_000 + i), DemandReason::OpenPosition, None))
        .collect();
    for i in 0..400_u32 {
        let milli = if i < 60 { 10 + i * 16 } else { 1_010 + i };
        entries.push(entry(
            format!("{:06}", 100_000 + i),
            DemandReason::EntryNearCandidate,
            Some(milli),
        ));
    }
    let document = HotDemandDocument::new(2 * SECOND, "runner", entries, vec![]);
    let demands = document.demands(MarketId::Kr).expect("demands");
    let kr = HotConfig {
        include_nxt: false,
        book: BookFeed::Held,
        ..HotConfig::kr()
    };
    let mut hot = HotSet::new(kr, 2 * KIS_WS_SUBSCRIPTION_CAP_DEFAULT, 0).expect("hot set");
    let update = hot.apply(&demands, 3 * SECOND).expect("allocation");
    assert_eq!(update.wire_units(), 70);
    assert_eq!(
        update
            .targets
            .iter()
            .filter(|target| target.tr_id == TR_KRX_QUOTE)
            .count(),
        5,
        "the book for the held names only"
    );
    assert_eq!(hot.book_symbols().len(), 5);
    let subscribed: std::collections::BTreeSet<String> = update
        .allocation
        .subscribed
        .iter()
        .map(|s| s.instrument_id.to_string())
        .collect();
    assert_eq!(subscribed.len(), 65);
    assert!(
        (60..400).all(|i| !subscribed.contains(&format!("{:06}", 100_000 + i))),
        "none beyond one ATR"
    );
    assert_eq!(update.allocation.rest_only.len(), 340);
    assert!(update.allocation.rejected.is_empty());
    assert!(update.allocation.degraded.is_empty());
}
