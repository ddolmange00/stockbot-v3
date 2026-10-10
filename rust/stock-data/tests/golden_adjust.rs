//! Golden: corporate-action price adjustment (DAT-13 — `stock_data::adjust`).
//!
//! Every expected number below is worked by hand in the comment beside it:
//! a 2:1 split, a KR bonus issue (ex-date derived from the record date), a
//! capital reduction across a trading halt, a rights issue (theoretical
//! ex-rights price), the migrated-history seam, and the PIT rules
//! (effective ≠ knowable, delivery vs ideal clock, a late announcement).

use stock_data::adjust::{
    AdjustedSeries, AsOf, BarBasis, Cash, CumClose, CutReason, FactorStatus, FlagReason, Knowable,
    PricePolicy, Ratio, RawAction, ReplayMode, ResolveConfig, ResolvedAction, SeriesBar,
    adjust_series, assign_basis, assign_basis_received, explain_breaks, previous_session,
    resolve_actions,
};
use stock_data::bar::Bar;
use stock_data::edge::events::CensorReason;
use stock_data::edge::segments::{DEFAULT_GAP_DAYS, series_segments};
use stock_data::error::KernelError;
use stock_domain::canonical::{CorporateActionKind, CorporateActionRow, date32_from_iso};
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;

const DAY_NS: i64 = 86_400_000_000_000;
const US_ID: &str = "US-000000789";
const KR_ID: &str = "KR-000001077";

fn d(iso: &str) -> i32 {
    date32_from_iso(iso).expect("iso date")
}

fn bar(date: i32, open: i64, high: i64, low: i64, close: i64, volume: i64) -> Bar {
    let p = |raw| Price::new(raw, 0).expect("price");
    Bar::new(
        i64::from(date) * DAY_NS,
        p(open),
        p(high),
        p(low),
        p(close),
        volume,
    )
    .expect("bar")
}

/// `(date, close, volume)` → raw bars with high = close + 2, low = close − 2.
fn series(points: &[(&str, i64, i64)], basis: BarBasis) -> Vec<SeriesBar> {
    points
        .iter()
        .map(|(iso, close, volume)| SeriesBar {
            date: d(iso),
            bar: bar(d(iso), *close, close + 2, close - 2, *close, *volume),
            basis,
        })
        .collect()
}

fn ratio(num: i128, den: i128) -> Ratio {
    Ratio::new(num, den).expect("ratio")
}

struct Row {
    id: &'static str,
    source: &'static str,
    instrument: &'static str,
    kind: CorporateActionKind,
    ex: Option<&'static str>,
    record: Option<&'static str>,
    ratio: Option<(i128, i128)>,
    cash: Option<(i64, u8, &'static str)>,
    knowable: Knowable,
    ingested: i64,
}

impl Row {
    fn new(id: &'static str, source: &'static str, kind: CorporateActionKind) -> Row {
        Row {
            id,
            source,
            instrument: US_ID,
            kind,
            ex: None,
            record: None,
            ratio: None,
            cash: None,
            knowable: Knowable::At(0),
            ingested: 0,
        }
    }

    fn build(self) -> RawAction {
        RawAction {
            action_row_id: format!("{}:r0", self.id),
            action_id: self.id.to_string(),
            instrument_id: self.instrument.to_string(),
            kind: self.kind,
            ex_date: self.ex.map(d),
            record_date: self.record.map(d),
            ratio: self.ratio.map(|(num, den)| ratio(num, den)),
            cash: self.cash.map(|(raw, scale, currency)| Cash {
                raw,
                scale,
                currency: currency.to_string(),
            }),
            knowable: self.knowable,
            ingested_at_ns: self.ingested,
            source_id: self.source.to_string(),
            source_revision: format!("{}:rev", self.source),
            revision: 0,
            supersedes: None,
            quality: Quality::Healthy,
        }
    }
}

fn at(iso: &str) -> i64 {
    i64::from(d(iso)) * DAY_NS + 12 * 3_600_000_000_000
}

fn as_of(iso: &str) -> AsOf {
    AsOf {
        at_ns: at(iso),
        market_date: d(iso),
        mode: ReplayMode::IdealPit,
    }
}

fn view(
    instrument: &str,
    market: MarketId,
    bars: &[SeriesBar],
    rows: &[RawAction],
    when: &AsOf,
) -> AdjustedSeries {
    let sessions: Vec<i32> = bars.iter().map(|b| b.date).collect();
    adjust_series(
        instrument,
        market,
        bars,
        rows,
        &[],
        when,
        &sessions,
        &PricePolicy::back_adjusted(),
        &ResolveConfig::default(),
    )
    .expect("view")
}

fn closes(view: &AdjustedSeries) -> Vec<i64> {
    view.bars.iter().map(|b| b.bar.close().raw()).collect()
}

/// US 2:1 split, ex 2026-08-17. Raw closes 200 202 204 | 103 104, volume
/// 1000 ×3 | 2000 ×2.
fn split_bars() -> Vec<SeriesBar> {
    series(
        &[
            ("2026-08-12", 200, 1_000),
            ("2026-08-13", 202, 1_000),
            ("2026-08-14", 204, 1_000),
            ("2026-08-17", 103, 2_000),
            ("2026-08-18", 104, 2_000),
        ],
        BarBasis::Raw,
    )
}

fn split_row(knowable: Knowable) -> RawAction {
    let mut row = Row::new("ca:split", "massive", CorporateActionKind::Split);
    row.ex = Some("2026-08-17");
    row.ratio = Some((2, 1));
    row.knowable = knowable;
    row.build()
}

// ── split: prices, volume, ATR, 252-day high, RVOL ─────────────────────────

#[test]
fn split_back_adjusts_prices_volume_and_derived_inputs() {
    let bars = split_bars();
    let rows = [split_row(Knowable::At(at("2026-08-04")))];
    let v = view(US_ID, MarketId::Us, &bars, &rows, &as_of("2026-08-18"));

    // Scale 0 + 4 extra decimals: 200 × 1/2 = 100.0000 → 1_000_000.
    assert_eq!(v.scale, 4);
    assert_eq!(
        closes(&v),
        vec![1_000_000, 1_010_000, 1_020_000, 1_030_000, 1_040_000]
    );
    // Volume ÷ (1/2): the traded value of each session is unchanged.
    let volumes: Vec<i64> = v.bars.iter().map(|b| b.bar.volume()).collect();
    assert_eq!(volumes, vec![2_000, 2_000, 2_000, 2_000, 2_000]);
    assert!(v.cuts.is_empty(), "{:?}", v.cuts);
    assert_eq!(v.applied, vec![0]);
    assert_eq!(v.actions[0].status, FactorStatus::SingleSource);
    assert_eq!(v.actions[0].price_factor, Some(ratio(1, 2)));

    // 252-day high: raw max high = 206 (pre-split, a price nobody can trade
    // again); adjusted = max(103, 105, 106) → 106.0000.
    let high = v.bars.iter().map(|b| b.bar.high().raw()).max();
    assert_eq!(high, Some(1_060_000));

    // True range on the ex-date: raw prev close 204 vs low 101 → 103;
    // adjusted prev close 102 → max(105 − 101, |105 − 102|, |101 − 102|) = 4.
    let tr = |prev: &Bar, cur: &Bar| {
        let (h, l, c) = (cur.high().raw(), cur.low().raw(), prev.close().raw());
        (h - l).max((h - c).abs()).max((l - c).abs())
    };
    assert_eq!(tr(&bars[2].bar, &bars[3].bar), 103);
    assert_eq!(tr(&v.bars[2].bar, &v.bars[3].bar), 40_000);

    // RVOL of the last session over the four before: raw 2000 / 1250 = 1.6,
    // adjusted 2000 / 2000 = 1.0.
    let rvol = |vols: &[i64]| vols[4] as f64 / (vols[..4].iter().sum::<i64>() as f64 / 4.0);
    let raw_vols: Vec<i64> = bars.iter().map(|b| b.bar.volume()).collect();
    assert!((rvol(&raw_vols) - 1.6).abs() < 1e-12);
    assert!((rvol(&volumes) - 1.0).abs() < 1e-12);

    // The stored break (103/204 = 0.505 < 0.56) is explained, not cut.
    let report = explain_breaks(&bars, &v);
    assert_eq!(report.stored_breaks, vec![3]);
    assert_eq!(report.explained, vec![3]);
    assert!(report.introduced.is_empty());

    // Segments: the raw series is two segments, the view one.
    let kernel: Vec<Bar> = bars.iter().map(|b| b.bar).collect();
    assert_eq!(series_segments(&kernel, false, DEFAULT_GAP_DAYS).len(), 2);
    let segments = v.segments(DEFAULT_GAP_DAYS);
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0].tail, CensorReason::SeriesEnd);
}

/// The traded value (`turnover`) is a money amount at the bar's price scale:
/// the view moves it to its own scale with the prices and never multiplies it
/// by the factor — a `back_adjusted()` reader (4 extra decimals) reads the same
/// won / dollars a stored-bar reader does, and close × volume still equals it.
#[test]
fn split_view_keeps_the_traded_value_on_the_price_scale() {
    // The split fixture's sessions with their traded value (scale 0, whole
    // dollars): 200 × 1,000 = 200,000 … 103 × 2,000 = 206,000, and one session
    // whose provider gave none.
    let turnovers = [
        Some(200_000),
        Some(202_000),
        Some(204_000),
        Some(206_000),
        None,
    ];
    let bars: Vec<SeriesBar> = split_bars()
        .into_iter()
        .zip(turnovers)
        .map(|(stored, turnover)| SeriesBar {
            bar: Bar::with_turnover(
                stored.bar.ts_ns(),
                stored.bar.open(),
                stored.bar.high(),
                stored.bar.low(),
                stored.bar.close(),
                stored.bar.volume(),
                turnover,
            )
            .expect("bar"),
            ..stored
        })
        .collect();
    let rows = [split_row(Knowable::At(at("2026-08-04")))];
    let v = view(US_ID, MarketId::Us, &bars, &rows, &as_of("2026-08-18"));
    assert_eq!(v.scale, 4);

    // 200,000 dollars at scale 4 = 2,000,000,000 ticks (× 10^4, no factor);
    // the session without a value stays without one (never 0).
    let traded: Vec<Option<i64>> = v.bars.iter().map(|b| b.bar.turnover()).collect();
    assert_eq!(
        traded,
        vec![
            Some(2_000_000_000),
            Some(2_020_000_000),
            Some(2_040_000_000),
            Some(2_060_000_000),
            None,
        ]
    );
    // Read back as dollars it is what was reported, not 10^4 smaller.
    let dollars = |raw: i64| raw as f64 / 10f64.powi(i32::from(v.scale));
    assert_eq!(dollars(traded[0].expect("value")), 200_000.0);
    // And it is the adjusted close × the adjusted volume on the view's scale:
    // pre-split 100.0000 × 2,000 = 200,000; ex-date 103.0000 × 2,000 = 206,000.
    for (b, value) in v.bars.iter().zip(&traded).take(4) {
        assert_eq!(
            b.bar.close().raw() * b.bar.volume(),
            value.expect("value"),
            "{}",
            b.date
        );
    }

    // With no factor and no extra decimals the view is the stored bar, turnover
    // and all.
    let sessions: Vec<i32> = bars.iter().map(|b| b.date).collect();
    let plain = adjust_series(
        US_ID,
        MarketId::Us,
        &bars,
        &[],
        &[],
        &as_of("2026-08-18"),
        &sessions,
        &PricePolicy {
            basis: stock_data::adjust::PriceBasis::BackAdjusted,
            extra_scale: 0,
        },
        &ResolveConfig::default(),
    )
    .expect("view");
    let stored: Vec<Bar> = bars.iter().map(|b| b.bar).collect();
    assert_eq!(plain.kernel_bars(), stored);
}

#[test]
fn raw_policy_leaves_prints_alone() {
    let bars = split_bars();
    let rows = [split_row(Knowable::At(at("2026-08-04")))];
    let sessions: Vec<i32> = bars.iter().map(|b| b.date).collect();
    let v = adjust_series(
        US_ID,
        MarketId::Us,
        &bars,
        &rows,
        &[],
        &as_of("2026-08-18"),
        &sessions,
        &PricePolicy::raw(),
        &ResolveConfig::default(),
    )
    .expect("view");
    assert_eq!(
        closes(&v),
        vec![2_000_000, 2_020_000, 2_040_000, 1_030_000, 1_040_000]
    );
    // On the raw basis the split is a real discontinuity and stays a cut.
    assert_eq!(v.cuts.len(), 1);
    assert_eq!(v.cuts[0].index, 3);
}

// ── PIT ────────────────────────────────────────────────────────────────────

/// The split's ex-date is 08-17, but its announcement only arrives on 08-20.
/// A view as of 08-18 cannot know it: its lineage is exactly that of a ledger
/// without the row, and the US break nothing explains yet is flagged pending —
/// not cut (owner 2026-10-10; before `price-policy.2026-10-10.6` it was an
/// `UnexplainedBreak` cut). From 08-20 on the same bars are adjusted.
#[test]
fn a_late_announcement_changes_only_views_after_it_is_knowable() {
    let bars = split_bars();
    let late = [split_row(Knowable::At(at("2026-08-20")))];

    let before = view(US_ID, MarketId::Us, &bars, &late, &as_of("2026-08-18"));
    let without = view(US_ID, MarketId::Us, &bars, &[], &as_of("2026-08-18"));
    assert_eq!(before, without, "an unknowable row changes nothing");
    assert_eq!(before.factor_revision, without.factor_revision);
    assert!(before.cuts.is_empty());
    assert_eq!(before.flags.len(), 1);
    assert_eq!(before.flags[0].index, 3);
    assert_eq!(before.flags[0].reason, FlagReason::PendingVerification);

    let after = view(US_ID, MarketId::Us, &bars, &late, &as_of("2026-08-20"));
    assert!(after.cuts.is_empty());
    assert!(after.flags.is_empty(), "a knowable factor explains it");
    assert_ne!(after.factor_revision, before.factor_revision);
}

/// Date-only availability: readable from the next session, not on the day.
/// Delivery replay additionally waits for our own receipt.
#[test]
fn next_session_and_delivery_clocks() {
    let bars = split_bars();
    let rows = [split_row(Knowable::NextSessionAfter(d("2026-08-17")))];
    let on_the_day = view(US_ID, MarketId::Us, &bars, &rows, &as_of("2026-08-17"));
    assert!(on_the_day.applied.is_empty());
    let next = view(US_ID, MarketId::Us, &bars, &rows, &as_of("2026-08-18"));
    assert_eq!(next.applied, vec![0]);

    let mut received_late = split_row(Knowable::At(at("2026-08-04")));
    received_late.ingested_at_ns = at("2026-08-30");
    let rows = [received_late];
    let ideal = view(US_ID, MarketId::Us, &bars, &rows, &as_of("2026-08-18"));
    assert_eq!(ideal.applied, vec![0]);
    let mut delivery = as_of("2026-08-18");
    delivery.mode = ReplayMode::Delivery;
    let delivered = view(US_ID, MarketId::Us, &bars, &rows, &delivery);
    assert!(delivered.applied.is_empty());
    // Not yet received: the US break is pending, not cut (owner 2026-10-10).
    assert!(delivered.cuts.is_empty());
    assert_eq!(delivered.flags.len(), 1);
}

// ── KR bonus issue: derived ex-date, field-level merge ─────────────────────

/// KR sessions around the bonus issue (record date Wed 10-28 → ex Tue 10-27).
fn bonus_bars() -> Vec<SeriesBar> {
    series(
        &[
            ("2026-10-22", 29_800, 10_000),
            ("2026-10-23", 30_000, 10_000),
            ("2026-10-26", 30_000, 10_000),
            ("2026-10-27", 20_300, 15_000),
            ("2026-10-28", 20_400, 15_000),
        ],
        BarBasis::Raw,
    )
}

fn dart_bonus(after: i128, before: i128) -> Row {
    let mut row = Row::new(
        "dart_ds005:20260914000031",
        "dart_ds005",
        CorporateActionKind::BonusIssue,
    );
    row.instrument = KR_ID;
    row.record = Some("2026-10-28");
    row.ratio = Some((after, before));
    row.knowable = Knowable::NextSessionAfter(d("2026-09-14"));
    row
}

#[test]
fn kr_bonus_issue_derives_its_ex_date_and_adjusts() {
    let bars = bonus_bars();
    // 1,000,000 → 1,500,000 shares: price × 2/3. 30,000 × 2/3 = 20,000.0000.
    let rows = [dart_bonus(1_500_000, 1_000_000).build()];
    let v = view(KR_ID, MarketId::Kr, &bars, &rows, &as_of("2026-10-28"));
    let action = &v.actions[0];
    assert_eq!(action.ex_date, Some(d("2026-10-27")));
    assert!(action.ex_date_derived);
    assert_eq!(action.price_factor, Some(ratio(2, 3)));
    // 29,800 × 2/3 = 19,866.6666… → half-even at 4 decimals = 198,666,667.
    assert_eq!(
        closes(&v),
        vec![
            198_666_667,
            200_000_000,
            200_000_000,
            203_000_000,
            204_000_000
        ]
    );
    // Volume × 3/2.
    assert_eq!(v.bars[0].bar.volume(), 15_000);
    // 20,300 / 30,000 = 0.677 is outside the ±30 % limit: a stored break, explained.
    let report = explain_breaks(&bars, &v);
    assert_eq!(report.explained, vec![3]);
    assert!(v.cuts.is_empty());
}

/// On the ex-day (10-27) the record date (10-28) is still ahead: only the
/// exchange calendar can place the ex-date. With the bar dates alone the
/// factor is missing and the basis change is cut, never guessed.
#[test]
fn the_ex_day_view_needs_the_calendar_not_the_bars() {
    let bars = bonus_bars();
    let rows = [dart_bonus(1_500_000, 1_000_000).build()];
    let ex_day = &bars[..4];
    let bar_dates = view(KR_ID, MarketId::Kr, ex_day, &rows, &as_of("2026-10-27"));
    assert!(matches!(
        bar_dates.actions[0].status,
        FactorStatus::Missing { .. }
    ));
    assert!(bar_dates.applied.is_empty());
    assert_eq!(bar_dates.unplaced, vec![0]);
    assert_eq!(bar_dates.cuts.len(), 1, "the stored break stays a cut");

    let calendar: Vec<i32> = bars.iter().map(|b| b.date).collect();
    let v = adjust_series(
        KR_ID,
        MarketId::Kr,
        ex_day,
        &rows,
        &[],
        &as_of("2026-10-27"),
        &calendar,
        &PricePolicy::back_adjusted(),
        &ResolveConfig::default(),
    )
    .expect("view");
    assert_eq!(v.applied, vec![0]);
    assert!(v.cuts.is_empty());
}

#[test]
fn sources_merge_field_by_field_and_agree_within_tolerance() {
    let bars = bonus_bars();
    // KSD states the ex-date and 0.5 per share (3/2); DART the issued count:
    // 14,563,291 → 21,642,556 (treasury shares get none). Price factors
    // 0.666667 vs 0.672899 differ by 0.935 % < 1 %: equivalent. The first
    // source in order (dart_ds005) states the ratio that is used.
    let mut ksd = Row::new(
        "kis_ksd:HHKDB669101C0:abc",
        "kis_ksd",
        CorporateActionKind::BonusIssue,
    );
    ksd.instrument = KR_ID;
    ksd.ex = Some("2026-10-27");
    ksd.record = Some("2026-10-28");
    ksd.ratio = Some((3, 2));
    ksd.knowable = Knowable::At(at("2026-10-03"));
    let rows = [dart_bonus(21_642_556, 14_563_291).build(), ksd.build()];
    let v = view(KR_ID, MarketId::Kr, &bars, &rows, &as_of("2026-10-28"));
    let action = &v.actions[0];
    assert_eq!(
        action.status,
        FactorStatus::Agreed {
            within_tolerance: true
        }
    );
    assert!(!action.ex_date_derived, "KSD states the ex-date");
    assert_eq!(action.price_factor, Some(ratio(14_563_291, 21_642_556)));
    assert_eq!(action.sources, vec!["dart_ds005", "kis_ksd"]);
    assert!(v.cuts.is_empty());
}

/// US (`ca-resolve.2026-10-04.2`): Massive types a 2-for-1 "in the form of a
/// stock dividend" `stock_dividend` (BONUS_ISSUE); Tiingo states only
/// `splitFactor` 2.0 (SPLIT). One action, AGREED, the factor ½ applied once —
/// the closes are the plain split's (`split_back_adjusts_…`), not ¼. A ratio
/// the two disagree on is a conflict and a cut, never two factors. KR keeps a
/// bonus issue and a par-value split apart (different events there).
#[test]
fn us_stock_dividend_and_split_statements_of_one_event_are_one_action() {
    let bars = split_bars();
    let row = |id: &'static str, source: &'static str, kind, ratio| {
        let mut row = Row::new(id, source, kind);
        row.ex = Some("2026-08-17");
        row.ratio = Some(ratio);
        row.knowable = Knowable::At(at("2026-08-04"));
        row
    };
    let massive = row(
        "massive_ca:split:E1:e0",
        "massive_ca",
        CorporateActionKind::BonusIssue,
        (2, 1),
    );
    let tiingo = row(
        "tiingo_actions:split:FICT:2026-08-17:e0",
        "tiingo_actions",
        CorporateActionKind::Split,
        (2, 1),
    );
    let v = view(
        US_ID,
        MarketId::Us,
        &bars,
        &[massive.build(), tiingo.build()],
        &as_of("2026-08-18"),
    );
    assert_eq!(v.actions.len(), 1, "{:?}", v.actions);
    let action = &v.actions[0];
    assert_eq!(
        action.status,
        FactorStatus::Agreed {
            within_tolerance: false
        }
    );
    assert_eq!(action.kind, CorporateActionKind::BonusIssue);
    assert_eq!(action.price_factor, Some(ratio(1, 2)));
    assert_eq!(action.sources, vec!["massive_ca", "tiingo_actions"]);
    assert_eq!(
        closes(&v),
        vec![1_000_000, 1_010_000, 1_020_000, 1_030_000, 1_040_000]
    );
    assert_eq!(explain_breaks(&bars, &v).explained, vec![3]);

    // Tiingo alone: a SPLIT, single source.
    let alone = row(
        "tiingo_actions:split:FICT:2026-08-17:e0",
        "tiingo_actions",
        CorporateActionKind::Split,
        (2, 1),
    );
    let v = view(
        US_ID,
        MarketId::Us,
        &bars,
        &[alone.build()],
        &as_of("2026-08-18"),
    );
    assert_eq!(v.actions[0].kind, CorporateActionKind::Split);
    assert_eq!(v.actions[0].status, FactorStatus::SingleSource);

    // Different ratios: one action, CONFLICTED, no factor, a cut.
    let massive = row(
        "massive_ca:split:E1:e0",
        "massive_ca",
        CorporateActionKind::BonusIssue,
        (11, 10),
    );
    let tiingo = row(
        "tiingo_actions:split:FICT:2026-08-17:e0",
        "tiingo_actions",
        CorporateActionKind::Split,
        (2, 1),
    );
    let v = view(
        US_ID,
        MarketId::Us,
        &bars,
        &[massive.build(), tiingo.build()],
        &as_of("2026-08-18"),
    );
    assert_eq!(v.actions.len(), 1);
    assert_eq!(
        v.actions[0].status,
        FactorStatus::Conflicted {
            fields: vec!["ratio".to_string()]
        }
    );
    assert!(v.applied.is_empty());
    assert_eq!(v.cuts.len(), 1);

    // One source typing two rows differently states two events, even 18 days
    // apart (Massive, US lake 2026-10-04: a 1:35 reverse split, then an
    // 1139:1000 stock dividend) — both stay, neither drops the other.
    let mut reverse = Row::new(
        "massive_ca:split:P:e0",
        "massive_ca",
        CorporateActionKind::ReverseSplit,
    );
    reverse.ex = Some("2024-11-25");
    reverse.ratio = Some((1, 35));
    let mut dividend = Row::new(
        "massive_ca:split:E:e0",
        "massive_ca",
        CorporateActionKind::BonusIssue,
    );
    dividend.ex = Some("2024-12-13");
    dividend.ratio = Some((1139, 1000));
    // Tiingo states the reverse split (and, as a split, the stock dividend).
    let mut tiingo_reverse = Row::new(
        "tiingo_actions:split:FICT:2024-11-25:e0",
        "tiingo_actions",
        CorporateActionKind::ReverseSplit,
    );
    tiingo_reverse.ex = Some("2024-11-25");
    tiingo_reverse.ratio = Some((1, 35));
    let resolved = resolve_actions(
        &[reverse.build(), dividend.build()],
        &as_of("2026-08-18"),
        &[],
        &|_, _| None,
        &ResolveConfig::default(),
    )
    .expect("resolve");
    let kinds: Vec<_> = resolved.iter().map(|a| (a.kind, a.status.code())).collect();
    assert_eq!(
        kinds,
        vec![
            (CorporateActionKind::ReverseSplit, "SINGLE_SOURCE"),
            (CorporateActionKind::BonusIssue, "SINGLE_SOURCE"),
        ]
    );
    let mut reverse = Row::new(
        "massive_ca:split:P:e0",
        "massive_ca",
        CorporateActionKind::ReverseSplit,
    );
    reverse.ex = Some("2024-11-25");
    reverse.ratio = Some((1, 35));
    let mut dividend = Row::new(
        "massive_ca:split:E:e0",
        "massive_ca",
        CorporateActionKind::BonusIssue,
    );
    dividend.ex = Some("2024-12-13");
    dividend.ratio = Some((1139, 1000));
    let resolved = resolve_actions(
        &[reverse.build(), dividend.build(), tiingo_reverse.build()],
        &as_of("2026-08-18"),
        &[],
        &|_, _| None,
        &ResolveConfig::default(),
    )
    .expect("resolve");
    let kinds: Vec<_> = resolved.iter().map(|a| (a.kind, a.status.code())).collect();
    assert_eq!(
        kinds,
        vec![
            (CorporateActionKind::ReverseSplit, "AGREED"),
            (CorporateActionKind::BonusIssue, "SINGLE_SOURCE"),
        ]
    );

    // KR: a bonus issue and a split on one day stay two actions.
    let mut bonus = row(
        "kis_ksd:b",
        "kis_ksd",
        CorporateActionKind::BonusIssue,
        (2, 1),
    );
    bonus.instrument = KR_ID;
    let mut split = row("kis_ksd:s", "kis_ksd", CorporateActionKind::Split, (2, 1));
    split.instrument = KR_ID;
    let resolved = resolve_actions(
        &[bonus.build(), split.build()],
        &as_of("2026-08-18"),
        &[],
        &|_, _| None,
        &ResolveConfig::default(),
    )
    .expect("resolve");
    assert_eq!(resolved.len(), 2);
}

/// Material disagreement: no factor, no winner, and the series is cut at the
/// action — the stored break remains a break.
#[test]
fn conflicting_sources_produce_no_factor_and_a_cut() {
    let bars = bonus_bars();
    let mut ksd = Row::new(
        "kis_ksd:HHKDB669101C0:abc",
        "kis_ksd",
        CorporateActionKind::BonusIssue,
    );
    ksd.instrument = KR_ID;
    ksd.ex = Some("2026-10-27");
    ksd.ratio = Some((2, 1));
    ksd.knowable = Knowable::At(at("2026-10-03"));
    let rows = [dart_bonus(1_500_000, 1_000_000).build(), ksd.build()];
    let v = view(KR_ID, MarketId::Kr, &bars, &rows, &as_of("2026-10-28"));
    assert_eq!(
        v.actions[0].status,
        FactorStatus::Conflicted {
            fields: vec!["ratio".to_string()]
        }
    );
    assert_eq!(v.actions[0].price_factor, None);
    assert_eq!(
        closes(&v)[..3],
        [298_000_000, 300_000_000, 300_000_000],
        "nothing applied"
    );
    assert_eq!(v.cuts.len(), 1);
    assert_eq!(
        v.cuts[0].reason,
        CutReason::ActionWithoutFactor {
            kind: CorporateActionKind::BonusIssue,
            ex_date: d("2026-10-27"),
            status: "CONFLICTED".to_string(),
        }
    );
    let report = explain_breaks(&bars, &v);
    assert_eq!(report.remaining.len(), 1);
    assert!(report.explained.is_empty());

    // Two sources stating different ex-dates conflict on the date too.
    let mut other = Row::new("kis_ksd:x", "kis_ksd", CorporateActionKind::BonusIssue);
    other.instrument = KR_ID;
    other.ex = Some("2026-10-27");
    other.knowable = Knowable::At(at("2026-10-03"));
    let mut third = Row::new("krx:y", "krx", CorporateActionKind::BonusIssue);
    third.instrument = KR_ID;
    third.ex = Some("2026-10-28");
    third.knowable = Knowable::At(at("2026-10-03"));
    let rows = [
        dart_bonus(1_500_000, 1_000_000).build(),
        other.build(),
        third.build(),
    ];
    let v = view(KR_ID, MarketId::Kr, &bars, &rows, &as_of("2026-10-28"));
    assert_eq!(
        v.actions[0].status,
        FactorStatus::Conflicted {
            fields: vec!["ex_date".to_string()]
        }
    );
}

/// A later filing of the same source corrects the earlier one (DART
/// `[기재정정]`); views before the correction keep the original.
#[test]
fn a_correction_of_the_same_source_wins_from_when_it_is_known() {
    let bars = bonus_bars();
    let original = dart_bonus(1_500_000, 1_000_000).build();
    let mut corrected = dart_bonus(2_000_000, 1_000_000);
    corrected.id = "dart_ds005:20260920000001";
    corrected.knowable = Knowable::NextSessionAfter(d("2026-10-26"));
    let rows = [original, corrected.build()];

    // The calendar (not the bars) has to reach the record date for the KR
    // ex-date derivation.
    let sessions: Vec<i32> = bars.iter().map(|b| b.date).collect();
    let early = adjust_series(
        KR_ID,
        MarketId::Kr,
        &bars[..3],
        &rows,
        &[],
        &as_of("2026-10-26"),
        &sessions,
        &PricePolicy::back_adjusted(),
        &ResolveConfig::default(),
    )
    .expect("view");
    assert_eq!(early.actions[0].price_factor, Some(ratio(2, 3)));
    assert_eq!(early.actions[0].status, FactorStatus::SingleSource);

    let late = view(KR_ID, MarketId::Kr, &bars, &rows, &as_of("2026-10-28"));
    assert_eq!(late.actions[0].price_factor, Some(ratio(1, 2)));
    assert_eq!(
        late.actions[0].rows,
        vec![("dart_ds005:20260920000001:r0".to_string(), 0)]
    );
}

// ── KR capital reduction across a halt, rights issue ───────────────────────

#[test]
fn capital_reduction_rebases_across_the_trading_halt() {
    // 10:1 reduction; trading halted 10-26 … 10-30, re-listed 11-02 at 10,200.
    let bars = series(
        &[
            ("2026-10-22", 990, 50_000),
            ("2026-10-23", 1_000, 50_000),
            ("2026-11-02", 10_200, 5_000),
        ],
        BarBasis::Raw,
    );
    let mut row = Row::new(
        "dart_ds005:cr",
        "dart_ds005",
        CorporateActionKind::CapitalReduction,
    );
    row.instrument = KR_ID;
    row.ex = Some("2026-11-02");
    row.ratio = Some((1, 10));
    row.knowable = Knowable::NextSessionAfter(d("2026-09-16"));
    let v = view(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[row.build()],
        &as_of("2026-11-02"),
    );
    // 1,000 × 10 = 10,000.0000; volume 50,000 / 10 = 5,000.
    assert_eq!(closes(&v), vec![99_000_000, 100_000_000, 102_000_000]);
    assert_eq!(v.bars[1].bar.volume(), 5_000);
    assert!(v.cuts.is_empty());
    // The 10-day halt is inside the 20-day gap rule: one segment.
    assert_eq!(v.segments(DEFAULT_GAP_DAYS).len(), 1);
}

#[test]
fn rights_issue_uses_the_theoretical_ex_rights_price() {
    // N = 1,000,000, n = 200,000 → ratio 6/5; issue price P = 8,000; cum close
    // C = 10,000. TERP = (10,000·5 + 8,000·1) / 6 = 9,666.67; factor = 29/30.
    let bars = series(
        &[("2026-10-23", 10_000, 1_000), ("2026-10-26", 9_700, 1_200)],
        BarBasis::Raw,
    );
    let mut row = Row::new("kis_ksd:rights", "kis_ksd", CorporateActionKind::Rights);
    row.instrument = KR_ID;
    row.ex = Some("2026-10-26");
    row.ratio = Some((1_200_000, 1_000_000));
    row.cash = Some((8_000, 0, "KRW"));
    row.knowable = Knowable::At(at("2026-10-01"));
    let v = view(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[row.build()],
        &as_of("2026-10-26"),
    );
    assert_eq!(v.actions[0].price_factor, Some(ratio(29, 30)));
    // 10,000 × 29/30 = 9,666.6666… → 96,666,667 at 4 decimals.
    assert_eq!(closes(&v), vec![96_666_667, 97_000_000]);
    assert_eq!(v.actions[0].cum_close.map(|c| c.raw), Some(10_000));

    // Without the issue price the factor is missing — and the basis change is
    // cut rather than silently left in.
    let mut no_price = Row::new("kis_ksd:rights", "kis_ksd", CorporateActionKind::Rights);
    no_price.instrument = KR_ID;
    no_price.ex = Some("2026-10-26");
    no_price.ratio = Some((1_200_000, 1_000_000));
    no_price.knowable = Knowable::At(at("2026-10-01"));
    let v = view(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[no_price.build()],
        &as_of("2026-10-26"),
    );
    assert!(matches!(v.actions[0].status, FactorStatus::Missing { .. }));
    assert_eq!(v.cuts.len(), 1);
}

#[test]
fn dividends_mergers_and_unsized_spinoffs() {
    let bars = bonus_bars();
    let mut dividend = Row::new("kis:div", "kis_us_rights", CorporateActionKind::Dividend);
    dividend.instrument = KR_ID;
    dividend.ex = Some("2026-10-27");
    let mut merger = Row::new("kis:mg", "kis_ksd", CorporateActionKind::Merger);
    merger.instrument = KR_ID;
    merger.ex = Some("2026-10-26");
    let v = view(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[dividend.build(), merger.build()],
        &as_of("2026-10-28"),
    );
    // Neither re-bases this series: no factor, no explicit cut (the stored
    // 0.677 jump still cuts as an unexplained break).
    assert!(
        v.actions
            .iter()
            .all(|a| matches!(a.status, FactorStatus::NotApplicable { .. }))
    );
    assert_eq!(v.cuts.len(), 1);
    assert_eq!(v.cuts[0].reason, CutReason::UnexplainedBreak);

    // A spin-off (인적분할) without its retained ratio cannot be undone.
    let mut spinoff = Row::new("dart:dv", "dart_ds005", CorporateActionKind::Spinoff);
    spinoff.instrument = KR_ID;
    spinoff.ex = Some("2026-10-27");
    let v = view(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[spinoff.build()],
        &as_of("2026-10-28"),
    );
    assert!(matches!(
        v.actions[0].status,
        FactorStatus::Unsupported { .. }
    ));
    assert!(matches!(
        v.cuts[0].reason,
        CutReason::ActionWithoutFactor { .. }
    ));

    // With it, the re-listing reference price is the retained fraction.
    let mut sized = Row::new("dart:dv", "dart_ds005", CorporateActionKind::Spinoff);
    sized.instrument = KR_ID;
    sized.ex = Some("2026-10-27");
    sized.ratio = Some((2, 3));
    let v = view(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[sized.build()],
        &as_of("2026-10-28"),
    );
    assert_eq!(v.actions[0].price_factor, Some(ratio(2, 3)));
    assert!(v.cuts.is_empty());
}

// ── migrated history seam ──────────────────────────────────────────────────

/// Migrated bars (provider-adjusted through their last date M = 08-14) then
/// raw prints.
fn seam_bars(migrated_closes: [i64; 3]) -> Vec<SeriesBar> {
    let mut bars = series(
        &[
            ("2026-08-12", migrated_closes[0], 2_000),
            ("2026-08-13", migrated_closes[1], 2_000),
            ("2026-08-14", migrated_closes[2], 2_000),
        ],
        BarBasis::AdjustedThrough(d("2026-08-14")),
    );
    bars.extend(series(
        &[("2026-08-17", 103, 2_000), ("2026-08-18", 104, 2_000)],
        BarBasis::Raw,
    ));
    bars
}

#[test]
fn a_split_after_the_migration_rebases_the_migrated_bars() {
    // Migrated bars hold raw-level prices (no action before M); the split on
    // 08-17 lands in the raw part: everything before it × 1/2.
    let bars = seam_bars([200, 202, 204]);
    let rows = [split_row(Knowable::At(at("2026-08-04")))];
    let v = view(US_ID, MarketId::Us, &bars, &rows, &as_of("2026-08-18"));
    assert_eq!(
        closes(&v),
        vec![1_000_000, 1_010_000, 1_020_000, 1_030_000, 1_040_000]
    );
    let report = explain_breaks(&bars, &v);
    assert_eq!(report.seams, vec![3]);
    assert_eq!(report.explained, vec![3], "the seam break is the split");
    assert!(!v.lookahead_risk);
    assert!(v.migrated_volume_unverified);
}

#[test]
fn a_split_the_provider_already_applied_is_not_applied_twice() {
    // Split ex 08-13 (inside the migrated range): the provider stored
    // 08-12 as 100 (200 × 1/2). With or without the ledger row the view is the
    // stored series — never 50.
    let mut bars = seam_bars([100, 101, 102]);
    bars[3] = SeriesBar {
        date: d("2026-08-17"),
        bar: bar(d("2026-08-17"), 103, 105, 101, 103, 2_000),
        basis: BarBasis::Raw,
    };
    let mut row = Row::new("ca:split", "massive", CorporateActionKind::Split);
    row.ex = Some("2026-08-13");
    row.ratio = Some((2, 1));
    row.knowable = Knowable::At(at("2026-08-04"));
    let with_row = view(
        US_ID,
        MarketId::Us,
        &bars,
        &[row.build()],
        &as_of("2026-08-18"),
    );
    let without = view(US_ID, MarketId::Us, &bars, &[], &as_of("2026-08-18"));
    let expected = vec![1_000_000, 1_010_000, 1_020_000, 1_030_000, 1_040_000];
    assert_eq!(closes(&with_row), expected);
    assert_eq!(closes(&without), expected);
    assert!(with_row.bars.iter().all(|b| b.multiplier.is_one()));
}

#[test]
fn a_view_older_than_the_migration_undoes_what_it_could_not_know() {
    // Provider adjusted 08-12/08-13 for a split on 08-14 (M = 08-14) that was
    // only announced on 08-13. A view as of 08-13 sees the bars up to 08-13:
    // the ledger undoes the baked-in 1/2 → raw prices 200, 202.
    let bars = seam_bars([100, 101, 102]);
    let mut row = Row::new("ca:split", "massive", CorporateActionKind::Split);
    row.ex = Some("2026-08-14");
    row.ratio = Some((2, 1));
    row.knowable = Knowable::At(at("2026-08-13"));
    let v = view(
        US_ID,
        MarketId::Us,
        &bars[..2],
        &[row.build()],
        &as_of("2026-08-13"),
    );
    assert_eq!(closes(&v), vec![2_000_000, 2_020_000]);
    assert!(v.lookahead_risk, "M is after the view's last bar");
    assert!(v.applied.is_empty());
}

#[test]
fn unknown_basis_is_cut_on_both_sides() {
    let mut bars = split_bars();
    bars[2].basis = BarBasis::Unknown;
    let v = view(US_ID, MarketId::Us, &bars, &[], &as_of("2026-08-18"));
    let at: Vec<(usize, CutReason)> = v.cuts.iter().map(|c| (c.index, c.reason.clone())).collect();
    assert_eq!(at[0], (2, CutReason::UnknownBasis));
    assert_eq!(at[1], (3, CutReason::UnknownBasis));
}

#[test]
fn basis_follows_the_migration_lineage() {
    let dates = [
        d("2026-08-12"),
        d("2026-08-13"),
        d("2026-08-14"),
        d("2026-08-17"),
    ];
    let sources = ["legacy_a", "legacy_a", "legacy_b", "krx_openapi"];
    let migrated = |source: &str| match source {
        "legacy_a" | "legacy_b" => Some(true),
        "krx_openapi" => Some(false),
        _ => None,
    };
    assert_eq!(
        assign_basis(&dates, &sources, &migrated),
        vec![
            BarBasis::AdjustedThrough(d("2026-08-13")),
            BarBasis::AdjustedThrough(d("2026-08-13")),
            BarBasis::AdjustedThrough(d("2026-08-14")),
            BarBasis::Raw,
        ]
    );
    assert_eq!(
        assign_basis(&dates[..1], &["mystery"], &migrated),
        vec![BarBasis::Unknown]
    );
}

// ── DAT-13c: placement, record-date materiality, migrated cuts, receipt ────

/// KSD rights rows (ex-date, record date, confirmed price, no ratio) and the
/// DART 유상증자결정 rows that state only the share counts and the day they
/// were filed (형지I&C 2025 and 2026, 2026-10-03 lake).
fn rights_rows() -> Vec<RawAction> {
    let ksd = |id: &'static str, ex: &'static str, record: &'static str, price: i64| {
        let mut row = Row::new(id, "kis_ksd", CorporateActionKind::Rights);
        row.instrument = KR_ID;
        row.ex = Some(ex);
        row.record = Some(record);
        row.cash = Some((price, 0, "KRW"));
        row.knowable = Knowable::At(at("2026-10-03"));
        row.build()
    };
    let dart = |id: &'static str, filed: &'static str, after: i128, before: i128| {
        let mut row = Row::new(id, "dart_ds005", CorporateActionKind::Rights);
        row.instrument = KR_ID;
        row.ratio = Some((after, before));
        row.knowable = Knowable::NextSessionAfter(d(filed));
        row.build()
    };
    vec![
        ksd("kis_ksd:2025", "2025-04-15", "2025-04-16", 1_371),
        ksd("kis_ksd:2026", "2026-06-04", "2026-06-05", 1_581),
        dart(
            "dart_ds005:20250522000063",
            "2025-05-22",
            60_041_686,
            31_541_686,
        ),
        dart(
            "dart_ds005:20260707000087",
            "2026-07-07",
            7_096_262,
            4_296_262,
        ),
    ]
}

fn fixed_close(raw: i64) -> impl Fn(&str, i32) -> Option<CumClose> {
    move |_: &str, ex: i32| {
        Some(CumClose {
            date: ex - 1,
            raw,
            scale: 0,
        })
    }
}

#[test]
fn a_dateless_rights_row_joins_the_one_issue_it_was_filed_near() {
    let rows = rights_rows();
    let sessions = [d("2026-10-02")];
    let close = fixed_close(2_210);
    let actions = resolve_actions(
        &rows,
        &AsOf::LEDGER,
        &sessions,
        &close,
        &ResolveConfig::default(),
    )
    .expect("resolve");
    assert_eq!(actions.len(), 2);
    for action in &actions {
        assert_eq!(action.sources, vec!["dart_ds005", "kis_ksd"]);
        assert_eq!(
            action.status,
            FactorStatus::Agreed {
                within_tolerance: false
            }
        );
    }
    // TERP / C = (C·N + P·n) / (C·(N + n)) with C = 2,210, P = 1,371,
    // N = 31,541,686, n = 28,500,000.
    assert_eq!(
        actions[0].price_factor,
        Some(ratio(
            2_210 * 31_541_686 + 1_371 * 28_500_000,
            2_210 * 60_041_686
        ))
    );
    assert_eq!(actions[1].ex_date, Some(d("2026-06-04")));

    // A row filed far from every issue, or near two of them, is its own
    // unplaced action — never attached by guess.
    let mut far = Row::new("dart_ds005:far", "dart_ds005", CorporateActionKind::Rights);
    far.instrument = KR_ID;
    far.ratio = Some((3, 2));
    far.knowable = Knowable::NextSessionAfter(d("2027-03-02"));
    let mut both = rows.clone();
    both.push(far.build());
    let wide_config = ResolveConfig {
        undated_window_days: 500,
        ..ResolveConfig::default()
    };
    let wide =
        resolve_actions(&rows, &AsOf::LEDGER, &sessions, &close, &wide_config).expect("wide");
    assert_eq!(
        wide.len(),
        4,
        "each DART row is near both issues: neither joins, each stays its own action"
    );
    let far_view = resolve_actions(
        &both,
        &AsOf::LEDGER,
        &sessions,
        &close,
        &ResolveConfig::default(),
    )
    .expect("far");
    assert_eq!(far_view.len(), 3);
    let unplaced = far_view
        .iter()
        .find(|a| a.ex_date.is_none())
        .expect("unplaced");
    assert_eq!(unplaced.rows, vec![("dart_ds005:far:r0".to_string(), 0)]);
    assert!(matches!(unplaced.status, FactorStatus::Missing { .. }));
}

#[test]
fn a_record_date_disagreement_does_not_block_a_stated_ex_date() {
    // 인바이오젠 2023: DART 감자기준일 Sat 09-23, KSD the session before
    // (Fri 09-22); both state the re-listing day 10-23.
    let mut dart = Row::new(
        "dart:cr",
        "dart_ds005",
        CorporateActionKind::CapitalReduction,
    );
    dart.instrument = KR_ID;
    dart.ex = Some("2023-10-23");
    dart.record = Some("2023-09-23");
    dart.ratio = Some((10_044_216, 200_884_334));
    dart.knowable = Knowable::NextSessionAfter(d("2023-08-04"));
    let mut ksd = Row::new("ksd:cr", "kis_ksd", CorporateActionKind::CapitalReduction);
    ksd.instrument = KR_ID;
    ksd.ex = Some("2023-10-23");
    ksd.record = Some("2023-09-22");
    ksd.knowable = Knowable::At(at("2026-10-03"));
    let close = fixed_close(1_000);
    let actions = resolve_actions(
        &[dart.build(), ksd.build()],
        &AsOf::LEDGER,
        &[d("2023-10-23")],
        &close,
        &ResolveConfig::default(),
    )
    .expect("resolve");
    let action = &actions[0];
    assert!(action.status.has_factor(), "{:?}", action.status);
    assert_eq!(action.immaterial, vec!["record_date".to_string()]);
    assert_eq!(action.price_factor, Some(ratio(200_884_334, 10_044_216)));

    // Without a stated ex-date the record date places it: then it is material.
    let mut other = Row::new("ksd:b", "kis_ksd", CorporateActionKind::BonusIssue);
    other.instrument = KR_ID;
    other.record = Some("2026-10-29");
    other.knowable = Knowable::At(at("2026-10-03"));
    let bars = bonus_bars();
    let v = view(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[dart_bonus(1_500_000, 1_000_000).build(), other.build()],
        &as_of("2026-10-28"),
    );
    assert_eq!(
        v.actions[0].status,
        FactorStatus::Conflicted {
            fields: vec!["record_date".to_string()]
        }
    );
    assert!(v.actions[0].immaterial.is_empty());
}

#[test]
fn rows_of_one_record_date_are_one_action() {
    // A KSD 액면병합 row received before the re-listing day was out (record
    // date only) and the later row with it, 31 days apart: one action.
    let early = |id: &'static str, ex: Option<&'static str>, when: &str| {
        let mut row = Row::new(id, "kis_ksd", CorporateActionKind::ReverseSplit);
        row.instrument = KR_ID;
        row.ex = ex;
        row.record = Some("2026-09-01");
        row.ratio = Some((1, 5));
        row.knowable = Knowable::At(at(when));
        row.build()
    };
    let rows = [
        early("kis_ksd:a", None, "2026-08-20"),
        early("kis_ksd:b", Some("2026-10-02"), "2026-10-01"),
    ];
    let close = fixed_close(1_000);
    let actions = resolve_actions(
        &rows,
        &AsOf::LEDGER,
        &[d("2026-10-02")],
        &close,
        &ResolveConfig::default(),
    )
    .expect("resolve");
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].ex_date, Some(d("2026-10-02")));
    assert_eq!(actions[0].price_factor, Some(ratio(5, 1)));
    assert_eq!(actions[0].rows, vec![("kis_ksd:b:r0".to_string(), 0)]);
}

#[test]
fn an_action_without_a_factor_cuts_only_where_the_basis_changes() {
    // Rights issue ex 10-26, price not known: raw 10-21/10-22, migrated history
    // adjusted through 10-30 for 10-23, then raw prints.
    let mut bars = series(
        &[("2026-10-21", 10_000, 1_000), ("2026-10-22", 10_100, 1_000)],
        BarBasis::Raw,
    );
    bars.extend(series(
        &[("2026-10-23", 9_300, 1_000)],
        BarBasis::AdjustedThrough(d("2026-10-30")),
    ));
    bars.extend(series(
        &[("2026-10-26", 9_350, 1_000), ("2026-10-27", 9_400, 1_000)],
        BarBasis::Raw,
    ));
    let mut row = Row::new("kis_ksd:rights", "kis_ksd", CorporateActionKind::Rights);
    row.instrument = KR_ID;
    row.ex = Some("2026-10-26");
    row.ratio = Some((1_200_000, 1_000_000));
    row.knowable = Knowable::At(at("2026-10-01"));
    let rows = [row.build()];
    let v = view(KR_ID, MarketId::Kr, &bars, &rows, &as_of("2026-10-27"));
    assert!(matches!(v.actions[0].status, FactorStatus::Missing { .. }));
    // The migrated 10-23 bar is already on the new basis: the cut is where the
    // raw bars before it end (index 2), not on the ex-date (index 3).
    let at_index: Vec<usize> = v.cuts.iter().map(|c| c.index).collect();
    assert_eq!(at_index, vec![2]);

    // All history before the ex-date migrated: nothing to cut.
    let v = view(KR_ID, MarketId::Kr, &bars[2..], &rows, &as_of("2026-10-27"));
    assert!(v.cuts.is_empty(), "{:?}", v.cuts);
}

#[test]
fn a_migrated_source_is_adjusted_through_the_day_it_was_received() {
    // 214680: halted, history fetched on the re-listing day 09-10 (last bar
    // 09-09) — it already carries the 1:5 consolidation of 09-10.
    let dates = [d("2026-09-08"), d("2026-09-09"), d("2026-09-10")];
    let sources = ["kis_history", "kis_history", "krx_openapi"];
    let received = [d("2026-09-10"), d("2026-09-10"), d("2026-09-27")];
    let migrated = |source: &str| Some(source == "kis_history");
    let basis = assign_basis_received(&dates, &sources, &received, &migrated);
    assert_eq!(
        basis,
        vec![
            BarBasis::AdjustedThrough(d("2026-09-10")),
            BarBasis::AdjustedThrough(d("2026-09-10")),
            BarBasis::Raw,
        ]
    );
    let bars: Vec<SeriesBar> = [(4_800, 0), (4_800, 0), (5_040, 2_902_127)]
        .iter()
        .zip(dates.iter().zip(&basis))
        .map(|((close, volume), (date, basis))| SeriesBar {
            date: *date,
            bar: bar(*date, *close, *close, *close, *close, *volume),
            basis: *basis,
        })
        .collect();
    let mut row = Row::new("kis_ksd:rs", "kis_ksd", CorporateActionKind::ReverseSplit);
    row.instrument = KR_ID;
    row.ex = Some("2026-09-10");
    row.ratio = Some((1, 5));
    row.knowable = Knowable::At(at("2026-09-01"));
    let v = view(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[row.build()],
        &as_of("2026-09-10"),
    );
    assert!(v.bars.iter().all(|b| b.multiplier.is_one()), "applied once");
    assert!(explain_breaks(&bars, &v).introduced.is_empty());
}

#[test]
fn a_limit_move_stays_a_limit_move_after_rebasing() {
    // +30.00 % exactly (1,000 → 1,300), then a 7:1 split: both bars × 1/7.
    // 142.8571|43 rounds down, 185.7142|86 up — the view prices' ratio is
    // 1.30000021, but the series has no break there.
    let bars = series(
        &[
            ("2026-08-12", 1_000, 1_000),
            ("2026-08-13", 1_300, 1_000),
            ("2026-08-14", 186, 7_000),
        ],
        BarBasis::Raw,
    );
    let mut row = Row::new("ca:split", "kis_ksd", CorporateActionKind::Split);
    row.instrument = KR_ID;
    row.ex = Some("2026-08-14");
    row.ratio = Some((7, 1));
    row.knowable = Knowable::At(at("2026-08-01"));
    let v = view(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[row.build()],
        &as_of("2026-08-14"),
    );
    assert_eq!(closes(&v)[..2], [1_428_571, 1_857_143]);
    assert!(v.cuts.is_empty(), "{:?}", v.cuts);
    let report = explain_breaks(&bars, &v);
    assert!(report.introduced.is_empty());
    assert_eq!(report.explained, vec![2]);
}

#[test]
fn a_rights_cum_close_is_the_session_before_the_ex_date() {
    // No bar on 10-23 (the session before the ex-date): no cum close, no
    // factor — the last earlier close is not the reference price.
    let bars = series(
        &[("2026-10-22", 10_000, 1_000), ("2026-10-26", 9_700, 1_200)],
        BarBasis::Raw,
    );
    let mut row = Row::new("kis_ksd:rights", "kis_ksd", CorporateActionKind::Rights);
    row.instrument = KR_ID;
    row.ex = Some("2026-10-26");
    row.ratio = Some((1_200_000, 1_000_000));
    row.cash = Some((8_000, 0, "KRW"));
    row.knowable = Knowable::At(at("2026-10-01"));
    let calendar = [d("2026-10-22"), d("2026-10-23"), d("2026-10-26")];
    let v = adjust_series(
        KR_ID,
        MarketId::Kr,
        &bars,
        &[row.build()],
        &[],
        &as_of("2026-10-26"),
        &calendar,
        &PricePolicy::back_adjusted(),
        &ResolveConfig::default(),
    )
    .expect("view");
    assert_eq!(
        v.actions[0].status,
        FactorStatus::Missing {
            reason: "no raw-basis close on the session before the ex-date".to_string()
        }
    );
    assert_eq!(v.cuts.len(), 1);
}

// ── determinism, layer-1 reading, helpers ──────────────────────────────────

#[test]
fn the_view_is_deterministic_in_row_order() {
    let bars = bonus_bars();
    let mut ksd = Row::new(
        "kis_ksd:HHKDB669101C0:abc",
        "kis_ksd",
        CorporateActionKind::BonusIssue,
    );
    ksd.instrument = KR_ID;
    ksd.ex = Some("2026-10-27");
    ksd.ratio = Some((3, 2));
    ksd.knowable = Knowable::At(at("2026-10-03"));
    let mut other = Row::new("us:x", "massive", CorporateActionKind::Split);
    other.ex = Some("2026-10-27");
    other.ratio = Some((2, 1));
    let rows = vec![
        dart_bonus(21_642_556, 14_563_291).build(),
        ksd.build(),
        other.build(),
    ];
    let mut reversed = rows.clone();
    reversed.reverse();
    let a = view(KR_ID, MarketId::Kr, &bars, &rows, &as_of("2026-10-28"));
    let b = view(KR_ID, MarketId::Kr, &bars, &reversed, &as_of("2026-10-28"));
    assert_eq!(a, b);
    assert_eq!(
        serde_json::to_string(&a).expect("json"),
        serde_json::to_string(&b).expect("json")
    );
    assert!(a.factor_revision.starts_with("adj1:"));
    assert_eq!(a.actions.len(), 1, "another instrument's row is ignored");
}

#[test]
fn layer_one_rows_read_from_the_dataset_and_layer_two_rows_are_skipped() {
    let mut row = CorporateActionRow {
        action_row_id: "dart_ds005:20260914000031:BONUS_ISSUE:r0",
        action_id: "dart_ds005:20260914000031",
        record_kind: "RAW_EVENT",
        instrument_id: KR_ID,
        action_kind: "BONUS_ISSUE",
        ex_date: None,
        record_date: Some(d("2026-10-30")),
        pay_date: None,
        ratio_num: Some(21_642_556),
        ratio_den: Some(14_563_291),
        cash_amount_raw: None,
        cash_amount_scale: None,
        currency: None,
        announced_at_ns: None,
        effective_at_ns: None,
        available_at_ns: None,
        available_date: Some(d("2026-09-14")),
        availability_policy: "NEXT_SESSION",
        ingested_at_ns: 1_791_010_989_792_942_700,
        factor_price_num: None,
        factor_price_den: None,
        factor_qty_num: None,
        factor_qty_den: None,
        factor_policy_version: None,
        derived_from_action_id: None,
        source_id: "dart_ds005",
        source_revision: "dart_ds005:20260914000031:MAJOR_REPORT:0",
        revision: 0,
        supersedes: None,
        quality: "HEALTHY",
    };
    let raw = RawAction::from_row(&row).expect("row").expect("layer 1");
    assert_eq!(raw.kind, CorporateActionKind::BonusIssue);
    assert_eq!(raw.knowable, Knowable::NextSessionAfter(d("2026-09-14")));
    assert_eq!(raw.ratio, Some(ratio(21_642_556, 14_563_291)));
    assert_eq!(raw.market().expect("market"), MarketId::Kr);

    row.record_kind = "ADJUSTMENT_FACTOR";
    assert_eq!(RawAction::from_row(&row).expect("row"), None);
}

#[test]
fn previous_session_needs_the_calendar_to_reach_the_day() {
    let sessions = [d("2026-10-26"), d("2026-10-27"), d("2026-10-28")];
    assert_eq!(
        previous_session(&sessions, d("2026-10-28")),
        Some(d("2026-10-27"))
    );
    assert_eq!(previous_session(&sessions, d("2026-10-29")), None);
    assert_eq!(previous_session(&sessions, d("2026-10-26")), None);
}

#[test]
fn ratio_arithmetic_is_exact_and_rounds_half_even() {
    assert_eq!(ratio(6, 4), ratio(3, 2));
    assert_eq!(
        ratio(2, 3).checked_mul(ratio(3, 2)).expect("mul"),
        Ratio::ONE
    );
    // 5 × 1/2 = 2.5 → 2 (even), 7 × 1/2 = 3.5 → 4 (even).
    assert_eq!(ratio(1, 2).apply(5, 0, 0).expect("apply"), 2);
    assert_eq!(ratio(1, 2).apply(7, 0, 0).expect("apply"), 4);
    assert_eq!(
        ratio(14_563_291, 21_642_556)
            .rel_diff_ppm(ratio(2, 3))
            .expect("ppm"),
        9_352
    );
    assert!(Ratio::new(0, 1).is_err());
    // A long chain stays bounded and deterministic.
    let mut acc = Ratio::ONE;
    for _ in 0..8 {
        acc = acc
            .checked_mul(ratio(21_642_557, 14_563_291))
            .expect("bounded");
    }
    assert!(acc.num() <= stock_data::adjust::ratio::TERM_LIMIT);
}

#[test]
fn a_ratio_past_the_exact_range_is_refused_not_clamped() {
    // 10^19 / 3: the rescale by k = 11 would leave the denominator at 0 (it
    // became 1 before DAT-13d — a value 3.7× off, silently).
    let huge = Ratio::new(10_000_000_000_000_000_000, 3);
    assert!(
        matches!(huge, Err(KernelError::FactorOutOfRange(_))),
        "{huge:?}"
    );
    // A chain whose terms do not reduce stops being representable instead of
    // drifting.
    let mut acc = Ratio::ONE;
    let mut refused = false;
    for _ in 0..40 {
        match acc.checked_mul(ratio(1_000_003, 7)) {
            Ok(next) => acc = next,
            Err(error) => {
                assert!(matches!(error, KernelError::FactorOutOfRange(_)));
                refused = true;
                break;
            }
        }
    }
    assert!(refused);
    // A price the factor would carry past i64 is out of range, never saturated.
    assert!(matches!(
        ratio(1_000_000, 1).apply(i64::MAX / 10, 0, 4),
        Err(KernelError::FactorOutOfRange(_))
    ));
    // The tolerance check stays exact where diff × 10^6 alone would leave
    // u128: (10^18 − 1)/5 vs (10^15 + 3)/(10^15 + 1).
    assert_eq!(
        ratio(999_999_999_999_999_999, 5)
            .rel_diff_ppm(ratio(1_000_000_000_000_003, 1_000_000_000_000_001))
            .expect("ppm"),
        199_999_999_999_999_598_800_001
    );
    // 10^18/(10^18 − 1) vs 1 = 10^-18 → rounds up to 1 ppm.
    assert_eq!(
        ratio(1_000_000_000_000_000_000, 999_999_999_999_999_999)
            .rel_diff_ppm(Ratio::ONE)
            .expect("ppm"),
        1
    );
}

/// JAGX-like (2026-10-04 US lake: `adjust-breaks US` failed whole on JAGX —
/// "integer arithmetic overflowed"): two reverse splits, 1:1,000 and
/// 1:1,000,000, on a crashing stock. On the last bar's basis the oldest bar
/// would be 1.5·10^15 × 10^4 ticks — past `i64`. The view must not fail: the
/// chain stops at the nearest action after that bar (RS1), the bars before it
/// stay on the basis that traded just before RS1, and the series is cut there
/// with the reason.
///
/// Scale 0 bars, view scale 4 (limit: adjusted close ≤ 9.22·10^14):
/// a1 1,500,000 · a2 900,000 | RS1 1:1000 | b1 900,000,000 · b2 600,000,000 |
/// RS2 1:1,000,000 (35 days later — its own action) | c1 c2 600,000,000,000,000.
/// a1 × 10^9 = 1.5·10^15 ✗ · a2 × 10^9 = 9·10^14 ✓ (but shares a1's chain) ·
/// b1 × 10^6 = 9·10^14 ✓ · b2 × 10^6 = 6·10^14 ✓ · c ✓.
#[test]
fn a_chain_past_the_fixed_point_range_is_cut_at_the_nearest_action() {
    let bars = series(
        &[
            ("2020-01-02", 1_500_000, 1_000),
            ("2020-01-03", 900_000, 1_000),
            ("2020-01-06", 900_000_000, 10),
            ("2020-01-24", 600_000_000, 10),
            ("2020-02-10", 600_000_000_000_000, 1),
            ("2020-02-11", 600_000_000_000_000, 1),
        ],
        BarBasis::Raw,
    );
    let mut rs1 = Row::new("ca:rs1", "massive", CorporateActionKind::ReverseSplit);
    rs1.ex = Some("2020-01-06");
    rs1.ratio = Some((1, 1_000));
    let mut rs2 = Row::new("ca:rs2", "massive", CorporateActionKind::ReverseSplit);
    rs2.ex = Some("2020-02-10");
    rs2.ratio = Some((1, 1_000_000));
    let rows = [rs1.build(), rs2.build()];
    let v = view(US_ID, MarketId::Us, &bars, &rows, &as_of("2020-02-12"));

    let range_cut = CutReason::FactorOutOfRange {
        kind: CorporateActionKind::ReverseSplit,
        ex_date: d("2020-01-06"),
    };
    assert_eq!(v.actions.len(), 2);
    assert!(
        v.actions
            .iter()
            .all(|a| a.status == FactorStatus::SingleSource)
    );
    // RS1 could not be carried back; RS2 moved the bars between them.
    assert_eq!(v.out_of_range, vec![0]);
    assert_eq!(v.applied, vec![1]);
    assert_eq!(
        v.cuts
            .iter()
            .map(|cut| (cut.index, cut.reason.clone()))
            .collect::<Vec<_>>(),
        vec![(2, range_cut.clone())]
    );
    // Before RS1: as traded (the basis just before RS1), × 10^4 for the view
    // scale. From RS1 on: the last bar's basis.
    assert_eq!(
        closes(&v),
        vec![
            15_000_000_000,
            9_000_000_000,
            9_000_000_000_000_000_000,
            6_000_000_000_000_000_000,
            6_000_000_000_000_000_000,
            6_000_000_000_000_000_000,
        ]
    );
    assert_eq!(v.bars[0].multiplier, Ratio::ONE);
    assert_eq!(v.bars[2].multiplier, ratio(1_000_000, 1));
    // Volume ÷ multiplier: 10 / 10^6 rounds to 0 (under half a share); the
    // bars before the cut keep theirs.
    let volumes: Vec<i64> = v.bars.iter().map(|b| b.bar.volume()).collect();
    assert_eq!(volumes, vec![1_000, 1_000, 0, 0, 1, 1]);

    // RS2's break is explained; RS1's stays, with the range as its reason.
    let report = explain_breaks(&bars, &v);
    assert_eq!(report.stored_breaks, vec![2, 4]);
    assert_eq!(report.explained, vec![4]);
    assert_eq!(report.remaining, vec![(2, range_cut)]);
    assert!(report.introduced.is_empty());
    assert_eq!(
        v.segments(DEFAULT_GAP_DAYS)
            .iter()
            .map(|s| (s.start, s.end, s.tail))
            .collect::<Vec<_>>(),
        vec![
            (0, 2, CensorReason::PriceBreak),
            (2, 6, CensorReason::SeriesEnd)
        ]
    );

    // A bar that does not fit even on its own basis has nothing to stop the
    // chain at: an error for that one series, never a clamped price.
    let alone = series(&[("2020-01-02", 1_000_000_000_000_000, 1)], BarBasis::Raw);
    let error = adjust_series(
        US_ID,
        MarketId::Us,
        &alone,
        &[],
        &[],
        &as_of("2020-02-12"),
        &[d("2020-01-02")],
        &PricePolicy::back_adjusted(),
        &ResolveConfig::default(),
    )
    .expect_err("past i64 on its own basis");
    assert!(matches!(error, KernelError::FactorOutOfRange(_)));
}

/// Two statements whose cash amounts cannot be put on one scale inside
/// `i128` (a corrupt scale): the action has no factor (`OUT_OF_RANGE`), the
/// series is not an error.
#[test]
fn stated_terms_past_the_exact_range_are_a_status_not_an_error() {
    let bars = series(
        &[("2026-08-12", 200, 1_000), ("2026-08-13", 202, 1_000)],
        BarBasis::Raw,
    );
    let mut ksd = Row::new("ca:r-ksd", "kis_ksd", CorporateActionKind::Rights);
    ksd.instrument = KR_ID;
    ksd.ex = Some("2026-08-13");
    ksd.ratio = Some((6, 5));
    ksd.cash = Some((8_000, 0, "KRW"));
    let mut dart = Row::new("ca:r-dart", "dart_ds005", CorporateActionKind::Rights);
    dart.instrument = KR_ID;
    dart.ex = Some("2026-08-13");
    dart.ratio = Some((6, 5));
    dart.cash = Some((8_000, 40, "KRW"));
    let rows = [ksd.build(), dart.build()];
    let v = view(KR_ID, MarketId::Kr, &bars, &rows, &as_of("2026-08-14"));
    assert_eq!(v.actions.len(), 1);
    assert_eq!(v.actions[0].status.code(), "OUT_OF_RANGE");
    assert!(v.actions[0].status.breaks_basis());
    assert_eq!(v.actions[0].price_factor, None);
}

/// DD 2025-11-03 (fact-check 2026-10-10, OCC #57534): Massive typed the
/// Qnity distribution `SPLIT 239/100`; the fact-check is revision 1 of that
/// row, a `SPINOFF` with the retained value 3469/8319. Massive re-issuing the
/// same `SPLIT 239/100` under a new id is outside the `supersedes` chain: read
/// as before it would be a second action (another family) and stack ×100/239
/// on top of the spin-off. The fact-check holds it (step 2): one factor, the
/// re-issue listed on the action. A share distribution of another family in
/// the window is another event and stays. A re-issue in the fact-check's own
/// family with other terms is held too (CTVA: no conflict that would drop the
/// fact-checked factor).
#[test]
fn a_fact_check_holds_its_event_against_a_provider_reissue() {
    let mut split = Row::new(
        "massive_ca:split:P:e0:SPLIT",
        "massive_ca",
        CorporateActionKind::Split,
    );
    split.ex = Some("2025-11-03");
    split.ratio = Some((239, 100));
    let split = split.build();
    let mut spin = Row::new(
        "massive_ca:split:P:e0:SPINOFF",
        "fact_check",
        CorporateActionKind::Spinoff,
    );
    spin.ex = Some("2025-11-03");
    spin.ratio = Some((3469, 8319));
    let mut spin = spin.build();
    spin.action_row_id = "massive_ca:split:P:e0:SPINOFF:r1".to_string();
    spin.revision = 1;
    spin.supersedes = Some(split.action_row_id.clone());
    let mut reissue = Row::new(
        "massive_ca:split:P:e1:SPLIT",
        "massive_ca",
        CorporateActionKind::Split,
    );
    reissue.ex = Some("2025-11-03");
    reissue.ratio = Some((239, 100));
    let reissue = reissue.build();
    let mut bonus = Row::new(
        "massive_ca:split:B:e0",
        "massive_ca",
        CorporateActionKind::BonusIssue,
    );
    bonus.ex = Some("2025-11-14");
    bonus.ratio = Some((11, 10));
    let bonus = bonus.build();
    let mut other_terms = Row::new(
        "massive_ca:spinoff:Q:e0",
        "massive_ca",
        CorporateActionKind::Spinoff,
    );
    other_terms.ex = Some("2025-11-03");
    other_terms.ratio = Some((1, 2));
    let other_terms = other_terms.build();

    let resolve = |rows: &[RawAction]| {
        resolve_actions(
            rows,
            &as_of("2026-10-11"),
            &[],
            &|_, _| None,
            &ResolveConfig::default(),
        )
        .expect("resolve")
    };
    let factors =
        |actions: &[ResolvedAction]| -> Vec<(CorporateActionKind, Option<Ratio>, &'static str)> {
            actions
                .iter()
                .map(|a| (a.kind, a.price_factor, a.status.code()))
                .collect()
        };

    // The corrected row alone: the spin-off, nothing held.
    let alone = resolve(&[split.clone(), spin.clone()]);
    assert_eq!(
        factors(&alone),
        vec![(
            CorporateActionKind::Spinoff,
            Some(ratio(3469, 8319)),
            "SINGLE_SOURCE"
        )]
    );
    assert!(alone[0].held.is_empty());

    // The re-issue (and a re-issue in the spin-off's family with other terms):
    // held, listed; the bonus issue of another family stays its own action.
    let all = resolve(&[split, spin, reissue, bonus, other_terms]);
    assert_eq!(
        factors(&all),
        vec![
            (
                CorporateActionKind::Spinoff,
                Some(ratio(3469, 8319)),
                "SINGLE_SOURCE"
            ),
            (
                CorporateActionKind::BonusIssue,
                Some(ratio(10, 11)),
                "SINGLE_SOURCE"
            ),
        ]
    );
    assert_eq!(
        all[0].held,
        vec![
            ("massive_ca:spinoff:Q:e0:r0".to_string(), 0),
            ("massive_ca:split:P:e1:SPLIT:r0".to_string(), 0),
        ]
    );
    assert!(all[1].held.is_empty());
}

/// WIMI 2025 (`ca-resolve.2026-10-11.4`): a 2:1 split ex 04-03 and a 1:20 consolidation
/// ex 04-14 — two events eleven days apart, each stated by Massive and by Tiingo. Before,
/// the 20-day window made them one action conflicted on its ex-date and ratio (no factor,
/// a cut). One source stating two ex-dates with ratios that are not equivalent is two
/// events: two actions, each agreed by both sources. A source restating one event under
/// another ex-date with the same ratio (a re-issue under a new id) stays one action,
/// conflicted on the ex-date, as before.
#[test]
fn two_events_of_one_family_in_the_window_are_two_actions() {
    let row = |id: &'static str, source: &'static str, kind, ex: &'static str, ratio| {
        let mut r = Row::new(id, source, kind);
        r.ex = Some(ex);
        r.ratio = Some(ratio);
        r.build()
    };
    let rows = [
        row(
            "massive_ca:split:A:e0",
            "massive_ca",
            CorporateActionKind::Split,
            "2025-04-03",
            (2, 1),
        ),
        row(
            "tiingo_actions:split:WIMI:2025-04-03:e0",
            "tiingo_actions",
            CorporateActionKind::Split,
            "2025-04-03",
            (2, 1),
        ),
        row(
            "massive_ca:split:B:e0",
            "massive_ca",
            CorporateActionKind::ReverseSplit,
            "2025-04-14",
            (1, 20),
        ),
        row(
            "tiingo_actions:split:WIMI:2025-04-14:e0",
            "tiingo_actions",
            CorporateActionKind::ReverseSplit,
            "2025-04-14",
            (1, 20),
        ),
    ];
    let resolved = resolve_actions(
        &rows,
        &as_of("2026-10-11"),
        &[],
        &|_, _| None,
        &ResolveConfig::default(),
    )
    .expect("resolve");
    let got: Vec<_> = resolved
        .iter()
        .map(|a| (a.kind, a.ex_date, a.status.code(), a.sources.len()))
        .collect();
    assert_eq!(
        got,
        vec![
            (
                CorporateActionKind::Split,
                Some(d("2025-04-03")),
                "AGREED",
                2
            ),
            (
                CorporateActionKind::ReverseSplit,
                Some(d("2025-04-14")),
                "AGREED",
                2
            ),
        ]
    );

    // The same 2:1 re-issued by Massive under a new id five days later: one action.
    let reissue = [
        row(
            "massive_ca:split:A:e0",
            "massive_ca",
            CorporateActionKind::Split,
            "2025-04-03",
            (2, 1),
        ),
        row(
            "massive_ca:split:A2:e0",
            "massive_ca",
            CorporateActionKind::Split,
            "2025-04-08",
            (2, 1),
        ),
        row(
            "tiingo_actions:split:WIMI:2025-04-03:e0",
            "tiingo_actions",
            CorporateActionKind::Split,
            "2025-04-03",
            (2, 1),
        ),
    ];
    let resolved = resolve_actions(
        &reissue,
        &as_of("2026-10-11"),
        &[],
        &|_, _| None,
        &ResolveConfig::default(),
    )
    .expect("resolve");
    assert_eq!(resolved.len(), 1, "{resolved:?}");
}
