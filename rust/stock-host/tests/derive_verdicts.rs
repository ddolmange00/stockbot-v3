//! The runner's price basis (`composition::derive_basis::PriceBasisBook`) and the
//! fact-checked break verdicts (owner decision 2026-10-10, `stock_data::adjust::view`
//! "Remaining breaks"): a US lane a verdict reaches is read on its view — continuous
//! across a break the check found real, cut after a bar it found wrong — the book's
//! stamp moves when a verdict becomes knowable (the daily facts re-derive), and a US
//! lane neither a row nor a verdict reaches stays the stored lane (no view, no cut —
//! `tests/fixtures/derive/unreached_lanes.json`).

use std::collections::HashMap;

use stock_analysis::price_basis::{BasisLineage, Ledger};
use stock_data::adjust::{BreakVerdict, BreakVerdictKind};
use stock_data::bar::Bar;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_host::composition::derive_basis::PriceBasisBook;

const DAY_NS: i64 = 86_400_000_000_000;
const HOUR_NS: i64 = 3_600_000_000_000;
/// 2026-05-25 (a Monday) as days since 1970-01-01.
const START: i64 = 20_598;

/// Ten US weekdays labelled 14:30 UTC; the sixth closes at 0.45× the fifth.
fn lane() -> Vec<Bar> {
    let mut out = Vec::new();
    let mut day = START;
    for i in 0..10 {
        while (day + 3).rem_euclid(7) >= 5 {
            day += 1;
        }
        let close = if i >= 5 { 4_500 } else { 10_000 } + i64::from(i) * 10;
        let p = |raw| Price::new(raw, 2).expect("price");
        out.push(
            Bar::new(
                day * DAY_NS + 14 * HOUR_NS + HOUR_NS / 2,
                p(close),
                p(close + 50),
                p(close - 50),
                p(close),
                1_000,
            )
            .expect("bar"),
        );
        day += 1;
    }
    out
}

fn book(kind: Option<BreakVerdictKind>, bars: &[Bar], checked: i64) -> PriceBasisBook {
    let id = "US-000000123";
    let verdicts: Vec<BreakVerdict> = kind
        .map(|kind| BreakVerdict {
            verdict_id: format!("US:{id}:r0"),
            instrument_id: id.to_string(),
            ticker: "ABVX".to_string(),
            session_date: i32::try_from(bars[5].ts_ns() / DAY_NS).expect("date"),
            kind,
            available_at_ns: checked,
            ingested_at_ns: checked,
            revision: 0,
        })
        .into_iter()
        .collect();
    let ledger = Ledger::from_parts(
        Vec::new(),
        vec![("ABVX".to_string(), id.to_string(), 0, None)],
    )
    .with_verdicts(verdicts);
    PriceBasisBook::from_parts(MarketId::Us, ledger, BasisLineage::of([]), HashMap::new())
}

#[test]
fn a_verdict_decides_whether_a_us_break_cuts_the_runner_lane() {
    let bars = lane();
    let last = bars.last().expect("bars").ts_ns();
    let checked = last + DAY_NS;

    // No verdict: no row or verdict reaches the lane — the stored lane, read as before.
    let none = book(None, &bars, checked);
    assert!(!none.reaches(MarketId::Us, "ABVX", last));

    // REAL_MOVE: reached, continuous once knowable (one segment, nothing cut).
    let real = book(Some(BreakVerdictKind::RealMove), &bars, checked);
    assert!(real.reaches(MarketId::Us, "ABVX", last));
    let after = real.series(MarketId::Us, "ABVX", &bars, None, checked);
    assert_eq!(after.after_last_cut, 0);
    assert_eq!(after.segments.len(), 1);
    assert_eq!(after.bars, bars, "a verdict moves no price");
    // Before the check the break is pending — still continuous: no rule-based cut.
    let before = real.series(MarketId::Us, "ABVX", &bars, None, checked - 1);
    assert_eq!(before.after_last_cut, 0);
    assert_eq!(before.segments.len(), 1);
    // The stamp moves when the verdict becomes knowable (the daily key re-derives).
    assert_ne!(
        real.stamp(MarketId::Us, checked - 1),
        real.stamp(MarketId::Us, checked)
    );

    // DATA_ERROR: the facts read only the bars after the wrong one.
    let error = book(Some(BreakVerdictKind::DataError), &bars, checked);
    let cut = error.series(MarketId::Us, "ABVX", &bars, None, checked);
    assert_eq!(cut.after_last_cut, 5);
    assert_eq!(cut.segments.len(), 2);
    assert_eq!(cut.last_segment(), &bars[5..]);
    let pending = error.series(MarketId::Us, "ABVX", &bars, None, checked - 1);
    assert_eq!(
        pending.after_last_cut, 0,
        "not knowable yet: pending, not cut"
    );
}
