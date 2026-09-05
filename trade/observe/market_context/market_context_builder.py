"""market_context_builder — scan-level MarketContext 단일 생산자 (flow/03 market_context 레이어).

1차 PR: 기존 단일 KR market_breadth snapshot 을 board별 BoardContext 로 구조화.
2단계: board별 index OHLCV → trend_state/volatility_state/composite_regime, board별 투자자 순매수 →
kr_flow_state, + raw metrics(provenance 동결). ★ scan_orchestrator 의 breadth_health 단일 문자열을
대체·확장 — market_regime(str)은 병행 유지(RG-M1 breadth_cohort 보존), MarketContext 는 그 superset 으로
provenance.market_context 에 stamp. board sub-state 는 soft cohort 축(랭킹 무영향·hard gate 아님).
설계 = flow/03/plan/00_layer_design.md §1.3 + 02_substate_impl.md. sector/theme/microstructure 는 후속.

SH-8.9(owner 2026-07-22 "비어있으면 알아서 채워넣게 해야하는거 아니야?"): ``build_market_context``
는 이제까지 scan_orchestrator 안에서만 호출됐다 — 스캔이 안 돌면(재기동 직후·야간) 계산할 데이터
(index_history_cache_path 캐시에 264봉 이상)가 이미 있어도 아무도 계산을 안 시켜 "오늘의 판"이 구조적
으로 빈칸이었다. 아래 ``refresh_market_context_cache_fallback``가 스캔-비의존 데몬 진입점이다 — 저장된
지수 캐시만으로(네트워크 fetch 0) 같은 builder 를 호출해 별도 경로(``market_context_fallback_path``)에
영속한다. 후보 파일에 market_context 가 있으면 그쪽이 항상 우선(surface_export._read_market_context 가
후보 파일 부재/공백일 때만 이 폴백을 읽는다 — 스캔 시점 사실이 캐시-재계산보다 정확).
"""

from __future__ import annotations

import logging
from datetime import datetime
from typing import TYPE_CHECKING

from trade.shared.contracts.market_context import BoardContext, MarketContext
from trade.shared.quant.market_regime import (
    compute_composite_regime,
    compute_kr_flow_state,
    compute_market_posture,
    compute_trend_state,
    compute_volatility_state,
)
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.time_utils import market_trading_date, utc_now_iso

if TYPE_CHECKING:
    from collections.abc import Sequence
    from pathlib import Path

    from trade.observe.market_context.market_breadth import MarketBreadthSnapshot
    from trade.shared.contracts.daily_bar import DailyBar
    from trade.strategy.signals.flow_signals.supply_flow import InvestorFlowDay

logger = logging.getLogger(__name__)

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


#: 스냅샷 파일 신원 → **보드별 kr_flow_state 문자열만**. 파싱 dict 전체를 들고 있지 않는다
#: (S13: 표면 스냅샷은 실측 170MB 라 파싱 dict 를 상주시키면 이 한 문자열을 위해 프로세스가
#: 수백 MB 를 붙들었다 — observe/order 두 루프가 각자 하나씩). 파싱 자체는 파일이 바뀔 때만
#: 하고, 파싱 결과는 아래 추출 뒤 즉시 버린다.
_FLOW_CACHE: dict[str, tuple[tuple[int, int], dict[str, str]]] = {}


def _board_flow_states(raw: object) -> dict[str, str]:
    """스냅샷 문서 → ``{board: kr_flow_state}``. 모양이 다르면 빈 dict(모름 = 결측·날조 0)."""
    if not isinstance(raw, dict):
        return {}
    candidates = raw.get("candidates")
    context = candidates.get("market_context") if isinstance(candidates, dict) else None
    if not isinstance(context, dict):
        return {}
    states: dict[str, str] = {}
    for name, block in context.items():
        if not isinstance(block, dict):
            continue
        value = block.get("kr_flow_state")
        if isinstance(value, str) and value:
            states[str(name)] = value
    return states


def load_board_flow_state(snapshot_path, board: str = "kospi") -> str | None:
    """R3: surface_snapshot 의 board kr_flow_state 직독(mtime 캐시·부재/파손 = None inert).

    manage 유효 레짐(effective_manage_regime 3번째 입력) 소비 전용 — flow 는 일 단위 EOD 데이터라
    스캔이 갱신한 스냅샷 투영을 읽는 것이 정직(거울 정합·재계산 0). fail-open: None = trend 그대로.

    캐시는 **필요한 문자열만** 담는다(:data:`_FLOW_CACHE`) — 파일이 안 바뀌면 재판독 0, 바뀌면
    한 번 파싱해 보드별 상태만 남기고 문서는 버린다.
    """
    if snapshot_path is None:
        return None
    try:
        from pathlib import Path as _P

        from trade.shared.utils.atomic_json import read_json_or_none

        pth = _P(snapshot_path)
        stat = pth.stat()
        # Windows can preserve the same coarse ``st_mtime`` across two immediate atomic/test
        # rewrites.  Nanosecond timestamp + size prevents returning a cached valid snapshot after
        # the file was replaced by a corrupt/different payload in the same clock tick.
        identity = (stat.st_mtime_ns, stat.st_size)
        key = str(pth)
        hit = _FLOW_CACHE.get(key)
        if hit is None or hit[0] != identity:
            _FLOW_CACHE[key] = (identity, _board_flow_states(read_json_or_none(pth)))
        return _FLOW_CACHE[key][1].get(board)
    except (OSError, ValueError, AttributeError, TypeError):
        # 감사 R2~R5 S2: 중첩 wrong-type(valid-JSON 이나 dict 아님)도 fail-open — 이 함수는
        # 관리 레짐의 보조 관측만 공급하므로 손상 스냅샷은 결측(None)으로 두고 평가 루프를 막지 않는다.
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
    kospi_flow_source: str | None = None,
    kosdaq_flow_source: str | None = None,
) -> MarketContext:
    """단일 KR breadth + (선택) board별 index OHLCV·투자자 순매수 → MarketContext.

    index_bars/flow_days 미제공 시 해당 sub-state 는 None — 1차 PR(breadth-only)과 byte-identical
    provenance(랭킹-inert). 제공 시 board별 trend/vol/composite·kr_flow + raw metrics(provenance 동결) 채움.
    board sub-state 는 soft cohort 축(랭킹 무영향·hard gate 아님). 완료봉/완결일만 넘길 것(look-ahead-safe).
    """
    kospi = _board_context(
        breadth, kospi_index_bars, kospi_flow_days, "KOSPI", kospi_flow_source
    )
    kosdaq = _board_context(
        breadth, kosdaq_index_bars, kosdaq_flow_days, "KOSDAQ", kosdaq_flow_source
    )
    sources: dict[str, str] = {}
    if breadth is not None:
        sources["breadth"] = "market_breadth(KR통합)"
    if kospi_index_bars is not None or kosdaq_index_bars is not None:
        sources["index_regime"] = "kis_index_cache(SH-8.11) / krx 폴백"
    if kospi_flow_days is not None or kosdaq_flow_days is not None:
        sources["investor_flow"] = "kis_market_investor(FHPTJ04040000)"
    # SH-8.16(owner 2026-07-22): 레짐이 **아예 비었으면**(breadth·index·flow 세 축 모두 두 board 다
    # 결손 → 표시할 판이 없음) 껍데기 대신 사유를 남긴다. 한 축이라도 실값이면 None(정상 산출 —
    # 정상 case 는 to_dict 에서 blank_reason 생략돼 byte-identical). "왜 비었는지"는 소스 provider 의
    # blank_reasons/로그에 상세가 있고(KIS·KRX 어디서 죽었는지), 여기는 그 상위 요약이다.
    blank_reason: str | None = None
    if not _has_any_regime_signal(kospi) and not _has_any_regime_signal(kosdaq):
        blank_reason = (
            "시장 레짐 미산출 — breadth·지수 일봉·투자자 수급 입력이 두 board 모두 결손"
            "(스캔 데이터 소스 실패 또는 캐시 미충전). 상세 사유는 board_context provider "
            "blank_reasons/로그 참조."
        )
    return MarketContext(
        asof_session=asof_session,
        computed_at_utc=computed_at_utc,
        kospi=kospi,
        kosdaq=kosdaq,
        data_sources=sources,
        blank_reason=blank_reason,
    )


def _has_any_regime_signal(board: BoardContext) -> bool:
    """board 에 표시 가능한 레짐 신호가 하나라도 있는가(breadth/trend/vol/composite/kr_flow)."""
    return any(
        getattr(board, attr) is not None
        for attr in ("breadth_state", "trend_state", "volatility_state",
                     "composite_regime", "kr_flow_state")
    )


def _board_context(
    breadth: MarketBreadthSnapshot | None,
    index_bars: Sequence[DailyBar] | None,
    flow_days: Sequence[InvestorFlowDay] | None,
    board_name: str,
    flow_source: str | None,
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
    flow_asof_session: str | None = None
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
            try:
                flow_asof_session = datetime.strptime(
                    max(day.date for day in flow_days), "%Y%m%d"
                ).date().isoformat()
            except (TypeError, ValueError):
                # A classified series without an exact source date must not be presented as current.
                flow_asof_session = None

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
        flow_asof_session=flow_asof_session,
        flow_source=flow_source if n_flow and isinstance(flow_source, str) else None,
        foreign_net_z20=foreign_net_z20,
        flow_metrics=flow_metrics,
    )


# ── SH-8.9 스캔-비의존 폴백 ────────────────────────────────────────────────────────────────
# env MARKET_CONTEXT_FALLBACK_SEC 로 조정 가능(러너 스케줄러 폴 주기). 지수 캐시는 완료봉(일봉)만
# 갱신되므로 60s 폴은 과함 — fingerprint 로 무변경 재계산은 skip 되지만, 스레드 자체의 기본 주기는
# 낮춰(5분) 불필요한 파일 I/O 를 아낀다. 값은 owner 조정 전 임시 상수(SSOT=이 자리 하나).
DEFAULT_MARKET_CONTEXT_FALLBACK_POLL_SEC = 300.0


def _index_bars_from_cache(state_dir: str | Path, market: str) -> list[DailyBar]:
    """저장된 지수 캐시(index_history_cache_path) → 시간오름차순 DailyBar[]. 네트워크 0(read-only)."""
    from trade.observe.market_context.krx_index_history import cache_to_bars, load_cache
    from trade.shared.paths import index_history_cache_path

    cache = load_cache(index_history_cache_path(market, state_dir))
    return cache_to_bars(cache)


def refresh_market_context_cache_fallback(
    state_dir: str | Path, *, now=None, board_context_provider=None,
) -> dict | None:
    """SH-8.9 데몬 진입점: 지수 캐시와 선택형 board 수급으로 MarketContext를 영속.

    ``board_context_provider``가 없으면 기존처럼 저장된 지수 캐시만 읽는다. 있으면 provider가 같은
    완료세션 anchor로 자른 지수와 KIS 시장 투자자 순매수를 함께 받아 ``kr_flow_state``까지 만든다.
    fingerprint에는 봉뿐 아니라 수급 최신일·행수·source도 포함하므로 지수가 그대로여도 수급이
    갱신되면 재계산한다. 절대 raise 하지 않는다(데몬 fail-soft 계약).

    반환 = 현재 폴백 dict(계산 실패/캐시 부재 = 구 폴백 유지 또는 None). ``source_fingerprint``·
    ``kospi_bar_count``·``kosdaq_bar_count``·``computed_at_utc`` 를 함께 영속해 표시층이 "언제·몇
    봉으로 계산됐는지" 정직 표기할 수 있게 한다(owner 2026-07-22: "실시간인지 과거인지 알 수 없다").
    """
    from trade.shared.paths import market_context_fallback_path

    out_path = market_context_fallback_path(state_dir)
    try:
        if board_context_provider is None:
            kospi_bars = _index_bars_from_cache(state_dir, "KOSPI")
            kosdaq_bars = _index_bars_from_cache(state_dir, "KOSDAQ")
            kospi_flow = kosdaq_flow = []
            provenance: dict[str, str] = {}
            blank_reasons: dict[str, str] = {}
        else:
            kospi_bars = list(board_context_provider.get_index_bars("KOSPI") or ())
            kosdaq_bars = list(board_context_provider.get_index_bars("KOSDAQ") or ())
            kospi_flow = list(board_context_provider.get_investor_flow("KOSPI") or ())
            kosdaq_flow = list(board_context_provider.get_investor_flow("KOSDAQ") or ())
            provenance = dict(getattr(board_context_provider, "provenance", {}) or {})
            blank_reasons = dict(
                getattr(board_context_provider, "blank_reasons", {}) or {}
            )
        fp = (
            f"kospi:{kospi_bars[-1].date if kospi_bars else None}:{len(kospi_bars)}"
            f"|kosdaq:{kosdaq_bars[-1].date if kosdaq_bars else None}:{len(kosdaq_bars)}"
            f"|flow:kospi:{kospi_flow[-1].date if kospi_flow else None}:{len(kospi_flow)}:"
            f"{provenance.get('KOSPI')}"
            f"|kosdaq:{kosdaq_flow[-1].date if kosdaq_flow else None}:{len(kosdaq_flow)}:"
            f"{provenance.get('KOSDAQ')}"
        )
        cached = read_json_or_none(out_path)
        if isinstance(cached, dict) and cached.get("source_fingerprint") == fp:
            return cached  # 캐시 불변 — 재계산 skip(interpretation_brief 동형 fingerprint 캐시)
        if not kospi_bars and not kosdaq_bars and not kospi_flow and not kosdaq_flow:
            # 계산할 입력 자체가 아직 없음 — honest: 새로 쓰지 않고 구 폴백(있으면) 유지.
            return cached if isinstance(cached, dict) else None
        newest_complete = max(
            (
                item.date
                for item in [*kospi_bars, *kosdaq_bars, *kospi_flow, *kosdaq_flow]
            ),
            default=None,
        )
        asof_session = (
            datetime.strptime(newest_complete, "%Y%m%d").date().isoformat()
            if newest_complete is not None
            else market_trading_date("KR", now)
        )
        mc = build_market_context(
            None,
            asof_session=asof_session,
            computed_at_utc=utc_now_iso(),
            kospi_index_bars=kospi_bars or None,
            kosdaq_index_bars=kosdaq_bars or None,
            kospi_flow_days=kospi_flow or None,
            kosdaq_flow_days=kosdaq_flow or None,
            kospi_flow_source=provenance.get("KOSPI"),
            kosdaq_flow_source=provenance.get("KOSDAQ"),
        ).to_dict()
        mc["source_fingerprint"] = fp
        mc["kospi_bar_count"] = len(kospi_bars)
        mc["kosdaq_bar_count"] = len(kosdaq_bars)
        if blank_reasons:
            mc["board_context_blank_reasons"] = blank_reasons
        write_json(out_path, mc)
        logger.info(
            "market_context_fallback: 재계산(kospi_bars=%d kosdaq_bars=%d)",
            len(kospi_bars), len(kosdaq_bars),
        )
        return mc
    except Exception as exc:  # 데몬 무중단 계약
        logger.warning("market_context_fallback refresh skipped (fail-soft): %s", exc)
        try:
            cached = read_json_or_none(out_path)
            return cached if isinstance(cached, dict) else None
        except Exception:
            return None
