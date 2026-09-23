//! S8 E golden — the PIT four clocks a normalized fact carries
//! (`IMP-50-DATA.md` §2/§12, `DAT-11`, `ARCHITECTURE.md` §2-b).
//!
//! What this file has to prove:
//!
//! 1. **Three source clocks, not one.** `occurred`, `available` and `ingested`
//!    are separate answers to separate questions — when it happened, when it
//!    was publishable, when we got it — and a consumer can ask for any of them
//!    by name.
//! 2. **Ordering is refused, never repaired.** `occurred <= available <=
//!    ingested <= decision` is the look-ahead invariant; clamping a violation
//!    would turn a broken feed into a plausible one.
//! 3. **Identity excludes delivery.** Receiving one datum twice, later the
//!    second time, is a duplicate. If the ingest clock counted as identity a
//!    reconnect would look like the source contradicting itself.
//! 4. **Bars carry the ingest clock too.** The bar path is the only producer of
//!    facts inside the host, so a clock it drops is a clock no replay has.

use std::collections::BTreeMap;

use stock_domain::{market::MarketId, numeric::Fixed, quality::Quality, time::Clock};
use stock_provider::orchestrator::registry::ProviderId;
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{BarRow, SOURCE_ID};

const NS: i64 = 1_000_000_000;
/// 2026-09-22T01:00:00Z, the instant the host composition goldens also use.
const START: i64 = 1_790_384_400 * NS;

fn fact(occurred: i64, available: i64, ingested: i64) -> NormalizedFact {
    NormalizedFact {
        provider: ProviderId::new("KIS_WS").expect("registered provider id"),
        route: "kr-bars".into(),
        instrument: "KRX:005930".into(),
        market: MarketId::Kr,
        occurred_at_ns: occurred,
        available_at_ns: available,
        ingested_at_ns: ingested,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([("close".into(), Fixed::new(70_000, 0).expect("scale 0"))]),
    }
}

/// Each clock is addressable, and the binding's choice is what selects it.
#[test]
fn the_three_source_clocks_are_separate_answers() {
    let datum = fact(START, START + NS, START + 5 * NS);
    assert_eq!(datum.clock_ns(Clock::Event), START);
    assert_eq!(datum.clock_ns(Clock::Knowledge), START + NS);
    assert_eq!(datum.clock_ns(Clock::Engine), START + 5 * NS);
    // The three differ, so a consumer that reads the wrong one is wrong by a
    // measurable amount rather than accidentally right.
    assert_eq!(
        [Clock::Event, Clock::Knowledge, Clock::Engine]
            .map(|clock| datum.clock_ns(clock))
            .windows(2)
            .filter(|pair| pair[0] < pair[1])
            .count(),
        2
    );
    // They survive the wire, which is what a DELIVERY_REPLAY journal depends on.
    let bytes = serde_json::to_vec(&datum).expect("a fact must serialize");
    assert_eq!(
        serde_json::from_slice::<NormalizedFact>(&bytes).expect("and round-trip"),
        datum
    );
}

/// Every way of breaking the PIT order is refused at the same gate.
#[test]
fn pit_order_violations_are_refused_not_clamped() {
    let decision = START + 10 * NS;
    assert!(
        fact(START, START + NS, START + 2 * NS)
            .validate(decision)
            .is_ok()
    );
    // Boundary: all four clocks equal is legal — a datum can be published,
    // received and acted on in the same nanosecond.
    assert!(
        fact(decision, decision, decision)
            .validate(decision)
            .is_ok()
    );
    for (occurred, available, ingested, label) in [
        (
            START + NS,
            START,
            START + 2 * NS,
            "published before it happened",
        ),
        (
            START,
            START + 3 * NS,
            START + NS,
            "received before published",
        ),
        (
            START,
            START + NS,
            decision + 1,
            "received after the decision",
        ),
        (-1, START, START + NS, "negative event time"),
    ] {
        let broken = fact(occurred, available, ingested);
        assert!(broken.validate(decision).is_err(), "{label}");
        // Refusal is not a repair: the value the caller passed is untouched.
        assert_eq!(broken.occurred_at_ns, occurred, "{label}");
        assert_eq!(broken.available_at_ns, available, "{label}");
        assert_eq!(broken.ingested_at_ns, ingested, "{label}");
    }
}

/// A datum received twice is one datum. Only the ingest clock may differ.
#[test]
fn datum_identity_excludes_the_delivery_clock() {
    let first = fact(START, START + NS, START + 2 * NS);
    let redelivered = fact(START, START + NS, START + 9 * NS);
    assert!(first.same_datum(&redelivered));
    assert!(redelivered.same_datum(&first));
    assert_ne!(first, redelivered, "the clocks themselves still differ");

    // Anything that is part of the datum still breaks identity.
    let mut corrected = first.clone();
    corrected.revision = 1;
    assert!(!first.same_datum(&corrected));
    let mut repriced = first.clone();
    repriced
        .values
        .insert("close".into(), Fixed::new(70_100, 0).expect("scale 0"));
    assert!(!first.same_datum(&repriced));
    let mut republished = first.clone();
    republished.available_at_ns = START + 3 * NS;
    assert!(
        !first.same_datum(&republished),
        "publication time is the datum's, not ours"
    );
}

/// The bar producer is the only in-host fact producer. It stamps ingest from
/// the clock it was handed — a replay supplies the recorded instant — and the
/// same PIT gate applies to it as to an injected fact.
#[test]
fn a_bar_fact_carries_the_ingest_clock_it_was_given() {
    let row = BarRow {
        instrument_id: "KRX:005930".into(),
        market: "KR".into(),
        ts_ns: START,
        open: 70_000,
        high: 70_200,
        low: 69_900,
        close: 70_100,
        price_scale: 0,
        volume: 1_200,
        turnover: Some(84_120_000),
        pit_available_at_ns: START + 2 * NS,
        quality: "HEALTHY".into(),
        source_id: SOURCE_ID.into(),
        revision: 0,
        // What the writer recorded. The fact's ingest clock is the argument, not
        // this column: a replay hands the recorded instant back in and the live
        // path hands in its own, so there is one clock and one caller of it.
        ingested_at_ns: Some(START + 2 * NS),
    };
    let provider = ProviderId::new("KIS_WS").expect("registered provider id");
    let built = NormalizedFact::from_bar(&row, provider.clone(), "kr-bars".into(), START + 6 * NS)
        .expect("a complete bar row must normalize");
    // Bar facts occur at interval end, become knowable when the aggregator
    // closed them, and are ingested when this process took them.
    assert_eq!(built.occurred_at_ns, START + NS);
    assert_eq!(built.available_at_ns, START + 2 * NS);
    assert_eq!(built.ingested_at_ns, START + 6 * NS);

    // Claiming receipt before the bar was knowable is refused here, not later.
    assert!(
        NormalizedFact::from_bar(&row, provider, "kr-bars".into(), START + NS).is_err(),
        "ingest cannot precede availability"
    );
}
