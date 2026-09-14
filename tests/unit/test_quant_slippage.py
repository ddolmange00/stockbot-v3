"""slippage — depth/size-aware market impact (Bouchaud sqrt + Almgren-Chriss, pure)."""
from __future__ import annotations

import math
from itertools import pairwise

import pytest

from stockbot.shared.quant.slippage import (
    DEFAULT_SIZE_AWARE_SLIPPAGE,
    SizeAwareSlippageModel,
    size_aware_slippage_bps,
    square_root_impact_bps,
)

# ──────────────────────────────────────────────────────── square_root_impact_bps


def test_sqrt_impact_known_value():
    # Y=0.5, sigma=200bps, notional/ADV = 1e10/1e11 = 0.1 → 0.5*200*sqrt(0.1) = 100*0.316227..
    val = square_root_impact_bps(1e10, 1e11, 200.0, coefficient=0.5)
    assert val == pytest.approx(0.5 * 200.0 * math.sqrt(0.1))
    assert val == pytest.approx(31.6227766, abs=1e-5)


def test_sqrt_impact_zero_notional_is_zero():
    assert square_root_impact_bps(0.0, 1e11, 200.0) == 0.0


def test_sqrt_impact_concave_in_participation():
    # 4x the size → 2x the impact (sqrt law), NOT 4x.
    small = square_root_impact_bps(1e9, 1e11, 200.0)
    big = square_root_impact_bps(4e9, 1e11, 200.0)
    assert big == pytest.approx(2.0 * small)


def test_sqrt_impact_rejects_bad_input():
    with pytest.raises(ValueError):
        square_root_impact_bps(-1.0, 1e11, 200.0)        # negative notional
    with pytest.raises(ValueError):
        square_root_impact_bps(1e9, 0.0, 200.0)          # ADV not > 0 (no divide-by-zero)
    with pytest.raises(ValueError):
        square_root_impact_bps(1e9, -1e11, 200.0)
    with pytest.raises(ValueError):
        square_root_impact_bps(1e9, 1e11, -5.0)          # negative sigma
    with pytest.raises(ValueError):
        square_root_impact_bps(1e9, 1e11, 200.0, coefficient=-0.1)
    with pytest.raises(ValueError):
        square_root_impact_bps(math.nan, 1e11, 200.0)


# ──────────────────────────────────────────────────────── size_aware_slippage_bps


def test_size_aware_monotone_increasing_in_size():
    sizes = [1e7, 1e8, 1e9, 1e10, 5e10]
    bps = [
        size_aware_slippage_bps(
            notional=s, adv=1e11, sigma_daily_bps=200.0, spread_bps=10.0
        )
        for s in sizes
    ]
    # strictly increasing (only the Bouchaud term moves; it rises with notional).
    assert all(b2 > b1 for b1, b2 in pairwise(bps))


def test_size_aware_components_sum():
    # market order: half-spread(10/2=5) + taker(1.0) + sqrt-impact.
    impact = square_root_impact_bps(1e10, 1e11, 200.0, coefficient=0.5)
    total = size_aware_slippage_bps(
        notional=1e10, adv=1e11, sigma_daily_bps=200.0, spread_bps=10.0
    )
    assert total == pytest.approx(5.0 + 1.0 + impact)


def test_size_aware_limit_order_pays_only_half_spread():
    total = size_aware_slippage_bps(
        notional=1e10, adv=1e11, sigma_daily_bps=200.0, spread_bps=12.0,
        is_market_order=False,
    )
    assert total == pytest.approx(6.0)  # 12/2, no taker, no sqrt impact


def test_size_aware_zero_size_market_is_spread_plus_taker_floor():
    total = size_aware_slippage_bps(
        notional=0.0, adv=1e11, sigma_daily_bps=200.0, spread_bps=8.0
    )
    assert total == pytest.approx(4.0 + 1.0)  # half-spread + taker, sqrt impact = 0


def test_size_aware_custom_model_coefficients():
    model = SizeAwareSlippageModel(bouchaud_y=1.0, taker_impact_bps=2.0)
    impact = square_root_impact_bps(1e10, 1e11, 200.0, coefficient=1.0)
    total = size_aware_slippage_bps(
        notional=1e10, adv=1e11, sigma_daily_bps=200.0, spread_bps=10.0, model=model
    )
    assert total == pytest.approx(5.0 + 2.0 + impact)


def test_size_aware_rejects_bad_spread():
    with pytest.raises(ValueError):
        size_aware_slippage_bps(
            notional=1e10, adv=1e11, sigma_daily_bps=200.0, spread_bps=-1.0
        )


def test_model_validates_coefficients():
    with pytest.raises(ValueError):
        SizeAwareSlippageModel(bouchaud_y=-0.1)
    with pytest.raises(ValueError):
        SizeAwareSlippageModel(taker_impact_bps=math.inf)


def test_default_model_singleton_values():
    assert DEFAULT_SIZE_AWARE_SLIPPAGE.bouchaud_y == pytest.approx(0.5)
    assert DEFAULT_SIZE_AWARE_SLIPPAGE.taker_impact_bps == pytest.approx(1.0)
