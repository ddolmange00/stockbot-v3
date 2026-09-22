//! Golden: completed-bar history behind the indicator kernels (S8 E data plane).
//!
//! The fixture is the five-bar series of
//! `rust/stock-data/tests/golden_indicators.rs::five_bars` — true ranges
//! `[6, 4, 7, 5]`, hand-calculated `wilder_atr(bars, 2) = 5.5`. Reusing it is
//! the point of the last test: a series assembled from facts by the store must
//! reach the kernel as the same series, not as something that merely rounds to
//! the same place.

use std::collections::BTreeMap;

use chrono::DateTime;
use stock_data::bar::Bar;
use stock_data::feature_registry::MissingReason;
use stock_data::indicators::wilder_atr;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_domain::quality::Quality;
use stock_host::composition::{Admitted, BarRejected, BarStore, BarsUnavailable, WarmupState};
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_stream::facts::NormalizedFact;

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const INSTRUMENT: &str = "KRX:005930";
/// Bars enough for the fixture; `M1` is a timeframe the capability registry
/// pins no warmup for, so the number is stated by this caller, not derived.
const M1_CAPACITY: usize = 64;

fn start() -> i64 {
    DateTime::parse_from_rfc3339("2026-09-22T01:00:00Z")
        .expect("fixture instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

fn p(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("scale 0 is in contract")
}

fn m1() -> CapabilityId {
    CapabilityId("OHLCV.M1".into())
}

fn warm_store() -> BarStore {
    BarStore::from_capabilities(&builtin())
        .with_capacity(Timeframe::M1, M1_CAPACITY)
        .expect("M1 has no derived minimum to undercut")
}

/// The bar the fixture's row `index` describes, labelled at its interval start.
fn fixture_bar(index: i64, open: i64, high: i64, low: i64, close: i64, volume: i64) -> Bar {
    Bar::new(
        start() + index * MINUTE,
        p(open),
        p(high),
        p(low),
        p(close),
        volume,
    )
    .expect("valid fixture bar")
}

/// The same bar as a normalized fact: `occurred_at_ns` is the interval **end**
/// (`NormalizedFact::from_bar`), published at the close and received a second
/// later, so delivery lag is part of every fixture rather than an afterthought.
fn bar_fact(index: i64, open: i64, high: i64, low: i64, close: i64, volume: i64) -> NormalizedFact {
    let end = start() + (index + 1) * MINUTE;
    NormalizedFact {
        provider: ProviderId::new("KIS_WS").expect("registered provider id"),
        route: "kr-bars".into(),
        instrument: INSTRUMENT.into(),
        market: MarketId::Kr,
        occurred_at_ns: end,
        available_at_ns: end,
        ingested_at_ns: end + NS,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([
            ("open".into(), p(open)),
            ("high".into(), p(high)),
            ("low".into(), p(low)),
            ("close".into(), p(close)),
            ("volume".into(), Fixed::new(volume, 0).expect("count")),
        ]),
    }
}

/// `decision_at_ns` for the fact of row `index`: the instant it was received.
fn decision(index: i64) -> i64 {
    start() + (index + 1) * MINUTE + NS
}

/// Five bars whose true ranges are `[6, 4, 7, 5]`
/// (`stock-data/tests/golden_indicators.rs::five_bars`).
fn five_rows() -> [(i64, i64, i64, i64, i64, i64); 5] {
    [
        (0, 99, 102, 98, 100, 10),
        (1, 100, 105, 99, 104, 20),
        (2, 104, 107, 103, 106, 30),
        (3, 106, 108, 101, 102, 40),
        (4, 102, 104, 99, 103, 50),
    ]
}

fn admit_five(store: &mut BarStore) {
    for (index, open, high, low, close, volume) in five_rows() {
        let fact = bar_fact(index, open, high, low, close, volume);
        assert_eq!(
            store.admit(&m1(), &fact, decision(index)),
            Ok(Admitted::Appended),
            "row {index}"
        );
    }
}

/// A short lane is `MISSING` + `WARMUP`, never a padded or zero-filled slice —
/// and a timeframe nobody declared a depth for has no invented capacity.
#[test]
fn warmup_short_is_missing_not_zero() {
    let mut store = warm_store();
    for index in 0..14 {
        let fact = bar_fact(index, 100, 101, 99, 100, 1);
        assert_eq!(
            store.admit(&m1(), &fact, decision(index)),
            Ok(Admitted::Appended)
        );
    }

    // Fourteen bars cannot answer a fifteen-bar question. `atr_14` needs
    // `period + 1` (`feature_registry.rs` `atr_14` min_observations = 15).
    let short = store
        .bars(INSTRUMENT, Timeframe::M1, 15)
        .expect_err("fifteen bars are not there");
    assert_eq!(short, BarsUnavailable::Warmup { have: 14, need: 15 });
    assert_eq!(short.quality(), Quality::Missing);
    assert_eq!(short.missing_reason(), MissingReason::Warmup);
    // The window it can answer is answered exactly, not approximately.
    assert_eq!(
        store.bars(INSTRUMENT, Timeframe::M1, 14).map(<[Bar]>::len),
        Ok(14)
    );

    // An unobserved lane is MISSING/NO_INPUT, a different statement from warmup.
    let absent = store
        .bars("KRX:000660", Timeframe::M1, 1)
        .expect_err("never observed");
    assert_eq!(absent.missing_reason(), MissingReason::NoInput);

    // D1 capacity comes from the feature registry's deepest warmup
    // (`market_rv20_pctile` = 264, `stock-data/src/feature_registry.rs`).
    assert_eq!(store.capacity(Timeframe::D1), Some(264));
    let warming = store.warmup_state(INSTRUMENT, Timeframe::D1);
    assert_eq!(warming, WarmupState::Warming { have: 0, need: 264 });
    assert_eq!(warming.quality(), Quality::Missing);
    // M1 has no declared minimum, so warmup is `Unpinned`, not a fabricated one.
    assert_eq!(
        store.warmup_state(INSTRUMENT, Timeframe::M1),
        WarmupState::Unpinned { have: 14 }
    );

    // Without a declared capacity the store refuses to serve rather than guess.
    let underived = BarStore::from_capabilities(&builtin());
    assert_eq!(underived.capacity(Timeframe::M1), None);
    assert_eq!(
        underived.bars(INSTRUMENT, Timeframe::M1, 1),
        Err(BarsUnavailable::CapacityUnset(Timeframe::M1))
    );
    // More than the lane can ever hold is refused as a contract error, not as
    // warmup that patience would fix.
    assert_eq!(
        store.bars(INSTRUMENT, Timeframe::M1, M1_CAPACITY + 1),
        Err(BarsUnavailable::BeyondCapacity {
            timeframe: Timeframe::M1,
            requested: M1_CAPACITY + 1,
            capacity: M1_CAPACITY,
        })
    );
    assert_eq!(
        store.bars(INSTRUMENT, Timeframe::M1, 0),
        Err(BarsUnavailable::EmptyWindow)
    );
}

/// Anything that is not a whole, closed, trustworthy bar stays out of history.
#[test]
fn incomplete_bar_never_enters_history() {
    let mut store = warm_store();
    admit_five(&mut store);
    let before: Vec<Bar> = store
        .bars(INSTRUMENT, Timeframe::M1, 5)
        .expect("five warmed")
        .to_vec();

    // (a) A fact that does not carry the whole bar.
    let mut partial = bar_fact(5, 103, 106, 102, 105, 60);
    partial.values.remove("close");
    assert!(matches!(
        store.admit(&m1(), &partial, decision(5)),
        Err(BarRejected::Incomplete(_))
    ));

    // (b) A datum whose own quality says it is not an observation.
    let mut stale = bar_fact(5, 103, 106, 102, 105, 60);
    stale.quality = Quality::Stale;
    assert_eq!(
        store.admit(&m1(), &stale, decision(5)),
        Err(BarRejected::Quality(Quality::Stale))
    );

    // (c) Inverted geometry is `Bar`'s refusal, not a repair.
    let mut inverted = bar_fact(5, 103, 100, 102, 105, 60);
    inverted.values.insert("high".into(), p(100));
    assert!(matches!(
        store.admit(&m1(), &inverted, decision(5)),
        Err(BarRejected::Malformed(_))
    ));

    // (d) A calendar-bounded timeframe has no derivable interval start here.
    let daily = bar_fact(5, 103, 106, 102, 105, 60);
    assert_eq!(
        store.admit(&CapabilityId("OHLCV.D1".into()), &daily, decision(5)),
        Err(BarRejected::CalendarBoundedTimeframe(Timeframe::D1))
    );

    // (e) A capability that is not a bar at all.
    let sector = CapabilityId("SECTOR_RS.MAP".into());
    assert_eq!(
        store.admit(&sector, &bar_fact(5, 103, 106, 102, 105, 60), decision(5)),
        Err(BarRejected::NotABarCapability(sector))
    );

    // Five refusals later the history is exactly what it was.
    assert_eq!(store.bars(INSTRUMENT, Timeframe::M1, 5), Ok(&before[..]));
    assert!(store.revisions().is_empty());
}

/// A correction replaces a bar only by a strictly higher revision, the outcome
/// does not depend on arrival order, and the replacement is auditable.
#[test]
fn revision_correction_is_deterministic_and_audited() {
    let mut store = warm_store();
    admit_five(&mut store);

    // The late tick corrects row 4: same interval, revision 1, higher high.
    let mut corrected = bar_fact(4, 102, 109, 99, 103, 55);
    corrected.values.insert("high".into(), p(109));
    corrected.revision = 1;
    assert_eq!(
        store.admit(&m1(), &corrected, decision(4)),
        Ok(Admitted::Revised { from: 0, to: 1 })
    );
    let latest = store
        .latest_completed(INSTRUMENT, Timeframe::M1)
        .expect("a bar is held");
    assert_eq!(latest.bar.high(), p(109));
    assert_eq!(latest.provenance.revision, 1);
    assert_eq!(store.revisions().len(), 1);
    let record = &store.revisions()[0];
    assert_eq!((record.from_revision, record.to_revision), (0, 1));
    assert_eq!(record.occurred_at_ns, corrected.occurred_at_ns);
    assert_eq!(record.observed_at_ns, corrected.ingested_at_ns);
    assert_eq!(record.timeframe, Timeframe::M1);

    // The superseded revision cannot come back, and re-delivery is idempotent.
    let (index, open, high, low, close, volume) = five_rows()[4];
    let original = bar_fact(index, open, high, low, close, volume);
    assert_eq!(
        store.admit(&m1(), &original, decision(4)),
        Ok(Admitted::Superseded { stored: 1 })
    );
    assert_eq!(
        store.admit(&m1(), &corrected, decision(4)),
        Ok(Admitted::Duplicate)
    );
    assert_eq!(store.revisions().len(), 1, "neither is a new correction");

    // A different bar under a revision already published is refused, never an
    // overwrite of what a decision may already have read.
    let mut contradiction = corrected.clone();
    contradiction.values.insert("high".into(), p(111));
    assert_eq!(
        store.admit(&m1(), &contradiction, decision(4)),
        Err(BarRejected::RevisionConflict {
            occurred_at_ns: corrected.occurred_at_ns,
            revision: 1,
        })
    );

    // Arrival order does not decide the outcome: correction first, original
    // second, and the same bar is held.
    let mut reordered = warm_store();
    for (index, open, high, low, close, volume) in five_rows().into_iter().take(4) {
        let fact = bar_fact(index, open, high, low, close, volume);
        assert_eq!(
            reordered.admit(&m1(), &fact, decision(index)),
            Ok(Admitted::Appended)
        );
    }
    assert_eq!(
        reordered.admit(&m1(), &corrected, decision(4)),
        Ok(Admitted::Appended)
    );
    assert_eq!(
        reordered.admit(&m1(), &original, decision(4)),
        Ok(Admitted::Superseded { stored: 1 })
    );
    assert_eq!(
        reordered.bars(INSTRUMENT, Timeframe::M1, 5),
        store.bars(INSTRUMENT, Timeframe::M1, 5),
        "the held series does not depend on arrival order"
    );
}

/// The three source clocks survive storage unchanged, and a datum that is
/// look-ahead at the decision instant is refused rather than clamped.
#[test]
fn pit4_ordering_is_preserved_and_future_facts_refused() {
    let mut store = warm_store();
    let published_late = {
        let mut fact = bar_fact(0, 99, 102, 98, 100, 10);
        // Published two seconds after the interval closed, received a second
        // after that: a delivery this store must not flatten.
        fact.available_at_ns = fact.occurred_at_ns + 2 * NS;
        fact.ingested_at_ns = fact.occurred_at_ns + 3 * NS;
        fact
    };
    assert_eq!(
        store.admit(&m1(), &published_late, published_late.ingested_at_ns),
        Ok(Admitted::Appended)
    );
    let held = store
        .latest_completed(INSTRUMENT, Timeframe::M1)
        .expect("a bar is held")
        .provenance;
    assert_eq!(held.occurred_at_ns, published_late.occurred_at_ns);
    assert_eq!(held.available_at_ns, published_late.available_at_ns);
    assert_eq!(held.ingested_at_ns, published_late.ingested_at_ns);
    // The bar is labelled at its interval start, one minute before the end.
    assert_eq!(
        store
            .latest_completed(INSTRUMENT, Timeframe::M1)
            .expect("a bar is held")
            .bar
            .ts_ns(),
        published_late.occurred_at_ns - MINUTE
    );

    // Received after the decision: the datum did not exist for that decision.
    assert!(matches!(
        store.admit(&m1(), &published_late, published_late.ingested_at_ns - 1),
        Err(BarRejected::Pit(_))
    ));
    // Published before the event it reports.
    let mut impossible = bar_fact(1, 100, 105, 99, 104, 20);
    impossible.available_at_ns = impossible.occurred_at_ns - NS;
    assert!(matches!(
        store.admit(&m1(), &impossible, decision(1)),
        Err(BarRejected::Pit(_))
    ));
    // A bar of an interval that has not happened yet.
    let mut future = bar_fact(9, 100, 105, 99, 104, 20);
    future.available_at_ns = future.occurred_at_ns;
    future.ingested_at_ns = future.occurred_at_ns;
    assert!(matches!(
        store.admit(&m1(), &future, decision(0)),
        Err(BarRejected::Pit(_))
    ));

    // None of the three refusals reached history.
    assert_eq!(
        store.bars(INSTRUMENT, Timeframe::M1, 1).map(<[Bar]>::len),
        Ok(1)
    );

    // A late interval that fell out of the window is refused, not appended out
    // of order: a series must stay a series.
    let mut tight = BarStore::from_capabilities(&builtin())
        .with_capacity(Timeframe::M1, 2)
        .expect("stated capacity");
    for index in 0..3 {
        let fact = bar_fact(index + 1, 100, 101, 99, 100, 1);
        assert_eq!(
            tight.admit(&m1(), &fact, decision(index + 1)),
            Ok(Admitted::Appended)
        );
    }
    let overtaken = bar_fact(0, 100, 101, 99, 100, 1);
    assert_eq!(
        tight.admit(&m1(), &overtaken, decision(3)),
        Err(BarRejected::LateBeyondWindow {
            occurred_at_ns: overtaken.occurred_at_ns,
            capacity: 2,
        })
    );
}

/// The series the store hands a kernel is the series the kernel would have been
/// given directly — same bars, same order, same value.
#[test]
fn indicator_over_store_matches_stock_data_kernel_on_fixture() {
    let mut store = warm_store();
    admit_five(&mut store);

    let direct: Vec<Bar> = five_rows()
        .into_iter()
        .map(|(index, open, high, low, close, volume)| {
            fixture_bar(index, open, high, low, close, volume)
        })
        .collect();
    let stored = store
        .bars(INSTRUMENT, Timeframe::M1, 5)
        .expect("five warmed");
    assert_eq!(stored, &direct[..]);

    let from_store = wilder_atr(stored, 2).expect("well formed").expect("warm");
    let from_fixture = wilder_atr(&direct, 2).expect("well formed").expect("warm");
    assert_eq!(from_store.stat(), from_fixture.stat());
    // Hand calculation of `golden_indicators.rs`: TRs [6, 4, 7, 5],
    // seed (6+4)/2 = 5.0, then (5.0+7)/2 = 6.0, then (6.0+5)/2 = 5.5.
    assert_eq!(from_store.stat(), 5.5);
    assert_eq!(from_store.price_scale(), 0);

    // A four-bar window is the last four bars, so a shorter window is a
    // different — and still exact — answer, never a truncation of this one.
    let tail = store
        .bars(INSTRUMENT, Timeframe::M1, 4)
        .expect("four warmed");
    assert_eq!(tail, &direct[1..]);
}
