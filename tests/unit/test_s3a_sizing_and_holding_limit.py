"""S3-a — 단일 최종배수 함수(STR-14) · 보유 상한(STR-16) · 피라미딩 leg 회수(STR-4 shadow).

`STRATEGY.md` §5-3(곱수 체인)·§7-1(보유 상한·피라미딩 arm 시 leg 회수) 의 코드 계약을 잠근다.
"""
from __future__ import annotations

import re
from pathlib import Path

import pytest

from stockbot.shared.quant.risk_sizer import (
    SizeMultInputs,
    SizeMultParams,
    final_size_multiplier,
    load_size_mult_params,
    plan_rr_ratio,
)

_REPO_ROOT = Path(__file__).resolve().parents[2]
_RUNTIME = _REPO_ROOT / "stockbot"


# ======================================================================================
# STR-14 — 최종배수 단일 경로 잠금
# ======================================================================================
def test_sizing_multiplier_chain_lives_only_in_risk_sizer():
    """곱수 체인의 구현은 ``shared/quant/risk_sizer.py`` 한 파일에만 있다.

    드리프트 형상: 누군가 또 다른 모듈에서 ``grade x vol x regime`` 을 곱하면 진입 경로별 사이즈가
    갈린다(codex 계획 감사 S0). 기계 강제 = 체인의 특징 토큰(``regime_mult``/``overheat_mult`` 곱셈)
    이 다른 **런타임** 모듈에 없음을 검사. 구 구현(``entry/conviction.py`` 의 ContextMult 체인)은
    STR-3 정리에서 **삭제**됐다(아래 테스트가 부재를 박제).
    """
    owner = _RUNTIME / "shared/quant/risk_sizer.py"
    offenders: dict[str, list[str]] = {}
    for py in _RUNTIME.rglob("*.py"):
        if py == owner:
            continue
        hits = [
            line.strip()
            for line in py.read_text(encoding="utf-8").splitlines()
            # 곱수 체인의 곱셈 = regime_mult 또는 overheat_mult 가 `*` 로 다른 배수와 곱해지는 식.
            if re.search(r"(regime_mult|overheat_mult)\s*\*", line)
            or re.search(r"\*\s*(regime_mult|overheat_mult)", line)
        ]
        if hits:
            offenders[str(py.relative_to(_REPO_ROOT))] = hits
    assert not offenders, (
        "사이징 곱수 곱셈은 shared/quant/risk_sizer.final_size_multiplier 한 곳만(STR-14): "
        f"{offenders}"
    )


def test_legacy_context_multiplier_chain_is_deleted():
    """구 체인(``entry.conviction`` 의 ContextMultParams/ContextMultipliers/context_multipliers)은
    저장소 전역에서 삭제됐다 — 사이징 곱수 구현이 두 벌로 갈릴 자리 자체를 없앤다(STR-3/STR-14)."""
    import stockbot.entry.conviction as conviction

    for name in ("ContextMultParams", "ContextMultipliers", "context_multipliers",
                 "load_context_mult_params"):
        assert not hasattr(conviction, name), f"구 곱수 체인 잔존: {name}"
    leftovers: list[str] = []
    for py in _RUNTIME.rglob("*.py"):
        if "context_multipliers(" in py.read_text(encoding="utf-8"):
            leftovers.append(str(py.relative_to(_REPO_ROOT)))
    assert leftovers == [], f"context_multipliers 참조가 남았다: {leftovers}"


def test_final_size_multiplier_absent_axes_are_neutral():
    """부재 = 1.0(honest-absent). 부재를 벌점으로 날조하지 않는다."""
    mult, bd = final_size_multiplier(SizeMultInputs())
    assert mult == 1.0
    assert bd["rr_mult"] == bd["market_band_mult"] == bd["drawdown_mult"] == 1.0
    assert bd["streak_mult"] == bd["regime_mult"] == bd["overheat_mult"] == 1.0


def test_grade_axis_absent_is_neutral_but_corrupt_is_clamped_low():
    """부재(None) = 1.0 중립 · **불량**(NaN/0/음수) = 체인 하한 + 경고.

    구 코드는 둘을 같은 1.0 으로 강등해, 깨진 conviction 이 정상 B 등급과 구별 불가한 크기로
    발주됐다(원칙 D — 손상을 정상으로 강등 금지).
    """
    assert final_size_multiplier(SizeMultInputs(grade_mult=None))[1]["grade_mult"] == 1.0
    lo = SizeMultParams().chain_clamp_lo
    for bad in (float("nan"), 0.0, -1.0, float("inf")):
        mult, bd = final_size_multiplier(SizeMultInputs(grade_mult=bad))
        assert bd["grade_mult"] == lo, bad
        assert mult == lo, bad


def test_grade_axis_invalid_is_logged_not_silent(caplog):
    import logging

    with caplog.at_level(logging.WARNING):
        final_size_multiplier(SizeMultInputs(grade_mult=float("nan")))
    assert "size_mult_grade_invalid" in [r.getMessage() for r in caplog.records]


def test_final_size_multiplier_document_four_new_axes():
    """`STRATEGY.md` 가 선언만 하고 코드에 없던 4곱수(rr·market_band·dd·streak)가 실제로 곱해진다."""
    # §5-1 RR: [1.5, 3.0) = 0.5x · >= 3.0 = 중립.
    assert final_size_multiplier(SizeMultInputs(rr_ratio=2.0))[1]["rr_mult"] == 0.5
    assert final_size_multiplier(SizeMultInputs(rr_ratio=3.0))[1]["rr_mult"] == 1.0
    # < 1.5 는 RiskEngine 절대 floor 소관 — 여기서 이중 처벌하지 않는다.
    assert final_size_multiplier(SizeMultInputs(rr_ratio=1.2))[1]["rr_mult"] == 1.0
    # §1 KR:US 배분 밴드: 이탈(False)만 감쇠, 미상(None)은 중립.
    assert final_size_multiplier(SizeMultInputs(market_band_ok=False))[1]["market_band_mult"] == 0.5
    assert final_size_multiplier(SizeMultInputs(market_band_ok=True))[1]["market_band_mult"] == 1.0
    # §8 누적 DD 8% 초과 → 0.5x(차단 아님).
    # 경계는 ``portfolio_gates.cumulative_drawdown_breached``(``>=``)와 같다 — 정확히 8.00% 에서
    # 경고·회고 의제는 나는데 크기만 1.0× 로 남으면 §8 이 한 숫자로 말하는 규칙이 두 숫자가 된다.
    assert final_size_multiplier(SizeMultInputs(cumulative_drawdown_pct=8.0))[1]["drawdown_mult"] == 0.5
    assert final_size_multiplier(SizeMultInputs(cumulative_drawdown_pct=7.99))[1]["drawdown_mult"] == 1.0
    assert final_size_multiplier(SizeMultInputs(cumulative_drawdown_pct=8.1))[1]["drawdown_mult"] == 0.5
    # §8 5연패 → 0.5x.
    assert final_size_multiplier(SizeMultInputs(loss_streak=4))[1]["streak_mult"] == 1.0
    assert final_size_multiplier(SizeMultInputs(loss_streak=5))[1]["streak_mult"] == 0.5


def test_final_size_multiplier_regime_and_vol_axes():
    """STR-3 이관(구 ``entry.conviction.context_multipliers`` 테스트): 레짐·vol-targeting 축.

    레짐은 **이 함수 한 곳**에서만 곱해진다(등급 축과 이중계상 금지). BREAKOUT: bear 0.6 /
    sideways 0.8 / bull 1.0. 비-BREAKOUT: bear 0.8 / sideways 0.9. archetype 미상 = 1.0(정직 중립).
    """
    def _regime(archetype, state):
        return final_size_multiplier(
            SizeMultInputs(archetype=archetype, regime_state=state)
        )[1]["regime_mult"]

    assert _regime("BREAKOUT", "bear") == 0.6
    assert _regime("BREAKOUT", "sideways") == 0.8
    assert _regime("BREAKOUT", "bull") == 1.0
    assert _regime("PULLBACK", "bear") == 0.8
    assert _regime("PULLBACK", "sideways") == 0.9
    assert _regime(None, "bear") == 1.0          # 미등록 playbook = 감쇠 날조 금지

    def _vol(pct):
        return final_size_multiplier(
            SizeMultInputs(realized_vol_annual_pct=pct)
        )[1]["vol_mult"]

    assert _vol(24.0) == 0.5   # target 12 / realized 24 = 0.5(하한 클램프)
    assert _vol(6.0) == 1.5    # 2.0 → 상한 1.5
    assert _vol(None) == 1.0


def test_final_size_multiplier_overheat_axis():
    """STR-3 이관: RSI 과열 감쇠(<=start 1.0 · >=full floor · 사이 선형)."""
    def _oh(rsi):
        return final_size_multiplier(SizeMultInputs(rsi_14=rsi))[1]["overheat_mult"]

    assert _oh(None) == 1.0                    # 부재 = 중립
    assert _oh(65.0) == 1.0                    # start(70) 미만 = 중립
    assert _oh(70.0) == 1.0                    # 경계 = 중립
    assert _oh(85.0) == pytest.approx(0.6)     # full = floor
    assert _oh(95.0) == pytest.approx(0.6)     # full 초과 = floor(클램프)
    assert _oh(77.5) == pytest.approx(0.8)     # 중앙 = 1.0 - 0.5*(1-0.6)
    # 과열은 최종배수에 접힌다: A급 1.5 x overheat 0.6 = 0.9.
    mult, _bd = final_size_multiplier(SizeMultInputs(grade_mult=1.5, rsi_14=85.0))
    assert mult == pytest.approx(0.9)


def test_size_mult_params_soft_only_floors_are_enforced():
    """STR-3 이관: 레짐 감쇠 하한 0.5(하드 게이트化 금지) · 과열 floor (0,1] 검증."""
    with pytest.raises(ValueError):
        SizeMultParams(regime_mult_bear_breakout=0.3)
    with pytest.raises(ValueError):
        SizeMultParams(regime_mult_sideways_breakout=0.3)
    with pytest.raises(ValueError):
        SizeMultParams(rsi_overheat_start=85.0, rsi_overheat_full=70.0)
    with pytest.raises(ValueError):
        SizeMultParams(overheat_mult_floor=0.0)
    with pytest.raises(ValueError):
        SizeMultParams(overheat_mult_floor=1.5)


def test_final_size_multiplier_clamp_is_unchanged():
    """체인 clamp [0.25, 2.0] 현행 유지 — 곱수는 0 이 될 수 없다(하드 차단은 A계열 게이트만)."""
    low, bd_low = final_size_multiplier(
        SizeMultInputs(
            grade_mult=0.5, archetype="BREAKOUT", regime_state="bear", rsi_14=90.0,
            rr_ratio=2.0, market_band_ok=False, cumulative_drawdown_pct=20.0, loss_streak=9,
        )
    )
    assert low == 0.25 and bd_low["raw_multiplier"] < 0.25
    high, bd_high = final_size_multiplier(
        SizeMultInputs(grade_mult=1.5, realized_vol_annual_pct=6.0)  # vol_mult clamp 1.5 → 2.25
    )
    assert high == 2.0 and bd_high["raw_multiplier"] == pytest.approx(2.25)


def test_regime_damping_needs_a_known_archetype():
    """archetype 미상(미등록 playbook) = 감쇠 없음(감쇠 날조 금지 · 구 spec-None 거동 보존)."""
    assert final_size_multiplier(
        SizeMultInputs(archetype=None, regime_state="bear")
    )[1]["regime_mult"] == 1.0
    assert final_size_multiplier(
        SizeMultInputs(archetype="PULLBACK", regime_state="bear")
    )[1]["regime_mult"] == 0.8


def test_plan_rr_ratio_refuses_to_fabricate():
    assert plan_rr_ratio(100.0, 90.0, 130.0) == pytest.approx(3.0)
    assert plan_rr_ratio(None, 90.0, 130.0) is None      # 좌표 결손
    assert plan_rr_ratio(100.0, 100.0, 130.0) is None    # 리스크 0
    assert plan_rr_ratio(100.0, 90.0, 95.0) is None      # 목표가 진입 아래


def test_load_size_mult_params_reads_the_legacy_env_keys_plus_four_new():
    class _S:
        def __init__(self, d):
            self._d = d

        def get_float(self, key, default):
            return float(self._d.get(key, default))

        def get_int(self, key, default):
            return int(self._d.get(key, default))

    p = load_size_mult_params(_S({
        "VOL_TARGET_ANNUAL_PCT": 10.0,       # 구 키(운영 env 무변경)
        "REGIME_MULT_BEAR_OTHER": 0.7,
        "RR_SIZE_MULT": 0.4,
        "MARKET_BAND_SIZE_MULT": 0.6,
        "DRAWDOWN_SIZE_MULT_TRIGGER_PCT": 5.0,
        "LOSS_STREAK_SIZE_MULT_TRIGGER": 3,
    }))
    assert p.vol_target_annual_pct == 10.0 and p.regime_mult_bear_other == 0.7
    assert p.rr_mult_band == 0.4 and p.market_band_mult == 0.6
    assert p.drawdown_trigger_pct == 5.0 and p.loss_streak_trigger == 3


def test_soft_multiplier_bounds_are_boot_fail_loud():
    with pytest.raises(ValueError, match="rr_mult_band"):
        SizeMultParams(rr_mult_band=1.5)       # > 1 = 벌점이 증액(모순)
    with pytest.raises(ValueError, match="market_band_mult"):
        SizeMultParams(market_band_mult=0.0)   # 0 = 하드 차단(A계열 소관)
    with pytest.raises(ValueError, match="loss_streak_trigger"):
        SizeMultParams(loss_streak_trigger=0)


# ======================================================================================
# STR-16 — SWING 60거래일 보유 상한 hard exit
# ======================================================================================










def test_holding_limit_has_its_own_exit_reason_not_time_stop():
    """보유 상한은 time-stop 과 **다른 코호트 축**이다(``position/time_stop.py`` 선언과 정합).

    time-stop = "한 번도 안 움직였다"(정체 ∧ MFE 미달 조건부) · 보유 상한 = "SWING 지평이 만료됐다"
    (무조건 달력 상한). 한 어휘로 접으면 둘의 net-R 을 나눠 볼 수 없다.
    """
    from stockbot.learning.exit_attribution.exit_reason_map import map_exit_reason
    from stockbot.shared.contracts.trade_journal import ExitReason, ExitTier

    cls = map_exit_reason("holding_limit", 90.0, 90.0)
    assert (cls.exit_reason, cls.exit_tier) == (ExitReason.HOLDING_LIMIT, ExitTier.FINAL)
    assert map_exit_reason("time_stop", 90.0, 90.0).exit_reason is ExitReason.TIME_STOP








def test_trading_days_held_resolver_is_honest_about_unknowns():
    from stockbot.position.time_stop import resolve_trading_days_held

    assert resolve_trading_days_held("2026-09-01", "2026-09-15") == 10  # XKRX 거래일
    assert resolve_trading_days_held(None, "2026-09-15") is None        # 진입 거래일 미스탬프
    assert resolve_trading_days_held("2026-09-01", None) is None        # 오늘 거래일 미상
    assert resolve_trading_days_held("2026-09-15", "2026-09-01") is None  # 시계 역행 = 결함
