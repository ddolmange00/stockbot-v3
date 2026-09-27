//! `stock_execution::performance` — closed-lot aggregates and the drawdown of
//! a sealed equity curve, against figures worked out by hand.

use stock_domain::numeric::Money;
use stock_execution::performance::{Amount, ClosedLot, REVIEW_MIN_CLOSED, aggregate, max_drawdown};

fn won(raw: i64) -> Money {
    Money::new(raw, 0).unwrap()
}

fn lot(pnl: i64, risk: Option<i64>) -> ClosedLot {
    ClosedLot {
        realized_pnl: won(pnl),
        initial_risk_1r: risk.map(won),
    }
}

/// No closed lot is no aggregate — not a zero win rate, not a zero drawdown.
#[test]
fn an_empty_sample_has_no_aggregate() {
    assert_eq!(aggregate(&[]).unwrap(), None);
    assert_eq!(max_drawdown(&[]).unwrap(), None);
}

/// Four lots, by hand:
///
/// | pnl | 1R | R (bp) |
/// |---|---|---|
/// | +30 000 | 10 000 | +30 000 |
/// | −10 000 | 10 000 | −10 000 |
/// | −5 001 | 10 000 | −5 001 (floored: −5 001 exactly) |
/// | 0 | — | excluded |
///
/// wins 1 · losses 2 · breakeven 1 → win rate 2 500 bp; gross profit 30 000,
/// gross loss 15 001 → PF = floor(300 000 000 / 15 001) = 19 998 bp; R n = 3,
/// mean = floor(14 999 / 3) = 4 999, median −5 001.
#[test]
fn four_lots_aggregate_as_worked_by_hand() {
    let result = aggregate(&[
        lot(30_000, Some(10_000)),
        lot(-10_000, Some(10_000)),
        lot(-5_001, Some(10_000)),
        lot(0, None),
    ])
    .unwrap()
    .expect("four lots");
    assert_eq!(
        (result.closed, result.wins, result.losses, result.breakeven),
        (4, 1, 2, 1)
    );
    assert_eq!(result.win_rate_bp, 2_500);
    assert_eq!(
        result.gross_profit,
        Amount {
            raw: 30_000,
            scale: 0
        }
    );
    assert_eq!(
        result.gross_loss,
        Amount {
            raw: 15_001,
            scale: 0
        }
    );
    assert_eq!(
        result.net,
        Amount {
            raw: 14_999,
            scale: 0
        }
    );
    assert_eq!(result.profit_factor_bp, Some(19_998));
    let r = result.r.expect("three lots carry 1R");
    assert_eq!((r.n, r.excluded), (3, 1));
    assert_eq!(
        (r.mean_bp, r.median_bp, r.min_bp, r.max_bp),
        (4_999, -5_001, -10_000, 30_000)
    );
    assert_eq!(result.evidence_label, "HOLD");
}

/// A ratio floors toward the larger loss: −1 won on a 3-won 1R is −3 334 bp,
/// not −3 333, and a mean of −1 and −2 bp is −2.
#[test]
fn fractional_ratios_round_to_the_worse_side() {
    let result = aggregate(&[lot(-1, Some(3))]).unwrap().unwrap();
    assert_eq!(result.r.unwrap().mean_bp, -3_334);
    // Profit factor is undefined without a loss, never infinite.
    let winners = aggregate(&[lot(5, Some(10)), lot(7, Some(10))])
        .unwrap()
        .unwrap();
    assert_eq!(winners.profit_factor_bp, None);
    assert_eq!(winners.win_rate_bp, 10_000);
    // Even sample: the median is the floored mean of the middle two.
    assert_eq!(winners.r.unwrap().median_bp, 6_000);
}

/// Mixed scales are summed at the widest one, exactly.
#[test]
fn scales_are_widened_before_summing() {
    let result = aggregate(&[
        ClosedLot {
            realized_pnl: Money::new(1_050, 2).unwrap(),
            initial_risk_1r: Some(Money::new(5, 0).unwrap()),
        },
        ClosedLot {
            realized_pnl: Money::new(-3, 0).unwrap(),
            initial_risk_1r: None,
        },
    ])
    .unwrap()
    .unwrap();
    assert_eq!(result.net, Amount { raw: 750, scale: 2 });
    assert_eq!(result.r.unwrap().mean_bp, 21_000);
    assert_eq!(result.r.unwrap().excluded, 1);
}

/// A lot without a positive 1R (an ACCUMULATE lot, or a zero budget) gives the
/// block no denominator: with no such lot at all there is no R block.
#[test]
fn no_r_block_without_a_positive_1r() {
    let result = aggregate(&[lot(100, None), lot(-50, Some(0))])
        .unwrap()
        .unwrap();
    assert_eq!(result.r, None);
    assert_eq!(result.profit_factor_bp, Some(20_000));
}

/// `STRATEGY.md` §11: HOLD below 30 closed lots, REVIEW from 30 on.
#[test]
fn the_evidence_label_turns_at_thirty() {
    let under: Vec<ClosedLot> = (0..REVIEW_MIN_CLOSED - 1)
        .map(|_| lot(1, Some(1)))
        .collect();
    assert_eq!(aggregate(&under).unwrap().unwrap().evidence_label, "HOLD");
    let at: Vec<ClosedLot> = (0..REVIEW_MIN_CLOSED).map(|_| lot(1, Some(1))).collect();
    assert_eq!(aggregate(&at).unwrap().unwrap().evidence_label, "REVIEW");
}

/// 100 → 120 → 90 → 130 → 104: the largest fall is 120 → 90 = 30 until 130 →
/// 104 = 26 does not beat it; 30 of a 120 peak is 2 500 bp.
#[test]
fn the_drawdown_is_the_largest_fall_from_a_running_peak() {
    let curve: Vec<Money> = [100, 120, 90, 130, 104].into_iter().map(won).collect();
    let drawdown = max_drawdown(&curve).unwrap().unwrap();
    assert_eq!(drawdown.points, 5);
    assert_eq!(drawdown.max_drawdown, Amount { raw: 30, scale: 0 });
    assert_eq!(drawdown.max_drawdown_bp, Some(2_500));
    assert_eq!((drawdown.peak_index, drawdown.trough_index), (1, 2));
    // A fractional basis point rounds to the larger fall: 1 of 3 = 3 334 bp.
    let third = max_drawdown(&[won(3), won(2)]).unwrap().unwrap();
    assert_eq!(third.max_drawdown_bp, Some(3_334));
    // A curve that never fell has a zero drawdown, which is a fact.
    let rising = max_drawdown(&[won(1), won(2)]).unwrap().unwrap();
    assert_eq!(rising.max_drawdown, Amount { raw: 0, scale: 0 });
    assert_eq!(rising.max_drawdown_bp, Some(0));
}
