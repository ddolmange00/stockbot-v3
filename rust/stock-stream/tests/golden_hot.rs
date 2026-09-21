//! Golden: HOT demand -> subscription diff (S8 E-4a §4).
//!
//! The scarcity rules themselves are `stock-feed`'s goldens. What is pinned
//! here is the wiring: that an allocated instrument becomes the right KIS
//! feeds, that the diff is a diff, and that a capacity breach reaches the
//! caller instead of looking like a routine eviction.

use std::collections::BTreeMap;

use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::{Demand, DemandReason, KIS_WS_SUBSCRIPTION_CAP_DEFAULT};
use stock_stream::hot::{
    HotConfig, HotSet, TR_KRX_QUOTE, TR_KRX_TRADE, TR_NXT_TRADE, TR_OVERSEAS_TRADE, UsVenue,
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
    }
}

fn feeds(update_targets: &[Subscription]) -> Vec<String> {
    update_targets
        .iter()
        .map(|target| format!("{}:{}", target.tr_id, target.tr_key))
        .collect()
}

#[test]
fn kr_instrument_becomes_three_feeds() {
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
            format!("{TR_KRX_QUOTE}:005930"),
            format!("{TR_KRX_TRADE}:005930"),
        ],
        "NXT trade, KRX book and KRX trade, sorted by tr_id"
    );
    assert_eq!(update.added.len(), 3);
    assert!(update.removed.is_empty());
    assert!(update.capacity_breach.is_none());
}

#[test]
fn trade_only_config_drops_the_book_and_nxt() {
    let config = HotConfig {
        market: MarketId::Kr,
        include_nxt: false,
        include_quote: false,
        us_venues: BTreeMap::new(),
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
            format!("{TR_KRX_QUOTE}:035720"),
            format!("{TR_KRX_TRADE}:035720"),
        ]
    );
    assert_eq!(
        feeds(&update.removed),
        vec![
            format!("{TR_NXT_TRADE}:005930"),
            format!("{TR_KRX_QUOTE}:005930"),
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
    assert_eq!(update.targets.len(), 3);
}

/// One wire unit cannot carry a three-feed KR instrument. Counting instruments
/// would have opened three subscriptions against a one-subscription cap and
/// found out from KIS (GPT-AUTO-CHECK-0002 P0).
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
    assert_eq!(breach.needed, 6, "two KR instruments cost six wire units");
    assert_eq!(breach.unsubscribed.len(), 2);
}

/// Three units is exactly one KR instrument; the second one breaches.
#[test]
fn a_three_unit_limit_carries_exactly_one_kr_instrument() {
    let mut hot = HotSet::new(HotConfig::kr(), 3, 0).expect("allocator builds");
    let update = hot
        .apply(
            &[
                demand("000660", DemandReason::OpenPosition, SECOND),
                demand("005930", DemandReason::OpenPosition, 2 * SECOND),
            ],
            2 * SECOND,
        )
        .expect("allocation succeeds");

    assert_eq!(update.targets.len(), 3);
    assert!(
        feeds(&update.targets)
            .iter()
            .all(|feed| feed.ends_with("000660"))
    );
    assert_eq!(update.capacity_breach.as_ref().map(|b| b.needed), Some(6));
}

/// The KIS default cap of 40 subscriptions holds 13 KR instruments = 39 feeds.
#[test]
fn the_default_cap_holds_thirteen_kr_instruments() {
    let limit = KIS_WS_SUBSCRIPTION_CAP_DEFAULT;
    let mut hot = HotSet::new(HotConfig::kr(), limit, 0).expect("allocator builds");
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
    assert_eq!(update.allocation.subscribed.len(), 13);
    assert_eq!(update.targets.len(), 39);
    assert!(
        update.targets.len() <= limit,
        "the target set may never exceed the provider cap"
    );
}

/// A US instrument costs two feeds, so the same cap holds twenty.
#[test]
fn the_default_cap_holds_twenty_us_instruments() {
    let limit = KIS_WS_SUBSCRIPTION_CAP_DEFAULT;
    let config = HotConfig {
        market: MarketId::Us,
        include_nxt: false,
        include_quote: false,
        us_venues: (0..25)
            .map(|index| (format!("SYM{index:03}"), UsVenue::Nas))
            .collect(),
    };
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
fn ui_demand_never_takes_a_slot_from_a_position() {
    // Three units: exactly one KR instrument fits, and it is the position.
    let mut hot = HotSet::new(HotConfig::kr(), 3, 0).expect("allocator builds");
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
/// a three-feed instrument is re-priced before it reaches the allocator.
#[test]
fn the_caller_cannot_understate_the_wire_cost() {
    let mut hot = HotSet::new(HotConfig::kr(), 4, 0).expect("allocator builds");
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
        "four units cannot carry two three-feed instruments, whatever the demand said"
    );
    assert_eq!(update.allocation.subscribed[0].weight, 3);
    assert_eq!(update.targets.len(), 3);
}

#[test]
fn us_instrument_becomes_the_two_overseas_feeds() {
    let config = HotConfig {
        market: MarketId::Us,
        include_nxt: false,
        include_quote: false,
        us_venues: BTreeMap::from([("AAPL".to_string(), UsVenue::Nas)]),
    };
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

#[test]
fn unknown_identity_is_refused_not_guessed() {
    let mut kr = HotSet::new(HotConfig::kr(), 8, 0).expect("allocator builds");
    let error = kr
        .apply(
            &[demand("AAPL", DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect_err("a US ticker is not a KRX code");
    assert_eq!(error.code(), "UNSUPPORTED_TARGET");

    let config = HotConfig {
        market: MarketId::Us,
        include_nxt: false,
        include_quote: false,
        us_venues: BTreeMap::new(),
    };
    let mut us = HotSet::new(config, 8, 0).expect("allocator builds");
    let error = us
        .apply(
            &[demand("AAPL", DemandReason::OpenPosition, SECOND)],
            SECOND,
        )
        .expect_err("a US symbol with no known venue must not be guessed");
    assert!(error.to_string().contains("no known venue"), "{error}");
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
