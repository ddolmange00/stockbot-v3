"""backtest labeling + net-of-cost aggregation (T3/AB-0001 substrate)."""
from __future__ import annotations

import pytest

from common.quant.backtest import (
    SignalPath,
    label_signal,
    run_backtest,
)
from common.quant.cost_model import KrCostModel
from common.quant.triple_barrier import Barriers, TouchLabel

ZERO_COST = KrCostModel(commission_rate_pct=0.0, tax_rate_pct=0.0, slippage_bps=0.0)


def _b(upper=5.0, lower=-3.0, max_bars=10):
    return Barriers(upper_pct=upper, lower_pct=lower, max_bars=max_bars)


def test_upper_touch_is_net_win_after_cost():
    p = SignalPath(100.0, highs=[106], lows=[104], closes=[105])
    ls = label_signal(p, _b())  # default KR cost ~0.31
    assert ls.outcome.label is TouchLabel.UPPER
    assert ls.net_return_pct == pytest.approx(5.0 - 0.31)
    assert ls.win is True
    assert ls.evaluable is True


def test_lower_touch_is_loss():
    p = SignalPath(100.0, highs=[101], lows=[96], closes=[97])
    ls = label_signal(p, _b())
    assert ls.outcome.label is TouchLabel.LOWER
    assert ls.net_return_pct == pytest.approx(-3.0 - 0.31)
    assert ls.win is False


def test_small_vertical_gross_gain_is_net_loss():
    # +0.2% gross vertical → net -0.11% after 0.31% cost → NOT a win (the anti-optimism point).
    p = SignalPath(100.0, highs=[101, 102], lows=[99, 99], closes=[100, 100.2])
    ls = label_signal(p, _b())
    assert ls.outcome.label is TouchLabel.VERTICAL
    assert ls.net_return_pct == pytest.approx(0.2 - 0.31)
    assert ls.win is False


def test_none_outcome_excluded_not_counted_as_loss():
    p = SignalPath(100.0, highs=[], lows=[], closes=[])
    ls = label_signal(p, _b())
    assert ls.evaluable is False
    assert ls.win is False
    assert ls.net_return_pct == 0.0


def test_zero_cost_preserves_gross():
    p = SignalPath(100.0, highs=[106], lows=[104], closes=[105])
    ls = label_signal(p, _b(), cost=ZERO_COST)
    assert ls.net_return_pct == pytest.approx(5.0)


def test_run_backtest_aggregates():
    signals = [
        SignalPath(100.0, highs=[106], lows=[104], closes=[105]),    # UPPER win
        SignalPath(100.0, highs=[101], lows=[96], closes=[97]),      # LOWER loss
        SignalPath(100.0, highs=[103], lows=[99], closes=[102]),     # VERTICAL +2% net win
        SignalPath(100.0, highs=[], lows=[], closes=[]),             # NONE (excluded)
    ]
    s = run_backtest(signals, _b(), cost=ZERO_COST)
    assert s.n == 4
    assert s.n_evaluable == 3
    assert s.wins == 2                       # UPPER + VERTICAL(+2%)
    assert s.win_rate == pytest.approx(2 / 3)
    assert s.total_net_return_pct == pytest.approx(5.0 - 3.0 + 2.0)
    assert s.avg_net_return_pct == pytest.approx((5.0 - 3.0 + 2.0) / 3)
    assert s.label_counts == {"upper": 1, "lower": 1, "vertical": 1, "none": 1}


def test_run_backtest_all_none_is_honest_empty():
    signals = [SignalPath(100.0, highs=[], lows=[], closes=[]) for _ in range(3)]
    s = run_backtest(signals, _b())
    assert s.n == 3
    assert s.n_evaluable == 0
    assert s.win_rate is None
    assert s.avg_net_return_pct is None
    assert s.total_net_return_pct == 0.0


def test_cost_makes_marginal_upper_still_win_but_smaller():
    # default cost 0.31 < 5% target, so UPPER stays a win; verify magnitude.
    s = run_backtest([SignalPath(100.0, highs=[106], lows=[104], closes=[105])], _b())
    assert s.wins == 1
    assert s.avg_net_return_pct == pytest.approx(5.0 - 0.31)


def test_to_dict_roundtrip_shape():
    s = run_backtest([SignalPath(100.0, highs=[106], lows=[104], closes=[105])], _b(), cost=ZERO_COST)
    d = s.to_dict()
    assert set(d) == {
        "n", "n_evaluable", "wins", "win_rate",
        "avg_net_return_pct", "total_net_return_pct", "label_counts",
    }
    assert d["label_counts"]["upper"] == 1


# ── MFE/MAE excursions attached to the label (trade_attribution wiring) ──────────────


def test_label_signal_attaches_excursions_over_held_bars():
    # VERTICAL outcome: neither barrier (+5/-3) is touched over 2 bars, so BOTH bars are held. MFE
    # = best high 104 (+4%), MAE = worst low 98 (-2%) — both within the actual holding window.
    p = SignalPath(100.0, highs=[104, 103], lows=[99, 98], closes=[103, 99])
    ls = label_signal(p, _b(), cost=ZERO_COST)
    assert ls.outcome.label is TouchLabel.VERTICAL
    assert ls.excursions is not None
    assert ls.excursions.mfe_pct == pytest.approx(4.0)    # best high 104
    assert ls.excursions.mae_pct == pytest.approx(-2.0)   # worst low 98 (bar 1, held)


def test_label_signal_excursions_only_held_bars_not_after_exit():
    # bar 0 UPPER exit (high 106 >= 105). A later bar dips to 90 but the trade ALREADY EXITED at
    # bar 0, so the MAE must NOT include bar 1's low (no held-after-exit fabrication). On bar 0 the
    # low (104) is above entry → MAE = 0 (entry is the adverse ceiling), NOT bar 1's -10%.
    p = SignalPath(100.0, highs=[106, 101], lows=[104, 90], closes=[105, 92])
    ls = label_signal(p, _b(), cost=ZERO_COST)
    assert ls.outcome.label is TouchLabel.UPPER
    assert ls.outcome.touch_index == 0
    assert ls.excursions.mfe_pct == pytest.approx(6.0)
    assert ls.excursions.mae_pct == pytest.approx(0.0)    # bar 0 low 104 > entry → 0, NOT bar 1's 90


def test_label_signal_excursions_r_normalized_with_stop():
    p = SignalPath(100.0, highs=[110], lows=[97], closes=[108])
    ls = label_signal(p, _b(), cost=ZERO_COST, stop_price=97.0)  # risk |100-97|=3
    assert ls.excursions.mfe_r == pytest.approx((110 - 100) / 3)
    assert ls.excursions.mae_r == pytest.approx((97 - 100) / 3)


def test_label_signal_empty_path_excursions_none():
    p = SignalPath(100.0, highs=[], lows=[], closes=[])
    ls = label_signal(p, _b(), cost=ZERO_COST)
    assert ls.evaluable is False
    assert ls.excursions is None


# ── size-aware round-trip cost helper (slippage wiring) ──────────────────────────────


def test_size_aware_round_trip_uses_commission_tax_plus_size_slippage():
    from common.quant.backtest import size_aware_round_trip_pct
    from common.quant.slippage import size_aware_slippage_bps

    cost = KrCostModel()  # commission 0.015% both sides, tax 0.18% sell
    rt = size_aware_round_trip_pct(
        cost, notional=1e10, adv=1e11, sigma_daily_bps=200.0, spread_bps=10.0,
    )
    leg_bps = size_aware_slippage_bps(
        notional=1e10, adv=1e11, sigma_daily_bps=200.0, spread_bps=10.0
    )
    expected = cost.commission_rate_pct * 2.0 + cost.tax_rate_pct + 2 * (leg_bps / 100.0)
    assert rt == pytest.approx(expected)


def test_size_aware_round_trip_grows_with_order_size():
    from common.quant.backtest import size_aware_round_trip_pct

    cost = KrCostModel()
    small = size_aware_round_trip_pct(
        cost, notional=1e8, adv=1e11, sigma_daily_bps=200.0, spread_bps=10.0
    )
    big = size_aware_round_trip_pct(
        cost, notional=1e10, adv=1e11, sigma_daily_bps=200.0, spread_bps=10.0
    )
    assert big > small


def test_size_aware_round_trip_limit_legs_take_no_slippage():
    from common.quant.backtest import size_aware_round_trip_pct

    cost = KrCostModel()
    rt = size_aware_round_trip_pct(
        cost, notional=1e10, adv=1e11, sigma_daily_bps=200.0, spread_bps=10.0,
        market_entry=False, market_exit=False,
    )
    # no MARKET leg → only commission (both sides) + tax, no slippage at all.
    assert rt == pytest.approx(cost.commission_rate_pct * 2.0 + cost.tax_rate_pct)


def test_size_aware_round_trip_does_not_mutate_cost_model():
    from common.quant.backtest import size_aware_round_trip_pct

    cost = KrCostModel()
    flat_before = cost.round_trip_pct()
    size_aware_round_trip_pct(
        cost, notional=1e10, adv=1e11, sigma_daily_bps=200.0, spread_bps=10.0
    )
    assert cost.round_trip_pct() == flat_before  # flat model behavior unchanged
