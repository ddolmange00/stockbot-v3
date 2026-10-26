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
//! 5. **Categories and flags ride the same datum.** `codes` and `flags` are
//!    gated, compared and serialized with the numbers; a fact that carries
//!    neither is byte-for-byte the fact it was before either existed.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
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
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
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

/// The 2026-10-05 transition at the tail: a US REST-tape minute (`kis-rest`)
/// written under the old blanket `DEGRADED` and one written `HEALTHY` under
/// the new rule are the same fact when their values are the same — the reader
/// takes the quality the values earn (`stock_data::volume_basis::
/// effective_bar_quality`): the prices' quality, `DEGRADED` only for a turnover
/// that contradicts the bar, an absent one being the traded value's gap; either
/// way no turnover is read. The websocket's (`kis-ws`) labels stand; KR's REST tape is read the
/// same way from 2026-10-26 (its 09:00 minute without a turnover keeps its prices).
#[test]
fn a_us_rest_minute_is_read_at_the_quality_its_values_earn() {
    let row = |market: &str, source: &str, quality: &str, turnover: Option<i64>| BarRow {
        instrument_id: "AAPL".into(),
        market: market.into(),
        ts_ns: START,
        open: 2_572_000,
        high: 2_573_000,
        low: 2_571_000,
        close: 2_572_000,
        price_scale: 4,
        volume: 100,
        turnover,
        pit_available_at_ns: START + 61 * NS,
        quality: quality.into(),
        source_id: source.into(),
        revision: 0,
        ingested_at_ns: Some(START + 61 * NS),
    };
    let provider = ProviderId::new("KIS_REST").expect("registered provider id");
    let read = |row: &BarRow| {
        NormalizedFact::from_bar_of(
            row,
            60 * NS,
            provider.clone(),
            "us-m1".into(),
            START + 62 * NS,
        )
        .expect("a complete minute row")
    };
    let valid = Some(257_200_000);
    let old = read(&row("US", "kis-rest", "DEGRADED", valid));
    let new = read(&row("US", "kis-rest", "HEALTHY", valid));
    assert_eq!(old.quality, Quality::Healthy);
    assert!(
        old.same_datum(&new),
        "one datum, whichever rule labelled it"
    );
    assert_eq!(
        read(&row("US", "kis_overseas_minute", "DEGRADED", valid)).quality,
        Quality::Healthy
    );
    // The prices and the traded value apart (lead 46 2026-10-13): an absent turnover is the
    // traded value's gap, not the prices' — HEALTHY, no turnover read; one that contradicts the
    // bar (average 2,600.0 above its high) is DEGRADED and not read either.
    for label in ["DEGRADED", "HEALTHY"] {
        let absent = read(&row("US", "kis-rest", label, None));
        assert_eq!(absent.quality, Quality::Healthy);
        assert!(!absent.values.contains_key("turnover"));
        let contradicting = read(&row("US", "kis-rest", label, Some(260_000_000)));
        assert_eq!(contradicting.quality, Quality::Degraded);
        assert!(!contradicting.values.contains_key("turnover"));
    }
    assert!(
        new.values.contains_key("turnover"),
        "an agreeing turnover is read"
    );
    // A DEGRADED S1 bar is the stream aggregator's outage mark: kept.
    assert_eq!(
        read(&row("US", SOURCE_ID, "DEGRADED", valid)).quality,
        Quality::Degraded
    );
    assert_eq!(
        read(&row("KR", "kis-rest", "DEGRADED", valid)).quality,
        Quality::Healthy
    );
    assert_eq!(
        read(&row("KR", "kis-rest", "DEGRADED", None)).quality,
        Quality::Healthy
    );
}

// ── codes and flags ──────────────────────────────────────────────────────────

/// A numbers-only fact exactly as the code before `codes`/`flags` existed
/// serialized it — bytes and SHA-256 captured from that build (fe66a6e7), not
/// from this one. Every recorded journal, every digest common truth takes over
/// a fact (`TruthView` revisions and fingerprints) and every fact id depends on
/// these bytes staying put.
const LEGACY_JSON: &str = concat!(
    r#"{"provider":"KIS_WS","route":"kr-bars","instrument":"KRX:005930","market":"KR","#,
    r#""occurred_at_ns":1790384401000000000,"available_at_ns":1790384402000000000,"#,
    r#""ingested_at_ns":1790384406000000000,"revision":0,"quality":"HEALTHY","#,
    r#""values":{"close":{"raw":70100,"scale":0},"volume":{"raw":1200,"scale":0}}}"#,
);
const LEGACY_SHA256: &str = "eceeb000382ddf2ee46841fc6834edf5f0270a2481fb0ce3481cbb00bce8d308";

fn sha256(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// A journal line written before the change still loads, and a fact without
/// codes or flags writes the very bytes it always did. The two maps appear on
/// the wire only when they hold something.
#[test]
fn a_numbers_only_fact_keeps_its_legacy_bytes() {
    let legacy: NormalizedFact =
        serde_json::from_str(LEGACY_JSON).expect("a legacy journal line loads");
    assert!(legacy.codes.is_empty() && legacy.flags.is_empty());
    let written = serde_json::to_string(&legacy).expect("serializes");
    assert_eq!(written, LEGACY_JSON);
    assert_eq!(sha256(&written), LEGACY_SHA256);

    let mut coded = legacy.clone();
    coded.codes.insert("session".into(), "REGULAR".into());
    let text = serde_json::to_string(&coded).expect("serializes");
    assert!(
        text.ends_with(r#""codes":{"session":"REGULAR"}}"#),
        "{text}"
    );
    assert!(!text.contains("flags"), "an empty map stays off the wire");
    assert_ne!(sha256(&text), LEGACY_SHA256);

    let mut flagged = legacy.clone();
    flagged.flags.insert("halted".into(), false);
    let text = serde_json::to_string(&flagged).expect("serializes");
    assert!(text.ends_with(r#""flags":{"halted":false}}"#), "{text}");
    assert!(!text.contains("codes"));

    for fact in [coded, flagged] {
        let bytes = serde_json::to_vec(&fact).expect("serializes");
        assert_eq!(
            serde_json::from_slice::<NormalizedFact>(&bytes).expect("round-trips"),
            fact
        );
    }
}

/// A fact with no numbers: `values` emptied, the named fields given by `add`.
fn categorical(add: impl FnOnce(&mut NormalizedFact)) -> NormalizedFact {
    let mut datum = fact(START, START + NS, START + 2 * NS);
    datum.values.clear();
    add(&mut datum);
    datum
}

/// Every rule of the datum gate, at the value it accepts and the first value
/// past it: the field count, names, one map per name, and what a code may be.
#[test]
fn codes_and_flags_pass_the_same_gate_as_numbers() {
    let decision = START + 10 * NS;
    let ok = |datum: &NormalizedFact, label: &str| {
        assert!(datum.validate(decision).is_ok(), "{label} must pass");
    };
    let refused = |datum: &NormalizedFact, label: &str| {
        assert!(datum.validate(decision).is_err(), "{label} must be refused");
    };

    // A code or a flag alone is a datum; nothing at all is not.
    ok(
        &categorical(|f| {
            f.codes.insert("session".into(), "REGULAR".into());
        }),
        "a code alone",
    );
    ok(
        &categorical(|f| {
            f.flags.insert("halted".into(), false);
        }),
        "a flag alone",
    );
    refused(&categorical(|_| {}), "no field at all");

    // 256 fields across the three maps, then one more (was 128: the runner's confluence fact
    // needs ≈145, lead a2 2026-10-20).
    let full = categorical(|f| {
        for index in 0..128 {
            f.values
                .insert(format!("v{index}"), Fixed::new(1, 0).expect("scale 0"));
            f.codes.insert(format!("c{index}"), "X".into());
        }
    });
    ok(&full, "256 fields");
    let mut over = full.clone();
    over.flags.insert("one_more".into(), true);
    refused(&over, "257 fields");
    let why = over.validate(decision).expect_err("257 fields");
    assert!(
        why.contains("fields=257/256"),
        "the refusal names the bound: {why}"
    );

    // Names: 128 bytes pass, 129 and blank do not — in every map.
    let long = "n".repeat(128);
    let longer = "n".repeat(129);
    ok(
        &categorical(|f| {
            f.codes.insert(long.clone(), "X".into());
        }),
        "a 128-byte code name",
    );
    for name in [longer.as_str(), "", "  "] {
        refused(
            &categorical(|f| {
                f.codes.insert(name.into(), "X".into());
            }),
            "a bad code name",
        );
        refused(
            &categorical(|f| {
                f.flags.insert(name.into(), true);
            }),
            "a bad flag name",
        );
    }

    // One name, one type.
    let mut twice = fact(START, START + NS, START + 2 * NS);
    twice.codes.insert("close".into(), "X".into());
    refused(&twice, "a name that is both a number and a code");
    refused(
        &categorical(|f| {
            f.codes.insert("x".into(), "A".into());
            f.flags.insert("x".into(), true);
        }),
        "a name that is both a code and a flag",
    );

    // Code values: non-blank, at most 256 bytes, spellable as a guard literal.
    for (value, pass, label) in [
        ("n".repeat(256), true, "256 bytes"),
        ("n".repeat(257), false, "257 bytes"),
        (String::new(), false, "empty"),
        ("   ".into(), false, "blank"),
        (" A ".into(), true, "padded, kept verbatim"),
        (
            "it's".into(),
            true,
            "a single quote alone (spelled \"it's\")",
        ),
        (
            r#"say "hi""#.into(),
            true,
            "a double quote alone (spelled 'say \"hi\"')",
        ),
        (
            r#"it's "x""#.into(),
            false,
            "both quotes: no literal can equal it",
        ),
    ] {
        let datum = categorical(|f| {
            f.codes.insert("kind".into(), value.clone());
        });
        if pass {
            ok(&datum, label);
            assert_eq!(datum.codes["kind"], value, "{label}: stored verbatim");
        } else {
            refused(&datum, label);
        }
    }

    // The PIT gate still applies to a fact that carries no number.
    let mut early = categorical(|f| {
        f.flags.insert("halted".into(), true);
    });
    early.ingested_at_ns = decision + 1;
    refused(&early, "a flag received after the decision");
}

/// Codes and flags are part of the datum: changing either breaks identity,
/// re-receiving the same ones does not.
#[test]
fn identity_covers_codes_and_flags() {
    let mut first = fact(START, START + NS, START + 2 * NS);
    first.codes.insert("session".into(), "REGULAR".into());
    first.flags.insert("halted".into(), false);
    let mut redelivered = first.clone();
    redelivered.ingested_at_ns = START + 9 * NS;
    assert!(first.same_datum(&redelivered));

    let mut recoded = first.clone();
    recoded
        .codes
        .insert("session".into(), "CLOSE_AUCTION".into());
    assert!(!first.same_datum(&recoded));
    let mut reflagged = first.clone();
    reflagged.flags.insert("halted".into(), true);
    assert!(!first.same_datum(&reflagged));
    let mut dropped = first.clone();
    dropped.flags.clear();
    assert!(
        !first.same_datum(&dropped),
        "an absent flag is not a false one"
    );
}
