"""Durable-source readers of the desk sections (moved out of ``surface_export``).

Each reader projects one producer file/store into a section dict; none calls a provider.
"""
from __future__ import annotations

import os
import re
import sqlite3
import sys
from collections.abc import Sequence
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.analysis.external_context_features import (
    read_us_watchlist_symbols,
    us_context_roots,
)
from stockbot.analysis.macro_interpretation import (
    interpret_macro_release,
    usable_consensus,
    usable_nowcast,
)
from stockbot.analysis.market_brief_store import MarketBriefStore
from stockbot.analysis.public_figure_digest import (
    DOC_SCHEMA_VERSION as FIGURE_DOC_SCHEMA_VERSION,
)
from stockbot.analysis.public_figure_digest import (
    PUBLIC_FIGURE_DIGEST_PROMPT_REVISION,
    PUBLIC_FIGURE_DIGEST_SCHEMA_VERSION,
    REACTION_ELIGIBLE_DAYS,
    digest_cache_dir,
    doc_cache_path,
    interpret_post_reactions,
    llm_digest_path,
    reaction_cache_path,
    watch_axis_plan,
)
from stockbot.analysis.public_figure_digest import (
    REACTION_SCHEMA_VERSION as FIGURE_REACTION_SCHEMA_VERSION,
)
from stockbot.analysis.public_figure_feed import interpret_public_figure_post
from stockbot.analysis.public_figure_store import (
    PUBLIC_FIGURE_STORE_FILENAME,
    PublicFigureStore,
)
from stockbot.app.runtime.idle_policy import (
    xkrx_calendar_or_none,
)
from stockbot.market_data.macro_release_store import MacroReleaseStore
from stockbot.market_data.market_regime import effective_demote_axes, effective_manage_regime
from stockbot.shared.contracts.market_brief import BriefKind
from stockbot.shared.paths import (
    watchlist_news_path,
)
from stockbot.shared.utils.atomic_json import (
    read_json_or_none,
)
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import (
    utc_now,
)
from stockbot.surface.desk_sections.common import _finite

log = get_logger(__name__)

#: 비-US 발표 일정 투영 상한(45일 창).  실측 주간 export 는 9통화 114행이라 창 전체로도
#: 수백 행 규모다 — 스냅샷 크기(S13 다이어트)와 화면 가독을 위해 시간순 앞에서 자른다.
_MACRO_FOREIGN_UPCOMING_LIMIT = 40


MARKET_BRIEF_HISTORY_DELIVERY = "DURABLE_STORE_ONLY"   # data/state/market_briefs/<date>/<KIND>/


def _load_market_context_cache_fallback(state_dir: Path | None) -> dict[str, Any] | None:
    """SH-8.9: 스캔-비의존 폴백(저장된 지수 캐시로 재계산된 market_context) 직독. fail-soft {None}."""
    if state_dir is None:
        return None
    try:
        from stockbot.shared.paths import market_context_fallback_path

        raw = read_json_or_none(market_context_fallback_path(state_dir))
    except OSError:
        return None
    if not isinstance(raw, dict) or (raw.get("kospi") is None and raw.get("kosdaq") is None):
        return None
    return raw


def _market_context_is_empty(mc: dict[str, Any] | None) -> bool:
    """market_context 가 **실질적으로 비었는가**(키 부재뿐 아니라 빈 껍데기도 포함).

    ⚠️ 실사고(2026-07-22): SH-8.9 폴백이 ``mc is None`` 일 때만 발동해, 후보 파일이 **키는 있는데
    값이 전부 None 인 껍데기**(``{market_regime:None, kospi:{}, kosdaq:{}, ...}`` 7키)를 실었을 때
    폴백을 건너뛰고 그 껍데기를 그대로 화면에 투영했다. 폴백 파일은 바로 옆에서 정상 로드되는데도
    쓰이지 않아, owner 화면의 "오늘의 판"이 재기동 후에도 계속 빈칸이었다.

    판정 기준 = **board 레짐이 하나라도 실값을 갖는가**. `composite_regime` 이 두 board 모두 없으면
    표시할 판이 없는 것이므로 폴백을 태운다(있으면 스캔 산출이 항상 우선 — SH-8.9 설계 유지).
    """
    if not isinstance(mc, dict) or not mc:
        return True
    for board in ("kospi", "kosdaq"):
        node = mc.get(board)
        if isinstance(node, dict) and node.get("composite_regime"):
            return False
    return True


#: W6-e ``breadth_internals.boards[*]`` 투영 화이트리스트 — 비율·평활 축(전부 _finite 경유).
#: SSOT = ``stockbot.market_data.breadth_internals.BreadthInternalsSnapshot.to_dict`` +
#: ``market_context_builder.breadth_internals_payload`` 의 ``concentration_hhi``.
_BREADTH_INTERNALS_FLOAT_KEYS: tuple[str, ...] = (
    "advance_decline_ratio", "net_advance_pct", "net_advance_pct_ma",
    "above_ma20_pct", "above_ma50_pct", "above_ma200_pct",
    "new_high_pct", "new_low_pct", "net_new_high_pct", "nh_nl_ratio",
    "concentration_hhi",
)
#: 같은 블록의 **분모·카운터**(정수). 비율만 내보내면 화면이 모집단을 말할 수 없다.
_BREADTH_INTERNALS_COUNT_KEYS: tuple[str, ...] = (
    "member_count", "advances", "declines", "unchanged",
    "smoothing_sessions", "smoothing_sessions_used",
    "above_ma20_counted", "above_ma50_counted", "above_ma200_counted",
    "high_low_window", "new_high_count", "new_low_count", "new_high_low_counted",
    "symbols_seen", "absent_at_session", "ad_missing_prior",
    "ad_corporate_action_suspect", "corporate_action_suspect",
)


def _read_market_context(
    doc: dict[str, Any] | None, state_dir: Path | None = None
) -> dict[str, Any]:
    """W0(대시보드): 후보 파일 provenance 의 market_regime/market_context 를 표면 섹션으로 투영.

    감사(2026-07-17)의 최대 발견 — 봇은 board 별 레짐(composite_regime·trend/vol/flow metrics)과
    breadth 를 매일 완전하게 산출해 후보 파일에 싣는데, 표면 provenance 화이트리스트(3키)가 전부
    드롭해 대시보드가 "오늘의 판"을 그릴 수 없었다. 화이트리스트 **명시 투영**(원문 dict 통짜
    전달 금지 — 스키마 오염·비밀 누수 방지 규율 유지). 부재/비-dict → honest blank.
    cum 단위는 외부 교차 검증 완료(2026-07-18: 언론 "11거래일 연속 ~22조" = 일평균 ~2조 ↔
    cum20 -40.6조/20일 = -2.03조/일 부합 — 파서 버그 아닌 실제 시장).

    SH-8.9(owner 2026-07-22): 후보 파일에 market_context 가 아예 없을 때(스캔 미가동 — ``doc`` 가
    None 이거나 provenance 에 키 자체가 없을 때)만, 저장된 지수 캐시로 재계산된 폴백을 대신
    투영한다 — **후보 파일 산출이 있으면 그쪽이 항상 우선**(이 함수는 스캔 값이 이미 있으면 폴백을
    아예 조회하지 않는다). 폴백 사용 시 ``source.kind="index_cache_fallback"`` + 계산 시각·봉수를
    스탬프해 "실시간 스캔값인지 캐시 재계산인지" 화면에서 구분 가능하게 한다.
    """
    prov = (
        _prov_raw
        if isinstance(doc, dict) and isinstance(_prov_raw := doc.get("provenance"), dict)
        else {}
    )
    mc = _mc_raw if isinstance(_mc_raw := prov.get("market_context"), dict) else None
    source = (
        _source_raw
        if isinstance(_source_raw := prov.get("market_context_source"), dict) else None
    )
    fb = _load_market_context_cache_fallback(state_dir)
    candidate_asof = mc.get("asof_session") if isinstance(mc, dict) else None
    fallback_asof = fb.get("asof_session") if isinstance(fb, dict) else None
    fallback_is_newer = (
        isinstance(fallback_asof, str)
        and isinstance(candidate_asof, str)
        and fallback_asof > candidate_asof
    )
    if fb is not None and (_market_context_is_empty(mc) or fallback_is_newer):
        mc = fb
        source = {
            "kind": "index_cache_fallback",
            "computed_at_utc": fb.get("computed_at_utc"),
            "kospi_bar_count": fb.get("kospi_bar_count"),
            "kosdaq_bar_count": fb.get("kosdaq_bar_count"),
        }
    mc = mc if isinstance(mc, dict) else {}

    def _board(name: str) -> dict[str, Any] | None:
        b = mc.get(name)
        if not isinstance(b, dict):
            return None
        tm = _tm_raw if isinstance(_tm_raw := b.get("trend_metrics"), dict) else {}
        vm = _vm_raw if isinstance(_vm_raw := b.get("vol_metrics"), dict) else {}
        fm = _fm_raw if isinstance(_fm_raw := b.get("flow_metrics"), dict) else {}
        pm = _pm_raw if isinstance(_pm_raw := b.get("posture_metrics"), dict) else {}
        # 모든 수치는 _finite 경유 — 손상 파일의 리터럴 NaN 토큰은 read_json_or_none 을 통과하고
        # (JSONDecodeError 아님) _broken 게이트를 우회하는데, Starlette JSONResponse(allow_nan=False)가
        # 그 NaN 에서 500 → /api/surface 전 패널 동시 blank. 모듈 never-crash-JSON 불변식(다른 섹션
        # builder 와 동일 규율)을 여기서도 지킨다(검수 2026-07-18).
        _ts = _ts_raw if isinstance(_ts_raw := b.get("trend_state"), str) else None
        _vs = _vs_raw if isinstance(_vs_raw := b.get("volatility_state"), str) else None
        _fs = _fs_raw if isinstance(_fs_raw := b.get("kr_flow_state"), str) else None
        return {
            "trend_state": b.get("trend_state"),
            "volatility_state": b.get("volatility_state"),
            "composite_regime": b.get("composite_regime"),
            # O-3(거울 red line 2026-07-19): 봇이 manage 에 **실소비**하는 유효 레짐 — 같은 3라벨
            # (trend/vol/kr_flow)에 봇의 그 순수 함수를 적용한 결정론 투영(강등 조건 SSOT =
            # market_regime.effective_demote_axes 공유·표면 자체 규칙 0). 화면이 composite
            # ("bull_panic")만 보여주고 봇은 sideways 로 사고하던 표시-실사고 불일치 봉합.
            # demoted_axes = 어느 축이 bull 을 강등했나(빈 리스트 = 무강등·구 스냅샷 = None 정직).
            "effective_manage_regime": effective_manage_regime(_ts, _vs, _fs),
            "effective_demoted_axes": list(effective_demote_axes(_ts, _vs, _fs)),
            # 다층 국면(owner 2026-07-19): 장기 trend x 단기 방향 → 행동 자세(급락장 "강세" 오독 차단).
            "posture": b.get("posture") if isinstance(b.get("posture"), str) else None,
            "kr_flow_state": b.get("kr_flow_state"),
            "flow_asof_session": (
                b.get("flow_asof_session")
                if isinstance(b.get("flow_asof_session"), str) else None
            ),
            "flow_source": (
                b.get("flow_source") if isinstance(b.get("flow_source"), str) else None
            ),
            "breadth_state": b.get("breadth_state"),
            "advance_decline_ratio": _finite(b.get("advance_decline_ratio")),
            # W6-e(2026-09-05): 생산자가 채우기 시작한 breadth 수치 3축. 화이트리스트가 명시라
            # 여기 없으면 파일에 값이 있어도 화면까지 못 간다(§3-O 소비자 배선).
            # ``index_up_breadth_down`` 은 bool 이라 _finite 를 태우지 않는다(True→1.0 왜곡 금지).
            "above_ma200_pct": _finite(b.get("above_ma200_pct")),
            "concentration_hhi": _finite(b.get("concentration_hhi")),
            "index_up_breadth_down": (
                b.get("index_up_breadth_down")
                if isinstance(b.get("index_up_breadth_down"), bool) else None
            ),
            "confidence": _finite(b.get("confidence")),
            "trend": {
                "ma200_dist_pct": _finite(tm.get("ma200_dist_pct")),
                "ret_63d_pct": _finite(tm.get("ret_63d_pct")),
                "adx_14": _finite(tm.get("adx_14")),
                "vote": _finite(tm.get("vote")),
            },
            "short": {
                "ret_20d_pct": _finite(pm.get("ret_20d_pct")),
                "dd_from_high_60d_pct": _finite(pm.get("dd_from_high_60d_pct")),
                "ma20_dist_pct": _finite(pm.get("ma20_dist_pct")),
                "ma50_dist_pct": _finite(pm.get("ma50_dist_pct")),
            },
            "vol": {
                "rv20_annual_pct": _finite(vm.get("rv20_annual_pct")),
                "rv20_percentile": _finite(vm.get("rv20_percentile")),
                "atr_pct": _finite(vm.get("atr_pct")),
                "atr_percentile": _finite(vm.get("atr_percentile")),
            },
            "flow": {
                "foreign_net_z20": _finite(fm.get("foreign_net_z20")),
                "inst_net_z20": _finite(fm.get("inst_net_z20")),
                "foreign_cum5_krw": _finite(fm.get("foreign_cum5_krw")),
                "foreign_cum20_krw": _finite(fm.get("foreign_cum20_krw")),
            },
        }

    def _internals() -> dict[str, Any] | None:
        """W6-e 시장 내부지표(``breadth_internals``) 화이트리스트 투영.

        ``BoardContext`` 3필드로는 담기지 않는 20/50일선 비율·52주 신고저·평활 A/D 와 **각 축의
        분모**가 여기 산다(생산자 = ``market_context_builder.breadth_internals_payload``). 분모를
        빼고 비율만 내보내면 화면이 "43%"가 5,000종목 중인지 40종목 중인지 말할 수 없다.
        """
        raw = mc.get("breadth_internals")
        if not isinstance(raw, dict):
            return None
        contract = raw.get("measurement_contract")
        boards: dict[str, Any] = {}
        for name, node in (raw.get("boards") or {}).items():
            if not isinstance(node, dict) or not isinstance(name, str):
                continue
            board: dict[str, Any] = {
                key: _finite(node.get(key)) for key in _BREADTH_INTERNALS_FLOAT_KEYS
            }
            board.update({key: node.get(key) for key in _BREADTH_INTERNALS_COUNT_KEYS})
            board["session"] = node.get("session") if isinstance(node.get("session"), str) else None
            board["blank_reasons"] = [
                str(reason) for reason in (node.get("blank_reasons") or [])
            ]
            boards[name] = board
        return {
            "requested_anchor": raw.get("requested_anchor"),
            "effective_anchor": raw.get("effective_anchor"),
            "window_sessions": raw.get("window_sessions"),
            "symbols_scanned": raw.get("symbols_scanned"),
            "symbols_with_anchor_bar": raw.get("symbols_with_anchor_bar"),
            "source": raw.get("source") if isinstance(raw.get("source"), str) else None,
            "stale": raw.get("stale") if isinstance(raw.get("stale"), bool) else None,
            "blank_reason": (
                raw.get("blank_reason") if isinstance(raw.get("blank_reason"), str) else None
            ),
            "measurement_contract": {
                "metric": contract.get("metric"),
                "horizon_days": contract.get("horizon_days"),
                "basis": contract.get("basis"),
                "observation_unit": contract.get("observation_unit"),
                "min_observations": contract.get("min_observations"),
                "min_abs_t": _finite(contract.get("min_abs_t")),
            } if isinstance(contract, dict) else None,
            "boards": boards,
        }

    def _unsupported() -> dict[str, str] | None:
        """산출할 수 없다고 **생산자가 각인한** 축(예: vkospi). 빈칸을 사유 없이 두지 않는다."""
        raw = mc.get("unsupported_axes")
        if not isinstance(raw, dict):
            return None
        return {
            str(axis): str(reason) for axis, reason in raw.items() if isinstance(reason, str)
        }

    if mc:
        # The fallback producer can have a real payload (bar counts/provenance) while still lacking
        # the 264 completed bars required for a regime label.  Preserve that explicit reason instead
        # of turning a partially populated object into a silent collection of null regime fields.
        raw_reason = mc.get("blank_reason")
        blank_reason = raw_reason if isinstance(raw_reason, str) and raw_reason.strip() else None
    elif doc is None:
        blank_reason = (
            "최신 스캔 후보 파일 없음 — 지수 캐시 폴백도 미가용(재기동 직후 264봉 미만이거나 계산 대기)."
        )
    else:
        blank_reason = (
            "오늘 daily 스캔(PREMARKET/CLOSE) 산출분 없음 — market_context 는 INTRADAY 에선 계산하지 않음."
            " 지수 캐시 폴백도 미가용."
        )
    return {
        "market_regime": prov.get("market_regime")
        if isinstance(prov.get("market_regime"), str) else None,
        "asof_session": mc.get("asof_session"),
        "computed_at_utc": mc.get("computed_at_utc"),
        "data_sources": {
            "investor_flow": mc["data_sources"]["investor_flow"]
        } if (
            isinstance(mc.get("data_sources"), dict)
            and isinstance(mc["data_sources"].get("investor_flow"), str)
        ) else {},
        "kospi": _board("kospi"),
        "kosdaq": _board("kosdaq"),
        # W6-e: 보드 3필드 밖의 내부지표(분모 포함)와 UNSUPPORTED 각인. 부재 = None(구 스냅샷과
        # "산출됐는데 비었다"를 화면이 구분할 수 있게 키 자체는 항상 낸다).
        "breadth_internals": _internals(),
        "unsupported_axes": _unsupported(),
        # 같은 거래일 daily 스캔(PREMARKET/CLOSE)에서 이식된 경우 또는 SH-8.9 지수 캐시 폴백의
        # 출처(파일/kind·scan_mode·시각) — "스캔 시점 산출인지 캐시 재계산인지" 정직 표기용.
        # 직접 산출(daily 파일이 최신)이면 None.
        "source": source,
        "blank_reason": blank_reason,
    }


def build_market_flows_section(candidates: dict[str, Any]) -> dict[str, Any]:
    """Project attributed board flow facts with their real completed-session anchor.

    The scan trading date is not a valid substitute for the provider's latest flow date: KIS/KRX
    investor flow can be delayed.  If either provider attribution or a board as-of date is absent,
    expose the capability as unsupported instead of presenting a stale value as current.
    """
    context = candidates.get("market_context")
    market_context = context if isinstance(context, dict) else {}
    data_sources = market_context.get("data_sources")
    source_contract = (
        data_sources.get("investor_flow")
        if isinstance(data_sources, dict) and isinstance(data_sources.get("investor_flow"), str)
        else None
    )
    rows: list[dict[str, Any]] = []
    unanchored = False
    for key, label in (("kospi", "KOSPI"), ("kosdaq", "KOSDAQ")):
        board = market_context.get(key)
        if not isinstance(board, dict):
            continue
        flow = _flow_raw if isinstance(_flow_raw := board.get("flow"), dict) else {}
        state = board.get("kr_flow_state")
        has_fact = isinstance(state, str) or any(value is not None for value in flow.values())
        if not has_fact:
            continue
        as_of = board.get("flow_asof_session")
        source = board.get("flow_source")
        if not isinstance(as_of, str) or not as_of or not isinstance(source, str) or not source:
            unanchored = True
            continue
        rows.append({
            "board": label,
            "state": state if isinstance(state, str) else None,
            "flow_asof_session": as_of,
            "source": source,
            "foreign_net_z20": _finite(flow.get("foreign_net_z20")),
            "inst_net_z20": _finite(flow.get("inst_net_z20")),
            "foreign_cum5_krw": _finite(flow.get("foreign_cum5_krw")),
            "foreign_cum20_krw": _finite(flow.get("foreign_cum20_krw")),
        })
    supported = bool(rows) and not unanchored
    if not supported:
        rows = []
    return {
        "status": "VALID" if supported else "UNSUPPORTED",
        "rows": rows,
        "source": ",".join(f"{row['board']}:{row['source']}" for row in rows) or None,
        "source_contract": source_contract,
        "as_of": max((row["flow_asof_session"] for row in rows), default=None),
        "computed_at_utc": market_context.get("computed_at_utc"),
        "freshness": candidates.get("freshness"),
        "blank_reason": None if supported else (
            "투자자 수급 provider 또는 board별 실제 as-of 거래일이 없어 현재 수급으로 표시할 수 없음."
        ),
        "error": None,
    }


def build_briefing_session_section(
    *,
    candidates: dict[str, Any],
    market_flows: dict[str, Any],
    sector_flow: dict[str, Any],
    sector_rs: dict[str, Any],
    intake_funnel: dict[str, Any],
) -> dict[str, Any]:
    """Publish one completed-session anchor without rewriting each source's observation date."""

    def normalized(value: object) -> str | None:
        raw = str(value or "").strip()
        if re.fullmatch(r"\d{8}", raw):
            return f"{raw[:4]}-{raw[4:6]}-{raw[6:]}"
        if re.fullmatch(r"\d{4}-\d{2}-\d{2}", raw):
            return raw
        return None

    context = candidates.get("market_context")
    context = context if isinstance(context, dict) else {}
    anchors = {
        "market_context": normalized(context.get("asof_session")),
        "market_flows": normalized(market_flows.get("as_of")),
        "sector_flow": normalized(sector_flow.get("data_date")),
        "sector_rs": normalized(sector_rs.get("ref_date") or sector_rs.get("asof")),
    }
    completed = [value for value in anchors.values() if value is not None]
    session_date = max(completed, default=None)
    source_dates = {
        "candidate_scan": normalized(candidates.get("trading_date")),
        "intake_funnel": normalized(intake_funnel.get("trading_date")),
    }
    source_dates.update(anchors)
    stale_sources = [
        {"section": name, "source_date": value, "session_date": session_date}
        for name, value in source_dates.items()
        if session_date is not None and value is not None and value < session_date
    ]
    return {
        "schema": "briefing_session.v1",
        "status": "OBSERVED" if session_date else "UNAVAILABLE",
        "session_date": session_date,
        "basis": "LATEST_COMPLETED_KR_SESSION" if session_date else None,
        "anchor_dates": anchors,
        "source_dates": source_dates,
        "stale_sources": stale_sources,
        "blank_reason": None if session_date else "완료된 국장 세션을 확인할 기준일이 없습니다.",
        "error": None,
    }


def _ownership_registration_rows(
    kr_rows: Sequence[dict[str, Any]],
    state_dir: Path,
    *,
    kr_error: object = None,
) -> tuple[list[dict[str, Any]], str | None]:
    """KR 표면 + US 활성 관심종목을 ownership 관측 등록집합으로 합친다.

    US 원장은 공용 ``WatchlistCurationStore`` 판독 경로를 재사용한다. 파일 부재는 아직 US 관심종목이
    없는 정상 상태지만, 손상은 빈 등록집합으로 숨기지 않고 호출자가 ``PARTIAL`` 로 각인할 오류다.
    """
    rows: list[dict[str, Any]] = []
    seen: set[tuple[str, str]] = set()
    for source in kr_rows:
        if not isinstance(source, dict):
            continue
        symbol = str(source.get("symbol") or "").strip().upper()
        if not symbol:
            continue
        market = str(source.get("market") or "KR").strip().upper()
        identity = (market, symbol)
        if identity in seen:
            continue
        seen.add(identity)
        rows.append({**source, "symbol": symbol, "market": market})

    roots = us_context_roots(state_dir)
    if roots is None:  # ``state_dir`` 가 필수인 현재 호출에서는 방어 분기다.
        return rows, None
    symbols, note = read_us_watchlist_symbols(roots)
    for symbol in sorted(symbols):
        normalized = str(symbol or "").strip().upper()
        identity = ("US", normalized)
        if not normalized or identity in seen:
            continue
        seen.add(identity)
        rows.append({
            "symbol": normalized,
            "name": normalized,
            "market": "US",
            "registration_source": "US_WATCHLIST",
        })
    errors = [str(kr_error)[:300]] if kr_error else []
    if note and note.startswith("UNREADABLE:"):
        errors.append(f"US 워치리스트 손상: {note}"[:300])
    error = " | ".join(errors)[:300] or None
    return rows, error


def _read_kr_macro_calendar(state_dir: Path) -> dict[str, Any]:
    """W4-P0b KR 경제지표 발표 캘린더(mods.go.kr 일 캐시) 소축 투영 — 표시 전용·출처표시 동봉.
    캐시 부재 = 수집 OFF(KOGL 유형 미확인) 사유가 그대로 나간다(발표 없음으로 위장 금지)."""
    from stockbot.markets.kr.sources.kr_macro_calendar import load_kr_macro_upcoming

    return load_kr_macro_upcoming(state_dir, days=45, limit=12)


def _read_kr_earnings(state_dir: Path) -> dict[str, Any]:
    """KR-EC 국장 실적 캘린더(kr_earnings_calendar.json 일 캐시) 화이트리스트 투영 — 표시 전용·
    추정 라벨(estimated/basis) 관통(날조 금지 — 확정일 아님을 화면이 그대로 안다). 부재 = honest blank."""
    raw = read_json_or_none(state_dir / "kr_earnings_calendar.json")
    if not isinstance(raw, dict):
        return {"rows": [], "kst_date": None,
                "blank_reason": "kr_earnings 캐시 없음 — DART_API_KEY 미배선 또는 첫 배치 전"}
    rows = []
    for r in raw.get("rows") or []:
        if not isinstance(r, dict):
            continue
        rows.append({k: r.get(k) for k in ("symbol", "date", "basis", "estimated", "n_samples", "deadline")})
    return {"rows": rows[:80], "kst_date": raw.get("kst_date"),
            "source": raw.get("source") if isinstance(raw.get("source"), str) else None,
            "blank_reason": None}


def _read_kr_market_news(state_dir: Path) -> dict[str, Any]:
    """Project the durable broad KR market-news cache without fetching in the browser."""
    raw = read_json_or_none(state_dir / "kr_market_news.json")
    if not isinstance(raw, dict) or raw.get("schema") != "kr_market_news.v1":
        return {
            "schema": "kr_market_news.v1", "status": "EMPTY", "rows": [],
            "generated_at_utc": None, "source": None,
            "blank_reason": "국장 시장 영향 뉴스 캐시 없음 — Naver 자격증명 또는 첫 수집 확인 필요",
        }
    rows = []
    for row in raw.get("rows") or []:
        if not isinstance(row, dict) or not isinstance(row.get("title"), str):
            continue
        rows.append({
            key: row.get(key)
            for key in ("market", "topic", "title", "url", "published_at", "source")
        })
    return {
        "schema": "kr_market_news.v1",
        "status": str(raw.get("status") or ("OK" if rows else "EMPTY")),
        "rows": rows[:80],
        "generated_at_utc": raw.get("generated_at_utc"),
        "source": raw.get("source") if isinstance(raw.get("source"), str) else None,
        "failed_topics": [str(value) for value in (raw.get("failed_topics") or [])[:10]],
        "blank_reason": None if rows else "수집된 국장 시장 영향 뉴스가 없습니다.",
    }


def _read_watchlist_news(state_dir: Path) -> dict[str, Any]:
    """Project the per-watchlist-symbol news cache (no fetching in the export or the browser).

    A missing file and a schema mismatch are different events: the first is "the collector has not
    run yet", the second is "an unknown producer wrote here".  Both stay honest blanks instead of
    an empty list that would look like "this symbol simply has no news".
    """
    try:
        raw = read_json_or_none(watchlist_news_path(state_dir))
    except (OSError, ValueError) as exc:
        return {
            "schema": "watchlist_news.v1", "status": "BROKEN", "rows": [],
            "generated_at_utc": None, "source": None, "symbol_count": 0,
            "failed_symbols": [], "blank_reason": None,
            "error": f"관심종목 뉴스 캐시 손상: {exc}"[:300],
        }
    if raw is None:
        return {
            "schema": "watchlist_news.v1", "status": "EMPTY", "rows": [],
            "generated_at_utc": None, "source": None, "symbol_count": 0,
            "failed_symbols": [],
            "blank_reason": "관심종목 뉴스 캐시 없음 — 자격증명(KR=Naver·US=Finnhub) 또는 첫 수집 확인 필요",
        }
    if not isinstance(raw, dict) or raw.get("schema") != "watchlist_news.v1":
        return {
            "schema": "watchlist_news.v1", "status": "BROKEN", "rows": [],
            "generated_at_utc": None, "source": None, "symbol_count": 0,
            "failed_symbols": [],
            "blank_reason": None,
            "error": "관심종목 뉴스 캐시 스키마 불일치(구/미지원 버전).",
        }
    rows: list[dict[str, Any]] = []
    for row in raw.get("rows") or []:
        if not isinstance(row, dict) or not isinstance(row.get("symbol"), str):
            continue
        items = []
        for item in row.get("items") or []:
            if not isinstance(item, dict) or not isinstance(item.get("title"), str):
                continue
            items.append({
                key: item.get(key) for key in ("title", "url", "published_at", "source")
            })
            if len(items) >= 5:
                break
        rows.append({
            "symbol": row.get("symbol"),
            "name": row.get("name"),
            "market": row.get("market"),
            "status": row.get("status"),
            "fetched_at_utc": row.get("fetched_at_utc"),
            "error": row.get("error"),
            "items": items,
        })
    return {
        "schema": "watchlist_news.v1",
        "status": str(raw.get("status") or ("OK" if rows else "EMPTY")),
        "rows": rows[:200],
        "generated_at_utc": raw.get("generated_at_utc"),
        "source": raw.get("source") if isinstance(raw.get("source"), str) else None,
        "symbol_count": len(rows),
        "failed_symbols": [str(value) for value in (raw.get("failed_symbols") or [])[:20]],
        "blank_reason": None if rows else "관심종목이 없거나 아직 수집된 기사가 없습니다.",
    }


def _read_us_market(state_dir: Path) -> dict[str, Any]:
    """전일 미국장 브리핑(us_market_brief.json — us_trade.observe.us_market_brief 일 캐시) 화이트리스트
    투영(owner 2026-07-19 "미장 소식"). 부재/파손 = honest blank(키 미배선·러너 미가동). 재계산·추가
    fetch 0(캐시 직독).

    ⚠️ 여기 실리는 ``quotes``/``sectors`` 는 **전일 확정 종가**다(일 캐시). 같은 축의 **실시간**은
    ``_us_realtime_live``(KIS · SH-8.14-A)가 ``index_live``/``sectors_live`` 로 따로 낸다 —
    나이가 다른 두 사실을 한 키에 합치지 않는다(합치면 소비자가 어느 쪽이 지금인지 구분 못 한다)."""
    path = state_dir / "us_market_brief.json"
    blank: dict[str, Any] = {"schema_version": None, "quotes": [], "news": [], "kst_date": None, "fetched_at_utc": None,
             "market_data_at_utc": None,
             "blank_reason": "us_market_brief 캐시 없음 — FINNHUB_API_KEY 미배선 또는 러너 미가동"}
    raw = read_json_or_none(path)
    if not isinstance(raw, dict):
        return blank
    quotes = []
    for q in raw.get("quotes") or []:
        if not isinstance(q, dict):
            continue
        quotes.append({
            "symbol": str(q.get("symbol") or ""),
            "label": str(q.get("label") or ""),
            "current": _finite(q.get("current")),
            "prev_close": _finite(q.get("prev_close")),
            "change_pct": _finite(q.get("change_pct")),
            # Cache write time is not the same as the market observation time.  Keep the
            # provider timestamp so the surface can label an intraday cache honestly.
            "ts_epoch": _finite(q.get("ts_epoch")),
        })
    news = []
    for n in raw.get("news") or []:
        if not isinstance(n, dict) or not n.get("headline"):
            continue
        _url = n.get("url")
        news.append({
            "headline": str(n.get("headline")),
            "source": str(n.get("source") or ""),
            "ts_epoch": _finite(n.get("ts_epoch")),
            # 클릭 이동(owner) — http(s) 만 통과(표시층 주입 방어).
            "url": _url if isinstance(_url, str) and _url.startswith(("http://", "https://")) else None,
            "summary": str(n.get("summary") or "") or None,
        })
    sectors = []
    for s in raw.get("sectors") or []:
        if not isinstance(s, dict):
            continue
        sectors.append({
            "symbol": str(s.get("symbol") or ""),
            "label": str(s.get("label") or ""),
            "change_pct": _finite(s.get("change_pct")),
        })
    earnings = []
    for e in raw.get("earnings") or []:
        if not isinstance(e, dict) or not e.get("date") or not e.get("symbol"):
            continue
        earnings.append({
            "date": str(e.get("date")), "symbol": str(e.get("symbol")),
            "hour": e.get("hour") if isinstance(e.get("hour"), str) else None,
            "quarter": (
                e.get("quarter") if isinstance(e.get("quarter"), int)
                and not isinstance(e.get("quarter"), bool) else None
            ),
            "year": (
                e.get("year") if isinstance(e.get("year"), int)
                and not isinstance(e.get("year"), bool) else None
            ),
            "eps_estimate": _finite(e.get("eps_estimate")),
            "revenue_estimate": _finite(e.get("revenue_estimate")),
            "eps_prior_year_actual": _finite(e.get("eps_prior_year_actual")),
            "eps_prior_year_period": (
                str(e.get("eps_prior_year_period"))
                if e.get("eps_prior_year_period") else None
            ),
            "eps_yoy_status": str(e.get("eps_yoy_status") or "UNAVAILABLE"),
            "eps_yoy_delta": _finite(e.get("eps_yoy_delta")),
            "eps_yoy_pct": _finite(e.get("eps_yoy_pct")),
            "eps_yoy_reason": str(e.get("eps_yoy_reason") or "") or None,
        })
    econ = []
    for e in raw.get("econ_calendar") or []:
        if not isinstance(e, dict) or not e.get("date") or not e.get("name"):
            continue
        # 일정 소스는 현재 FRED(date/name)만 채우지만, 향후 공식 발표값 소스가
        # actual/estimate/previous를 보강할 때 surface 경계에서 잘리지 않게 계약을
        # 먼저 고정한다. 값이 없으면 None — 화면은 이를 발표 전/미수집으로 표시한다.
        econ.append({
            "event_id": str(e.get("event_id") or "") or None,
            "date": str(e.get("date")),
            "name": str(e.get("name")),
            "actual": _finite(e.get("actual")),
            "estimate": _finite(e.get("estimate")),
            "survey_consensus": _finite(e.get("survey_consensus", e.get("estimate"))),
            "model_nowcast": _finite(e.get("model_nowcast")),
            "previous": _finite(e.get("previous")),
            "previous_initial": _finite(e.get("previous_initial")),
            "previous_revised": _finite(e.get("previous_revised")),
            "unit": str(e.get("unit") or "") or None,
            "importance": str(e.get("importance") or "") or None,
            "scheduled_at_utc": (
                str(e.get("scheduled_at_utc")) if e.get("scheduled_at_utc") else None
            ),
            "released_at_utc": (
                str(e.get("released_at_utc")) if e.get("released_at_utc") else None
            ),
            "quality": str(e.get("quality") or "") or None,
            "source_status": str(e.get("source_status") or "") or None,
            "source_url": (
                e.get("source_url") if isinstance(e.get("source_url"), str)
                and e.get("source_url", "").startswith(("http://", "https://")) else None
            ),
        })
    quote_epochs = [
        ts for q in quotes
        if isinstance(ts := q.get("ts_epoch"), (int, float))
        and not isinstance(ts, bool) and ts > 0
    ]
    market_data_at_utc = None
    if quote_epochs:
        try:
            market_data_at_utc = datetime.fromtimestamp(
                max(quote_epochs), UTC
            ).isoformat()
        except (OSError, OverflowError, ValueError):
            market_data_at_utc = None
    return {
        "schema_version": (
            str(raw.get("schema_version")) if raw.get("schema_version") else None
        ),
        "quotes": quotes, "news": news, "sectors": sectors, "earnings": earnings,
        "econ_calendar": econ,
        "kst_date": raw.get("kst_date") if isinstance(raw.get("kst_date"), str) else None,
        "fetched_at_utc": (
            raw.get("fetched_at_utc") if isinstance(raw.get("fetched_at_utc"), str) else None
        ),
        "market_data_at_utc": market_data_at_utc,
        "blank_reason": None if (quotes or news) else "캐시에 데이터 0(fetch 실패 지속)",
    }


def _project_prediction_markets(value: object) -> list[dict[str, Any]]:
    """Whitelist finalized on-chain CONTEXT_ONLY fills; malformed rows are not promoted."""
    if not isinstance(value, list):
        return []
    projected: list[dict[str, Any]] = []
    for raw in value[:12]:
        if not isinstance(raw, dict):
            continue
        probability = _finite(raw.get("probability"))
        if (
            probability is None
            or not 0.0 <= probability <= 1.0
            or raw.get("provider") != "POLYMARKET"
            or raw.get("provider_route") != "POLYGON_ONCHAIN"
            or raw.get("probability_basis") != "LAST_CONFIRMED_ONCHAIN_FILL"
            or raw.get("mapping_basis") != "EXACT_ONCHAIN_TOKEN_REGISTRY"
            or raw.get("confirmation_basis") != "POLYGON_FINALIZED_BLOCK_TAG"
            or raw.get("chain_id") != 137
            or raw.get("decision_use") != "CONTEXT_ONLY"
        ):
            continue
        source_url = str(raw.get("source_url") or "")[:500]
        if not source_url.startswith("https://polymarket.com/event/"):
            source_url = ""
        evidence_url = str(raw.get("evidence_url") or "")[:500]
        if not re.fullmatch(
            r"https://polygonscan\.com/tx/0x[0-9a-fA-F]{64}#eventlog",
            evidence_url,
        ):
            evidence_url = ""
        token_id = str(raw.get("outcome_token_id") or "")[:78]
        block_number = raw.get("block_number")
        log_index = raw.get("log_index")
        if (
            not token_id.isdigit()
            or int(token_id) <= 0
            or isinstance(block_number, bool)
            or not isinstance(block_number, int)
            or block_number < 0
            or isinstance(log_index, bool)
            or not isinstance(log_index, int)
            or log_index < 0
        ):
            continue
        volume = _finite(raw.get("volume_usd"))
        liquidity = _finite(raw.get("liquidity_usd"))
        projected.append({
            "provider": "POLYMARKET",
            "provider_route": "POLYGON_ONCHAIN",
            "mapping_id": str(raw.get("mapping_id") or "")[:160] or None,
            "market_id": None,
            "condition_id": str(raw.get("condition_id") or "")[:160] or None,
            "outcome_token_id": token_id,
            "market_slug": str(raw.get("market_slug") or "")[:240] or None,
            "question": str(raw.get("question") or "")[:500] or None,
            "outcome_label": str(raw.get("outcome_label") or "")[:120] or None,
            "probability": probability,
            "probability_basis": "LAST_CONFIRMED_ONCHAIN_FILL",
            "observed_at_utc": str(raw.get("observed_at_utc") or "")[:80] or None,
            "provider_updated_at_utc": (
                str(raw.get("provider_updated_at_utc") or "")[:80] or None
            ),
            "market_closes_at_utc": (
                str(raw.get("market_closes_at_utc") or "")[:80] or None
            ),
            "volume_usd": volume if volume is None or volume >= 0 else None,
            "liquidity_usd": liquidity if liquidity is None or liquidity >= 0 else None,
            "source_url": source_url or None,
            "evidence_url": evidence_url or None,
            "mapping_basis": "EXACT_ONCHAIN_TOKEN_REGISTRY",
            "identity_verification": (
                "FINALIZED_TRANSACTION_CONDITION_AND_TOKEN_ID"
            ),
            "chain_id": 137,
            "confirmation_basis": "POLYGON_FINALIZED_BLOCK_TAG",
            "exchange": str(raw.get("exchange") or "")[:32] or None,
            "exchange_address": str(raw.get("exchange_address") or "")[:42] or None,
            "side": str(raw.get("side") or "")[:8] or None,
            "block_number": block_number,
            "block_hash": str(raw.get("block_hash") or "")[:66] or None,
            "transaction_hash": str(raw.get("transaction_hash") or "")[:66] or None,
            "log_index": log_index,
            "decision_use": "CONTEXT_ONLY",
        })
    return projected


def _read_macro_release_analysis(
    state_dir: Path, now: datetime | None = None
) -> dict[str, Any]:
    path = state_dir / "macro_releases.sqlite3"
    if not path.exists():
        return {
            "schema": "macro_release_analysis.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            "error": None,
            "blank_reason": "공식 macro PIT 스냅샷 없음",
        }
    try:
        cutoff = now or utc_now()
        if cutoff.tzinfo is None:
            cutoff = cutoff.replace(tzinfo=UTC)
        cutoff = cutoff.astimezone(UTC)
        # Upcoming schedules belong to the calendar card, not to "발표 해석".  The old unbounded
        # read fed the oldest schedule-only rows to a UI ``slice(0, 12)`` and made current releases
        # look permanently UNOBSERVED.
        # 이 카드는 US 축(2년물·달러·지수선물 서술)이다 — 공용 원장의 KR 행(W4-P0b)은
        # `kr_macro_calendar` 카드가 받는다. country 없는 구 행은 US(폴백 = 현행 동작 보존).
        events = [
            event for event in MacroReleaseStore(path, read_only=True).latest(
                (cutoff - timedelta(days=90)).isoformat(), cutoff.isoformat(),
                as_of_utc=cutoff.isoformat(),
            )
            if str(event.get("country") or "US").upper() == "US"
        ]
        rows = [
            {
                **interpret_macro_release(event, event.get("reactions") or {}, as_of=cutoff.isoformat()),
                # 해석 산출에는 **도착시각**이 없다. 결정 피처의 PIT 게이트는 사건 시각이 아니라
                # 수집 시각만 쓰므로(사건 시각 폴백 = lookahead), **actual 이 처음 관측된 시각**
                # (store fold 파생 — 감사 A5)을 우선 싣는다.  구 수집분은 received_at_utc 가 매
                # 사이클 갱신돼 "언제 알게 됐나"가 전진하던 결함이 있었다.
                "received_at_utc": (
                    event.get("actual_first_captured_at_utc") or event.get("received_at_utc")
                ),
                "scheduled_at_utc": event.get("scheduled_at_utc"),
                "released_at_utc": event.get("released_at_utc"),
                "actual": event.get("actual"),
                "unit": event.get("unit"),
                "data_period": event.get("data_period"),
                "actual_source": event.get("actual_source"),
                "actual_series_id": event.get("actual_series_id"),
                "actual_basis": event.get("actual_basis"),
                "quality": event.get("quality"),
                # 반응 관측 상세(macro_reaction_collector 산출) — interpret 가 쓰는 reactions/
                # confirmation 에 더해 화면 타임라인·근거 라벨·결손 사유를 그대로 투영한다.
                "reaction_timeline": event.get("reaction_timeline"),
                "reaction_basis": event.get("reaction_basis"),
                "reaction_baselines": event.get("reaction_baselines"),
                "reaction_gaps": event.get("reaction_gaps"),
                "reaction_windows_min": event.get("reaction_windows_min"),
                "reaction_captured_at_utc": event.get("reaction_captured_at_utc"),
                # 컨센서스 출처·수집시각(PIT 증빙) — 예상 열의 근거를 화면이 말할 수 있게 한다.
                "survey_consensus": usable_consensus(event)[0],
                "survey_consensus_raw": event.get("survey_consensus"),
                "consensus_source": event.get("consensus_source"),
                "consensus_captured_at_utc": event.get("consensus_captured_at_utc"),
            }
            for event in events
            if isinstance(event, dict)
        ]
        rows.sort(
            key=lambda row: str(
                row.get("released_at_utc") or row.get("scheduled_at_utc") or ""
            ),
            reverse=True,
        )
    except (OSError, ValueError, TypeError, sqlite3.Error) as exc:
        return {
            "schema": "macro_release_analysis.v1",
            "status": "BROKEN",
            "as_of": None,
            "rows": [],
            "error": f"macro release store unreadable: {type(exc).__name__}",
            "blank_reason": None,
        }
    observed_count = sum(row.get("what_changed") != "ACTUAL_UNAVAILABLE" for row in rows)
    # ── 다음 발표(upcoming) — 같은 원장의 미래 일정 행을 예상(설문/모델)과 함께 투영한다.
    # 과거 해석과 분리된 별도 목록이다(발표 해석 rows 에 미래 일정을 섞으면 UNOBSERVED 로 오염).
    upcoming: list[dict[str, Any]] = []
    foreign_upcoming: list[dict[str, Any]] = []
    try:
        all_future = list(MacroReleaseStore(path, read_only=True).latest(
            cutoff.isoformat(), (cutoff + timedelta(days=45)).isoformat(),
            as_of_utc=cutoff.isoformat(),
        ))
    except (OSError, ValueError, TypeError, sqlite3.Error):
        all_future = []
    # country 없는 구 행은 US(폴백 = 현행 동작 보존).  W11-A 로 원장에 비-US 보조 행(EUR/JPY/CNY)
    # 이 들어오므로 **버리지 않고 국가별로 갈라서** 낸다 — 미장 카드에 국가 표기 없이 섞이면
    # 화면이 거짓말을 하고, 조용히 버리면 owner 가 수집한 사실이 사라진다(§3-O⑤).
    future_events = [
        event for event in all_future
        if str(event.get("country") or "US").upper() == "US"
    ]
    for event in future_events:
        if not isinstance(event, dict) or event.get("actual") is not None:
            continue
        scheduled = str(event.get("scheduled_at_utc") or "")
        if not scheduled:
            continue
        upcoming.append({
            "event_id": event.get("event_id"),
            "kind": event.get("kind"),
            "scheduled_at_utc": scheduled,
            "survey_consensus": event.get("survey_consensus"),
            "survey_consensus_raw": event.get("survey_consensus_raw"),
            "consensus_source": event.get("consensus_source"),
            "consensus_captured_at_utc": event.get("consensus_captured_at_utc"),
            "model_nowcast": usable_nowcast(event, as_of=cutoff.isoformat())[0],
            "model_nowcast_raw": event.get("model_nowcast"),
            "model_nowcast_unavailable_reason": usable_nowcast(event, as_of=cutoff.isoformat())[1],
            "model_nowcast_as_of": event.get("model_nowcast_as_of"),
            "model_nowcast_captured_at_utc": event.get("model_nowcast_captured_at_utc"),
            "model_nowcast_source": event.get("model_nowcast_source"),
            # 특정 결과조건의 시장확률. 설문/모델 예상 수치와 단위가 달라 별도 배열로만 낸다.
            "prediction_markets": _project_prediction_markets(
                event.get("prediction_markets")
            ),
            "prediction_market_captured_at_utc": event.get(
                "prediction_market_captured_at_utc"
            ),
            "quality": event.get("quality"),
            "source_url": event.get("source_url"),
        })
    upcoming.sort(key=lambda row: str(row.get("scheduled_at_utc") or ""))
    for event in all_future:
        if not isinstance(event, dict):
            continue
        country = str(event.get("country") or "US").upper()
        # 제외 2종: US/USD 는 위 upcoming 축이, ``KR``(W4-P0b mods.go.kr 발표 캘린더)은 전용 카드
        # (kr_macro_calendar)가 이미 소유한다 — 실으면 같은 일정이 두 카드에 두 번 뜬다.
        # ``KRW``(보조 캘린더의 원화 행 · 실측 0건)는 그 전용 카드의 소스가 아니므로 **여기 남긴다**
        # (버리면 수집한 사실이 화면에서 사라진다 — country 칸이 KRW 라고 말한다).
        if country in {"US", "USD", "KR"} or event.get("actual") is not None:
            continue
        scheduled = str(event.get("scheduled_at_utc") or "")
        if not scheduled:
            continue
        # 비-US 행은 숫자 컨센서스를 갖지 않는다(생산자가 승격을 막는다) — 원문 문자열만 낸다.
        foreign_upcoming.append({
            "event_id": event.get("event_id"),
            "country": country,
            "kind": event.get("kind"),
            "title_raw": event.get("title_raw"),
            "scheduled_at_utc": scheduled,
            "importance_raw": event.get("importance_raw"),
            "previous_raw": event.get("previous_raw"),
            "schedule_source": event.get("schedule_source"),
        })
    foreign_upcoming.sort(key=lambda row: str(row.get("scheduled_at_utc") or ""))
    foreign_upcoming = foreign_upcoming[:_MACRO_FOREIGN_UPCOMING_LIMIT]
    foreign_countries: dict[str, int] = {}
    for row in foreign_upcoming:
        code = str(row.get("country") or "")
        foreign_countries[code] = foreign_countries.get(code, 0) + 1
    # ── 반응 이력 요약(시장변동예측 재료) — **자기 PIT 관측**(+30분 확인창)의 kind별 축 분포.
    # 예측 수치를 만들지 않는다: 관측된 표본의 중앙값·범위·n 만 낸다(소표본은 n 이 말한다).
    reaction_history: dict[str, dict[str, Any]] = {}
    for row in rows:
        kind = str(row.get("kind") or "")
        reactions = row.get("transmission") or {}
        if not kind or not isinstance(reactions, dict) or not reactions:
            continue
        bucket = reaction_history.setdefault(kind, {"n": 0, "axes": {}})
        bucket["n"] += 1
        for axis, value in reactions.items():
            if not isinstance(value, (int, float)):
                continue
            bucket["axes"].setdefault(str(axis), []).append(float(value))
    for bucket in reaction_history.values():
        summarized: dict[str, Any] = {}
        for axis, values in bucket["axes"].items():
            ordered = sorted(values)
            mid = len(ordered) // 2
            median = (
                ordered[mid] if len(ordered) % 2
                else (ordered[mid - 1] + ordered[mid]) / 2.0
            )
            summarized[axis] = {
                "median_pct": round(median, 4),
                "min_pct": round(ordered[0], 4),
                "max_pct": round(ordered[-1], 4),
                "n": len(ordered),
            }
        bucket["axes"] = summarized
    return {
        "schema": "macro_release_analysis.v1",
        "status": "OBSERVED" if observed_count else "PENDING_ACTUAL" if rows else "EMPTY",
        "as_of": max(
            (str(event.get("received_at_utc") or "") for event in events), default=""
        ) or None,
        "rows": rows,
        "upcoming": upcoming,
        # 비-US 일정(보조 캘린더 다통화 보존분) — **별 축**이다.  해석 rows·US upcoming 과 절대
        # 섞지 않는다: kind 는 제목 슬러그이고 예상 숫자가 없어 서프라이즈 축으로 읽으면 안 된다.
        "foreign_upcoming": foreign_upcoming,
        "foreign_countries": foreign_countries,
        "foreign_note": (
            "비-US 일정은 제목 원문·중요도만 보존합니다(추적 kind·예상 숫자 없음). 미국 "
            "서프라이즈·이벤트 게이트 계산에는 들어가지 않습니다."
        ),
        "reaction_history": reaction_history,
        "reaction_history_basis": "관측된 발표의 +30분 확인창 % 변화 — 예측이 아니라 표본 분포",
        "observed_count": observed_count,
        "unobserved_count": len(rows) - observed_count,
        "error": None,
        "blank_reason": (
            None
            if observed_count
            else "최근 90일 공식 일정은 있으나 실제값이 확인된 발표가 없습니다."
            if rows
            else "최근 90일 공식 발표 행 없음"
        ),
    }


def _parse_utc_instant(value: object) -> datetime | None:
    text = str(value or "").strip()
    if not text:
        return None
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    return (parsed if parsed.tzinfo else parsed.replace(tzinfo=UTC)).astimezone(UTC)


def _figure_digest_projection(cache_dir: Path, post_id: str) -> dict[str, Any]:
    """post 별 원문 실독 다이제스트 투영 — 없음/실패를 '정상'으로 위장하지 않는다.

    검수 반영: ①원문 fetch 의 결정적 REJECTED 는 "대기"가 아니라 수집 불가로 말한다(S2-3)
    ②(원문 지문·프롬프트 계약) 신원이 현재와 다르면 구 산출을 현재 것처럼 내보내지 않는다
    (S2-5) ③절단·실독 URL 을 함께 실어 화면에서 대조 가능하게 한다(S2-4·S3-2).
    """
    try:
        doc = read_json_or_none(doc_cache_path(cache_dir, post_id)) if post_id else None
        raw = read_json_or_none(llm_digest_path(cache_dir, post_id)) if post_id else None
    except ValueError:  # 비정형 post_id — 섹션 전체를 BROKEN 으로 끌고 가지 않는다
        doc = raw = None
    doc_record = (
        doc if isinstance(doc, dict)
        and doc.get("schema_version") == FIGURE_DOC_SCHEMA_VERSION
        and doc.get("post_id") == post_id
        else None
    )
    if doc_record is not None and doc_record.get("status") == "REJECTED":
        return {
            "status": "DOC_REJECTED",
            "reason": (
                f"원문 수집 불가 — {doc_record.get('reject_reason') or '사유 미기록'}"
            ),
        }
    if not (
        isinstance(raw, dict)
        and raw.get("schema_version") == PUBLIC_FIGURE_DIGEST_SCHEMA_VERSION
        and raw.get("post_id") == post_id
    ):
        return {
            "status": "PENDING",
            "reason": "원문 AI 해석 대기 — 분석 워커의 로컬 LLM 슬롯이 아직 생산하지 않았습니다",
        }
    if raw.get("prompt_revision") != PUBLIC_FIGURE_DIGEST_PROMPT_REVISION:
        return {
            "status": "STALE_IDENTITY",
            "reason": "해석 계약(프롬프트)이 갱신돼 재생산 대기 중입니다",
            "model": raw.get("model"),
            "created_at_utc": raw.get("created_at_utc"),
        }
    if doc_record is not None and doc_record.get("status") == "FETCHED":
        expected = str(doc_record.get("text_sha256") or "")[:16]
        if expected and raw.get("source_doc_fingerprint") != expected:
            return {
                "status": "STALE_IDENTITY",
                "reason": "원문이 갱신돼 재생산 대기 중입니다",
                "model": raw.get("model"),
                "created_at_utc": raw.get("created_at_utc"),
            }
    if raw.get("status") != "PRODUCED" or not isinstance(raw.get("digest"), dict):
        return {
            "status": "REJECTED",
            "reason": str(raw.get("reject_reason") or "다이제스트 폐기(사유 미기록)"),
            "model": raw.get("model"),
            "created_at_utc": raw.get("created_at_utc"),
        }
    digest = raw["digest"]
    return {
        "status": "PRODUCED",
        "summary": digest.get("summary"),
        "key_points": digest.get("key_points") or [],
        "stance": digest.get("stance"),
        "stance_evidence": digest.get("stance_evidence"),
        "model": raw.get("model"),
        "prompt_revision": raw.get("prompt_revision"),
        "created_at_utc": raw.get("created_at_utc"),
        "source_truncated": bool(doc_record.get("text_truncated"))
        if doc_record is not None else None,
        "source_read_url": (
            doc_record.get("followed_url") or doc_record.get("source_url")
        ) if doc_record is not None else None,
        "authority": "CONTEXT_ONLY",
    }


def _figure_reaction_projection(
    cache_dir: Path, post_id: str, category: object, published_at_utc: object,
) -> dict[str, Any] | None:
    """확인 자산 반응 관측 + 결정적 우호/부담 판정(read-time — 정책 갱신이 즉시 반영)."""
    axes, _want_kr = watch_axis_plan(category)
    if not axes:
        return None
    try:
        raw = read_json_or_none(reaction_cache_path(cache_dir, post_id)) if post_id else None
    except ValueError:
        raw = None
    record = (
        raw if isinstance(raw, dict)
        and raw.get("schema_version") == FIGURE_REACTION_SCHEMA_VERSION
        else None
    )
    if record is None:
        # 검수 S3-1: 수집 자격 창(60일) 밖 post 를 "관측 대기"로 표기하면 영원한 거짓 대기다.
        published = _parse_utc_instant(published_at_utc)
        if published is not None and (
            datetime.now(UTC) - published
        ) > timedelta(days=REACTION_ELIGIBLE_DAYS):
            return {
                "confirmation": "NOT_COLLECTED",
                "confirmation_ko": (
                    f"관측 창({REACTION_ELIGIBLE_DAYS}일) 밖 발표라 반응을 수집하지 않습니다"
                ),
                "axis_rows": [],
                "kr_next_session": {"status": "NOT_APPLICABLE", "rows": []},
            }
    return interpret_post_reactions(category, record)


def _read_public_figure_posts(state_dir: Path) -> dict[str, Any]:
    path = state_dir / PUBLIC_FIGURE_STORE_FILENAME
    if not path.exists():
        return {
            "schema": "public_figure_posts.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            "error": None,
            "blank_reason": "검증된 인물·기관 원문 스냅샷 없음",
        }
    try:
        raw_rows = PublicFigureStore(path).latest(limit=100)
        rows = []
        for source in raw_rows:
            url = str(source.get("source_url") or "")
            # 원문은 append-only 증거지만 분류·전달경로 정책은 read-time projection이다. 초기 버전이
            # 저장한 interpretation_json을 그대로 우선하면 새 오분류 규칙과 설명 필드가 영구히
            # 적용되지 않는다. 저장된 확장 필드는 보존하되 현재 정책 필드가 항상 권위를 갖는다.
            stored_interpretation = source.get("interpretation")
            interpretation = {
                **(
                    stored_interpretation
                    if isinstance(stored_interpretation, dict) else {}
                ),
                **interpret_public_figure_post(source),
            }
            # owner 2026-08-26: 템플릿 위에 실물을 얹는다 — ①원문 실독 LLM 다이제스트
            # ②확인 자산 실관측 + 결정적 우호/부담 판정. LOW(행정 공지)는 화면에서 제외되는
            # 행이라 투영을 붙이지 않는다(파일 읽기 낭비 + 소비자 없음).
            post_id = str(source.get("post_id") or "")
            original_digest: dict[str, Any] | None = None
            reaction_reading: dict[str, Any] | None = None
            if str(interpretation.get("relevance") or "").upper() != "LOW":
                cache_dir = digest_cache_dir(state_dir)
                original_digest = _figure_digest_projection(cache_dir, post_id)
                reaction_reading = _figure_reaction_projection(
                    cache_dir, post_id, interpretation.get("category"),
                    source.get("published_at_utc"),
                )
            rows.append({
                "post_id": post_id,
                "person_id": str(source.get("person_id") or ""),
                "display_name": str(source.get("display_name") or ""),
                "platform": str(source.get("platform") or ""),
                "verification": str(source.get("verification") or ""),
                "published_at_utc": source.get("published_at_utc"),
                "collected_at_utc": source.get("collected_at_utc"),
                "source_url": url if url.startswith("https://") else None,
                "title": str(source.get("raw_title") or ""),
                "excerpt": str(source.get("raw_excerpt") or ""),
                "mapped_symbols": [
                    str(symbol) for symbol in source.get("mapped_symbols") or []
                    if isinstance(symbol, str)
                ],
                "interpretation": interpretation,
                "original_digest": original_digest,
                "reaction_reading": reaction_reading,
            })
    except (OSError, ValueError, TypeError) as exc:
        return {
            "schema": "public_figure_posts.v1",
            "status": "BROKEN",
            "as_of": None,
            "rows": [],
            "error": f"public figure store unreadable: {type(exc).__name__}",
            "blank_reason": None,
        }
    return {
        "schema": "public_figure_posts.v1",
        "status": "OBSERVED" if rows else "EMPTY",
        "as_of": max((str(row.get("collected_at_utc") or "") for row in rows), default="") or None,
        "rows": rows,
        "error": None,
        "blank_reason": None if rows else "최근 7일 검증 원문 없음",
    }


def _read_versioned_section(
    state_dir: Path,
    filename: str,
    *,
    schema: str,
    blank_reason: str,
) -> dict[str, Any]:
    raw = read_json_or_none(state_dir / filename)
    if not isinstance(raw, dict) or raw.get("schema") != schema:
        return {
            "schema": schema,
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            "error": None,
            "blank_reason": blank_reason,
        }
    common = {
        "schema": schema,
        "status": str(raw.get("status") or "UNAVAILABLE"),
        "as_of": raw.get("as_of") if isinstance(raw.get("as_of"), str) else None,
        "error": raw.get("error") if isinstance(raw.get("error"), str) else None,
        "blank_reason": (
            raw.get("blank_reason")
            if isinstance(raw.get("blank_reason"), str)
            else None
        ),
    }
    if schema == "open_gap_forecast.v1":
        input_rows = raw.get("inputs_used")
        inputs_used: dict[str, dict[str, Any]] = {}
        if isinstance(input_rows, dict):
            for name, source in input_rows.items():
                if not isinstance(name, str) or not isinstance(source, dict):
                    continue
                inputs_used[name] = {
                    key: source.get(key)
                    for key in (
                        "return_pct", "age_s", "quality", "weight",
                        "feature_value", "normalization",
                    )
                    if key in source
                }
        excluded = raw.get("excluded_inputs")
        return {
            **common,
            "forecast_pct": _finite(raw.get("forecast_pct")),
            "interval_low": _finite(raw.get("interval_low")),
            "interval_high": _finite(raw.get("interval_high")),
            "prob_gap_up": _finite(raw.get("prob_gap_up")),
            "inputs_used": inputs_used,
            "excluded_inputs": {
                str(name): str(reason)
                for name, reason in excluded.items()
                if isinstance(name, str) and isinstance(reason, str)
            } if isinstance(excluded, dict) else {},
            "training_end_session": (
                raw.get("training_end_session")
                if isinstance(raw.get("training_end_session"), str)
                else None
            ),
            "n_train": raw.get("n_train") if isinstance(raw.get("n_train"), int) else None,
            "walk_forward_mae": _finite(raw.get("walk_forward_mae")),
            "direction_hit_rate": _finite(raw.get("direction_hit_rate")),
            "model_version": (
                raw.get("model_version")
                if isinstance(raw.get("model_version"), str)
                else None
            ),
            "authority": (
                raw.get("authority")
                if raw.get("authority") == "OBSERVE_ONLY"
                else "OBSERVE_ONLY"
            ),
        }
    if schema == "linked_ideas.v1":
        rows: list[dict[str, Any]] = []
        for source in raw.get("rows") or []:
            if not isinstance(source, dict):
                continue
            evidence_url = source.get("evidence_url")
            rows.append({
                key: source.get(key)
                for key in (
                    "relation_id", "kr_symbol", "linked_symbol", "relation_type", "label",
                    "relationship",
                    "status", "verified_at", "common_sessions", "spread_returns", "zscore",
                )
                if key in source
            } | {
                "evidence_url": (
                    evidence_url
                    if isinstance(evidence_url, str) and evidence_url.startswith("https://")
                    else None
                ),
            })
        return {**common, "rows": rows}
    return {**common, "rows": []}


def _merge_us_market_sections(
    daily: dict[str, Any],
    live: dict[str, Any],
) -> dict[str, Any]:
    """전일 브리핑과 실시간 축을 합치되 카드 대표 시각은 실제 최신 관측으로 정한다.

    ``daily.fetched_at_utc``를 덮지 않는다. 그 값은 quotes/news 일 캐시의 provenance이고,
    실시간 축은 각 하위 블록의 ``fetched_at_utc``를 계속 소유한다. 최상위 ``as_of``만 이 복합
    섹션에서 가장 최근에 성공한 관측을 가리켜, 새 시세가 있는데도 오래된 뉴스 날짜가 시장 카드
    헤더에 대표 시각으로 노출되는 오류를 막는다.
    """
    merged = {**daily, **live}
    candidates: list[tuple[datetime, str]] = []
    values: list[object] = [daily.get("fetched_at_utc")]
    for key in ("futures_live", "index_live", "sectors_live"):
        block = live.get(key)
        if isinstance(block, dict):
            values.append(block.get("fetched_at_utc"))
    for value in values:
        if not isinstance(value, str) or not value.strip():
            continue
        try:
            parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
            if parsed.tzinfo is None or parsed.utcoffset() is None:
                continue
            candidates.append((parsed.astimezone(UTC), value))
        except ValueError:
            continue
    if candidates:
        merged["as_of"] = max(candidates, key=lambda item: item[0])[1]
    return merged


def _section_population(section: object, key: str) -> int:
    """섹션의 관측 건수(리스트 길이 또는 count 류 정수). 판독 불가 = 0(날조하지 않는다)."""
    if not isinstance(section, dict):
        return 0
    value = section.get(key)
    if isinstance(value, list | tuple):
        return len(value)
    if isinstance(value, int) and not isinstance(value, bool):
        return max(value, 0)
    return 0


def _layer_population(snapshot: dict[str, Any]) -> tuple[int, int]:
    """(state 계층 관측 건수 합, observe 계층 관측 건수 합).

    두 계층은 **서로 다른 env 키**(``DATA_STATE_DIR``/``DATA_OBSERVE_DIR``)로 해소되므로, 한쪽만
    어긋난 producer 는 "state 전부 0 + observe 실데이터"라는 지문을 남긴다(2026-08-04 SC-0 실사고).
    """
    scenarios = snapshot.get("scenarios")
    state_total = (
        _section_population(snapshot.get("watchlist"), "rows")
        + _section_population(scenarios, "watching")
        + _section_population(scenarios, "entered")
        + _section_population(snapshot.get("analysis_jobs"), "count")
        + _section_population(snapshot.get("scenario_evaluation_jobs"), "count")
        + _section_population(snapshot.get("command_receipts"), "count")
    )
    observe_total = (
        _section_population(snapshot.get("candidates"), "count")
        + _section_population(snapshot.get("company_analysis"), "count")
        + _section_population(snapshot.get("chart_series"), "count")
    )
    return state_total, observe_total


def _absolute_or_none(path: str | Path) -> str | None:
    """상대경로를 절대경로 문자열로. 해석 불가(cwd 삭제 등)면 ``None`` — 각인 실패가 export 를 죽이지 않는다."""
    try:
        return str(Path(path).resolve())
    except OSError:
        return None


def _build_producer_roots(
    snapshot: dict[str, Any],
    *,
    state_dir: Path,
    observe_dir: Path,
    ledger_root: str | Path,
) -> dict[str, Any]:
    """producer 가 **실제로 해석한** 계층 루트를 절대경로로 각인 + state 계층 결손 이상신호.

    2026-08-04 SC-0: 어떤 out-of-band producer 가 state 루트만 다른 곳으로 해석한 채 운영 스냅샷을
    덮어써(워치리스트 19·분석잡 47 → 화면 0) 모든 state 섹션이 "0건(정상)"이라는 **거짓 정상**을
    출력했다. 스냅샷에 producer 신원과 실해석 루트가 없어 사후 추적이 불가능했던 것이 결함의 절반이다
    — 이 블록이 그 절반을 닫는다(값과 출처는 항상 함께).
    """
    state_total, observe_total = _layer_population(snapshot)
    state_path = Path(state_dir)
    anomaly = None
    if state_total == 0 and observe_total > 0:
        anomaly = (
            f"state 계층 전 섹션 0건인데 observe 계층은 {observe_total}건 — "
            "state 루트 오해석 의심(워치리스트·시나리오·분석잡 원장을 확인하라)"
        )
        log.warning(
            "surface_state_layer_empty_while_observe_populated",
            extra={
                "state_dir": str(state_path),
                "observe_dir": str(observe_dir),
                "observe_population": observe_total,
                "state_dir_exists": state_path.exists(),
            },
        )
    return {
        "state_dir_resolved": _absolute_or_none(state_path),
        "observe_dir_resolved": _absolute_or_none(observe_dir),
        "ledger_dir_resolved": _absolute_or_none(ledger_root),
        "cwd": _absolute_or_none("."),
        "state_dir_exists": state_path.exists(),
        "state_population": state_total,
        "observe_population": observe_total,
        "entrypoint": Path(sys.argv[0]).name if sys.argv and sys.argv[0] else None,
        "pid": os.getpid(),
        "state_layer_anomaly": anomaly,
    }


def build_market_briefs_section(
    state_dir: str | Path,
    *,
    session_date: str,
) -> dict[str, Any]:
    """Project only requested-date briefs while exposing last-success metadata separately.

    S13-1(2026-09-05): 지난 날짜 브리핑 **본문**(``history``)은 더 이상 스냅샷에 싣지 않는다.
    실측 38.9MB(파일의 23.1%)였고 저장소 전 grep 소비자 0건이었다 — 데스크 투영은 그 자리를 비워
    보냈고(``build_desk_surface_projection``), 정본 API 도 ``kinds`` 만 읽었다. 이력은 원장
    (:class:`~trade.application.market_brief_store.MarketBriefStore`)이 소유하고 스냅샷은
    ``available_dates`` + :data:`MARKET_BRIEF_HISTORY_DELIVERY` 로 "어디에 있는지"만 말한다.
    ``run_retention`` 의 차트 revision 참조 수집은 ``data/state`` 원장을 직접 훑으므로(이 사본이
    아니라) pin 참조 무결성에는 영향이 없다.

    ``non_trading_session`` / ``non_trading_dates`` (2026-08-17 추가·additive): 그 날짜가 **확정
    휴장일**인지 표시한다. 발행 게이트(:func:`_export_surface_snapshot_unlocked`)는 앞으로의 오발행을
    막지만, 게이트 이전에 이미 영속된 브리핑(광복절 대체공휴일 실물 4건 — PREMARKET 1·POSTMARKET 3)은
    원장에 그대로 남는다(삭제 금지). 그것이 이력에서 정상 세션처럼 보이지 않도록 **소비자가 구분할
    수 있는 사실**을 같이 싣는다. 기존 키는 하나도 바꾸지 않는다(형태 변경 0 · 추가만).
    판정은 발행 게이트와 **같은 술어**(:func:`_kr_confirmed_non_trading_session`)를 쓴다 —
    확정 휴장만 True 이고 모름·캘린더 미가용·조회실패는 False(날조 0).
    """
    try:
        catalog = MarketBriefStore(state_dir).catalog()
    except OSError as exc:
        return {
            "status": "BROKEN", "session_date": session_date, "kinds": {},
            "non_trading_session": _kr_confirmed_non_trading_session(session_date),
            "non_trading_dates": [],
            "errors": [{"file": "<catalog>", "error": str(exc)[:300]}],
        }
    kinds: dict[str, Any] = {}
    current_count = 0
    for kind in BriefKind:
        history = [brief for brief in catalog.briefs if brief.kind is kind]
        current = [brief for brief in history if brief.session_date == session_date]
        last = history[-1] if history else None
        items = [brief.to_dict() for brief in current]
        current_count += len(items)
        kinds[kind.value] = {
            "status": "PRODUCED" if items else "NOT_PRODUCED",
            "items": items,
            "last_successful_at": last.data_cutoff if last else None,
            "last_successful_session_date": last.session_date if last else None,
        }
    errors = [{"file": name, "error": detail} for name, detail in catalog.errors]
    available_dates = sorted({brief.session_date for brief in catalog.briefs})[-30:]
    if current_count and errors:
        status = "PARTIAL"
    elif errors:
        status = "BROKEN"
    elif current_count:
        status = "VALID"
    else:
        status = "EMPTY"
    return {
        "status": status,
        "session_date": session_date,
        "kinds": kinds,
        "available_dates": available_dates,
        # 이력에 남은 오발행을 소비자가 표시할 수 있게 하는 사실 축(additive). 선택 날짜 1건 +
        # 이력 날짜 전수 — 화면은 이 목록으로 해당 날짜 묶음에 "비거래일" 표식을 붙일 수 있다.
        "non_trading_session": _kr_confirmed_non_trading_session(session_date),
        "non_trading_dates": [
            day for day in available_dates if _kr_confirmed_non_trading_session(day)
        ],
        # 지난 날짜 브리핑 **본문**은 여기 싣지 않는다(S13-1). 날짜 목록만 주고 본문은 정본
        # 원장(``data/state/market_briefs/<date>/<KIND>/``)이 소유한다 — 소비자는 아래 문자열로
        # "왜 본문이 없는지"를 읽는다(빈 dict 로 침묵하지 않는다).
        "history_delivery": MARKET_BRIEF_HISTORY_DELIVERY,
        "errors": errors,
        "blank_reason": "선택 거래일 브리핑 미생성." if status == "EMPTY" else None,
    }


_kr_holiday_calendar: Any = None
_kr_holiday_calendar_built = False


def _kr_holiday_calendar_or_none() -> Any:
    """XKRX 휴장 캘린더(지연 구성·재사용). 미가용이면 ``None`` = 모름(게이트 없이 기존 동작)."""
    global _kr_holiday_calendar, _kr_holiday_calendar_built
    if not _kr_holiday_calendar_built:
        _kr_holiday_calendar = xkrx_calendar_or_none()
        _kr_holiday_calendar_built = True
    return _kr_holiday_calendar


def _kr_confirmed_non_trading_session(session_date: str) -> bool:
    """``session_date``(YYYY-MM-DD)가 **확정 휴장일**이면 True. 모름·미가용·조회실패는 False.

    ``is_open_day`` 가 ``False`` 를 준 경우만 차단한다 — ``None``(모름)이나 캘린더 미가용은 기존
    동작을 그대로 둔다(원칙 A: 모름을 휴장으로 날조하지 않는다). 조회 예외도 흡수한다: XKRX 세션
    범위는 구성 시점 기준 ±1년이라 장수 프로세스가 경계를 넘으면 ``DateOutOfBounds`` 가 나는데,
    전파시키면 표면 export 전체가 죽는다(브리핑 한 건 때문에 스냅샷을 잃지 않는다).
    """
    calendar = _kr_holiday_calendar_or_none()
    if calendar is None:
        return False
    try:
        return calendar.is_open_day(session_date.replace("-", "")) is False
    except Exception as exc:
        log.warning(
            "market_brief_calendar_check_failed",
            extra={"session_date": session_date, "error": repr(exc)[:200]},
        )
        return False
