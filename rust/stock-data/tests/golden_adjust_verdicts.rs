//! Golden: US remaining breaks and fact-checked verdicts
//! (`stock_data::adjust::view`, "Remaining breaks"; owner decision 2026-10-10).
//!
//! The lane is ABVX around 2026-06-02 (a real −44 % day, fact-checked
//! `docs/research/2026-10-10-us-break-factcheck/verdicts.csv`): closes 129.69 →
//! 72.50, ratio 0.559 — below the 0.56 band. Before the rule the view cut there.

use stock_data::adjust::{
    AdjustedSeries, AsOf, BarBasis, BreakVerdict, BreakVerdictKind, CutReason, FlagReason,
    PricePolicy, ReplayMode, ResolveConfig, SeriesBar, adjust_series, explain_breaks,
};
use stock_data::bar::Bar;
use stock_data::edge::events::CensorReason;
use stock_domain::canonical::date32_from_iso;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;

const DAY_NS: i64 = 86_400_000_000_000;
const US_ID: &str = "US-000000123";
const KR_ID: &str = "KR-000000123";
/// 2026-10-10 08:32 UTC — the check.
const CHECKED: i64 = 1_791_621_120_000_000_000;

fn d(iso: &str) -> i32 {
    date32_from_iso(iso).expect("iso date")
}

/// `(date, close in cents)`, raw prints, scale 2.
fn lane(points: &[(&str, i64)]) -> Vec<SeriesBar> {
    points
        .iter()
        .map(|(iso, close)| {
            let p = |raw| Price::new(raw, 2).expect("price");
            SeriesBar {
                date: d(iso),
                bar: Bar::new(
                    i64::from(d(iso)) * DAY_NS,
                    p(*close),
                    p(close + 100),
                    p(close - 100),
                    p(*close),
                    1_000,
                )
                .expect("bar"),
                basis: BarBasis::Raw,
            }
        })
        .collect()
}

fn abvx() -> Vec<SeriesBar> {
    lane(&[
        ("2026-05-28", 12_800),
        ("2026-05-29", 12_900),
        ("2026-06-01", 12_969),
        ("2026-06-02", 7_250),
        ("2026-06-03", 7_400),
    ])
}

fn verdict(kind: BreakVerdictKind, instrument: &str, available_at_ns: i64) -> BreakVerdict {
    BreakVerdict {
        verdict_id: format!("US:{instrument}:2026-06-02:r0"),
        instrument_id: instrument.to_string(),
        session_date: d("2026-06-02"),
        kind,
        available_at_ns,
        ingested_at_ns: available_at_ns + 3_600_000_000_000,
        revision: 0,
    }
}

fn at(ns: i64, mode: ReplayMode) -> AsOf {
    AsOf {
        at_ns: ns,
        market_date: i32::try_from(ns.div_euclid(DAY_NS)).expect("date"),
        mode,
    }
}

fn view(
    instrument: &str,
    market: MarketId,
    bars: &[SeriesBar],
    verdicts: &[BreakVerdict],
    when: &AsOf,
) -> AdjustedSeries {
    let sessions: Vec<i32> = bars.iter().map(|b| b.date).collect();
    adjust_series(
        instrument,
        market,
        bars,
        &[],
        verdicts,
        when,
        &sessions,
        &PricePolicy::back_adjusted(),
        &ResolveConfig::default(),
    )
    .expect("view")
}

#[test]
fn a_us_break_nothing_explains_is_flagged_pending_and_never_cut() {
    let bars = abvx();
    let v = view(
        US_ID,
        MarketId::Us,
        &bars,
        &[],
        &at(CHECKED, ReplayMode::Delivery),
    );
    assert!(v.cuts.is_empty(), "no rule-based cut: {:?}", v.cuts);
    assert_eq!(v.flags.len(), 1);
    assert_eq!(v.flags[0].index, 3);
    assert_eq!(v.flags[0].reason, FlagReason::PendingVerification);
    assert_eq!(v.flags[0].reason.code(), "PENDING_VERIFICATION");
    assert!(v.verdicts.is_empty());
    // One continuous segment: the facts read the whole series.
    let segments = v.segments(20);
    assert_eq!(segments.len(), 1);
    assert_eq!((segments[0].start, segments[0].end), (0, 5));
    assert_eq!(segments[0].tail, CensorReason::SeriesEnd);
    // The stored break is reported as flagged, not as explained.
    let report = explain_breaks(&bars, &v);
    assert_eq!(report.stored_breaks, vec![3]);
    assert!(report.explained.is_empty());
    assert_eq!(report.flagged, vec![(3, FlagReason::PendingVerification)]);
    assert!(report.remaining.is_empty());
}

#[test]
fn a_real_move_verdict_counts_only_from_when_it_is_knowable() {
    let bars = abvx();
    let real = [verdict(BreakVerdictKind::RealMove, US_ID, CHECKED)];

    // A replay before the check: the break is still pending.
    let before = view(
        US_ID,
        MarketId::Us,
        &bars,
        &real,
        &at(CHECKED - 1, ReplayMode::IdealPit),
    );
    let without = view(
        US_ID,
        MarketId::Us,
        &bars,
        &[],
        &at(CHECKED - 1, ReplayMode::IdealPit),
    );
    assert_eq!(before, without, "an unknowable verdict changes nothing");
    assert_eq!(before.flags[0].reason, FlagReason::PendingVerification);

    // From the check on (ideal clock): continuous, no flag, the verdict listed.
    let after = view(
        US_ID,
        MarketId::Us,
        &bars,
        &real,
        &at(CHECKED, ReplayMode::IdealPit),
    );
    assert!(after.cuts.is_empty());
    assert!(after.flags.is_empty());
    assert_eq!(after.verdicts.len(), 1);
    assert_eq!(after.verdicts[0].index, 3);
    assert_eq!(after.verdicts[0].kind, BreakVerdictKind::RealMove);
    assert_eq!(after.bars, before.bars, "a verdict never moves a price");
    assert_ne!(after.factor_revision, before.factor_revision);

    // The delivery clock also waits for our commit.
    let delivered = view(
        US_ID,
        MarketId::Us,
        &bars,
        &real,
        &at(CHECKED, ReplayMode::Delivery),
    );
    assert_eq!(delivered.flags[0].reason, FlagReason::PendingVerification);
    let committed = view(
        US_ID,
        MarketId::Us,
        &bars,
        &real,
        &at(CHECKED + 3_600_000_000_000, ReplayMode::Delivery),
    );
    assert!(committed.flags.is_empty());

    // Another instrument's verdict is not this lane's.
    let elsewhere = [verdict(BreakVerdictKind::RealMove, "US-000000999", CHECKED)];
    let other = view(
        US_ID,
        MarketId::Us,
        &bars,
        &elsewhere,
        &at(CHECKED, ReplayMode::IdealPit),
    );
    assert_eq!(other.flags[0].reason, FlagReason::PendingVerification);
}

#[test]
fn a_data_error_verdict_cuts_until_the_bar_is_corrected() {
    let bars = abvx();
    let error = [verdict(BreakVerdictKind::DataError, US_ID, CHECKED)];
    let when = at(CHECKED, ReplayMode::IdealPit);
    let v = view(US_ID, MarketId::Us, &bars, &error, &when);
    assert_eq!(v.cuts.len(), 1);
    assert_eq!(v.cuts[0].index, 3);
    assert_eq!(
        v.cuts[0].reason,
        CutReason::VerifiedDataError {
            verdict_id: "US:US-000000123:2026-06-02:r0".to_string()
        }
    );
    assert!(v.flags.is_empty());
    assert_eq!(v.segments(20).len(), 2);

    // The bar corrected (a new revision inside the band): no break, no cut —
    // the verdict needs no retraction.
    let mut corrected = abvx();
    corrected[3] = lane(&[("2026-06-02", 12_100)])[0];
    let healed = view(US_ID, MarketId::Us, &corrected, &error, &when);
    assert!(healed.cuts.is_empty());
    assert!(healed.flags.is_empty());
    assert!(healed.verdicts.is_empty());

    // A later re-check supersedes from its own instant.
    let mut recheck = verdict(BreakVerdictKind::RealMove, US_ID, CHECKED + DAY_NS);
    recheck.verdict_id = "US:US-000000123:2026-06-02:r1".to_string();
    recheck.revision = 1;
    let both = [error[0].clone(), recheck];
    let early = view(US_ID, MarketId::Us, &bars, &both, &when);
    assert_eq!(early.cuts.len(), 1);
    let late = view(
        US_ID,
        MarketId::Us,
        &bars,
        &both,
        &at(CHECKED + DAY_NS, ReplayMode::IdealPit),
    );
    assert!(late.cuts.is_empty());
    assert_eq!(late.verdicts[0].verdict_id, "US:US-000000123:2026-06-02:r1");
}

#[test]
fn an_action_the_ledger_lacks_is_flagged_with_its_verdict() {
    let bars = abvx();
    let spin = [verdict(BreakVerdictKind::Spinoff, US_ID, CHECKED)];
    let v = view(
        US_ID,
        MarketId::Us,
        &bars,
        &spin,
        &at(CHECKED, ReplayMode::IdealPit),
    );
    assert!(v.cuts.is_empty());
    assert_eq!(
        v.flags[0].reason,
        FlagReason::ActionNotInLedger {
            verdict_id: "US:US-000000123:2026-06-02:r0".to_string(),
            kind: BreakVerdictKind::Spinoff,
        }
    );
    assert_eq!(v.verdicts[0].kind, BreakVerdictKind::Spinoff);
}

#[test]
fn kr_breaks_stay_cuts_whatever_a_verdict_says() {
    // 2026-06-02 KR: ×0.56 is far outside the ±30 % limit.
    let bars: Vec<SeriesBar> = abvx();
    let mut real = verdict(BreakVerdictKind::RealMove, KR_ID, CHECKED);
    real.verdict_id = "KR:KR-000000123:2026-06-02:r0".to_string();
    let with = view(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[real],
        &at(CHECKED, ReplayMode::IdealPit),
    );
    let without = view(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[],
        &at(CHECKED, ReplayMode::IdealPit),
    );
    assert_eq!(with, without);
    assert_eq!(with.cuts.len(), 1);
    assert_eq!(with.cuts[0].reason, CutReason::UnexplainedBreak);
    assert!(with.flags.is_empty());
    assert!(with.verdicts.is_empty());
}
