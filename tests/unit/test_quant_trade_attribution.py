"""trade_attribution — per-trade MFE/MAE excursions + attribution record (pure)."""
from __future__ import annotations

import math
from dataclasses import FrozenInstanceError

import pytest

from common.quant.trade_attribution import (
    Excursions,
    TradeAttribution,
    compute_mfe_mae,
)

# ──────────────────────────────────────────────────────────── compute_mfe_mae


def test_mfe_mae_known_path():
    # entry 100; highs peak at 110 (bar 1), lows trough at 95 (bar 1).
    ex = compute_mfe_mae(100.0, [105, 110, 108], [99, 95, 97])
    assert ex is not None
    assert ex.mfe_pct == pytest.approx(10.0)   # (110-100)/100
    assert ex.mae_pct == pytest.approx(-5.0)   # (95-100)/100
    assert ex.mfe_bar == 1
    assert ex.mae_bar == 1
    assert ex.mfe_r is None and ex.mae_r is None  # no stop supplied


def test_mfe_mae_r_normalized():
    # entry 100, stop 95 → initial risk |100-95| = 5. MFE 110 → +2.0R; MAE 95 → -1.0R.
    ex = compute_mfe_mae(100.0, [110], [95], stop_price=95.0)
    assert ex.mfe_r == pytest.approx(2.0)
    assert ex.mae_r == pytest.approx(-1.0)


def test_mfe_mae_r_clamps_outliers():
    # MAE blows through 2x the stop distance: entry 100, stop 95 (risk 5), low 80 → raw -4.0R,
    # floored to -2.0R. MFE 200 → raw +20R, capped to +10R.
    ex = compute_mfe_mae(100.0, [200], [80], stop_price=95.0)
    assert ex.mae_r == pytest.approx(-2.0)
    assert ex.mfe_r == pytest.approx(10.0)


def test_mfe_mae_r_clamp_can_be_disabled():
    ex = compute_mfe_mae(
        100.0, [200], [80], stop_price=95.0, mae_r_floor=None, mfe_r_cap=None
    )
    assert ex.mae_r == pytest.approx(-4.0)
    assert ex.mfe_r == pytest.approx(20.0)


def test_mfe_argmax_is_first_occurrence():
    # two bars reach the same high 110 → MFE bar is the EARLIEST (bar 0).
    ex = compute_mfe_mae(100.0, [110, 110], [100, 100])
    assert ex.mfe_bar == 0


def test_mfe_mae_entry_is_the_favorable_floor():
    # a losing trade that never exceeds entry: MFE = 0 (entry baseline — a FAVORABLE excursion can
    # never be negative, Sweeney/V2 convention), MAE = worst low. mfe_bar = -1 (never rose).
    ex = compute_mfe_mae(100.0, [99, 98, 97], [95, 94, 93])
    assert ex.mfe_pct == pytest.approx(0.0)
    assert ex.mfe_bar == -1
    assert ex.mae_pct == pytest.approx(-7.0)   # worst low 93
    assert ex.mae_bar == 2


def test_mfe_mae_entry_is_the_adverse_ceiling():
    # a winning trade that never dips below entry: MAE = 0 (entry baseline), MFE = best high.
    ex = compute_mfe_mae(100.0, [103, 108, 106], [101, 104, 105])
    assert ex.mfe_pct == pytest.approx(8.0)    # best high 108
    assert ex.mfe_bar == 1
    assert ex.mae_pct == pytest.approx(0.0)
    assert ex.mae_bar == -1


def test_mfe_mae_empty_path_returns_none():
    assert compute_mfe_mae(100.0, [], []) is None


def test_mfe_mae_negligible_risk_leaves_r_none():
    # stop ~= entry → |entry-stop| < 1e-9 → R undefined (do not divide by ~0).
    ex = compute_mfe_mae(100.0, [105], [98], stop_price=100.0)
    assert ex.mfe_r is None and ex.mae_r is None
    assert ex.mfe_pct == pytest.approx(5.0)  # pct still computed


def test_mfe_mae_rejects_bad_input():
    with pytest.raises(ValueError):
        compute_mfe_mae(0.0, [100], [99])           # entry not > 0
    with pytest.raises(ValueError):
        compute_mfe_mae(-5.0, [100], [99])
    with pytest.raises(ValueError):
        compute_mfe_mae(100.0, [100, 101], [99])    # length mismatch
    for bad in (math.nan, math.inf):
        with pytest.raises(ValueError):
            compute_mfe_mae(100.0, [bad], [99])
        with pytest.raises(ValueError):
            compute_mfe_mae(100.0, [100], [bad])
    with pytest.raises(ValueError):
        compute_mfe_mae(100.0, [105], [98], stop_price=math.nan)


def test_excursions_to_dict_roundtrip():
    ex = compute_mfe_mae(100.0, [110], [95], stop_price=95.0)
    d = ex.to_dict()
    assert d == {
        "mfe_pct": ex.mfe_pct, "mae_pct": ex.mae_pct,
        "mfe_r": ex.mfe_r, "mae_r": ex.mae_r,
        "mfe_bar": ex.mfe_bar, "mae_bar": ex.mae_bar,
    }


# ──────────────────────────────────────────────────────────── TradeAttribution


def test_trade_attribution_record_to_dict():
    ex = compute_mfe_mae(100.0, [110], [95], stop_price=95.0)
    rec = TradeAttribution(
        symbol="005930", entry_date="20260605", entry_price=100.0,
        excursions=ex, realized_return_pct=4.69,
        features={"score": 72.0, "sector": "semis", "rvol": 3.1},
    )
    d = rec.to_dict()
    assert d["symbol"] == "005930"
    assert d["entry_date"] == "20260605"
    assert d["excursions"]["mfe_r"] == pytest.approx(2.0)
    assert d["realized_return_pct"] == pytest.approx(4.69)
    assert d["features"] == {"score": 72.0, "sector": "semis", "rvol": 3.1}


def test_trade_attribution_open_trade_none_fields():
    rec = TradeAttribution(symbol="000660", entry_date="20260605", entry_price=50000.0)
    d = rec.to_dict()
    assert d["excursions"] is None
    assert d["realized_return_pct"] is None
    assert d["features"] == {}


def test_excursions_dataclass_is_frozen():
    ex = Excursions(mfe_pct=1.0, mae_pct=-1.0, mfe_r=None, mae_r=None, mfe_bar=0, mae_bar=0)
    with pytest.raises(FrozenInstanceError):
        ex.mfe_pct = 2.0  # type: ignore[misc]
