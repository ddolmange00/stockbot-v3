"""trade_attribution — per-trade MFE/MAE excursions + attribution record (pure)."""
from __future__ import annotations

import math
from dataclasses import FrozenInstanceError

import pytest

from stockbot.shared.quant.trade_attribution import (
    Excursions,
    PnlAttribution,
    TradeAttribution,
    TradeEfficiency,
    compute_mfe_mae,
    compute_pnl_attribution,
    compute_trade_efficiency,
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


# ──────────────────────────────────────────────── compute_pnl_attribution (6-way IS, mode a)


def _is_children_sum(pnl: PnlAttribution) -> float:
    # mode (a) identity: IS = (entry_slip + exit_slip) + missed + comm + STT + surtax
    return (
        pnl.entry_slippage_krw
        + pnl.exit_slippage_krw
        + pnl.missed_opportunity_cost_krw
        + pnl.commission_krw
        + pnl.securities_transaction_tax_krw
        + pnl.agriculture_surtax_krw
    )


def test_pnl_attribution_parent_identity_full_fill():
    pnl = compute_pnl_attribution(
        target_qty=100, closed_qty=100,
        entry_arrival_price=1000.0, entry_avg_fill_price=1002.0,
        exit_arrival_price=1100.0, exit_avg_fill_price=1098.0,
        commission_krw=300.0, securities_transaction_tax_krw=220.0, agriculture_surtax_krw=0.0,
        initial_risk_per_share_krw=50.0,
    )
    # paper_gross=10000, realized_gross=9600, net=9080, IS=920
    assert pnl.implementation_shortfall_krw == pytest.approx(920.0)
    assert pnl.implementation_shortfall_krw == pytest.approx(_is_children_sum(pnl))
    # split children stay None (mode a — no calibration), so no double-count with raw slippage
    assert pnl.arrival_drift_slippage_krw is None
    assert pnl.fill_quality_residual_krw is None
    assert pnl.temporary_market_impact_krw is None
    assert pnl.permanent_market_impact_krw is None


def test_pnl_attribution_identity_partial_fill():
    pnl = compute_pnl_attribution(
        target_qty=100, closed_qty=60,
        entry_arrival_price=1000.0, entry_avg_fill_price=1000.0,
        exit_arrival_price=1100.0, exit_avg_fill_price=1100.0,
        commission_krw=0.0, securities_transaction_tax_krw=0.0, agriculture_surtax_krw=0.0,
    )
    assert pnl.missed_opportunity_cost_krw == pytest.approx(4000.0)  # (100-60)*(1100-1000)
    assert pnl.implementation_shortfall_krw == pytest.approx(_is_children_sum(pnl))


def test_pnl_attribution_no_arrival_none_fields():
    pnl = compute_pnl_attribution(
        target_qty=100, closed_qty=100,
        entry_avg_fill_price=1000.0, exit_avg_fill_price=1100.0,
        commission_krw=0.0, securities_transaction_tax_krw=0.0, agriculture_surtax_krw=0.0,
    )
    assert pnl.paper_gross_pnl_krw is None
    assert pnl.missed_opportunity_cost_krw is None
    assert pnl.entry_slippage_krw is None
    assert pnl.exit_slippage_krw is None
    assert pnl.implementation_shortfall_krw is None  # IS needs paper_gross
    assert pnl.realized_gross_pnl_krw == pytest.approx(10000.0)  # fills alone still give gross
    assert pnl.realized_net_pnl_krw == pytest.approx(10000.0)


def test_pnl_attribution_missing_cost_net_none():
    pnl = compute_pnl_attribution(
        target_qty=100, closed_qty=100,
        entry_arrival_price=1000.0, entry_avg_fill_price=1000.0,
        exit_arrival_price=1100.0, exit_avg_fill_price=1100.0,
        commission_krw=300.0,  # stt/surtax omitted -> incomplete net
    )
    assert pnl.realized_net_pnl_krw is None
    assert pnl.implementation_shortfall_krw is None
    assert pnl.realized_r_multiple is None
    assert pnl.realized_gross_pnl_krw == pytest.approx(10000.0)


def test_pnl_attribution_realized_r():
    pnl = compute_pnl_attribution(
        target_qty=10, closed_qty=10,
        entry_arrival_price=1000.0, entry_avg_fill_price=1000.0,
        exit_arrival_price=1100.0, exit_avg_fill_price=1100.0,
        commission_krw=0.0, securities_transaction_tax_krw=0.0, agriculture_surtax_krw=0.0,
        initial_risk_per_share_krw=50.0,
    )
    # net=1000, R*q=500 -> 2.0R
    assert pnl.realized_r_multiple == pytest.approx(2.0)


def test_pnl_attribution_raises_on_bad_input():
    with pytest.raises(ValueError):  # closed > target
        compute_pnl_attribution(target_qty=10, closed_qty=20, entry_avg_fill_price=1000.0, exit_avg_fill_price=1100.0)
    with pytest.raises(ValueError):  # non-positive fill price
        compute_pnl_attribution(target_qty=10, closed_qty=5, entry_avg_fill_price=0.0, exit_avg_fill_price=1100.0)


# ──────────────────────────────────────────────── compute_trade_efficiency


def test_trade_efficiency_known():
    ex = Excursions(mfe_pct=10.0, mae_pct=-5.0, mfe_r=2.0, mae_r=-1.0, mfe_bar=1, mae_bar=0)
    eff = compute_trade_efficiency(ex, entry_price=100.0, exit_price=108.0, realized_r=1.6)
    # favorable=10, adverse=-5, range=15, realized_move=8
    assert eff.entry_efficiency == pytest.approx(10 / 15)
    assert eff.exit_efficiency == pytest.approx(13 / 15)
    assert eff.total_efficiency == pytest.approx(8 / 15)
    assert eff.etd_pct == pytest.approx(2.0)
    assert eff.capture_ratio == pytest.approx(0.8)
    assert eff.edge_ratio == pytest.approx(2.0)
    assert eff.giveback_r == pytest.approx(0.4)


def test_trade_efficiency_zero_range_none():
    ex = Excursions(mfe_pct=0.0, mae_pct=0.0, mfe_r=None, mae_r=None, mfe_bar=-1, mae_bar=-1)
    eff = compute_trade_efficiency(ex, entry_price=100.0, exit_price=100.0)
    assert eff.entry_efficiency is None
    assert eff.exit_efficiency is None
    assert eff.total_efficiency is None
    assert eff.edge_ratio is None
    assert eff.capture_ratio is None
    assert eff.giveback_r is None
    assert isinstance(eff, TradeEfficiency)


def test_trade_efficiency_raises_bad_entry():
    ex = Excursions(mfe_pct=1.0, mae_pct=-1.0, mfe_r=None, mae_r=None, mfe_bar=0, mae_bar=0)
    with pytest.raises(ValueError):
        compute_trade_efficiency(ex, entry_price=0.0, exit_price=100.0)


def test_trade_efficiency_raises_on_bad_excursions():
    # Excursions sign / finite invariants enforced (Codex MAJOR — bogus/inf/nan efficiency 차단)
    good = {"entry_price": 100.0, "exit_price": 108.0}
    with pytest.raises(ValueError):  # mfe_pct must be >= 0
        compute_trade_efficiency(Excursions(-10.0, -5.0, None, None, 0, 0), **good)
    with pytest.raises(ValueError):  # mae_pct must be <= 0
        compute_trade_efficiency(Excursions(10.0, 5.0, None, None, 0, 0), **good)
    with pytest.raises(ValueError):  # mfe_r inf
        compute_trade_efficiency(Excursions(10.0, -5.0, math.inf, -1.0, 1, 0), **good)
    with pytest.raises(ValueError):  # realized_r nan
        compute_trade_efficiency(Excursions(10.0, -5.0, 2.0, -1.0, 1, 0), realized_r=math.nan, **good)
