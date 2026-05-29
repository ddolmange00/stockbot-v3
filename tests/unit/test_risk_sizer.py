"""Tests for RiskSizer -- ATR stop + risk-budget-fixed sizing."""
from __future__ import annotations

from v3_trader.position.risk_sizer import RiskSizer, SizingParams


def _sizer(**kw) -> RiskSizer:
    return RiskSizer(SizingParams(**kw)) if kw else RiskSizer()


# --------------------------------------------------------------------------- #
# core sizing math
# --------------------------------------------------------------------------- #

def test_basic_long_size(tmp_path=None):
    # equity 10,000,000 KRW, risk 1% = 100,000 KRW budget ; cap disabled to isolate risk math
    # tier large -> atr_mult 1.2 ; atr 500 -> stop_distance 600 ; per_share_risk 600
    # qty = floor(100000 / 600) = 166 ; stop_loss = 70000 - 600 = 69400
    s = _sizer(max_position_pct=1000.0).size_long(
        entry_price=70_000, atr=500, account_equity=10_000_000, tier="large"
    )
    assert s.atr_mult_used == 1.2
    assert s.per_share_risk == 600.0
    assert s.stop_loss == 69_400.0
    assert s.qty == 166
    assert s.capped_by is None
    assert s.sizable is True


def test_risk_amount_held_constant_across_atr(tmp_path=None):
    sizer = _sizer(max_position_pct=1000.0)  # isolate risk math from the notional cap
    tight = sizer.size_long(entry_price=70_000, atr=200, account_equity=10_000_000, tier="large")
    wide = sizer.size_long(entry_price=70_000, atr=800, account_equity=10_000_000, tier="large")
    # wider ATR -> wider stop -> smaller qty, but krw-at-risk budget is identical
    assert wide.per_share_risk > tight.per_share_risk
    assert wide.qty < tight.qty
    assert tight.risk_amount_krw == wide.risk_amount_krw == 100_000.0
    # realized risk (qty * per_share_risk) stays <= budget for both
    assert tight.qty * tight.per_share_risk <= 100_000.0
    assert wide.qty * wide.per_share_risk <= 100_000.0


def test_smaller_cap_tier_widens_stop_and_shrinks_qty(tmp_path=None):
    sizer = _sizer(max_position_pct=1000.0)
    mega = sizer.size_long(entry_price=70_000, atr=500, account_equity=10_000_000, tier="mega")
    micro = sizer.size_long(entry_price=70_000, atr=500, account_equity=10_000_000, tier="micro")
    assert mega.atr_mult_used == 1.0
    assert micro.atr_mult_used == 2.5
    assert micro.per_share_risk > mega.per_share_risk
    assert micro.qty < mega.qty


def test_unknown_tier_uses_fallback_multiple(tmp_path=None):
    s = _sizer().size_long(entry_price=70_000, atr=500, account_equity=10_000_000, tier="bogus")
    assert s.atr_mult_used == 2.0  # SizingParams.atr_mult_fallback


# --------------------------------------------------------------------------- #
# notional cap
# --------------------------------------------------------------------------- #

def test_notional_cap_limits_qty(tmp_path=None):
    # tiny ATR -> huge raw qty; max_position_pct caps notional at 20% of equity
    sizer = _sizer()
    s = sizer.size_long(entry_price=1_000, atr=1, account_equity=10_000_000, tier="large")
    # raw: stop_distance 1.2, risk 100000 -> raw_qty 83333 ; notional cap = 2,000,000 -> qty 2000
    assert s.capped_by == "max_position"
    assert s.qty == 2000
    assert s.notional_krw <= 2_000_000.0


def test_custom_risk_pct(tmp_path=None):
    s = _sizer(risk_per_trade_pct=2.0, max_position_pct=1000.0).size_long(
        entry_price=70_000, atr=500, account_equity=10_000_000, tier="large"
    )
    assert s.risk_amount_krw == 200_000.0
    assert s.qty == 333  # floor(200000 / 600)


# --------------------------------------------------------------------------- #
# boundary / no-entry cases
# --------------------------------------------------------------------------- #

def test_zero_atr_no_entry(tmp_path=None):
    s = _sizer().size_long(entry_price=70_000, atr=0, account_equity=10_000_000)
    assert s.qty == 0
    assert s.sizable is False
    assert s.reason == "invalid_inputs"


def test_negative_equity_no_entry(tmp_path=None):
    s = _sizer().size_long(entry_price=70_000, atr=500, account_equity=-1)
    assert s.qty == 0
    assert s.reason == "invalid_inputs"


def test_nan_inputs_no_entry(tmp_path=None):
    # NaN is unordered (nan <= 0 is False); a bare sign check would let it crash math.floor.
    nan = float("nan")
    for kw in (
        {"entry_price": nan, "atr": 500, "account_equity": 10_000_000},
        {"entry_price": 70_000, "atr": nan, "account_equity": 10_000_000},
        {"entry_price": 70_000, "atr": 500, "account_equity": nan},
    ):
        s = _sizer().size_long(**kw)
        assert s.qty == 0
        assert s.reason == "invalid_inputs"


def test_inf_inputs_no_entry(tmp_path=None):
    inf = float("inf")
    s = _sizer().size_long(entry_price=inf, atr=500, account_equity=10_000_000)
    assert s.qty == 0
    assert s.reason == "invalid_inputs"


def test_nonpositive_atr_mult_falls_back(tmp_path=None):
    # A misconfigured tier multiple (<=0) would divide-by-zero; sizer falls back to the V2 default.
    s = _sizer(atr_mult_by_tier={"large": 0.0}).size_long(
        entry_price=70_000, atr=500, account_equity=10_000_000, tier="large"
    )
    assert s.atr_mult_used == 2.0  # atr_mult_fallback, not 0.0
    assert s.qty >= 1


def test_stop_below_zero_no_entry(tmp_path=None):
    # atr_mult 2.5 (micro) * atr 50000 = 125000 > entry 70000 -> stop <= 0
    s = _sizer().size_long(entry_price=70_000, atr=50_000, account_equity=10_000_000, tier="micro")
    assert s.qty == 0
    assert s.reason == "stop_below_zero"


def test_risk_budget_below_one_share_no_entry(tmp_path=None):
    # tiny equity: risk budget 1% of 10,000 = 100 KRW ; per_share_risk 600 -> raw_qty 0
    s = _sizer().size_long(entry_price=70_000, atr=500, account_equity=10_000, tier="large")
    assert s.qty == 0
    assert s.reason == "risk_budget_below_one_share"


def test_notional_cap_below_one_share_no_entry(tmp_path=None):
    # entry price exceeds the entire notional cap -> cannot afford one share
    # equity 10,000 ; max_position 20% = 2,000 ; entry 70,000 -> cap qty 0
    # but first raw_qty must be >=1: risk 1% of 10,000 = 100 ... per_share_risk small enough?
    # use large equity for raw qty>=1 but entry > cap: equity 1,000,000, entry 300,000, atr 1
    s = _sizer().size_long(entry_price=300_000, atr=1, account_equity=1_000_000, tier="large")
    # cap = 200,000 < entry 300,000 -> qty 0
    assert s.qty == 0
    assert s.reason == "notional_cap_below_one_share"
