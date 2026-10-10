//! Golden: a yfinance-migrated stretch is total-return adjusted (Yahoo `auto_adjust`:
//! splits **and** cash dividends), the price policy is capital-adjusted only
//! (owner decision 2026-10-11, `docs/research/2026-10-11-yfinance-seam-audit.md` F1).
//!
//! The lane is built from one known raw series (weekdays 2026-03-02 .. 05-01, US):
//! two USD 1.00 dividends (ex 2026-03-09 inside the yfinance stretch, ex 2026-04-15
//! after the seam) and a 2:1 split (ex 2026-04-22). The bars before 2026-03-16 are
//! what yfinance served on 2026-08-24 — the raw closes times the split factor and
//! Yahoo's dividend factors `1 − D / raw close before ex`, rounded to 1/10,000 like
//! the migration (`scripts/ops/migrate_us_ledgers.py`); from 2026-03-16 the raw prints
//! (`kis_overseas_dailyprice`).
//!
//! `fixtures/adjust_total_return_lane.json` is the view's bars, multipliers, cuts and
//! flags. Re-write it only on purpose:
//! `STOCK_DATA_UPDATE_GOLDEN=1 cargo test -p stock-data --test golden_adjust_total_return`.

use std::path::PathBuf;

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};
use stock_data::adjust::{
    AdjustedSeries, AsOf, Cash, Knowable, PricePolicy, Ratio, RawAction, ReplayMode, ResolveConfig,
    SeriesBar, adjust_series, assign_basis_received,
};
use stock_data::bar::Bar;
use stock_domain::canonical::{CorporateActionKind, date32_from_iso};
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;

const DAY_NS: i64 = 86_400_000_000_000;
const ID: &str = "US-000000777";
const YF: &str = "yfinance_adjusted_history";
const KIS: &str = "kis_overseas_dailyprice";
const SEAM: &str = "2026-03-16";
const DIV1: &str = "2026-03-09";
const DIV2: &str = "2026-04-15";
const SPLIT: &str = "2026-04-22";
const RECEIPT: &str = "2026-08-24";

fn d(iso: &str) -> i32 {
    date32_from_iso(iso).expect("iso date")
}

fn day(iso: &str) -> NaiveDate {
    NaiveDate::parse_from_str(iso, "%Y-%m-%d").expect("date")
}

/// The raw closes (USD) of the weekdays 2026-03-02 ..= 2026-05-01: a slow drift up, each
/// dividend taken off the price on its ex-date, halved from the split.
fn raw_series() -> Vec<(NaiveDate, f64)> {
    let mut out = Vec::new();
    let mut date = day("2026-03-02");
    let mut i = 0.0;
    while date <= day("2026-05-01") {
        if date.weekday().num_days_from_monday() < 5 {
            let mut close = 50.0 + 0.1 * i + if i as i64 % 3 == 0 { 0.35 } else { 0.0 };
            if date >= day(DIV1) {
                close -= 1.0;
            }
            if date >= day(DIV2) {
                close -= 1.0;
            }
            if date >= day(SPLIT) {
                close /= 2.0;
            }
            out.push((date, close));
            i += 1.0;
        }
        date = date.succ_opt().expect("next day");
    }
    out
}

/// What yfinance served for `date` on the receipt day: the raw close times every later
/// split and Yahoo's factor of every later dividend (through the receipt).
fn yahoo_adjusted(raw: &[(NaiveDate, f64)], date: NaiveDate) -> f64 {
    let close_before = |ex: NaiveDate| {
        raw.iter()
            .rev()
            .find(|(day, _)| *day < ex)
            .map(|(_, close)| *close)
            .expect("a close before the ex-date")
    };
    let own = raw.iter().find(|(day, _)| *day == date).expect("bar").1;
    let mut factor = 1.0;
    for ex in [DIV1, DIV2] {
        if date < day(ex) {
            factor *= 1.0 - 1.0 / close_before(day(ex));
        }
    }
    if date < day(SPLIT) {
        factor *= 0.5;
    }
    own * factor
}

fn ticks(usd: f64) -> i64 {
    (usd * 10_000.0).round() as i64
}

fn lane() -> Vec<SeriesBar> {
    let raw = raw_series();
    let dates: Vec<i32> = raw.iter().map(|(date, _)| d(&date.to_string())).collect();
    let sources: Vec<&str> = raw
        .iter()
        .map(|(date, _)| if *date < day(SEAM) { YF } else { KIS })
        .collect();
    let received: Vec<i32> = raw
        .iter()
        .map(|(date, _)| {
            if *date < day(SEAM) {
                d(RECEIPT)
            } else {
                d(&date.to_string())
            }
        })
        .collect();
    let basis = assign_basis_received(&dates, &sources, &received, &|source| Some(source == YF));
    raw.iter()
        .zip(basis)
        .map(|((date, close), basis)| {
            let stored = if *date < day(SEAM) {
                yahoo_adjusted(&raw, *date)
            } else {
                *close
            };
            let p = |usd: f64| Price::new(ticks(usd), 4).expect("price");
            SeriesBar {
                date: d(&date.to_string()),
                bar: Bar::new(
                    i64::from(d(&date.to_string())) * DAY_NS,
                    p(stored),
                    p(stored * 1.01),
                    p(stored * 0.99),
                    p(stored),
                    1_000_000,
                )
                .expect("bar"),
                basis,
            }
        })
        .collect()
}

fn row(kind: CorporateActionKind, ex: &str) -> RawAction {
    let dividend = kind == CorporateActionKind::Dividend;
    RawAction {
        action_row_id: format!("massive_ca:{}:{ex}:r0", kind.code()),
        action_id: format!("massive_ca:{}:{ex}", kind.code()),
        instrument_id: ID.to_string(),
        kind,
        ex_date: Some(d(ex)),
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

fn ledger() -> Vec<RawAction> {
    vec![
        row(CorporateActionKind::Dividend, DIV1),
        row(CorporateActionKind::Dividend, DIV2),
        row(CorporateActionKind::Split, SPLIT),
    ]
}

fn view() -> AdjustedSeries {
    let bars = lane();
    let sessions: Vec<i32> = bars.iter().map(|bar| bar.date).collect();
    let at_ns = i64::from(d("2026-10-11")) * DAY_NS;
    adjust_series(
        ID,
        MarketId::Us,
        &bars,
        &ledger(),
        &[],
        &AsOf {
            at_ns,
            market_date: d("2026-10-11"),
            mode: ReplayMode::IdealPit,
        },
        &sessions,
        &PricePolicy::back_adjusted(),
        &ResolveConfig::default(),
    )
    .expect("view")
}

/// The view's bars, multipliers, cuts and flags (the factor revision moves with the rule).
fn summary(series: &AdjustedSeries) -> Value {
    json!({
        "scale": series.scale,
        "bars": series.bars.iter().map(|bar| json!({
            "date": bar.date,
            "close": bar.bar.close().raw(),
            "multiplier": format!("{}/{}", bar.multiplier.num(), bar.multiplier.den()),
        })).collect::<Vec<_>>(),
        "cuts": serde_json::to_value(&series.cuts).expect("cuts"),
        "flags": serde_json::to_value(&series.flags).expect("flags"),
    })
}

fn golden(name: &str, actual: &Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(format!("{name}.json"));
    let text = format!("{}\n", serde_json::to_string_pretty(actual).expect("json"));
    if std::env::var_os("STOCK_DATA_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &text).expect("write golden");
        return;
    }
    let held = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("golden {} missing", path.display()));
    assert_eq!(held.replace("\r\n", "\n"), text, "golden {name} differs");
}

#[test]
fn a_yfinance_stretch_on_the_capital_adjusted_basis() {
    golden("adjust_total_return_lane", &summary(&view()));
}

/// What the golden must say, in words: every bar of the view is the raw series on the
/// split-adjusted basis (×½ before 2026-04-22) to the migration's rounding — the yfinance
/// stretch has its dividend factors undone, the seam is the raw move (50.00 / 50.25), and no
/// dividend is left in the bars.
#[test]
fn the_view_is_the_raw_series_on_the_capital_adjusted_basis() {
    let series = view();
    assert!(
        series.dividends_not_undone.is_empty(),
        "{:?}",
        series.dividends_not_undone
    );
    let raw = raw_series();
    let scale = 10f64.powi(i32::from(series.scale));
    for ((date, close), bar) in raw.iter().zip(&series.bars) {
        let expected = if *date < day(SPLIT) {
            close / 2.0
        } else {
            *close
        };
        let got = bar.bar.close().raw() as f64 / scale;
        assert!(
            (got / expected - 1.0).abs() < 1e-5,
            "{date}: view {got} vs raw on the view's basis {expected}"
        );
    }
    let seam = raw
        .iter()
        .position(|(date, _)| *date == day(SEAM))
        .expect("seam");
    let ratio =
        series.bars[seam].bar.close().raw() as f64 / series.bars[seam - 1].bar.close().raw() as f64;
    assert!((ratio - 50.0 / 50.25).abs() < 1e-5, "seam {ratio}");
}

/// A total-return bar adjusted only through its own date (a stretch received on its last
/// day) and a dividend on the last day a bar carries: no dividend between, nothing undone,
/// no failure (the real US lake had both — the first draft panicked on an empty range).
#[test]
fn a_bar_adjusted_through_its_own_date_carries_no_dividend() {
    let mut bars = lane();
    let last_yf = bars
        .iter()
        .rposition(|bar| bar.date < d(SEAM))
        .expect("a yfinance bar");
    for bar in &mut bars[..=last_yf] {
        bar.basis = stock_data::adjust::BarBasis::AdjustedTotalReturnThrough(bar.date);
    }
    let sessions: Vec<i32> = bars.iter().map(|bar| bar.date).collect();
    let at_ns = i64::from(d("2026-10-11")) * DAY_NS;
    let series = adjust_series(
        ID,
        MarketId::Us,
        &bars,
        &ledger(),
        &[],
        &AsOf {
            at_ns,
            market_date: d("2026-10-11"),
            mode: ReplayMode::IdealPit,
        },
        &sessions,
        &PricePolicy::back_adjusted(),
        &ResolveConfig::default(),
    )
    .expect("view");
    assert_eq!(series.bars.len(), bars.len());
}
