//! Golden: US remaining breaks and fact-checked verdicts
//! (`stock_data::adjust::view`, "Remaining breaks"; owner decision 2026-10-10).
//!
//! The lane is ABVX around 2026-06-02 (a real −44 % day, fact-checked
//! `docs/research/2026-10-10-us-break-factcheck/verdicts.csv`): closes 129.69 →
//! 72.50, ratio 0.559 — below the 0.56 band. Before the rule the view cut there.

use stock_data::adjust::{
    AdjustedSeries, AsOf, BarBasis, BreakVerdict, BreakVerdictKind, CutReason, FlagReason,
    Knowable, PricePolicy, Ratio, RawAction, ReplayMode, ResolveConfig, SeriesBar, adjust_series,
    explain_breaks,
};
use stock_data::bar::Bar;
use stock_data::edge::events::CensorReason;
use stock_domain::canonical::{CorporateActionKind, date32_from_iso};
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;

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
        ticker: String::new(), // the kernel never reads it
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

/// TJGC 2025-12-10 (`verdicts.csv`): the last migrated bar (yfinance,
/// adjusted through its receipt for the 2026-05-26 1:3 consolidation) closed
/// 2.931, the first raw print 0.8951 — a stored ratio of 0.305, and the
/// fact-check recorded `DATA_ERROR` for it. On the view the ledger's 1:3 row
/// re-bases the raw prints before the ex-date (×3), so the pair reads
/// 2.931 → 2.6853 (−8.4 %, the move the checker found): no break, so the
/// verdict is not consulted and nothing is cut. Without the ledger row the
/// same verdict cuts — a `DATA_ERROR` cuts only while the pair still breaks
/// on the view's basis.
#[test]
fn a_data_error_verdict_does_not_cut_a_seam_the_view_joins() {
    let tjgc = "US-000005440";
    let receipt = d("2026-08-24");
    let bar = |iso: &str, close: i64, basis: BarBasis| {
        let p = |raw| Price::new(raw, 4).expect("price");
        SeriesBar {
            date: d(iso),
            bar: Bar::new(
                i64::from(d(iso)) * DAY_NS,
                p(close),
                p(close + 50),
                p(close - 50),
                p(close),
                1_000,
            )
            .expect("bar"),
            basis,
        }
    };
    let migrated = BarBasis::AdjustedThrough(receipt);
    let bars = vec![
        bar("2025-12-05", 29_000, migrated),
        bar("2025-12-08", 29_500, migrated),
        bar("2025-12-09", 29_310, migrated),
        bar("2025-12-10", 8_951, BarBasis::Raw),
        bar("2025-12-11", 9_000, BarBasis::Raw),
        bar("2026-05-22", 7_300, BarBasis::Raw),
        bar("2026-05-26", 21_900, BarBasis::Raw),
        bar("2026-05-27", 22_000, BarBasis::Raw),
    ];
    let consolidation = RawAction {
        action_row_id: format!("massive_ca:split:{tjgc}:2026-05-26:e0:r0"),
        action_id: format!("massive_ca:split:{tjgc}:2026-05-26:e0"),
        instrument_id: tjgc.to_string(),
        kind: CorporateActionKind::ReverseSplit,
        ex_date: Some(d("2026-05-26")),
        record_date: None,
        ratio: Some(Ratio::new(1, 3).expect("ratio")),
        cash: None,
        knowable: Knowable::At(CHECKED - 7 * DAY_NS),
        ingested_at_ns: CHECKED - 7 * DAY_NS,
        source_id: "massive_ca".to_string(),
        source_revision: "massive_ca:rev".to_string(),
        revision: 0,
        supersedes: None,
        quality: Quality::Healthy,
    };
    let mut error = verdict(BreakVerdictKind::DataError, tjgc, CHECKED);
    error.session_date = d("2025-12-10");
    error.verdict_id = format!("US:{tjgc}:2025-12-10:r0");
    let when = at(CHECKED, ReplayMode::IdealPit);
    let sessions: Vec<i32> = bars.iter().map(|b| b.date).collect();
    let run = |actions: &[RawAction]| {
        adjust_series(
            tjgc,
            MarketId::Us,
            &bars,
            actions,
            std::slice::from_ref(&error),
            &when,
            &sessions,
            &PricePolicy::back_adjusted(),
            &ResolveConfig::default(),
        )
        .expect("view")
    };

    let joined = run(std::slice::from_ref(&consolidation));
    assert_eq!(
        joined.applied.len(),
        1,
        "the 1:3 factor re-bases the raw prints"
    );
    assert!(joined.cuts.is_empty(), "{:?}", joined.cuts);
    assert!(joined.flags.is_empty(), "{:?}", joined.flags);
    assert!(joined.verdicts.is_empty(), "no break, no verdict consulted");
    // One stretch (the fixture skips Dec–May: a calendar gap, not a cut).
    assert_eq!(joined.segments(400).len(), 1);

    // The ledger row absent: the stored ratio is the view's, the verdict cuts.
    let stored = run(&[]);
    assert_eq!(
        stored
            .cuts
            .iter()
            .map(|c| (c.index, c.reason.clone()))
            .collect::<Vec<_>>(),
        vec![(
            3,
            CutReason::VerifiedDataError {
                verdict_id: format!("US:{tjgc}:2025-12-10:r0")
            }
        )]
    );
}

/// `IDENTITY_CHANGE` (5a lane identity survey, lead 2026-10-11): the lane's bars before the
/// session are another security's. A break there (the ABVX lane, ×0.559 — B 2025-05-09 is
/// ×0.41) is cut by the verdict; no break (×0.84 — ARIS 2026-02-19) is cut all the same, and a
/// corrected bar does not heal it (unlike `DATA_ERROR`). With no bar on the session, the cut is
/// at the first bar after it.
#[test]
fn an_identity_change_cuts_before_its_session_whatever_the_ratio() {
    let change = [verdict(BreakVerdictKind::IdentityChange, US_ID, CHECKED)];
    let when = at(CHECKED, ReplayMode::IdealPit);
    let reason = CutReason::VerifiedIdentityChange {
        verdict_id: "US:US-000000123:2026-06-02:r0".to_string(),
    };

    let broke = view(US_ID, MarketId::Us, &abvx(), &change, &when);
    assert_eq!(broke.cuts.len(), 1, "{:?}", broke.cuts);
    assert_eq!((broke.cuts[0].index, &broke.cuts[0].reason), (3, &reason));
    assert!(broke.flags.is_empty(), "no pending flag: {:?}", broke.flags);
    assert_eq!(broke.verdicts.len(), 1);
    assert_eq!(broke.verdicts[0].index, 3);
    assert_eq!(broke.verdicts[0].kind, BreakVerdictKind::IdentityChange);

    let quiet = lane(&[
        ("2026-05-28", 12_800),
        ("2026-05-29", 12_900),
        ("2026-06-01", 12_969),
        ("2026-06-02", 10_900),
        ("2026-06-03", 11_000),
    ]);
    let cut = view(US_ID, MarketId::Us, &quiet, &change, &when);
    assert_eq!(cut.cuts.len(), 1, "{:?}", cut.cuts);
    assert_eq!((cut.cuts[0].index, &cut.cuts[0].reason), (3, &reason));
    assert!(cut.flags.is_empty());
    assert_eq!(cut.verdicts.len(), 1);
    assert_eq!(cut.segments(20).len(), 2);

    let gap = lane(&[
        ("2026-05-28", 12_800),
        ("2026-05-29", 12_900),
        ("2026-06-04", 10_900),
        ("2026-06-05", 11_000),
    ]);
    let later = view(US_ID, MarketId::Us, &gap, &change, &when);
    let at_index: Vec<usize> = later.cuts.iter().map(|c| c.index).collect();
    assert_eq!(at_index, vec![2]);
}

/// Point in time: a replay of an instant before the check reads the lane as it was — the
/// break pending, nothing cut.
#[test]
fn an_identity_change_cuts_only_from_its_check() {
    let change = [verdict(BreakVerdictKind::IdentityChange, US_ID, CHECKED)];
    let before = view(
        US_ID,
        MarketId::Us,
        &abvx(),
        &change,
        &at(CHECKED - DAY_NS, ReplayMode::IdealPit),
    );
    assert!(before.cuts.is_empty(), "{:?}", before.cuts);
    assert_eq!(before.flags.len(), 1);
    assert_eq!(before.flags[0].reason, FlagReason::PendingVerification);
    assert!(before.verdicts.is_empty());
}
