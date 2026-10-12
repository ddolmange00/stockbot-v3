//! Goldens for `structure::tiers` (STR-32 §0-3 1, `STRUCTURE.TIERS`): one
//! tier's state, pivot run, slope, S1/R1 and last break on a hand-built daily
//! zigzag, and the alignment table.

use stock_data::bar::Bar;
use stock_data::structure::fvg::Bias;
use stock_data::structure::swings::PivotTimeframe;
use stock_data::structure::tiers::{Alignment, Tier, TierState, alignment, tier};
use stock_domain::numeric::{Fixed, Price};

fn px(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("price")
}

fn bar(ts: i64, close: i64) -> Bar {
    Bar::new(
        ts,
        px(close),
        px(close + 1),
        px(close - 1),
        px(close),
        1_000,
    )
    .expect("bar")
}

/// 100 → 130 → 112 → 145 → 121 → 160 in steps of 3: two higher highs (130,
/// 145) and two higher lows (112, 121) confirmed; the last leg is open.
fn rising_zigzag() -> Vec<Bar> {
    let mut closes = vec![100];
    for (target, step) in [(130, 3), (112, -3), (145, 3), (121, -3), (160, 3)] {
        let mut close = *closes.last().expect("a close");
        while (step > 0 && close < target) || (step < 0 && close > target) {
            close += step;
            closes.push(close);
        }
    }
    closes
        .into_iter()
        .enumerate()
        .map(|(i, close)| bar(i as i64 + 1, close))
        .collect()
}

#[test]
fn a_rising_zigzag_is_an_up_tier_with_its_run_slope_support_and_bull_break() {
    let bars = rising_zigzag();
    let got = tier(PivotTimeframe::D1, &bars).expect("tier");
    assert_eq!(got.state, Some(TierState::Up));
    assert_eq!((got.highs, got.lows), (2, 2));
    assert!(got.pivot_run >= 2, "{}", got.pivot_run);
    assert!(
        got.slope_ppm.is_some_and(|ppm| ppm > 0),
        "{:?}",
        got.slope_ppm
    );
    assert!(got.s1_atr.is_some_and(|d| d > 0.0), "{:?}", got.s1_atr);
    assert_eq!(got.r1_atr, None, "no zone above the open high");
    assert_eq!(
        got.last_break.map(|(_, direction)| direction),
        Some(Bias::Bull)
    );

    // Too short for two of each: no state, the counts say how short.
    let short = tier(PivotTimeframe::D1, &bars[..12]).expect("tier");
    assert_eq!(short.state, None);
    assert!(short.highs < 2 || short.lows < 2);
    assert_eq!(short.pivot_run, 0);
}

fn fixed(tf: PivotTimeframe, state: Option<TierState>) -> Tier {
    Tier {
        tf,
        state,
        highs: 2,
        lows: 2,
        pivot_run: 0,
        slope_ppm: None,
        s1_atr: None,
        r1_atr: None,
        last_break: None,
    }
}

#[test]
fn alignment_reads_the_long_tier_against_the_present_lower_ones() {
    use PivotTimeframe::{D1, H1, M15, W1};
    use TierState::{Down, Range, Up};
    let t = fixed;
    let cases = [
        // (w1, d1, h1, m15) → (alignment, basis)
        (
            (None, Some(Up), Some(Up), Some(Up)),
            Some((Alignment::AlignedUp, vec![D1, H1, M15])),
        ),
        (
            (None, Some(Up), Some(Down), Some(Up)),
            Some((Alignment::PullbackInUptrend, vec![D1, H1, M15])),
        ),
        (
            (None, Some(Up), Some(Up), None),
            Some((Alignment::AlignedUp, vec![D1, H1])),
        ),
        (
            (None, Some(Down), Some(Up), Some(Up)),
            Some((Alignment::CounterTrend, vec![D1, H1, M15])),
        ),
        (
            (None, Some(Range), Some(Up), None),
            Some((Alignment::Range, vec![D1, H1])),
        ),
        // D1 undecided: W1 stands in.
        (
            (Some(Up), None, Some(Range), None),
            Some((Alignment::PullbackInUptrend, vec![W1, H1])),
        ),
        ((None, None, Some(Up), Some(Up)), None),
    ];
    for ((w1, d1, h1, m15), want) in cases {
        let (w1, d1, h1, m15) = (
            w1.map(|s| t(W1, Some(s))),
            Some(t(D1, d1)),
            h1.map(|s| t(H1, Some(s))),
            m15.map(|s| t(M15, Some(s))),
        );
        assert_eq!(
            alignment(w1.as_ref(), d1.as_ref(), h1.as_ref(), m15.as_ref()),
            want,
            "{w1:?} {d1:?} {h1:?} {m15:?}"
        );
    }
    assert_eq!(Alignment::PullbackInUptrend.code(), "PULLBACK_IN_UPTREND");
}
