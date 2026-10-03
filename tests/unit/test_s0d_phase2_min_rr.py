"""S0D Phase2 T-3 — 최소 R:R 게이트 회귀 가드.

설계 SSOT = flow/13_strategies/S0D_dynamic_plan/plan/02_dynamic_trading_program.md §3 T-3.
문헌 §4: 데이 2:1·스윙 3:1. target=None(트레일 모드) 면제(fail-open). 판정식 SSOT =
portfolio_gates.rr_too_low(order_loop RiskEngine·shadow 공통). target = candidate persisted
scenario_target(재계산 금지·결정론).
"""
from __future__ import annotations

from stockbot.risk.portfolio_gates import rr_too_low


# ═══════════════════════════════════════ 공유 판정식 rr_too_low (branch table)
# STR-3(2026-09-15): 단타 폐기로 sleeve(DAY/SWING) 분기가 사라져 최소 R:R 은 호출부가 넘기는
# 단일 값(``RiskParams.min_rr_swing``)이다 — style 인자·DAY 최소값도 함께 삭제됐다.
def test_rr_too_low_blocks_below_min():
    # 최소 3.0. entry 10000·stop 9500(R=500)·target 11000(rr=2.0) → 2.0<3.0 → True(REJECT).
    assert rr_too_low(10_000.0, 9_500.0, 11_000.0, min_rr=3.0)
    # target 11500 → rr=3.0 정확히 최소 = 통과(< 판정, 등호 미포함).
    assert not rr_too_low(10_000.0, 9_500.0, 11_500.0, min_rr=3.0)


def test_rr_too_low_trail_mode_exempt():
    # target None = 트레일 모드 → 면제(fail-open·명시). 아무리 stop 이 넓어도 REJECT 안 함.
    assert not rr_too_low(10_000.0, 5_000.0, None, min_rr=3.0)


def test_rr_too_low_no_op_on_invalid_inputs():
    # 판정 불가 no-op(False): entry<=0 · stop None · stop>=entry · target<=entry · target 비유한.
    assert not rr_too_low(0.0, 9_500.0, 11_000.0, min_rr=3.0)
    assert not rr_too_low(10_000.0, None, 11_000.0, min_rr=3.0)
    assert not rr_too_low(10_000.0, 10_500.0, 11_000.0, min_rr=3.0)
    assert not rr_too_low(10_000.0, 9_500.0, 9_800.0, min_rr=3.0)   # target<entry
    assert not rr_too_low(10_000.0, 9_500.0, float("inf"), min_rr=3.0)
    assert not rr_too_low(10_000.0, 9_500.0, float("nan"), min_rr=3.0)
