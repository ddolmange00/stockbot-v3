//! Golden: completed-bar history behind the indicator kernels (S8 E data plane).
//!
//! The fixture is the five-bar series of
//! `rust/stock-data/tests/golden_indicators.rs::five_bars` — true ranges
//! `[6, 4, 7, 5]`, hand-calculated `wilder_atr(bars, 2) = 5.5`. Reusing it is
//! the point of the fixed-width tests: a series assembled from facts by the
//! store must reach the kernel as the same series, not as something that merely
//! rounds to the same place.
//!
//! The calendar-bounded lanes (`D1`, `W1`) follow: with a market's calendar
//! injected, the store reads a bar's interval from that calendar — weekends,
//! holidays, the 2026-06-03 ad-hoc closure, the ISO week, the year end, the
//! NYSE early close — and refuses a day it does not know. Last, a fixed-width
//! bar cut at a session close: stored under its grid start, and only when the
//! calendar bears the cut out.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::{DateTime, Datelike, NaiveDate};
use sha2::{Digest, Sha256};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, TradingDaySet, UsRuleCalendar};
use stock_data::feature_registry::MissingReason;
use stock_data::indicators::wilder_atr;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_domain::quality::Quality;
use stock_domain::time::Pit4;
use stock_features::lanes::{
    Admitted, BarFact, BarRejected, BarStore, BarsUnavailable, WarmupState,
};
use stock_strategy::registry::capability::{CapabilityId, builtin};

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

/// The stream's normalized fact as these fixtures write it — its fields by their names — read
/// by the lanes through [`BarFact`]: the entry check is the stream's PIT-4 clock check (its
/// message `invalid PIT clocks: …`; the stream's shape checks are its own and no fixture here
/// reaches them), and the identity the host's `fact_digest` framing, receipt clock left out.
#[derive(Clone, Debug, PartialEq)]
struct TestFact {
    provider: String,
    route: String,
    instrument: String,
    market: MarketId,
    occurred_at_ns: i64,
    available_at_ns: i64,
    ingested_at_ns: i64,
    revision: u32,
    quality: Quality,
    values: BTreeMap<String, Fixed>,
    codes: BTreeMap<String, String>,
    flags: BTreeMap<String, bool>,
}

impl BarFact for TestFact {
    fn instrument(&self) -> &str {
        &self.instrument
    }
    fn market(&self) -> MarketId {
        self.market
    }
    fn occurred_at_ns(&self) -> i64 {
        self.occurred_at_ns
    }
    fn available_at_ns(&self) -> i64 {
        self.available_at_ns
    }
    fn ingested_at_ns(&self) -> i64 {
        self.ingested_at_ns
    }
    fn revision(&self) -> u32 {
        self.revision
    }
    fn quality(&self) -> Quality {
        self.quality
    }
    fn value(&self, name: &str) -> Option<Fixed> {
        self.values.get(name).copied()
    }
    fn flag(&self, name: &str) -> Option<bool> {
        self.flags.get(name).copied()
    }
    fn validate(&self, decision_at_ns: i64) -> Result<(), String> {
        Pit4::new(
            self.occurred_at_ns,
            self.available_at_ns,
            self.ingested_at_ns,
            decision_at_ns,
        )
        .map(|_| ())
        .map_err(|error| format!("invalid PIT clocks: {error}"))
    }
    fn identity(&self) -> [u8; 32] {
        let mut datum = String::new();
        let mut field = |name: &str, value: &str| {
            datum.push_str(&format!("{name}={}:{value}\n", value.len()));
        };
        field("provider", &self.provider);
        field("route", &self.route);
        field("instrument", &self.instrument);
        field("market", self.market.code());
        field("occurred_at_ns", &self.occurred_at_ns.to_string());
        field("available_at_ns", &self.available_at_ns.to_string());
        field("revision", &self.revision.to_string());
        field("quality", self.quality.code());
        for (name, value) in &self.values {
            field(
                "value",
                &format!("{}:{name}={}/{}", name.len(), value.raw(), value.scale()),
            );
        }
        for (name, code) in &self.codes {
            field("code", &format!("{}:{name}={code}", name.len()));
        }
        for (name, flag) in &self.flags {
            field("flag", &format!("{}:{name}={flag}", name.len()));
        }
        Sha256::digest(datum.as_bytes()).into()
    }
}

fn warm_store() -> BarStore {
    BarStore::from_capabilities(&builtin())
        .with_capacity(Timeframe::M1, M1_CAPACITY)
        .expect("M1 has no derived minimum to undercut")
}

/// The read-set identity keeps the admitted fact's source metadata and stays
/// aligned with the bounded bar window when its front is trimmed. Empty or
/// invalid windows have no identity, and receipt-only duplicates keep it.
#[test]
fn input_identity_follows_admitted_revisions_and_the_retained_window() {
    let mut bounded = BarStore::from_capabilities(&builtin())
        .with_capacity(Timeframe::M1, 3)
        .unwrap();
    let mut reference = warm_store();
    for (index, open, high, low, close, volume) in five_rows() {
        let fact = bar_fact(index, open, high, low, close, volume);
        bounded.admit(&m1(), &fact, decision(index)).unwrap();
        if index >= 2 {
            reference.admit(&m1(), &fact, decision(index)).unwrap();
        }
    }
    let window = |store: &BarStore| store.input_digest(INSTRUMENT, Timeframe::M1, 0..3).unwrap();
    let first = window(&bounded);
    assert_eq!(
        first,
        window(&reference),
        "trimming retains the corresponding fact identities"
    );
    for range in [0..0, 0..4, 4..5] {
        assert!(
            bounded
                .input_digest(INSTRUMENT, Timeframe::M1, range)
                .is_none()
        );
    }
    let (index, open, high, low, close, volume) = five_rows()[4];
    let mut corrected = bar_fact(index, open, high, low, close, volume);
    corrected.revision = 1;
    corrected
        .codes
        .insert("source_revision".into(), "fixture-v2".into());
    let prefix = bounded
        .input_digest(INSTRUMENT, Timeframe::M1, 0..2)
        .unwrap();
    bounded.admit(&m1(), &corrected, decision(index)).unwrap();
    assert_ne!(
        window(&bounded),
        first,
        "unchanged numbers retain their new input identity"
    );
    assert_eq!(
        bounded
            .input_digest(INSTRUMENT, Timeframe::M1, 0..2)
            .unwrap(),
        prefix
    );
    let corrected_digest = window(&bounded);
    corrected.ingested_at_ns += MINUTE;
    assert_eq!(
        bounded
            .admit(&m1(), &corrected, corrected.ingested_at_ns)
            .unwrap(),
        Admitted::Duplicate
    );
    assert_eq!(window(&bounded), corrected_digest);
    let mut superseded = corrected.clone();
    superseded.revision = 0;
    assert!(matches!(
        bounded.admit(&m1(), &superseded, superseded.ingested_at_ns),
        Ok(Admitted::Superseded { stored: 1 })
    ));
    assert_eq!(window(&bounded), corrected_digest);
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
fn bar_fact(index: i64, open: i64, high: i64, low: i64, close: i64, volume: i64) -> TestFact {
    let end = start() + (index + 1) * MINUTE;
    TestFact {
        provider: "KIS_WS".into(),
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
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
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
    // (The runner's boot floors over this capacity — `runner::derived_lane_floors` — are the
    // host's, tested with the runner.)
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

    // Quality is part of the immutable datum, even if OHLCV is identical.
    let generation = store.generation(INSTRUMENT, Timeframe::M1);
    let mut quality_conflict = corrected.clone();
    quality_conflict.quality = Quality::Degraded;
    assert_eq!(
        store.admit(&m1(), &quality_conflict, decision(4)),
        Err(BarRejected::RevisionConflict {
            occurred_at_ns: corrected.occurred_at_ns,
            revision: 1,
        })
    );
    assert_eq!(store.generation(INSTRUMENT, Timeframe::M1), generation);
    assert_eq!(
        store
            .latest_completed(INSTRUMENT, Timeframe::M1)
            .expect("held bar")
            .provenance
            .quality,
        Quality::Healthy
    );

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

// ── calendar-bounded lanes ──────────────────────────────────────────────────

const HOUR: i64 = 60 * MINUTE;
const KST: i64 = 9 * HOUR;
/// New York in late November 2026: EST, UTC-5.
const EST: i64 = -5 * HOUR;

fn date(text: &str) -> NaiveDate {
    text.parse().expect("fixture date")
}

/// Local `hh:mm` on `day`, `offset_ns` from UTC, as a UTC instant.
fn local(day: &str, hour: u32, minute: u32, offset_ns: i64) -> i64 {
    date(day)
        .and_hms_opt(hour, minute, 0)
        .expect("fixture time")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("in range")
        - offset_ns
}

fn kst(day: &str, hour: u32, minute: u32) -> i64 {
    local(day, hour, minute, KST)
}

/// KR session table 2026-05-01 ..= 2027-01-27: every weekday open but the
/// holidays below. 2026-06-03 is listed open; `TradingDaySet::kr`'s ad-hoc
/// closures shut it anyway.
fn kr_calendar() -> Arc<dyn MarketCalendar + Send + Sync> {
    let (first, last) = (date("2026-05-01"), date("2027-01-27"));
    let holidays = [
        "2026-05-05",
        "2026-09-24",
        "2026-09-25",
        "2026-12-25",
        "2026-12-31",
        "2027-01-01",
    ]
    .map(date);
    let mut open = BTreeSet::new();
    let mut day = first;
    while day <= last {
        if day.weekday().num_days_from_monday() < 5 && !holidays.contains(&day) {
            open.insert(day);
        }
        day = day.succ_opt().expect("next day");
    }
    Arc::new(TradingDaySet::kr(open, (first, last), "kr-bars-golden-v1").expect("calendar"))
}

fn d1() -> CapabilityId {
    CapabilityId("OHLCV.D1".into())
}

fn w1() -> CapabilityId {
    CapabilityId("OHLCV.W1".into())
}

/// A calendar-bounded bar fact of `market` ending at `end_ns`, published then
/// and received a second later.
fn session_fact(market: MarketId, end_ns: i64, close: i64, volume: i64) -> TestFact {
    let mut fact = bar_fact(0, close, close + 5, close - 5, close, volume);
    fact.market = market;
    fact.occurred_at_ns = end_ns;
    fact.available_at_ns = end_ns;
    fact.ingested_at_ns = end_ns + NS;
    fact
}

fn calendar_store() -> BarStore {
    BarStore::from_capabilities(&builtin())
        .with_calendar(kr_calendar())
        .expect("one KR calendar")
        .with_calendar(Arc::new(
            UsRuleCalendar::nyse("nyse-bars-golden-v1").expect("NYSE rules"),
        ))
        .expect("one US calendar")
        .with_capacity(Timeframe::W1, 8)
        .expect("W1 has no derived minimum")
}

fn admit(
    store: &mut BarStore,
    capability: &CapabilityId,
    fact: &TestFact,
) -> Result<Admitted, BarRejected> {
    store.admit(capability, fact, fact.ingested_at_ns)
}

/// A daily bar ends at its trading day's session completion and is stored at
/// that day's regular open; the day after a closure is simply the next bar.
#[test]
fn a_daily_bar_ends_at_its_session_completion() {
    let mut store = calendar_store();
    let tuesday = session_fact(MarketId::Kr, kst("2026-06-02", 15, 30), 100, 10);
    let thursday = session_fact(MarketId::Kr, kst("2026-06-04", 15, 30), 104, 20);
    assert_eq!(admit(&mut store, &d1(), &tuesday), Ok(Admitted::Appended));
    assert_eq!(admit(&mut store, &d1(), &thursday), Ok(Admitted::Appended));
    let held = store.bars(INSTRUMENT, Timeframe::D1, 2).expect("two days");
    assert_eq!(
        held.iter().map(Bar::ts_ns).collect::<Vec<_>>(),
        vec![kst("2026-06-02", 9, 0), kst("2026-06-04", 9, 0)],
        "labelled at each day's open; the closed Wednesday leaves no bar"
    );
    let latest = store
        .latest_completed(INSTRUMENT, Timeframe::D1)
        .expect("held");
    assert_eq!(latest.provenance.occurred_at_ns, kst("2026-06-04", 15, 30));
    // Capacity and warmup are the fixed-width lanes' own rules.
    assert_eq!(store.capacity(Timeframe::D1), Some(264));
    assert_eq!(
        store.warmup_state(INSTRUMENT, Timeframe::D1),
        WarmupState::Warming { have: 2, need: 264 }
    );

    // An end that is not the day's completion: the continuous-session close,
    // one nanosecond either side, the ad-hoc closure, a Saturday, a holiday.
    for (end, label) in [
        (
            kst("2026-06-02", 15, 20),
            "15:20 is not the day's completion",
        ),
        (kst("2026-06-02", 15, 30) - 1, "one nanosecond early"),
        (kst("2026-06-02", 15, 30) + 1, "one nanosecond late"),
        (kst("2026-06-03", 15, 30), "the 2026-06-03 ad-hoc closure"),
        (kst("2026-06-06", 15, 30), "a Saturday"),
        (kst("2026-05-05", 15, 30), "Children's Day"),
    ] {
        assert_eq!(
            admit(&mut store, &d1(), &session_fact(MarketId::Kr, end, 100, 1)),
            Err(BarRejected::NotASessionClose {
                timeframe: Timeframe::D1,
                occurred_at_ns: end,
            }),
            "{label}"
        );
    }
    // A day past the table is unknown — never read as closed or open.
    assert_eq!(
        admit(
            &mut store,
            &d1(),
            &session_fact(MarketId::Kr, kst("2027-02-01", 15, 30), 100, 1)
        ),
        Err(BarRejected::CalendarUnknown("2027-02-01".into()))
    );

    // US: the day after Thanksgiving completes at 13:00 ET.
    let early = session_fact(MarketId::Us, local("2026-11-27", 13, 0, EST), 50, 5);
    let mut us_store = calendar_store();
    assert_eq!(admit(&mut us_store, &d1(), &early), Ok(Admitted::Appended));
    assert_eq!(
        us_store
            .latest_completed(INSTRUMENT, Timeframe::D1)
            .expect("held")
            .bar
            .ts_ns(),
        local("2026-11-27", 9, 30, EST)
    );
    let full_close = local("2026-11-27", 16, 0, EST);
    assert_eq!(
        admit(
            &mut us_store,
            &d1(),
            &session_fact(MarketId::Us, full_close, 50, 5)
        ),
        Err(BarRejected::NotASessionClose {
            timeframe: Timeframe::D1,
            occurred_at_ns: full_close,
        }),
        "16:00 is not that day's completion"
    );
    // None of the refusals reached history.
    assert_eq!(
        store.bars(INSTRUMENT, Timeframe::D1, 2).map(<[Bar]>::len),
        Ok(2)
    );
}

/// A weekly bar ends at the completion of its ISO week's last trading day and
/// is stored at the open of its first: a closure inside, holidays at the end,
/// the year-end week that crosses into 2027.
#[test]
fn a_weekly_bar_spans_its_iso_weeks_trading_days() {
    let mut store = calendar_store();
    for (first, last) in [
        ("2026-06-01", "2026-06-05"), // Wednesday 06-03 closed inside
        ("2026-09-21", "2026-09-23"), // Chuseok Thursday and Friday
        ("2026-12-28", "2026-12-30"), // ISO week 53: 12-31 and 01-01 closed
    ] {
        let fact = session_fact(MarketId::Kr, kst(last, 15, 30), 100, 1);
        assert_eq!(
            admit(&mut store, &w1(), &fact),
            Ok(Admitted::Appended),
            "{last}"
        );
        assert_eq!(
            store
                .latest_completed(INSTRUMENT, Timeframe::W1)
                .expect("held")
                .bar
                .ts_ns(),
            kst(first, 9, 0),
            "{first}"
        );
    }
    // A trading day's close that is not the week's last is no weekly close.
    for end in [
        kst("2026-06-04", 15, 30),
        kst("2026-09-22", 15, 30),
        kst("2026-12-31", 15, 30),
    ] {
        assert_eq!(
            admit(&mut store, &w1(), &session_fact(MarketId::Kr, end, 100, 1)),
            Err(BarRejected::NotASessionClose {
                timeframe: Timeframe::W1,
                occurred_at_ns: end,
            })
        );
    }
    // The week of 2027-01-25 runs past the table: unknown, even on a day the
    // table knows.
    assert_eq!(
        admit(
            &mut store,
            &w1(),
            &session_fact(MarketId::Kr, kst("2027-01-27", 15, 30), 100, 1)
        ),
        Err(BarRejected::CalendarUnknown("2027-01-28".into()))
    );
    assert_eq!(
        store.bars(INSTRUMENT, Timeframe::W1, 3).map(<[Bar]>::len),
        Ok(3)
    );
}

/// A correction of a daily bar is audited exactly like a minute bar's.
#[test]
fn a_calendar_lane_corrects_and_audits_like_any_other() {
    let mut store = calendar_store();
    let original = session_fact(MarketId::Kr, kst("2026-06-02", 15, 30), 100, 10);
    assert_eq!(admit(&mut store, &d1(), &original), Ok(Admitted::Appended));
    let mut corrected = original.clone();
    corrected.revision = 1;
    corrected.values.insert("high".into(), p(120));
    assert_eq!(
        admit(&mut store, &d1(), &corrected),
        Ok(Admitted::Revised { from: 0, to: 1 })
    );
    assert_eq!(
        admit(&mut store, &d1(), &original),
        Ok(Admitted::Superseded { stored: 1 })
    );
    let record = &store.revisions()[0];
    assert_eq!(record.timeframe, Timeframe::D1);
    assert_eq!(record.occurred_at_ns, kst("2026-06-02", 15, 30));
    assert_eq!((record.from_revision, record.to_revision), (0, 1));
}

/// Without a calendar a calendar-bounded lane is refused and cannot answer —
/// a configuration fault, not warmup — and a second table for one market is
/// refused because two tables could disagree about a holiday.
#[test]
fn without_a_calendar_the_lane_refuses_rather_than_guesses() {
    let mut bare = warm_store();
    let tuesday = session_fact(MarketId::Kr, kst("2026-06-02", 15, 30), 100, 10);
    assert_eq!(
        admit(&mut bare, &d1(), &tuesday),
        Err(BarRejected::CalendarBoundedTimeframe(Timeframe::D1))
    );
    assert_eq!(
        bare.bars(INSTRUMENT, Timeframe::D1, 1),
        Err(BarsUnavailable::CalendarUnset(Timeframe::D1))
    );
    assert_eq!(
        BarsUnavailable::CalendarUnset(Timeframe::D1).missing_reason(),
        MissingReason::InputRejected
    );
    // A US-only store still refuses a KR daily bar: no KR table was given.
    let mut us_only = BarStore::from_capabilities(&builtin())
        .with_calendar(Arc::new(
            UsRuleCalendar::nyse("nyse-bars-golden-v1").expect("NYSE rules"),
        ))
        .expect("one calendar");
    assert_eq!(
        admit(&mut us_only, &d1(), &tuesday),
        Err(BarRejected::CalendarBoundedTimeframe(Timeframe::D1))
    );
    assert!(
        BarStore::from_capabilities(&builtin())
            .with_calendar(kr_calendar())
            .expect("first")
            .with_calendar(kr_calendar())
            .is_err()
    );
}

// ── bars cut at a session close ─────────────────────────────────────────────

/// New York in early June 2026: EDT, UTC-4.
const EDT: i64 = -4 * HOUR;

fn h1() -> CapabilityId {
    CapabilityId("OHLCV.H1".into())
}

/// The `session_truncated` flag a derived lane writes on a bar it cut at a
/// session close (`composition/bars.rs`, "Session close").
fn cut_fact(market: MarketId, end_ns: i64) -> TestFact {
    let mut fact = session_fact(market, end_ns, 100, 3);
    fact.flags.insert("session_truncated".into(), true);
    fact
}

fn cut_store() -> BarStore {
    [Timeframe::S1, Timeframe::M30, Timeframe::H1]
        .into_iter()
        .try_fold(calendar_store(), |store, timeframe| {
            store.with_capacity(timeframe, 8)
        })
        .expect("no derived minimum for these")
}

/// A bar cut at its session's close is stored under its grid interval's start
/// and keeps the close as its end — KR `[15:00, 16:00)` at 15:30, US
/// `[15:30, 16:30)` at 16:00, and `[12:30, 13:30)` at the 13:00 early close.
/// The flag must be borne out by the calendar: an end that is no session's
/// completion, one on its own grid, a second, a calendar-bounded bar, or a
/// market without a calendar is refused, and nothing refused is stored.
#[test]
fn a_cut_bar_is_stored_at_its_grid_start_and_ends_at_the_close() {
    let mut store = cut_store();
    for (market, end, start) in [
        (
            MarketId::Kr,
            kst("2026-06-02", 15, 30),
            kst("2026-06-02", 15, 0),
        ),
        (
            MarketId::Us,
            local("2026-06-02", 16, 0, EDT),
            local("2026-06-02", 15, 30, EDT),
        ),
        (
            MarketId::Us,
            local("2026-11-27", 13, 0, EST),
            local("2026-11-27", 12, 30, EST),
        ),
    ] {
        let mut lane = cut_store();
        assert_eq!(
            admit(&mut lane, &h1(), &cut_fact(market, end)),
            Ok(Admitted::Appended),
            "{market} {end}"
        );
        let held = lane
            .latest_completed(INSTRUMENT, Timeframe::H1)
            .expect("held");
        assert_eq!(held.bar.ts_ns(), start, "labelled at the grid start");
        assert_eq!(held.provenance.occurred_at_ns, end);
        assert!(held.provenance.session_truncated);
    }
    // The same KR hour ending on its own grid is an ordinary bar.
    let whole = session_fact(MarketId::Kr, kst("2026-06-02", 15, 0), 100, 3);
    assert_eq!(admit(&mut store, &h1(), &whole), Ok(Admitted::Appended));
    let held = store
        .latest_completed(INSTRUMENT, Timeframe::H1)
        .expect("held");
    assert_eq!(held.bar.ts_ns(), kst("2026-06-02", 14, 0));
    assert!(!held.provenance.session_truncated);

    // No session completes at 15:20, nor on the 2026-06-03 closure.
    for end in [kst("2026-06-02", 15, 20), kst("2026-06-03", 15, 30)] {
        assert_eq!(
            admit(&mut store, &h1(), &cut_fact(MarketId::Kr, end)),
            Err(BarRejected::NotASessionClose {
                timeframe: Timeframe::H1,
                occurred_at_ns: end,
            })
        );
    }
    // A completion on the lane's own grid, and a second: never cut.
    let close = kst("2026-06-02", 15, 30);
    for timeframe in [Timeframe::M30, Timeframe::S1] {
        let capability = CapabilityId(format!("OHLCV.{}", timeframe.code()));
        assert!(
            matches!(
                admit(&mut store, &capability, &cut_fact(MarketId::Kr, close)),
                Err(BarRejected::Malformed(_))
            ),
            "{timeframe}"
        );
    }
    // A daily bar ends at its session's own close.
    assert!(matches!(
        admit(&mut store, &d1(), &cut_fact(MarketId::Kr, close)),
        Err(BarRejected::Malformed(_))
    ));
    // Only the calendar places a cut bar's start.
    let mut us_only = BarStore::from_capabilities(&builtin())
        .with_calendar(Arc::new(
            UsRuleCalendar::nyse("nyse-bars-golden-v1").expect("NYSE rules"),
        ))
        .and_then(|store| store.with_capacity(Timeframe::H1, 8))
        .expect("a US store");
    assert_eq!(
        admit(&mut us_only, &h1(), &cut_fact(MarketId::Kr, close)),
        Err(BarRejected::CalendarBoundedTimeframe(Timeframe::H1))
    );
    assert_eq!(
        store.bars(INSTRUMENT, Timeframe::H1, 1).map(<[Bar]>::len),
        Ok(1),
        "only the whole hour"
    );
    assert!(store.bars(INSTRUMENT, Timeframe::M30, 1).is_err());
    assert!(store.bars(INSTRUMENT, Timeframe::S1, 1).is_err());
}
