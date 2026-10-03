"""S3-b 서킷·안전 — `STRATEGY.md` §8 "차단 vs 경고" 계약 테스트.

STR-5  누적 DD = 차단이 아니라 **경고 + 사이징 0.5× + 회고 의제 원장**
STR-5  일손실 = 당일 신규 진입 정지(유지) + kill auto-trip 의 **다음 거래일 개장 자동 해제**
STR-15 kill/일손실 발동 시 미체결 BUY 전량 취소 + 취소 확인 전 상태 전이 금지
STR-15 시세 stale 5/15/30분 단계 보호
"""
from __future__ import annotations

import pytest

from stockbot.risk.models import PortfolioState
from stockbot.shared.quant.risk_sizer import SizeMultInputs, final_size_multiplier

# ── STR-5 ① 누적 DD 경고화 ────────────────────────────────────────────────────────


def test_cumulative_drawdown_downsizes_instead_of_blocking():
    """차단 대신 사이징 0.5×(`final_size_multiplier` dd 축) — STRATEGY §8."""
    _mult, breakdown = final_size_multiplier(SizeMultInputs(cumulative_drawdown_pct=12.0))
    assert breakdown["drawdown_mult"] == 0.5


def test_portfolio_state_has_no_drawdown_axis():
    """DD 는 더 이상 RiskEngine 입력이 아니다(사이징·경고 축으로 이동)."""
    with pytest.raises(TypeError):
        PortfolioState(
            kill_switch_active=False,
            daily_pnl_pct=0.0,
            open_symbols=frozenset(),
            account_equity=1.0,
            data_quality_status="OK",
            cumulative_drawdown_pct=12.0,
        )
