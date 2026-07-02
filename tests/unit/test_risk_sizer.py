"""Tests for RiskSizer -- ATR stop + risk-budget-fixed sizing."""
from __future__ import annotations

import pytest

from engine.risk.risk_sizer import (
    RiskSizer,
    SizingParams,
    TierBoundaries,
    classify_market_cap_tier,
)


def _sizer(**kw) -> RiskSizer:
    return RiskSizer(SizingParams(**kw)) if kw else RiskSizer()


# --------------------------------------------------------------------------- #
# core sizing math
# --------------------------------------------------------------------------- #

def test_basic_long_size(tmp_path=None):
    # equity 10,000,000 KRW, risk 1% 명시(수학 핀은 base prior 변경과 무관) = 100,000 KRW budget
    # tier large -> atr_mult 1.2 ; atr 500 -> stop_distance 600 ; per_share_risk 600
    # qty = floor(100000 / 600) = 166 ; stop_loss = 70000 - 600 = 69400
    s = _sizer(max_position_pct=1000.0, risk_per_trade_pct=1.0).size_long(
        entry_price=70_000, atr=500, account_equity=10_000_000, tier="large"
    )
    assert s.atr_mult_used == 1.2
    assert s.per_share_risk == 600.0
    assert s.stop_loss == 69_400.0
    assert s.qty == 166
    assert s.capped_by is None
    assert s.sizable is True


def test_risk_amount_held_constant_across_atr(tmp_path=None):
    sizer = _sizer(max_position_pct=1000.0, risk_per_trade_pct=1.0)  # 수학 핀: rpt 명시(prior 무관)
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


# --------------------------- classify_market_cap_tier (M4) ---------------------------
# V2 KR boundaries (engine/tier_config.py:_BOUNDARIES_KR USD x 1400 reference):
# mega >=280조 / large >=42조 / mid >=7조 / small >=7000억 / micro below.

def test_classify_tier_boundaries():
    assert classify_market_cap_tier(300_000_000_000_000) == "mega"   # 300조 (삼성전자급)
    assert classify_market_cap_tier(280_000_000_000_000) == "mega"   # floor inclusive
    assert classify_market_cap_tier(50_000_000_000_000) == "large"   # 50조
    assert classify_market_cap_tier(42_000_000_000_000) == "large"
    assert classify_market_cap_tier(10_000_000_000_000) == "mid"     # 10조
    assert classify_market_cap_tier(7_000_000_000_000) == "mid"
    assert classify_market_cap_tier(1_000_000_000_000) == "small"    # 1조
    assert classify_market_cap_tier(700_000_000_000) == "small"      # 7000억 floor
    assert classify_market_cap_tier(200_000_000_000) == "micro"      # 2000억
    assert classify_market_cap_tier(100_000_000_000) == "micro"      # 1000억 = 거래 universe 하한


def test_classify_tier_unknown_for_missing_or_invalid():
    # None / 0 / negative / NaN / inf -> "unknown", never a fabricated tier (audit M4).
    assert classify_market_cap_tier(None) == "unknown"
    assert classify_market_cap_tier(0.0) == "unknown"
    assert classify_market_cap_tier(-1.0) == "unknown"
    assert classify_market_cap_tier(float("nan")) == "unknown"
    assert classify_market_cap_tier(float("inf")) == "unknown"


def test_classify_tier_unknown_rides_sizer_fallback():
    # The "unknown" tier must land on atr_mult_fallback (2.0), wider than "large" 1.2 ->
    # fewer shares = the conservative direction for a cap-less candidate.
    s = _sizer().size_long(
        entry_price=70_000, atr=500, account_equity=10_000_000,
        tier=classify_market_cap_tier(None),
    )
    assert s.atr_mult_used == 2.0


def test_tier_boundaries_validation():
    with pytest.raises(ValueError):
        TierBoundaries(floors_krw=(("mega", 1.0), ("large", 2.0)))  # not descending
    with pytest.raises(ValueError):
        TierBoundaries(floors_krw=(("mega", float("nan")),))       # non-finite
    with pytest.raises(ValueError):
        TierBoundaries(floors_krw=(("mega", -5.0),))               # non-positive


def test_classify_tier_bool_is_unknown():
    # bool은 int 서브클래스 — True가 'micro'로 라벨 날조되면 안 된다(파서와 동일 거부).
    assert classify_market_cap_tier(True) == "unknown"
    assert classify_market_cap_tier(False) == "unknown"


def test_sizing_params_rejects_invalid_fallback():
    # atr_mult_fallback<=0이면 _atr_mult 가드가 자기 자신으로 폴백 → size_long mid-tick
    # ZeroDivisionError. 생성 시점 fail-loud(부팅에서 잡힘).
    with pytest.raises(ValueError):
        SizingParams(atr_mult_fallback=0.0)
    with pytest.raises(ValueError):
        SizingParams(atr_mult_fallback=float("nan"))


# --- 지지 zone stop floor (L2) ------------------------------------------------

def test_support_floor_deepens_stop_and_recomputes_per_share_risk():
    # THE critical 핀: zone floor가 stop을 ATR 거리보다 깊게 내리면 per_share_risk=entry-stop로
    # 재계산되어 qty가 줄어야 예산을 지킨다(이전 버그: per_share_risk=stop_distance로 굳어 qty 미축소).
    # entry=10000·atr=300·mega(1.0)→atr_stop=9700. support_floor=8500→zone_stop=8500-0.5*300=8350.
    s = _sizer(max_position_pct=1000.0, risk_per_trade_pct=1.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", support_floor=8_500)
    assert s.stop_loss == 8_350.0          # min(9700, 8350) = zone floor
    assert s.per_share_risk == 1_650.0     # entry - stop (NOT 300 = stop_distance)
    assert s.qty == 60                     # floor(100000/1650), 깊은 stop → 작은 qty


def test_support_floor_none_byte_identical_to_atr_only():
    base = _sizer(max_position_pct=1000.0, risk_per_trade_pct=1.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega")
    same = _sizer(max_position_pct=1000.0, risk_per_trade_pct=1.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", support_floor=None)
    assert (base.stop_loss, base.per_share_risk, base.qty) == (9_700.0, 300.0, 333)
    assert (same.stop_loss, same.per_share_risk, same.qty) == (9_700.0, 300.0, 333)


def test_support_floor_shallow_is_lowering_only():
    # support_floor가 ATR stop보다 얕으면(zone_stop > atr_stop) min이 atr_stop 유지 — 위로 안 올림.
    # entry=10000·atr=300·atr_stop=9700, support_floor=9900→zone_stop=9750>9700.
    s = _sizer(max_position_pct=1000.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", support_floor=9_900)
    assert s.stop_loss == 9_700.0
    assert s.per_share_risk == 300.0


def test_support_floor_at_or_above_entry_ignored():
    s = _sizer(max_position_pct=1000.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", support_floor=10_500)
    assert s.stop_loss == 9_700.0          # support_floor>=entry → 무시(지지 아님)


def test_support_floor_driving_stop_below_zero_no_entry():
    # zone floor가 너무 깊어 stop<=0 → 무진입(stop_below_zero).
    s = _sizer().size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", support_floor=100)
    assert not s.sizable
    assert s.reason == "stop_below_zero"


def test_default_base_risk_prior_is_half_percent():
    # P2 prior 핀(flow/13 S00 research 02): base 0.5% x grade mult(A1.5/B1.0/C0.5) = 0.75/0.5/0.25%.
    assert SizingParams().risk_per_trade_pct == 0.5


def test_risk_multiplier_scales_budget_not_stop():
    # 불변식: risk_multiplier는 예산에만 곱하고 stop 기하는 불변(P2-2·narrow-verify 대상).
    kw = {"entry_price": 70_000, "atr": 500, "account_equity": 10_000_000, "tier": "large"}
    full = _sizer(max_position_pct=1000.0, risk_per_trade_pct=1.0).size_long(**kw)
    half = _sizer(max_position_pct=1000.0, risk_per_trade_pct=1.0).size_long(
        **kw, risk_multiplier=0.5)
    assert half.stop_loss == full.stop_loss and half.per_share_risk == full.per_share_risk
    assert half.risk_amount_krw == full.risk_amount_krw * 0.5
    assert half.qty == 83 and full.qty == 166


def test_risk_multiplier_invalid_is_no_entry():
    import math as _m
    s = _sizer(max_position_pct=1000.0)
    for bad in (0.0, -1.0, _m.nan, _m.inf):
        r = s.size_long(entry_price=70_000, atr=500, account_equity=10_000_000,
                        tier="large", risk_multiplier=bad)
        assert r.sizable is False and r.reason == "invalid_inputs"


# --------------------------------------------------------------------------- #
# S0D-D0: 전략별 구조 스톱 훅 (structure_stop)
# --------------------------------------------------------------------------- #

def test_structure_defaults():
    p = SizingParams()
    assert p.structure_buffer_atr == 0.4
    assert p.structure_floor_atr_mult == 0.3


def test_structure_stop_none_byte_identical():
    # structure_stop=None → 기존 tier ATR 경로 완전 불변(핀).
    kw = {"entry_price": 10_000, "atr": 300, "account_equity": 10_000_000, "tier": "mega"}
    base = _sizer(max_position_pct=1000.0).size_long(**kw)
    same = _sizer(max_position_pct=1000.0).size_long(**kw, structure_stop=None)
    assert (base.stop_loss, base.per_share_risk, base.qty) == (same.stop_loss, same.per_share_risk, same.qty)
    assert base.stop_basis == same.stop_basis == "atr_tier"


def test_structure_stop_binding_widens_stop_below_tier():
    # entry=10000·atr=300·mega(1.0) → atr_stop=9700. structure_stop=9500(orb_low)
    # → structure=9500-0.4*300=9380 vs floor_cap=10000-0.3*300=9910. min=9380(structure binding).
    s = _sizer(max_position_pct=1000.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", structure_stop=9_500)
    assert s.stop_loss == 9_380.0
    assert s.per_share_risk == 620.0
    assert s.stop_basis == "structure"


def test_structure_floor_cap_binds_when_structure_too_tight():
    # structure_stop=9950(entry 바로 밑) → structure=9950-0.4*300=9830 vs floor_cap=9910.
    # min=9830? 9830<9910 → structure binding. 더 타이트하려면 structure_stop을 entry에 더 붙임.
    # structure_stop=9990 → structure=9990-120=9870 vs floor_cap=9910 → 9870 (still structure).
    # floor cap이 binding하려면 structure-buffer > floor_cap: structure_stop=9995,buffer작게.
    s = _sizer(max_position_pct=1000.0, structure_buffer_atr=0.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", structure_stop=9_990)
    # structure=9990-0=9990 vs floor_cap=10000-0.3*300=9910 → min=9910 (floor cap binding, 과타이트 방지)
    assert s.stop_loss == 9_910.0
    assert s.stop_basis == "structure_floor"


def test_structure_stop_above_entry_falls_back_to_tier():
    # structure_stop >= entry → 무시, 순수 tier ATR 경로.
    s = _sizer(max_position_pct=1000.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", structure_stop=10_500)
    assert s.stop_loss == 9_700.0 and s.stop_basis == "atr_tier"


def test_structure_stop_nonfinite_or_nonpositive_falls_back():
    import math as _m
    for bad in (_m.nan, _m.inf, 0.0, -100.0):
        s = _sizer(max_position_pct=1000.0).size_long(
            entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", structure_stop=bad)
        assert s.stop_loss == 9_700.0 and s.stop_basis == "atr_tier"


def test_structure_and_support_floor_mutually_exclusive():
    with pytest.raises(ValueError, match="mutually exclusive"):
        _sizer().size_long(entry_price=10_000, atr=300, account_equity=10_000_000,
                           tier="mega", structure_stop=9_500, support_floor=9_400)


def test_support_floor_binding_basis_label():
    # support_floor 경로가 실제로 stop을 내리면 basis="atr_tier+floor", 아니면 "atr_tier".
    lowered = _sizer(max_position_pct=1000.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", support_floor=9_000)
    assert lowered.stop_basis == "atr_tier+floor"  # 9000-0.5*300=8850 < 9700
    high = _sizer(max_position_pct=1000.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", support_floor=9_900)
    assert high.stop_basis == "atr_tier"  # 9900-150=9750 > 9700 → floor 미발동


def test_structure_stop_too_deep_no_entry():
    # structure_stop이 아주 깊어(큰 buffer) stop<=0 → no_entry.
    s = _sizer(structure_buffer_atr=40.0).size_long(
        entry_price=1_000, atr=300, account_equity=10_000_000, tier="mega", structure_stop=900)
    assert s.sizable is False


def test_structure_params_validation():
    with pytest.raises(ValueError):
        SizingParams(structure_buffer_atr=-0.1)
    with pytest.raises(ValueError):
        SizingParams(structure_floor_atr_mult=0.0)  # floor는 양수여야 의미
