"""market_context_builder — scan-level MarketContext 단일 생산자 (flow/03 market_context 레이어).

1차 PR: 기존 단일 KR market_breadth snapshot 을 board별 BoardContext 로 구조화.
2단계: board별 index OHLCV → trend_state/volatility_state/composite_regime, board별 투자자 순매수 →
kr_flow_state, + raw metrics(provenance 동결). ★ scan_orchestrator 의 breadth_health 단일 문자열을
대체·확장 — market_regime(str)은 병행 유지(RG-M1 breadth_cohort 보존), MarketContext 는 그 superset 으로
provenance.market_context 에 stamp. board sub-state 는 soft cohort 축(랭킹 무영향·hard gate 아님).
설계 = flow/03/plan/00_layer_design.md §1.3 + 02_substate_impl.md. sector/theme/microstructure 는 후속.
"""

from __future__ import annotations

from typing import TYPE_CHECKING

from trade.shared.contracts.market_context import BoardContext, MarketContext
from trade.shared.quant.market_regime import (
    compute_composite_regime,
    compute_kr_flow_state,
    compute_market_posture,
    compute_trend_state,
    compute_volatility_state,
)

if TYPE_CHECKING:
    from collections.abc import Sequence

    from trade.observe.market_context.market_breadth import MarketBreadthSnapshot
    from trade.shared.contracts.daily_bar import DailyBar
    from trade.strategy.signals.flow_signals.supply_flow import InvestorFlowDay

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


_FLOW_CACHE: dict[str, tuple[float, dict]] = {}


def load_board_flow_state(snapshot_path, board: str = "kospi") -> str | None:
    """R3: surface_snapshot 의 board kr_flow_state 직독(mtime 캐시·부재/파손 = None inert).

    manage 유효 레짐(effective_manage_regime 3번째 입력) 소비 전용 — flow 는 일 단위 EOD 데이터라
    스캔이 갱신한 스냅샷 투영을 읽는 것이 정직(거울 정합·재계산 0). fail-open: None = trend 그대로.
    """
    if snapshot_path is None:
        return None
    try:
        from pathlib import Path as _P

        from trade.shared.utils.atomic_json import read_json_or_none

        pth = _P(snapshot_path)
        mtime = pth.stat().st_mtime
        key = str(pth)
        hit = _FLOW_CACHE.get(key)
        if hit is None or hit[0] != mtime:
            raw = read_json_or_none(pth)
            _FLOW_CACHE[key] = (mtime, raw if isinstance(raw, dict) else {})
        snap = _FLOW_CACHE[key][1]
        mc = (snap.get("candidates") or {}).get("market_context") or {}
        fs = (mc.get(board) or {}).get("kr_flow_state")
        return fs if isinstance(fs, str) and fs else None
    except (OSError, ValueError, AttributeError, TypeError):
        # 감사 R2~R5 S2: 중첩 wrong-type(valid-JSON 이나 dict 아님)도 fail-open — kill_switch
        # fail-safe read 패턴 정합·같은 배치 load_us_event_soon(broad except)와 일치.
        return None


def build_market_context(
    breadth: MarketBreadthSnapshot | None,
    asof_session: str,
    computed_at_utc: str,
    *,
    kospi_index_bars: Sequence[DailyBar] | None = None,
    kosdaq_index_bars: Sequence[DailyBar] | None = None,
    kospi_flow_days: Sequence[InvestorFlowDay] | None = None,
    kosdaq_flow_days: Sequence[InvestorFlowDay] | None = None,
) -> MarketContext:
    """단일 KR breadth + (선택) board별 index OHLCV·투자자 순매수 → MarketContext.

    index_bars/flow_days 미제공 시 해당 sub-state 는 None — 1차 PR(breadth-only)과 byte-identical
    provenance(랭킹-inert). 제공 시 board별 trend/vol/composite·kr_flow + raw metrics(provenance 동결) 채움.
    board sub-state 는 soft cohort 축(랭킹 무영향·hard gate 아님). 완료봉/완결일만 넘길 것(look-ahead-safe).
    """
    kospi = _board_context(breadth, kospi_index_bars, kospi_flow_days, "KOSPI")
    kosdaq = _board_context(breadth, kosdaq_index_bars, kosdaq_flow_days, "KOSDAQ")
    sources: dict[str, str] = {}
    if breadth is not None:
        sources["breadth"] = "market_breadth(KR통합)"
    if kospi_index_bars is not None or kosdaq_index_bars is not None:
        sources["index_regime"] = "krx_index_ohlcv"
    if kospi_flow_days is not None or kosdaq_flow_days is not None:
        sources["investor_flow"] = "krx_investor_flow"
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
    flow_days: Sequence[InvestorFlowDay] | None,
    board_name: str,
) -> BoardContext:
    """board 1개의 맥락: breadth(공통) + index regime + 수급(board별). 결손=None(data-honest)."""
    trend_state: str | None = None
    volatility_state: str | None = None
    composite: str | None = None
    trend_metrics: dict | None = None
    vol_metrics: dict | None = None
    posture: str | None = None
    posture_metrics: dict | None = None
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
        # 다층 국면(owner 2026-07-19): 장기 trend x 단기 방향 → 행동 자세. trend 미분류 = None(honest).
        pr = compute_market_posture(index_bars, trend_state)
        if pr is not None:
            posture, pm = pr
            posture_metrics = pm.to_dict()

    kr_flow_state: str | None = None
    flow_metrics: dict | None = None
    foreign_net_z20: float | None = None
    n_flow = 0
    if flow_days:
        foreign_nets = [d.foreign_net for d in flow_days]
        inst_nets = [d.inst_net for d in flow_days]
        fr = compute_kr_flow_state(foreign_nets, inst_nets)
        if fr is not None:
            kr_flow_state, fm = fr
            flow_metrics = fm.to_dict()
            foreign_net_z20 = fm.foreign_net_z20
            n_flow = 1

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
        confidence=(n_breadth + n_index + n_flow) / _N_SUB_STATES,
        breadth_state=breadth_state,
        advance_decline_ratio=adr,
        trend_state=trend_state,
        volatility_state=volatility_state,
        composite_regime=composite,
        trend_metrics=trend_metrics,
        vol_metrics=vol_metrics,
        posture=posture,
        posture_metrics=posture_metrics,
        kr_flow_state=kr_flow_state,
        foreign_net_z20=foreign_net_z20,
        flow_metrics=flow_metrics,
    )
