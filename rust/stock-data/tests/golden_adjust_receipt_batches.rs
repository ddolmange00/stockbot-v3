//! Golden (F2 B, `price-policy.2026-10-11.8`): a migrated bar is adjusted through the day
//! its own row was received. One yfinance lane in two receipt batches — the older
//! stretch received 2026-09-05, the recent one 2026-08-24 — and an action ex 2026-08-31
//! between the two receipts: it is in the older batch's prices (the provider applied it
//! before 09-05), never in the recent batch's (fetched before it). The raw prints around
//! the ex-date are KIS's.

use stock_data::adjust::{
    AdjustedSeries, AsOf, BarBasis, Cash, Knowable, PricePolicy, Ratio, RawAction, ReplayMode,
    ResolveConfig, SeriesBar, adjust_series, assign_basis_received,
};
use stock_data::bar::Bar;
use stock_domain::canonical::{CorporateActionKind, date32_from_iso};
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;

const DAY_NS: i64 = 86_400_000_000_000;
const ID: &str = "US-000000778";
const YF: &str = "yfinance_adjusted_history";
const KIS: &str = "kis_overseas_dailyprice";
const EX: &str = "2026-08-31";

fn d(iso: &str) -> i32 {
    date32_from_iso(iso).expect("iso date")
}

/// The lane: `(date, source, received, stored close in USD)`.
fn lane(older: f64, after_ex: f64) -> Vec<SeriesBar> {
    let rows = [
        ("2026-03-02", YF, "2026-09-05", older),
        ("2026-03-03", YF, "2026-09-05", older),
        ("2026-03-04", YF, "2026-08-24", 50.0),
        ("2026-03-05", YF, "2026-08-24", 50.0),
        ("2026-08-27", KIS, "2026-08-27", 50.0),
        ("2026-08-28", KIS, "2026-08-28", 50.0),
        ("2026-08-31", KIS, "2026-08-31", after_ex),
        ("2026-09-01", KIS, "2026-09-01", after_ex),
    ];
    let dates: Vec<i32> = rows.iter().map(|row| d(row.0)).collect();
    let sources: Vec<&str> = rows.iter().map(|row| row.1).collect();
    let received: Vec<i32> = rows.iter().map(|row| d(row.2)).collect();
    let basis = assign_basis_received(&dates, &sources, &received, &|source| Some(source == YF));
    rows.iter()
        .zip(basis)
        .map(|(row, basis)| {
            let p = Price::new((row.3 * 10_000.0_f64).round() as i64, 4).expect("price");
            SeriesBar {
                date: d(row.0),
                bar: Bar::new(i64::from(d(row.0)) * DAY_NS, p, p, p, p, 1_000_000).expect("bar"),
                basis,
            }
        })
        .collect()
}

fn action(kind: CorporateActionKind) -> RawAction {
    let dividend = kind == CorporateActionKind::Dividend;
    RawAction {
        action_row_id: format!("massive_ca:{}:{EX}:r0", kind.code()),
        action_id: format!("massive_ca:{}:{EX}", kind.code()),
        instrument_id: ID.to_string(),
        kind,
        ex_date: Some(d(EX)),
        record_date: None,
        ratio: (!dividend).then(|| Ratio::new(2, 1).expect("ratio")),
        cash: dividend.then(|| Cash {
            raw: 100,
            scale: 2,
            currency: "USD".to_string(),
        }),
        knowable: Knowable::At(0),
        ingested_at_ns: 0,
        source_id: "massive_ca".to_string(),
        source_revision: "massive_ca:rev".to_string(),
        revision: 0,
        supersedes: None,
        quality: Quality::Healthy,
    }
}

fn view(bars: &[SeriesBar], ledger: &[RawAction]) -> AdjustedSeries {
    let sessions: Vec<i32> = bars.iter().map(|bar| bar.date).collect();
    adjust_series(
        ID,
        MarketId::Us,
        bars,
        ledger,
        &[],
        &AsOf {
            at_ns: i64::from(d("2026-10-11")) * DAY_NS,
            market_date: d("2026-10-11"),
            mode: ReplayMode::IdealPit,
        },
        &sessions,
        &PricePolicy::back_adjusted(),
        &ResolveConfig::default(),
    )
    .expect("view")
}

/// A view close at the lane's scale 4 (the view carries prices at a finer scale; exact or refused).
fn close4(bar: &stock_data::adjust::AdjustedBar) -> i64 {
    bar.bar
        .close()
        .normalize_to(4)
        .expect("exact at scale 4")
        .raw()
}

fn multipliers(series: &AdjustedSeries) -> Vec<(i128, i128)> {
    series
        .bars
        .iter()
        .map(|bar| (bar.multiplier.num(), bar.multiplier.den()))
        .collect()
}

/// Each yfinance bar is adjusted through its own batch's receipt.
#[test]
fn each_migrated_bar_is_adjusted_through_its_own_receipt() {
    let bars = lane(25.0, 25.0);
    let basis: Vec<BarBasis> = bars.iter().map(|bar| bar.basis).collect();
    assert_eq!(
        &basis[..4],
        &[
            BarBasis::AdjustedTotalReturnThrough(d("2026-09-05")),
            BarBasis::AdjustedTotalReturnThrough(d("2026-09-05")),
            BarBasis::AdjustedTotalReturnThrough(d("2026-08-24")),
            BarBasis::AdjustedTotalReturnThrough(d("2026-08-24")),
        ]
    );
    assert!(basis[4..].iter().all(|b| *b == BarBasis::Raw));
}

/// A 2:1 split ex between the receipts: the older batch already holds it (25.00 =
/// 50.00 × ½, multiplier one), the recent batch does not (50.00 × ½), and neither do
/// the raw prints before the ex-date — one series of 25.00.
#[test]
fn a_split_between_two_receipts_is_in_the_later_batch_only() {
    let series = view(&lane(25.0, 25.0), &[action(CorporateActionKind::Split)]);
    assert_eq!(
        multipliers(&series),
        vec![
            (1, 1),
            (1, 1),
            (1, 2),
            (1, 2),
            (1, 2),
            (1, 2),
            (1, 1),
            (1, 1)
        ]
    );
    assert!(series.bars.iter().all(|bar| close4(bar) == 250_000));
}

/// A USD 1.00 dividend ex between the receipts (the close before it 50.00): the older
/// batch has Yahoo's factor 49/50 in it (49.00), undone (× 50/49); the recent batch never
/// had it — left as fetched (multiplier one), not raised by an undo of what it never held.
#[test]
fn a_dividend_between_two_receipts_is_undone_from_the_later_batch_only() {
    let series = view(&lane(49.0, 49.0), &[action(CorporateActionKind::Dividend)]);
    let held = multipliers(&series);
    assert_eq!(&held[..2], &[(50, 49), (50, 49)], "{held:?}");
    assert_eq!(&held[2..], &[(1, 1); 6], "{held:?}");
    assert!(
        series.bars[..6].iter().all(|bar| close4(bar) == 500_000),
        "{:?}",
        series.bars
    );
}
