"""market_context_builder — scan-level MarketContext 단일 생산자 (flow/03 Slice C).

1차 PR: 기존 단일 KR market_breadth snapshot 을 board별 BoardContext 로 구조화.
★ scan_orchestrator 의 breadth_health 단일 문자열(:396)을 대체·확장 — market_regime(str)은
병행 유지(RG-M1 breadth_cohort 보존), MarketContext 는 그 superset 으로 provenance.market_context
에 stamp. board별 provider · trend/vol/flow/sector/theme/microstructure sub-state 는 2단계 확장.
설계 = flow/03/plan/00_layer_design.md §1.3.
"""

from __future__ import annotations

from typing import TYPE_CHECKING

from common.contracts.market_context import BoardContext, MarketContext

if TYPE_CHECKING:
    from v3_discord.scanner.market_breadth import MarketBreadthSnapshot

# health(STRONG/NORMAL/WEAK/DETERIORATING) → breadth_state. NORMAL 은 4종(broad_strength/
# narrow_strength/broad_weakness/washout_rebound) 어디에도 안 맞는 중립이라 None.
# DETERIORATING(top집중+sub-normal) = 좁은 강세("지수↑·종목↓") = narrow_strength.
# washout_rebound(반등 패턴)는 현 breadth 로 판정 불가 → 2단계.
_BREADTH_STATE = {
    "STRONG": "broad_strength",
    "WEAK": "broad_weakness",
    "DETERIORATING": "narrow_strength",
}
# 7 sub-state: trend/volatility/breadth/kr_flow/sector_rotation/theme/microstructure (설계 §1.1).
_N_SUB_STATES = 7


def build_market_context(
    breadth: MarketBreadthSnapshot | None,
    asof_session: str,
    computed_at_utc: str,
) -> MarketContext:
    """단일 KR breadth → MarketContext (1차 PR).

    현 market_breadth_provider 는 KR 통합 단일 snapshot 만 주므로 board 분리는 아직 불가 —
    kospi/kosdaq 에 같은 breadth 를 stamp 하고 data_sources 에 KR통합임을 명시(data-honest).
    board별 분리 · 나머지 6 sub-state 는 2단계 확장(데이터 가용 시).
    """
    board = _board_from_breadth(breadth)
    sources = {"breadth": "market_breadth(KR통합)"} if breadth is not None else {}
    return MarketContext(
        asof_session=asof_session,
        computed_at_utc=computed_at_utc,
        kospi=board,
        kosdaq=board,
        data_sources=sources,
    )


def _board_from_breadth(breadth: MarketBreadthSnapshot | None) -> BoardContext:
    if breadth is None:
        # 결손: 미가용(data-honest) — microstructure unknown, confidence 0.
        return BoardContext(microstructure="unknown", confidence=0.0)
    return BoardContext(
        microstructure="unknown",  # KIS vi_cls_code probe 미배선 (2단계)
        confidence=1.0 / _N_SUB_STATES,  # breadth 1종만 가용 (1차)
        breadth_state=_BREADTH_STATE.get(breadth.health),
        advance_decline_ratio=breadth.advance_decline_ratio,
    )
