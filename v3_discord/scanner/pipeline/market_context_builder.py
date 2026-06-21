"""market_context_builder — scan-level MarketContext 단일 생산자 (flow/03 market_context 레이어).

1차 PR: 기존 단일 KR market_breadth snapshot 을 board별 BoardContext 로 구조화.
2단계: board별 index OHLCV → trend_state/volatility_state/composite_regime + raw metrics(provenance 동결).
★ scan_orchestrator 의 breadth_health 단일 문자열을 대체·확장 — market_regime(str)은 병행 유지
(RG-M1 breadth_cohort 보존), MarketContext 는 그 superset 으로 provenance.market_context 에 stamp.
board sub-state 는 measure-first(랭킹 무영향·hard gate 아님). 설계 = flow/03/plan/00_layer_design.md §1.3
+ 02_substate_impl.md. kr_flow/sector/theme/microstructure sub-state 는 후속(provider 가용 시).
"""

from __future__ import annotations

from typing import TYPE_CHECKING

from common.contracts.market_context import BoardContext, MarketContext
from common.quant.market_regime import (
    compute_composite_regime,
    compute_trend_state,
    compute_volatility_state,
)

if TYPE_CHECKING:
    from collections.abc import Sequence

    from common.market_data.daily_bar import DailyBar
    from v3_discord.scanner.market_breadth import MarketBreadthSnapshot

# health(STRONG/NORMAL/WEAK/DETERIORATING) → breadth_state. NORMAL 은 4종(broad_strength/
# narrow_strength/broad_weakness/washout_rebound) 어디에도 안 맞는 중립이라 None.
# DETERIORATING(top집중+sub-normal) = 좁은 강세("지수↑·종목↓") = narrow_strength.
# washout_rebound(반등 패턴)는 현 breadth 로 판정 불가 → 후속.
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
    *,
    kospi_index_bars: Sequence[DailyBar] | None = None,
    kosdaq_index_bars: Sequence[DailyBar] | None = None,
) -> MarketContext:
    """단일 KR breadth + (선택) board별 index OHLCV → MarketContext.

    index_bars 미제공 시 trend/vol/composite 는 None — 1차 PR(breadth-only)과 byte-identical
    provenance(랭킹-inert). index_bars 제공 시 board별 trend_state/volatility_state/composite_regime +
    raw metrics(provenance 동결) 채움. board sub-state 는 measure-first(랭킹 무영향·hard gate 아님).
    완료봉만 넘길 것(look-ahead-safe — 호출자 보장).
    """
    kospi = _board_context(breadth, kospi_index_bars, "KOSPI")
    kosdaq = _board_context(breadth, kosdaq_index_bars, "KOSDAQ")
    sources: dict[str, str] = {}
    if breadth is not None:
        sources["breadth"] = "market_breadth(KR통합)"
    if kospi_index_bars is not None or kosdaq_index_bars is not None:
        sources["index_regime"] = "krx_index_ohlcv"
    return MarketContext(
        asof_session=asof_session,
        computed_at_utc=computed_at_utc,
        kospi=kospi,
        kosdaq=kosdaq,
        data_sources=sources,
    )


def _board_context(
    breadth: MarketBreadthSnapshot | None,
    index_bars: Sequence[DailyBar] | None,
    board_name: str,
) -> BoardContext:
    """board 1개의 맥락: breadth(공통) + index regime(board별 index_bars). 결손=None(data-honest)."""
    trend_state: str | None = None
    volatility_state: str | None = None
    composite: str | None = None
    trend_metrics: dict | None = None
    vol_metrics: dict | None = None
    n_index = 0
    if index_bars is not None:
        tr = compute_trend_state(index_bars)
        if tr is not None:
            trend_state, tm = tr
            trend_metrics = tm.to_dict()
            n_index += 1
        vr = compute_volatility_state(index_bars, board=board_name)
        if vr is not None:
            volatility_state, vm = vr
            vol_metrics = vm.to_dict()
            n_index += 1
        composite = compute_composite_regime(trend_state, volatility_state)

    if breadth is None:
        n_breadth = 0
        breadth_state: str | None = None
        adr: float | None = None
    else:
        n_breadth = 1
        breadth_state = _BREADTH_STATE.get(breadth.health)
        adr = breadth.advance_decline_ratio

    return BoardContext(
        microstructure="unknown",  # KIS vi_cls_code probe 미배선 (후속)
        confidence=(n_breadth + n_index) / _N_SUB_STATES,
        breadth_state=breadth_state,
        advance_decline_ratio=adr,
        trend_state=trend_state,
        volatility_state=volatility_state,
        composite_regime=composite,
        trend_metrics=trend_metrics,
        vol_metrics=vol_metrics,
    )
