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

W6-e(2026-09-05): 그 폴백이 **breadth 축을 구조적으로 비운 채** 굳어 있었다 — 이 함수가
``build_market_context(None, ...)`` 로 breadth 를 통째로 None 으로 넘겼기 때문이다(실측 산출물
``data/state/market_context_fallback.json``: ``breadth_state``·``advance_decline_ratio``·
``above_ma200_pct``·``concentration_hhi``·``index_up_breadth_down`` 전부 null · confidence 2/7).
계산할 데이터는 이미 디스크에 있었다: per-date 전시장 OHLCV 캐시(``MarketOhlcvCache``) + 밸류
마스터 멤버십. 이제 ``krx_breadth_provider.build_breadth_from_cache`` 로 **네트워크 0** 으로
breadth 스냅샷과 보드별 내부지표(20/50/200일선 위 비율·52주 신고/신저·세션간 A/D·쏠림 HHI)를
만들어 채운다. 캐시가 전진했을 때만 재계산하도록 fingerprint 에 캐시 최신 세션을 넣는다
(전 종목 시계열 조립은 실측 ~4.6s 라 매 폴마다 돌리면 안 된다).

폴백 파일은 **두 writer** 가 쓴다(러너 스레드 = provider 없음 · 데스크 시장데이터 갱신 =
provider 있음). fingerprint 가 서로 달라 번갈아 덮어쓰므로, provider 없는 실행이 수급 축을 가진
파일을 **덜 채워진 파일로 되돌리는** 강등이 실제로 일어났다. :func:`_filled_axis_count` 가 그
강등을 막는다(같은 세션에서 더 빈 결과로 덮지 않는다 — 값을 지어내지 않고 이미 있는 사실을
보존만 한다).
"""

from __future__ import annotations

import logging
from datetime import datetime
from typing import TYPE_CHECKING

from stockbot.market_data.market_regime import (
    compute_composite_regime,
    compute_kr_flow_state,
    compute_market_posture,
    compute_trend_state,
    compute_volatility_state,
)
from stockbot.shared.contracts.market_context import BoardContext, MarketContext
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.time_utils import market_trading_date, utc_now_iso

if TYPE_CHECKING:
    from collections.abc import Sequence
    from pathlib import Path

    from stockbot.market_data.breadth_internals import BreadthInternalsSnapshot
    from stockbot.market_data.market_context.market_breadth import MarketBreadthSnapshot
    from stockbot.markets.kr.sources.krx_breadth_provider import CachedBreadthBuild
    from stockbot.shared.contracts.daily_bar import DailyBar
    from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay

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

        from stockbot.shared.utils.atomic_json import read_json_or_none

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
    breadth_internals: dict[str, BreadthInternalsSnapshot] | None = None,
    concentration_hhi: dict[str, float | None] | None = None,
) -> MarketContext:
    """단일 KR breadth + (선택) board별 index OHLCV·투자자 순매수 → MarketContext.

    ``breadth_internals`` = 보드별 시장 내부지표 스냅샷(커널 ``trade.shared.quant.breadth_internals``
    산출 · 어댑터 ``krx_breadth_provider.build_breadth_from_cache``) · ``concentration_hhi`` = 보드별
    시총 HHI. 제공 시 ``above_ma200_pct``·``concentration_hhi``·``index_up_breadth_down`` 를 채운다 —
    이 셋은 계약 필드로만 존재하고 **생산자가 한 번도 없었던** 축이다(전 저장소 grep 결과 대입
    지점 0). 미제공이면 종전처럼 None(byte-identical).

    index_bars/flow_days 미제공 시 해당 sub-state 는 None — 1차 PR(breadth-only)과 byte-identical
    provenance(랭킹-inert). 제공 시 board별 trend/vol/composite·kr_flow + raw metrics(provenance 동결) 채움.
    board sub-state 는 soft cohort 축(랭킹 무영향·hard gate 아님). 완료봉/완결일만 넘길 것(look-ahead-safe).
    """
    internals = breadth_internals or {}
    hhi = concentration_hhi or {}
    kospi = _board_context(
        breadth, kospi_index_bars, kospi_flow_days, "KOSPI", kospi_flow_source,
        internals.get("KOSPI"), hhi.get("KOSPI"),
    )
    kosdaq = _board_context(
        breadth, kosdaq_index_bars, kosdaq_flow_days, "KOSDAQ", kosdaq_flow_source,
        internals.get("KOSDAQ"), hhi.get("KOSDAQ"),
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


def _above_ma_pct(internals: BreadthInternalsSnapshot, window: int) -> float | None:
    """커널 스냅샷에서 그 이평 창의 상회 비율(축 미산출이면 None)."""
    return next((ma.pct for ma in internals.moving_average if ma.window == window), None)


def _index_up_on(index_bars: Sequence[DailyBar] | None, session: str) -> bool | None:
    """**그 세션**(YYYY-MM-DD)에 지수가 직전 완료봉 대비 올랐나. 못 맞추면 None(모름).

    지수 캐시와 breadth 캐시는 서로 다른 세션까지 차 있을 수 있다(실측: 지수 20260904 · 전시장
    OHLCV 캐시 20260903). 마지막 봉 두 개를 그냥 쓰면 "9/4 지수 방향 vs 9/3 종목 A/D" 라는 서로
    다른 세션의 두 사실을 한 플래그로 합쳐 버린다 — 그래서 breadth 가 실제로 판정한 세션의 봉을
    찾아 그 봉과 직전 봉으로만 비교한다. 그 세션 봉이 캐시에 없으면 판정하지 않는다.
    """
    if index_bars is None or len(index_bars) < 2 or not session:
        return None
    target = session.replace("-", "")  # 커널 세션(YYYYMMDD)·ISO 둘 다 받는다
    for position in range(len(index_bars) - 1, 0, -1):
        if index_bars[position].date != target:
            continue
        last, prev = index_bars[position], index_bars[position - 1]
        if not (last.close > 0 and prev.close > 0):
            return None
        return last.close > prev.close
    return None


def _board_context(
    breadth: MarketBreadthSnapshot | None,
    index_bars: Sequence[DailyBar] | None,
    flow_days: Sequence[InvestorFlowDay] | None,
    board_name: str,
    flow_source: str | None,
    internals: BreadthInternalsSnapshot | None = None,
    concentration_hhi: float | None = None,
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

    # W6-e: 내부지표가 있을 때만 채우는 3축. 전부 **그 보드의** 시계열에서 나온다(KR 통합 breadth 와
    # 다른 축이라 섞지 않는다). index_up_breadth_down = "지수는 올랐는데 종목 과반은 내렸나" —
    # 두 입력(지수 세션간 방향 · 보드 세션간 A/D)이 **둘 다** 있을 때만 판정한다(하나라도 없으면
    # None = 모름. False 로 접으면 "괴리 없음"이라는 없던 사실이 생긴다).
    above_ma200_pct = _above_ma_pct(internals, 200) if internals is not None else None
    index_up = (
        _index_up_on(index_bars, internals.session) if internals is not None else None
    )
    board_adr = internals.advance_decline_ratio if internals is not None else None
    index_up_breadth_down = (
        bool(index_up and board_adr < 1.0)
        if index_up is not None and board_adr is not None
        else None
    )

    return BoardContext(
        microstructure="unknown",  # KIS vi_cls_code probe 미배선 (후속)
        confidence=(n_breadth + n_index + n_flow) / _N_SUB_STATES,
        breadth_state=breadth_state,
        advance_decline_ratio=adr,
        above_ma200_pct=above_ma200_pct,
        concentration_hhi=concentration_hhi,
        index_up_breadth_down=index_up_breadth_down,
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

#: 이 폴백 실행이 시장 수급을 **조회조차 안 했다**는 사실(축이 죽은 것과 다른 사실이다).
#: 구 구현은 provider 없는 분기에서 flow 를 빈 리스트로 두고 사유를 하나도 남기지 않아,
#: 산출물만 보면 "KIS 가 빈 결과를 줬다"와 구분되지 않았다(조용한 폴백 — §3-O②).
NO_BOARD_PROVIDER_FLOW_REASON = (
    "이 폴백 실행에 board_context_provider(공유 KIS 시세 클라이언트)가 없어 시장 투자자 순매수를 "
    "조회하지 않았다 — kr_flow_state/foreign_net_z20 omit. 축 자체의 실패가 아니라 미조회다."
)

#: VKOSPI 는 이 저장소에 **소스가 없다**(추정 금지). 실측 근거 2026-09-05:
#: ①KIS 시세 스택에 변동성지수 TR 미배선 ②로컬 지수 캐시는 KOSPI/KOSDAQ 2종뿐
#: ③로컬 아카이브 ``index_bars`` 코드 목록(150종)에 VKOSPI 계열 없음.
#: 대용(예: 실현변동성)으로 채우면 다른 지표를 VKOSPI 라고 부르는 것이라 하지 않는다.
VKOSPI_UNSUPPORTED_REASON = (
    "UNSUPPORTED: VKOSPI 소스 부재 — KIS 변동성지수 TR 미배선 · 지수 캐시(KOSPI/KOSDAQ)와 "
    "로컬 아카이브 index_bars 코드 목록에 VKOSPI 계열 없음(실측 2026-09-05). 대용 추정 금지."
)

#: board 별 '실값이 들어간 sub-state' 판정 키. 강등 방지(_filled_axis_count) 전용 척도다.
_FILLED_AXIS_KEYS = (
    "trend_state",
    "volatility_state",
    "breadth_state",
    "kr_flow_state",
    "composite_regime",
    "posture",
    "above_ma200_pct",
    "advance_decline_ratio",
    "concentration_hhi",
    "index_up_breadth_down",
    "foreign_net_z20",
)

#: state_dir → (breadth 캐시 세션, build). 같은 세션이면 재조립하지 않는다 — 전 종목 시계열
#: 조립은 실측 ~4.6s 라 폴 주기(기본 300s)마다 돌리면 데몬이 그 비용을 계속 문다.
_BREADTH_BUILD_CACHE: dict[str, tuple[str, object]] = {}


def _filled_axis_count(mc: dict) -> int:
    """두 board 의 실값 sub-state 총 개수 — 같은 세션의 '더 빈' 결과가 덮는 것을 막는 척도."""
    total = 0
    for board in ("kospi", "kosdaq"):
        node = mc.get(board)
        if isinstance(node, dict):
            total += sum(1 for key in _FILLED_AXIS_KEYS if node.get(key) is not None)
    return total


def breadth_internals_payload(build: CachedBreadthBuild) -> dict:
    """영속 dict 에 실리는 내부지표 블록(보드별 값 + 캐시 계보).

    ``BoardContext`` 는 계약상 ``above_ma200_pct``·``concentration_hhi``·
    ``index_up_breadth_down`` 세 필드만 갖는다. 20/50일선 비율·52주 신고/신저·평활 A/D 는 담을
    자리가 없어 **형제 키**로 나간다(``source_fingerprint``·``kospi_bar_count`` 와 같은 위치).
    계약 dataclass 를 넓히는 것은 소비자(surface_export 화이트리스트·desk)까지 한 슬라이스로
    묶어야 하는 변경이라 이 작업 경계 밖이다. 형태는 커널 ``to_dict()`` 다(미장의 같은 레코드 =
    lake ``features`` ``MKT:US`` ``us_breadth_*``, ``stockbot_io.derive.us_breadth``).
    """
    from stockbot.markets.kr.sources.krx_breadth_provider import (
        KR_BREADTH_MEASUREMENT_CONTRACT,
    )

    return {
        "requested_anchor": build.requested_anchor,
        "effective_anchor": build.effective_anchor,
        "window_sessions": build.window_sessions,
        "symbols_scanned": build.symbols_scanned,
        "symbols_with_anchor_bar": build.symbols_with_anchor_bar,
        "source": "+".join(build.provenance.sources),
        "stale": build.provenance.stale,
        "blank_reason": build.provenance.blank_reason,
        "measurement_contract": KR_BREADTH_MEASUREMENT_CONTRACT.to_dict(),
        "boards": {
            board: {
                **internals.to_dict(),
                "concentration_hhi": build.concentration_hhi.get(board),
            }
            for board, internals in sorted(build.internals.items())
        },
    }


#: 일 원장 보존 상한(세션). 방향 측정 창(52주 = 252 세션)보다 넉넉하되 무한 성장은 막는다.
MARKET_INTERNALS_HISTORY_MAX_SESSIONS = 500


#: 일 원장에 남기는 **지표만**. window_sessions/member_count 같은 운영 카운터는 예측 후보가
#: 아니라 커버리지 사실이라 넣지 않는다(넣으면 측정기가 그것들의 IC 도 성실히 계산해 낸다).
MARKET_INTERNALS_HISTORY_METRICS = (
    "above_ma20_pct",
    "above_ma50_pct",
    "above_ma200_pct",
    "new_high_count",
    "new_low_count",
    "new_high_pct",
    "new_low_pct",
    "net_new_high_pct",
    "nh_nl_ratio",
    "advance_decline_ratio",
    "net_advance_pct",
    "net_advance_pct_ma",
)


def _internals_history_row(build: CachedBreadthBuild) -> dict[str, float]:
    """보드별 내부지표를 ``KOSPI_above_ma20_pct`` 식 평면 키로 — 결측 지표는 **키를 만들지 않는다**.

    측정기(``market_direction_forward``)는 지표별로 실값인 날만 짝지어 IC 를 낸다. 결측을 0 으로
    채워 넣으면 그 0 이 관측으로 세어져 상관이 통째로 오염된다.
    """
    row: dict[str, float] = {}
    for board, internals in sorted(build.internals.items()):
        payload = internals.to_dict()
        for key in MARKET_INTERNALS_HISTORY_METRICS:
            value = payload.get(key)
            if isinstance(value, bool) or not isinstance(value, (int, float)):
                continue
            row[f"{board}_{key}"] = float(value)
        hhi = build.concentration_hhi.get(board)
        if isinstance(hhi, (int, float)) and not isinstance(hhi, bool):
            row[f"{board}_concentration_hhi"] = float(hhi)
    return row


def record_market_internals_history(state_dir, build: CachedBreadthBuild) -> dict | None:
    """내부지표를 **세션당 1행**으로 축적(같은 세션 재계산은 덮어쓴다). 실패는 fail-soft.

    ``market_context_fallback`` 은 당일 1건만 들고 덮어쓰므로 그 파일로는 방향 측정의 시계열이
    만들어지지 않는다. 이 원장이 forward 정산기의 유일한 일 단위 입력이다(생산자→소비자 완결).

    **불변**: 이미 기록된 세션 키는 덮지 않는다(미장 ``us_breadth_*`` features 의 첫 수신 유지와 같은
    규율) — 나중 패스가 값을 바꾸면 "그때 무엇을 봤나"가 사후에 흔들려 측정의 전제가 깨진다.
    """
    from stockbot.shared.paths import market_internals_history_path

    if not build.internals:
        return None
    session = build.effective_anchor
    if not (len(session) == 8 and session.isdigit()):
        return None
    iso = f"{session[:4]}-{session[4:6]}-{session[6:8]}"
    path = market_internals_history_path(state_dir)
    try:
        payload = read_json_or_none(path)
        sessions = payload.get("sessions") if isinstance(payload, dict) else None
        sessions = dict(sessions) if isinstance(sessions, dict) else {}
        if iso in sessions:
            return payload if isinstance(payload, dict) else None  # 기록 불변 — 덮지 않는다
        sessions[iso] = _internals_history_row(build)
        for stale in sorted(sessions)[:-MARKET_INTERNALS_HISTORY_MAX_SESSIONS]:
            sessions.pop(stale, None)
        document = {
            "schema_version": "market_internals_history.v1",
            "updated_at_utc": utc_now_iso(),
            "sessions": dict(sorted(sessions.items())),
        }
        write_json(path, document)
        return document
    except Exception as exc:  # 측정 sink 실패가 레짐 산출을 막지 않게(factor_snapshot 동형)
        logger.warning("market_internals_history: 기록 실패(fail-soft): %s", exc)
        return None


def iter_breadth_builds():
    """세션당 1회 조립된 breadth build 의 스냅샷 목록(스캔 경로 공용 seam — private memo 직접 순회 금지).

    ``list()`` 로 떠서 폴백 스레드의 동시 갱신과 경합하지 않는다(GIL 하 단일 C 호출). 조립은 하지 않는다 —
    warm 되기 전 첫 스캔 패스는 빈 목록을 받고 3축을 None 으로 둔다(다음 패스가 채움).
    """
    return [build for _session, build in list(_BREADTH_BUILD_CACHE.values())]


def _cached_breadth_build(state_dir, anchor: str, session: str):
    """같은 캐시 세션이면 직전 build 를 재사용(폴마다 전 종목 재조립 금지). 실패 = None + 로그."""
    from stockbot.markets.kr.sources.krx_breadth_provider import build_breadth_from_cache

    key = str(state_dir)
    hit = _BREADTH_BUILD_CACHE.get(key)
    if hit is not None and hit[0] == session:
        return hit[1]
    try:
        build = build_breadth_from_cache(anchor, state_dir=state_dir)
    except Exception as exc:  # 데몬 무중단 — breadth 축만 omit 하고 나머지 레짐은 계속 낸다
        logger.warning("market_context_fallback: breadth 캐시 조립 실패(fail-soft): %s", exc)
        return None
    _BREADTH_BUILD_CACHE[key] = (session, build)
    return build


def _index_bars_from_cache(state_dir: str | Path, market: str) -> list[DailyBar]:
    """저장된 지수 캐시(index_history_cache_path) → 시간오름차순 DailyBar[]. 네트워크 0(read-only)."""
    from stockbot.markets.kr.market_context.krx_index_history import cache_to_bars, load_cache
    from stockbot.shared.paths import index_history_cache_path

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
    from stockbot.shared.paths import market_context_fallback_path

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
        from stockbot.markets.kr.sources.krx_breadth_provider import (
            latest_cached_breadth_session,
        )

        cached = read_json_or_none(out_path)
        newest_complete = max(
            (
                item.date
                for item in [*kospi_bars, *kosdaq_bars, *kospi_flow, *kosdaq_flow]
            ),
            default=None,
        )
        breadth_anchor = newest_complete or market_trading_date("KR", now).replace("-", "")
        try:
            # 값싼 축(파일 1개 판독) — 전 종목 조립은 fingerprint 가 실제로 바뀔 때만 돈다.
            breadth_session = latest_cached_breadth_session(breadth_anchor, state_dir=state_dir)
        except Exception as exc:
            logger.warning("market_context_fallback: breadth 캐시 세션 조회 실패: %s", exc)
            breadth_session = None
        fp = (
            f"kospi:{kospi_bars[-1].date if kospi_bars else None}:{len(kospi_bars)}"
            f"|kosdaq:{kosdaq_bars[-1].date if kosdaq_bars else None}:{len(kosdaq_bars)}"
            f"|flow:kospi:{kospi_flow[-1].date if kospi_flow else None}:{len(kospi_flow)}:"
            f"{provenance.get('KOSPI')}"
            f"|kosdaq:{kosdaq_flow[-1].date if kosdaq_flow else None}:{len(kosdaq_flow)}:"
            f"{provenance.get('KOSDAQ')}"
            f"|breadth:{breadth_session}"
        )
        if isinstance(cached, dict) and cached.get("source_fingerprint") == fp:
            return cached  # 캐시 불변 — 재계산 skip(interpretation_brief 동형 fingerprint 캐시)
        if (
            not kospi_bars and not kosdaq_bars and not kospi_flow and not kosdaq_flow
            and breadth_session is None
        ):
            # 계산할 입력 자체가 아직 없음 — honest: 새로 쓰지 않고 구 폴백(있으면) 유지.
            return cached if isinstance(cached, dict) else None
        breadth_build = (
            _cached_breadth_build(state_dir, breadth_anchor, breadth_session)
            if breadth_session is not None
            else None
        )
        # asof 는 지수/수급 최신 완료일이 1차다(레짐 라벨의 anchor). 그것도 없으면 breadth 캐시가
        # 실제로 판정한 세션을 쓴다 — 어느 쪽도 없을 때만 오늘 거래일로 떨어진다.
        asof_source = newest_complete or (
            breadth_build.effective_anchor if breadth_build is not None else None
        )
        asof_session = (
            datetime.strptime(asof_source, "%Y%m%d").date().isoformat()
            if asof_source
            else market_trading_date("KR", now)
        )
        mc = build_market_context(
            breadth_build.snapshot if breadth_build is not None else None,
            asof_session=asof_session,
            computed_at_utc=utc_now_iso(),
            kospi_index_bars=kospi_bars or None,
            kosdaq_index_bars=kosdaq_bars or None,
            kospi_flow_days=kospi_flow or None,
            kosdaq_flow_days=kosdaq_flow or None,
            kospi_flow_source=provenance.get("KOSPI"),
            kosdaq_flow_source=provenance.get("KOSDAQ"),
            breadth_internals=(
                breadth_build.internals if breadth_build is not None else None
            ),
            concentration_hhi=(
                breadth_build.concentration_hhi if breadth_build is not None else None
            ),
        ).to_dict()
        mc["source_fingerprint"] = fp
        mc["kospi_bar_count"] = len(kospi_bars)
        mc["kosdaq_bar_count"] = len(kosdaq_bars)
        if breadth_build is not None:
            mc["breadth_internals"] = breadth_internals_payload(breadth_build)
            # 일 단위 관측 원장(측정 입력) — 레짐 dict 와 별개 파일이라 강등 가드와 독립이다.
            record_market_internals_history(state_dir, breadth_build)
        if board_context_provider is None:
            # 조용한 미조회 금지: 이 실행이 수급을 **안 물어봤다**는 사실을 산출물에 남긴다.
            blank_reasons.setdefault("KOSPI_flow", NO_BOARD_PROVIDER_FLOW_REASON)
            blank_reasons.setdefault("KOSDAQ_flow", NO_BOARD_PROVIDER_FLOW_REASON)
        if blank_reasons:
            mc["board_context_blank_reasons"] = blank_reasons
        mc["unsupported_axes"] = {"vkospi": VKOSPI_UNSUPPORTED_REASON}
        # 강등 금지: 같은 세션인데 이번 계산이 **더 빈** 결과면 덮지 않는다. 두 writer(러너 스레드 =
        # provider 없음 · 데스크 갱신 = provider 있음)가 번갈아 쓰는 파일이라, 이 가드가 없으면
        # 수급이 채워진 파일이 미조회 실행에 의해 매번 null 로 되돌아간다(실측 결함).
        if (
            isinstance(cached, dict)
            and cached.get("asof_session") == mc.get("asof_session")
            and _filled_axis_count(cached) > _filled_axis_count(mc)
        ):
            logger.info(
                "market_context_fallback: 강등 방지 — 기존 %d축 유지(이번 계산 %d축·같은 세션 %s)",
                _filled_axis_count(cached), _filled_axis_count(mc), asof_session,
            )
            return cached
        write_json(out_path, mc)
        logger.info(
            "market_context_fallback: 재계산(kospi_bars=%d kosdaq_bars=%d breadth=%s axes=%d)",
            len(kospi_bars), len(kosdaq_bars),
            breadth_build.effective_anchor if breadth_build is not None else None,
            _filled_axis_count(mc),
        )
        return mc
    except Exception as exc:  # 데몬 무중단 계약
        logger.warning("market_context_fallback refresh skipped (fail-soft): %s", exc)
        try:
            cached = read_json_or_none(out_path)
            return cached if isinstance(cached, dict) else None
        except Exception:
            return None
