"""Tests for RiskSizer -- ATR stop + risk-budget-fixed sizing."""
from __future__ import annotations

import math

import pytest

from stockbot.shared.quant.risk_sizer import (
    RiskSizer,
    SizingParams,
    TierBoundaries,
    average_daily_turnover,
    classify_market_cap_tier,
    load_sizing_params,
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


def test_structure_stop_none_byte_identical():
    # structure_stop=None → 기존 tier ATR 경로 완전 불변(핀).
    kw = {"entry_price": 10_000, "atr": 300, "account_equity": 10_000_000, "tier": "mega"}
    base = _sizer(max_position_pct=1000.0).size_long(**kw)
    same = _sizer(max_position_pct=1000.0).size_long(**kw, structure_stop=None)
    assert (base.stop_loss, base.per_share_risk, base.qty) == (same.stop_loss, same.per_share_risk, same.qty)
    assert base.stop_basis == same.stop_basis == "atr_tier"


def test_structure_stop_binding_widens_stop_below_tier():
    # entry=10000·atr=300·mega(1.0). structure_stop=9500(orb_low) → stop=9500-0.4*300=9380.
    # buffer 가 곧 최소거리 보장(entry-stop=620=0.5+0.4=... = (10000-9500)+120 >= buffer*ATR).
    s = _sizer(max_position_pct=1000.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", structure_stop=9_500)
    assert s.stop_loss == 9_380.0
    assert s.per_share_risk == 620.0
    assert s.stop_basis == "structure"


def test_structure_min_floor_widens_too_tight_structure_stop():
    # S0D Phase0 P0-3(2026-07-05 FINDING-1 결정 반전): 구조가 진입가에 초근접하면 buffer 만으로는
    # 최소거리가 부족(whipsaw) → min-floor 가 stop 을 entry - stop_min_atr*ATR 로 내린다.
    # entry=10000·atr=300·structure_stop=9990 → buffer stop 9870(dist 130 < 1.0*300=300) →
    # floor 발동 → stop = 10000 - 1.0*300 = 9700, basis="structure+floor".
    s = _sizer(max_position_pct=1000.0).size_long(
        entry_price=10_000, atr=300, account_equity=10_000_000, tier="mega", structure_stop=9_990)
    assert s.stop_loss == 9_700.0 and s.stop_basis == "structure+floor"
    assert (10_000 - s.stop_loss) == 1.0 * 300  # min-floor 최소거리 = stop_min_atr*ATR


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
        SizingParams(structure_buffer_atr=float("nan"))


# --------------------------------------------------------------------------- #
# ADV 참여율 상한 (2026-09-06 — 유동성 하한 재교정의 짝)
# --------------------------------------------------------------------------- #

class _Bar:
    """DailyBarLike 최소 구현(date/close/volume) — 완료 일봉 seam 대역."""

    def __init__(self, close: float, volume: float, date: str = "") -> None:
        self.close = close
        self.volume = volume
        self.date = date


def test_average_daily_turnover_needs_a_full_window():
    bars = [_Bar(1_000.0, 10_000.0) for _ in range(20)]
    assert average_daily_turnover(bars).value_krw == 10_000_000.0
    # 창보다 표본이 적으면 '있는 만큼의 평균'을 지어내지 않는다.
    assert math.isnan(average_daily_turnover(bars[:19]).value_krw)
    assert math.isnan(average_daily_turnover([]).value_krw)


def test_average_daily_turnover_rejects_malformed_bars():
    good = [_Bar(1_000.0, 10_000.0) for _ in range(19)]
    assert math.isnan(average_daily_turnover([*good, _Bar(float("nan"), 10_000.0)]).value_krw)
    assert math.isnan(average_daily_turnover([*good, _Bar(1_000.0, float("inf"))]).value_krw)
    assert math.isnan(average_daily_turnover([*good, _Bar(-1.0, 10_000.0)]).value_krw)
    # 전 종목 거래정지처럼 거래대금이 0 이면 참여율의 분모가 될 수 없다 → NaN(0 나눗셈 금지).
    assert math.isnan(average_daily_turnover([_Bar(1_000.0, 0.0) for _ in range(20)]).value_krw)


def test_participation_cap_shrinks_qty_and_stamps_the_reason():
    # notional = 2000주 x 10,000원 = 2천만. ADV 10억 x 1% = 1천만 → 1000주로 축소.
    s = _sizer().size_long(
        entry_price=10_000, atr=200, account_equity=100_000_000, tier="large",
        avg_daily_turnover_krw=1_000_000_000.0,
    )
    assert s.qty == 1_000
    # 명목 상한(20% = 2천만)이 먼저 물고 참여율이 그 위에서 또 물었다 → 둘 다 남는다(덮어쓰기 금지).
    assert s.capped_by == "max_position+participation"
    assert s.participation_pct == pytest.approx(1.0)
    assert s.sizable is True


def test_participation_cap_is_a_clip_not_a_block():
    """차단이 아니라 축소다 — 기회는 살리고 체결 충격만 깎는다(owner 목표: 기회 폭)."""
    s = _sizer().size_long(
        entry_price=10_000, atr=200, account_equity=100_000_000, tier="large",
        avg_daily_turnover_krw=5_000_000_000.0,  # 1% = 5천만 > 요구 2천만 → 무영향
    )
    assert s.qty == 2_000 and s.capped_by == "max_position"
    assert s.participation_pct == pytest.approx(0.4)


def test_missing_adv_leaves_sizing_unchanged_and_says_so():
    base = _sizer().size_long(
        entry_price=10_000, atr=200, account_equity=100_000_000, tier="large")
    for absent in (None, float("nan"), 0.0, -1.0):
        s = _sizer().size_long(
            entry_price=10_000, atr=200, account_equity=100_000_000, tier="large",
            avg_daily_turnover_krw=absent,
        )
        assert s.qty == base.qty  # 구 동작 그대로
        assert math.isnan(s.participation_pct)  # "적용 못 했다"가 결과에 남는다(조용한 강등 금지)


def test_participation_cap_below_one_share_is_no_entry_not_a_silent_breach():
    # 1주(10만원)조차 ADV 100만 x 1% = 1만원을 넘는다 → 상한을 몰래 넘기지 않고 무진입.
    s = _sizer().size_long(
        entry_price=100_000, atr=1_000, account_equity=100_000_000, tier="large",
        avg_daily_turnover_krw=1_000_000.0,
    )
    assert s.sizable is False
    assert s.reason == "participation_cap_below_one_share"


def test_participation_pct_is_measured_on_the_final_quantity():
    s = _sizer(max_position_pct=5.0).size_long(  # notional cap 500만 = 500주
        entry_price=10_000, atr=200, account_equity=100_000_000, tier="large",
        avg_daily_turnover_krw=1_000_000_000.0,  # 1% = 1천만 → 참여율 상한은 미발동
    )
    assert s.qty == 500 and s.capped_by == "max_position"
    assert s.participation_pct == pytest.approx(0.5)  # 5,000,000 / 1,000,000,000


def test_participation_pct_env_and_validation():
    tight = _sizer(max_participation_pct=0.5).size_long(
        entry_price=10_000, atr=200, account_equity=100_000_000, tier="large",
        avg_daily_turnover_krw=1_000_000_000.0,
    )
    # 2천만(명목 상한) → 0.5% x ADV = 500만(참여율) 2단 축소 = 두 상한 모두 기록.
    assert tight.qty == 500 and tight.capped_by == "max_position+participation"
    # 0/음수/비유한 참여율은 침묵 무력화(NaN 비교는 항상 False)이므로 boot fail-loud.
    for bad in (0.0, -1.0, float("nan"), float("inf")):
        with pytest.raises(ValueError, match="max_participation_pct"):
            SizingParams(max_participation_pct=bad)


def test_sizing_params_loader_reads_the_participation_env():
    from stockbot.shared.utils.env_loader import Settings

    assert load_sizing_params(Settings({}, "test")).max_participation_pct == (
        SizingParams().max_participation_pct
    )
    loaded = load_sizing_params(Settings({"KR_MAX_PARTICIPATION_PCT": "2.5"}, "test"))
    assert loaded.max_participation_pct == 2.5


# --------------------------------------------------------------------------- #
# L1-2 ADV 분모 조정기준 — 공식 체결대금 우선 + 계보 스탬프
# --------------------------------------------------------------------------- #
def _dated_bars(n: int = 20, *, close: float = 1_000.0, volume: float = 10_000.0):
    return [_Bar(close, volume, f"202608{i + 1:02d}") for i in range(n)]


def test_adv_prefers_official_turnover_and_stamps_the_basis():
    from stockbot.shared.quant.risk_sizer import (
        ADV_BASIS_OFFICIAL,
        ADV_BASIS_PROXY,
        average_daily_turnover,
    )

    bars = _dated_bars()
    proxy = average_daily_turnover(bars)
    assert proxy.value_krw == 10_000_000.0 and proxy.basis == ADV_BASIS_PROXY

    official = average_daily_turnover(bars, official_lookup=lambda _date: 8_000_000.0)
    assert official.value_krw == 8_000_000.0
    assert official.basis == ADV_BASIS_OFFICIAL
    assert (official.official_days, official.proxy_days) == (20, 0)


def test_adv_marks_a_partially_official_window_as_mixed():
    from stockbot.shared.quant.risk_sizer import ADV_BASIS_MIXED, average_daily_turnover

    bars = _dated_bars()
    seen = {b.date for b in bars[:5]}
    est = average_daily_turnover(
        bars, official_lookup=lambda date: 8_000_000.0 if date in seen else float("nan")
    )
    assert est.basis == ADV_BASIS_MIXED
    assert (est.official_days, est.proxy_days) == (5, 15)
    # 5일은 공식값, 15일은 근사 → 그 사이 값(둘 다 아님)
    assert 8_000_000.0 < est.value_krw < 10_000_000.0


def test_official_turnover_survives_a_split_that_breaks_the_close_x_volume_proxy():
    """액면분할 창: 수정주가 close 와 원시 volume 이 섞이면 근사 분모가 배수만큼 틀어진다.

    공식 체결대금은 그 세션에 실제로 오간 금액이라 조정기준과 무관하다 — 상한의 분모가
    5배로 부풀어(=상한이 5배 느슨해져) 과점 주문이 통과하던 경로가 여기서 닫힌다.
    """
    from stockbot.shared.quant.risk_sizer import (
        ADV_BASIS_OFFICIAL,
        ADV_BASIS_PROXY,
        average_daily_turnover,
    )

    # 분할 후 10일은 close 가 1/5 인데 volume 은 원시(5배 아님) → 근사가 실제의 1/5.
    bars = [_Bar(5_000.0, 2_000.0, f"202608{i + 1:02d}") for i in range(10)]
    bars += [_Bar(1_000.0, 2_000.0, f"202608{i + 11:02d}") for i in range(10)]
    proxy = average_daily_turnover(bars)
    assert proxy.basis == ADV_BASIS_PROXY
    assert proxy.value_krw == 6_000_000.0  # 왜곡된 분모(실제 1천만 대비 60%)

    official = average_daily_turnover(bars, official_lookup=lambda _d: 10_000_000.0)
    assert official.basis == ADV_BASIS_OFFICIAL and official.value_krw == 10_000_000.0


def test_adv_only_reads_dates_present_in_the_completed_bars():
    """look-ahead 0: 조회 대상은 입력 완료봉의 날짜뿐이다(창 밖 세션 조회 0건)."""
    from stockbot.shared.quant.risk_sizer import average_daily_turnover

    bars = _dated_bars(25)
    asked: list[str] = []

    def _lookup(date: str) -> float:
        asked.append(date)
        return 9_000_000.0

    est = average_daily_turnover(bars, window=20, official_lookup=_lookup)
    window_dates = [b.date for b in bars[-20:]]
    assert asked == window_dates                       # 창 안 20세션만
    assert bars[0].date not in asked                   # 창 밖 과거도 안 읽는다
    assert est.value_krw == 9_000_000.0


def test_adv_without_a_usable_window_is_unavailable_not_zero():
    from stockbot.shared.quant.risk_sizer import ADV_BASIS_UNAVAILABLE, average_daily_turnover

    est = average_daily_turnover(_dated_bars(19))
    assert math.isnan(est.value_krw) and est.basis == ADV_BASIS_UNAVAILABLE


def test_adv_lookup_junk_is_treated_as_missing_not_a_value():
    """조회기가 None·문자열·음수·비유한을 주면 그 세션은 결손(근사 폴백)으로 본다."""
    from stockbot.shared.quant.risk_sizer import ADV_BASIS_PROXY, average_daily_turnover

    for junk in (None, "8000000", float("inf"), 0.0, -1.0, True):
        est = average_daily_turnover(_dated_bars(), official_lookup=lambda _d, j=junk: j)
        assert est.basis == ADV_BASIS_PROXY, junk
        assert est.value_krw == 10_000_000.0, junk
