"""운영표면 read-only 리더 — 봇이 export 한 단일 스냅샷 ``surface_snapshot.json`` 을 직독한다.

통점 e: 대시보드가 트레이딩 루프의 in-tick 스냅샷(``shared/state/dashboard.json``)이나 candidate 파일 glob
대신, 트레이드 러너가 주기적으로 durable 소스에서 조립해 쓴 **단일 표면 스냅샷**(``surface_snapshot.v1``,
생산자 = ``trade.infra.surface_export``)을 읽는다. 이로써 봇이 OFF 여도 마지막 스냅샷이 렌더된다(별도
프로세스의 export 를 파일로만 읽어 코어 import 0).

honest-blank vs broken-blank(통점 e 구분)
  · 스냅샷 파일 부재            → data_status="offline", 각 섹션 blank_reason("봇 export 전")
  · 스냅샷 파일 손상/구스키마   → data_status="broken", 각 섹션 error(사문 유실 방지)
  · 정상                       → data_status="live", 생산자가 실은 섹션(각 섹션이 자체 blank_reason/error 보유)

⚠️ ``data_status`` 는 **파일 판독 결과**다(부재/손상/판독OK) — "데이터가 지금 살아 있다"는 뜻이 아니다.
봇이 3일 전에 멈춰도 파일은 멀쩡히 읽히므로 ``data_status`` 는 계속 ``live`` 다. 화면이 그 값을 그대로
"데이터 live" 라고 쓰면 **낡은 스냅샷을 실시간이라고 말하는 거짓 정상**이 된다(KP-4.5⑥). 그래서 판독
결과와 별개로 :func:`_data_freshness` 가 **데이터 자체의 상태**를 4단(LIVE/FALLBACK/DEGRADED/STALE ·
파일 문제면 OFFLINE/BROKEN)으로 판정해 ``data_freshness`` 키로 싣는다. 표시 권위는 이쪽이다.

각 섹션(생산자가 이미 honest-blank/broken 을 필드로 구분)을 그대로 투영하되, symbol 행에 한글명을 조인한다
(name_resolver·부재 시 코드 그대로 fail-soft). 부재/손상 → 절대 raise 안 함·날조 안 함.
"""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.watchlist import (
    WATCHLIST_ACTION_STATE_MAX_LEN,
    WATCHLIST_ACTION_STATES,
    WATCHLIST_CLASSIFICATION_MAX_LEN,
    WATCHLIST_CLASSIFICATIONS,
)
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.time_utils import parse_iso_or_none

SURFACE_DASHBOARD_SCHEMA = "surface_snapshot.v1"

# 워치리스트 분류 코드 → 화면 라벨(표시 전용). **어휘 자체는 계약이 소유**하고(WATCHLIST_CLASSIFICATIONS)
# 여기는 사람이 읽는 말로 옮기기만 한다 — 옵션 목록을 계약 frozenset 에서 생성하므로 새 코드가
# 추가되면 라벨이 없어도 코드 그대로 노출된다(조용히 사라지지 않는다). 포트폴리오 REASON_LABELS 동형.
WATCHLIST_CLASSIFICATION_LABELS: dict[str, str] = {
    "core_admission_candidate": "코어·유망주",
    "theme_tracking": "테마·기술 추적",
}
WATCHLIST_ACTION_STATE_LABELS: dict[str, str] = {
    "monitor": "관찰 중",
    "setup_wait": "좋은 자리 대기",
    "accumulating": "분할매수 중",
    "holding": "보유 중",
    "trimming": "분할익절 중",
    "reentry_wait": "익절 후 재진입",
}


def watchlist_classification_options() -> list[dict[str, str]]:
    """계약 어휘 → ``[{code, label}]``(코드 오름차순). 라벨 없는 코드는 코드 그대로 노출."""
    return [
        {"code": code, "label": WATCHLIST_CLASSIFICATION_LABELS.get(code, code)}
        for code in sorted(WATCHLIST_CLASSIFICATIONS)
    ]


def watchlist_classification_max_length() -> int:
    """스토어 계약의 분류 최대 길이(화면 입력 가드가 같은 값을 쓰게 한다)."""
    return WATCHLIST_CLASSIFICATION_MAX_LEN


def watchlist_action_state_options() -> list[dict[str, str]]:
    """현재 행동 계약 어휘 → ``[{code, label}]``."""
    return [
        {"code": code, "label": WATCHLIST_ACTION_STATE_LABELS.get(code, code)}
        for code in sorted(WATCHLIST_ACTION_STATES)
    ]


def watchlist_action_state_max_length() -> int:
    return WATCHLIST_ACTION_STATE_MAX_LEN

# 생산자 스키마 마커(stockbot.surface.surface_export.SURFACE_SNAPSHOT_SCHEMA). 구스키마 파일은 broken 처리.
_EXPECTED_SCHEMA = "surface_snapshot.v1"

_SECTION_KEYS = (
    "system", "performance", "positions", "scenarios", "watchlist", "candidates",
    "briefing_session", "sector_rs", "sector_flow", "market_flows",
    "intake_funnel", "us_market", "kr_market_news", "watchlist_news",
    "macro_release_analysis", "public_figure_posts",
    "source_health", "open_gap_forecast", "linked_ideas", "watchlist_disclosures",
    "external_context_features", "signal_scorecard",
    "kr_earnings", "kr_macro_calendar", "market_sentiment", "interpretation", "kr_index_live",
    "kr_night_live", "tokenized_markets", "external_position_consensus",
    "market_flow_analysis",
    "stock_ownership_radar", "benchmark_race", "macro_kr", "customs_trade",
    "experiments", "explanations", "instrument_workspaces", "trading_scenario_views",
    "scenario_evaluation_jobs",
)


# ── 데이터 신선도 판정(KP-4.5⑥) ────────────────────────────────────────────────────
# 스냅샷이 이보다 오래되면 STALE. 근거 = producer 의 export 주기 실측 리터럴
# (stockbot/app/runner.py ``_DEFAULT_SURFACE_EXPORT_SEC``=10s 장중 · ``_IDLE_SURFACE_EXPORT_SEC``=60s
# 절전). 5분 = 절전 주기로도 5회 연속 결번이라 "쓰는 프로세스가 없다"는 뜻이다. 대시보드는 러너
# 모듈을 import 하지 않으므로(무주문 floor·test_process_boundary) 값만 미러한다.
SNAPSHOT_STALE_AFTER_MIN = 5.0

# 폴백 판정에 쓰는 producer 리터럴 미러(같은 이유로 import 대신 값만 가져온다).
#   · benchmark_race.BASIS_US_USD_UNCONVERTED — 환율 미확보로 미장 축을 USD 그대로 그린 상태.
#   · kr_earnings row basis 의 법정 공시 값. 그 외(pattern 등)는 추정 캘린더다.
_BASIS_US_UNCONVERTED = "US_CLOSE_USD_UNCONVERTED"
_EARNINGS_BASIS_STATUTORY = "statutory"

FRESHNESS_LIVE = "LIVE"
FRESHNESS_FALLBACK = "FALLBACK"
FRESHNESS_DEGRADED = "DEGRADED"
FRESHNESS_STALE = "STALE"
FRESHNESS_OFFLINE = "OFFLINE"
FRESHNESS_BROKEN = "BROKEN"


#: 생산자 계약 문자열의 **로컬 사본**(S13). ``stockbot.surface.surface_export`` 를 import 하면 이 판독기가
#: 스캔·shadow 그래프 전체를 끌어와 표면의 무주문 능력 floor 전이 가드가 red 가 된다
#: (test_process_boundary._KNOWN_TRANSITIVE_ORDER_REACH). 그래서 값만 복제하고, 두 값이 갈리는
#: 드리프트는 테스트가 잡는다(test_surface_reader 의 delivery 계약 락).
_CHART_SERIES_BARS_DELIVERY = "STOCK_CHART_API"
_MARKET_BRIEF_HISTORY_DELIVERY = "DURABLE_STORE_ONLY"
_COMPANY_ANALYSIS_BODY_DELIVERY = "STOCK_ANALYSIS_API"


def _offline_section(reason: str) -> dict[str, Any]:
    return {"blank_reason": reason, "error": None}


def _broken_section(err: str) -> dict[str, Any]:
    return {"blank_reason": None, "error": err}


def _offline_snapshot(*, data_status: str, reason: str, error: str | None) -> dict[str, Any]:
    """스냅샷 부재/손상 시의 표면(각 섹션이 자체 blank_reason 또는 error 로 사유를 갖는다)."""
    section = _broken_section(error) if error else _offline_section(reason)
    # 섹션 **하위** 블록(자체 blank_reason 을 갖는 것들)이 쓸 사유. 섹션 사유를 그대로 물려주지 않고
    # 한 문장으로 합쳐 둔다 — 하위 블록이 사유 없이 비면 화면은 "셀 게 없었다"와 "읽을 파일이
    # 없었다"를 구분하지 못한다(§3-O⑤).
    subsection_reason = error or reason or "표면 스냅샷 없음."

    snap: dict[str, Any] = {
        "schema_version": SURFACE_DASHBOARD_SCHEMA,
        "snapshot_id": None,
        "producer_revision": None,
        # producer 가 실제로 해석한 계층 루트(SC-0 재발 가드). 스냅샷이 없으면 해석 사실 자체가
        # 없으므로 None — 빈 dict 로 "루트를 안다"고 위장하지 않는다.
        "producer_roots": None,
        "source_as_of": None,
        "section_health": {},
        "generated_at_utc": None,
        "data_status": data_status,
        # 파일이 없거나 깨진 것은 "낡음/일부 고장"과 다른 사건이라 4단 밖의 두 등급으로 말한다.
        "data_freshness": {
            "level": FRESHNESS_BROKEN if error else FRESHNESS_OFFLINE,
            "reason": error or reason or "표면 스냅샷 없음.",
            "age_minutes": None,
            "stale_after_minutes": SNAPSHOT_STALE_AFTER_MIN,
            "broken_sections": [],
            "stale_sections": [],
            "unsupported_sections": [],
            "fallbacks": [],
        },
        "system": {
            "loop_running": False,
            "loops": {},
            "kill_switch_active": False,
            "kill_switch_reason": None,
            "entry_paused": None,
            "entry_pause_reason": None,
            "order_capability": {"status": "UNKNOWN", "reason": "SNAPSHOT_UNAVAILABLE"},
            "mode": None,
            "env": None,
            "error": error,
        },
        "performance": {
            "daily_realized_pnl_krw": None,
            "realized_pnl_date": None,
            "peak_equity_krw": None,
            "open_position_count": None,
            "book_source": None,
            "pnl_basis": None,
            **section,
        },
        "positions": {
            "rows": [], "lanes": {
                "BOT_SHADOW": {"status": "SUPPORTED", "items": []},
                "MANUAL_EXTERNAL": {"status": "NOT_WIRED", "items": []},
            }, "book_source": None, **section,
        },
        "scenarios": {"watching": [], "entered": [], **section},
        "auto": {"status": "EMPTY", "count": 0, "lanes": {}, "details": {}, **section},
        "candidate_transition_events": [],
        "scenario_transition_events": [],
        "candidate_result_events": [],
        "scenario_result_events": [],
        "watchlist_transition_events": [],
        "watchlist": {"rows": [], "transition_events": [], **section},
        "briefing_session": {
            "schema": "briefing_session.v1", "status": "UNAVAILABLE",
            "session_date": None, "basis": None, "anchor_dates": {},
            "source_dates": {}, "stale_sources": [], **section,
        },
        "market_flows": {"status": "UNSUPPORTED", "rows": [], **section},
        "candidates": {
            "latest_file": None,
            "created_at_utc": None,
            "count": 0,
            "top": [],
            "items": [],
            # 어휘(검색식·등급)는 **생산자 계약이 소유**한다. 미러는 그 어휘를 재현하지 않고 빈
            # 목록으로 둔다 — 여기서 리터럴을 복제하면 계약이 바뀔 때 봇-off 화면만 옛 어휘를 말한다.
            # 화면은 0건 후보에서 칩 대신 섹션 blank_reason 을 렌더한다(renderScan 의 빈 분기).
            "strategy_vocab": [],
            # DK-18 S9-e: S9-c 가 신설한 등급·영수증 하위키를 미러에도 세운다(§6 mirror drift).
            # 키가 아예 없으면 화면은 "등급 축이 없는 옛 스냅샷"과 "봇-off"를 구분하지 못한다.
            "grade_vocab": [],
            "grade_note": None,
            "screener_receipts": {
                "status": "UNSUPPORTED",
                "rows": [],
                "scanned_count": 0,
                "death_tag_count": 0,
                "unknown_tags": [],
                "blank_reason": subsection_reason,
            },
            # 스캔 깔때기·오늘의 판·뉴스 다이제스트도 생산자 형상 그대로 자리를 만든다(값은 없음).
            "scan_run_evidence": None,
            "scan_evidence_status": "UNSUPPORTED",
            "scan_evidence_error": None,
            "market_context": {
                "market_regime": None,
                "asof_session": None,
                "computed_at_utc": None,
                "data_sources": {},
                "kospi": None,
                "kosdaq": None,
                # W6-e(2026-09-05): 생산자가 board 3필드 밖으로 내는 내부지표(분모 포함)와
                # UNSUPPORTED 각인. 미러에 키가 없으면 봇-off 화면이 "축이 없는 옛 스냅샷"과
                # "봇 off"를 구분하지 못한다(§6 mirror drift).
                "breadth_internals": None,
                "unsupported_axes": None,
                "source": None,
                "blank_reason": subsection_reason,
            },
            "news_digest": [],
            "trading_date": None,
            "scan_mode": None,
            "expires_at": None,
            "age_minutes": None,
            "freshness": "unknown",
            "top_score": None,
            "data_quality": {"status": None, "provider": None, "stale_symbol_count": 0},
            "provenance": {"git_sha": None, "generator": None, "run_id": None},
            **section,
        },
        "analysis_jobs": {"status": "EMPTY", "count": 0, "items": [], **section},
        "scenario_evaluation_jobs": {
            "status": "EMPTY", "count": 0, "items": [], "errors": [], **section,
        },
        # S13-3: 스냅샷 항목은 요약행이고 리포트 본문은 ``/api/stock/analysis`` 가 정본에서 읽는다 —
        # 미러도 그 계약을 세운다(없으면 봇-off 화면이 "본문 축이 없는 옛 스냅샷"과 "봇 off"를
        # 구분하지 못한다 · §6 mirror drift).
        "company_analysis": {
            "status": "EMPTY", "count": 0, "items": [],
            "body_delivery": _COMPANY_ANALYSIS_BODY_DELIVERY, **section,
        },
        "instrument_workspaces": {
            "status": "EMPTY", "count": 0, "items": [], "errors": [], **section,
        },
        # producer 는 만료·종결된 지난 계보를 errors 와 분리해 싣는다 — 미러가 이 키를 세우지
        # 않으면 봇-off 화면은 "지난 기록 때문에 비었다"와 "봇 off"를 구분하지 못한다.
        "trading_scenario_views": {
            "status": "EMPTY", "count": 0, "items": [], "errors": [],
            "expired_lineage": [], **section,
        },
        # S13-2: producer 의 ``items`` 는 봉 없는 신원 인덱스이고, 봉이 어디 사는지는
        # ``bars_delivery`` 가 말한다. 미러도 그 키를 세운다 — 없으면 봇-off 화면은 "차트 축이
        # 없는 옛 스냅샷"과 "봇 off"를 구분하지 못한다(§6 mirror drift).
        "chart_series": {
            "status": "EMPTY", "count": 0, "items": [],
            "bars_delivery": _CHART_SERIES_BARS_DELIVERY, **section,
        },
        "command_receipts": {"rows": [], **section},
        # S13-1: 브리핑 이력 본문은 스냅샷에 없다(정본 원장 소유) — 미러도 날짜 목록만 세우고
        # 어디서 오는지를 같이 말한다.
        "market_briefs": {
            "available_dates": [],
            "history_delivery": _MARKET_BRIEF_HISTORY_DELIVERY, **section,
        },
        "experiments": {"status": "NOT_OBSERVED", "items": [], **section},
        "explanations": {"status": "NOT_OBSERVED", "items": [], **section},
        # 해석 브리핑(owner 2026-07-19): producer _read_interpretation blank 형상 미러.
        "interpretation": {
            "market_thesis": None, "us_impact_on_kr": None, "news_notes": [],
            "kr_news_notes": [], "caveats": None, "model": None,
            "ownership_summary": None, "flow_summary": None,
            "external_products_summary": None,
            "generated_at_utc": None, "kst_date": None,
            **section,
        },
        # 전일 미국장(owner 2026-07-19): producer _read_us_market blank 형상 미러(§6 drift 가드).
        "us_market": {
            "quotes": [],
            "news": [],
            "sectors": [],
            "earnings": [],
            "econ_calendar": [],
            "kst_date": None,
            "fetched_at_utc": None,
            **section,
        },
        # KR-EC(2026-07-19): producer _read_kr_earnings blank 형상 미러(§6 drift 가드).
        "kr_earnings": {
            "rows": [],
            "kst_date": None,
            **section,
        },
        # W13 시장 심리(AAII 주간 설문 · SPY put/call): producer build_market_sentiment_section
        # blank 형상 미러(§6 drift 가드). 두 하위 블록은 **null 이 아니라** status/blank_reason 을
        # 가진 객체로 남는다 — 봇-off 화면이 "관측이 없다"와 "섹션 자체가 없다"를 구분해 읽는다.
        "market_sentiment": {
            "schema_version": "market_sentiment.v1",
            "as_of": None,
            "status": "MISSING",
            "aaii": {
                "week_ending": None, "bullish": None, "neutral": None, "bearish": None,
                "bull_bear_spread": None, "regime": None, "status": "MISSING",
                "blank_reason": subsection_reason, "source": "aaii_sentiment.v1",
            },
            "put_call": {
                "session_date": None, "symbol": "SPY", "ratio_full_chain": None,
                "by_expiration": [], "status": "MISSING", "blank_reason": subsection_reason,
                "source": "alpha_vantage_put_call_ratio.v1",
            },
            **section,
        },
        # W4-P0b(2026-09-05): producer _read_kr_macro_calendar(load_kr_macro_upcoming) blank 형상 미러.
        # status/attribution 은 producer 가 캐시 부재·OFF 사유와 함께 싣는 키다(§6 drift 가드).
        "kr_macro_calendar": {
            "status": "EMPTY",
            "rows": [],
            "attribution": None,
            **section,
        },
        # KR 실시간 지수(2026-07-22 SH-8.12): producer _kr_index_live blank 형상 미러(§6 drift 가드).
        # 세 하위 블록 각각이 자기 rows/fetched_at_utc/blank_reason 을 갖는다 — 값과 관측시각은
        # 항상 같이 간다(하나만 있으면 화면이 나이를 모른다).
        "kr_index_live": {
            "index": {"rows": [], "fetched_at_utc": None, "source": "kis", **section},
            "kosdaq": {"rows": [], "fetched_at_utc": None, "source": "kis", **section},
            "sectors": {"rows": [], "fetched_at_utc": None, "source": "kis", **section},
            **section,
        },
        # KR 야간 시장 축(2026-08-02): producer _kr_night_blank 형상 미러(§6 drift 가드).
        # 토큰화 perp·GDR 행과 공포탐욕 재료는 값이 없어도 **키가 사라지지 않는다** — 화면이
        # "왜 비었는지"를 blank_reason 으로 읽는다(빈칸을 숨기지 않는다).
        "kr_night_live": {
            "schema": "kr_night_live.v1",
            "status": "EMPTY",
            "tokenized": [],
            "gdr": [],
            "night_futures": {"blank_reason": reason or None},
            "index_perp": None,
            "fear_greed": {
                "score": None, "label": "판정불가", "available_count": 0,
                "component_count": 0, "components": [], "blank_reason": reason or None,
            },
            "usdkrw": None,
            "usdkrw_blank_reason": reason or None,
            "fetched_at_utc": None,
            **section,
        },
        "kr_market_news": {
            "schema": "kr_market_news.v1",
            "status": "EMPTY",
            "rows": [],
            "generated_at_utc": None,
            "source": None,
            **section,
        },
        # 관심종목별 뉴스: producer _read_watchlist_news blank 형상 미러(§6 drift 가드).
        # 봇-off 여도 rows/symbol_count 키가 사라지지 않는다 — 관심종목 화면이 "기사가 없다"와
        # "수집기가 아직 안 돌았다"를 구분해 읽는다.
        "watchlist_news": {
            "schema": "watchlist_news.v1",
            "status": "EMPTY",
            "rows": [],
            "generated_at_utc": None,
            "source": None,
            "symbol_count": 0,
            "failed_symbols": [],
            **section,
        },
        "watchlist_disclosures": {
            "schema": "watchlist_disclosures.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            "recent_24h_count": 0,
            "new_in_this_poll": 0,
            "watchlist_coverage": {},
            "source_status": {},
            **section,
        },
        "macro_release_analysis": {
            "schema": "macro_release_analysis.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            **section,
        },
        "public_figure_posts": {
            "schema": "public_figure_posts.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            **section,
        },
        "source_health": {
            "schema": "desk_source_health.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            **section,
        },
        "open_gap_forecast": {
            "schema": "open_gap_forecast.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            "forecast_pct": None,
            "interval_low": None,
            "interval_high": None,
            "prob_gap_up": None,
            "authority": "OBSERVE_ONLY",
            **section,
        },
        "linked_ideas": {
            "schema": "linked_ideas.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            **section,
        },
        # DK-8 외부 컨텍스트 결정 피처: producer build_features_section blank 형상 미러(§6 drift 가드).
        # 봇-off 여도 policy_version/authority 키가 사라지지 않는다 — 화면이 "무슨 정책의 관측이
        # 비었는지"를 읽는다(빈 패널 위장 금지).
        "external_context_features": {
            "schema": "external_context_features.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "policy_version": None,
            "authority": None,
            "rows": [],
            "durable_status": None,
            **section,
        },
        # 위 피처가 발행한 신호의 정산 요약. summary=None 은 "표본 0"이며 0 건을 0% 로 강등하지 않는다.
        # ``llm_*`` 는 판단 가산 레인(``<policy_version>+llm``)의 같은 지평 요약이다 — producer
        # (build_signal_scorecard_section)가 항상 두 레인을 나란히 내므로 봇-off 형상에서도 그 키가
        # 사라지지 않는다(화면이 "LLM 레인이 없는 것"과 "표본이 0인 것"을 구분한다 · §6 drift 가드).
        "signal_scorecard": {
            "schema": "signal_scorecard.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "policy_version": None,
            "llm_policy_version": None,
            "horizon_sessions": None,
            "returns_basis": "GROSS_PRICE_RETURN_NO_FEES_TAX_SLIPPAGE",
            # 적중률을 읽는 규칙(W6-a) — 기준선 없는 적중률은 그 날 시장 상승비율과 구분되지
            # 않는다. 독립 관측 단위는 신호 건수가 아니라 세션쌍이다.
            "baseline_revision": None,
            "baseline_status": "NOT_COMPUTED",
            "independent_sessions": 0,
            "summary": None,
            "llm_summary": None,
            **section,
        },
        "tokenized_markets": {
            "schema": "tokenized_markets.v1",
            "status": "EMPTY",
            "as_of": None,
            "source": "Bybit public market API",
            "rows": [],
            "counts": {"BYBIT_XSTOCK_SPOT": 0, "BYBIT_TRADFI_PERP": 0},
            "errors": [],
            **section,
        },
        "market_flow_analysis": {
            "schema": "market_flow_analysis.v1",
            "status": "EMPTY",
            "data_date": None,
            "source_unit": None,
            "rows": [],
            "highlights": [],
            "headline": None,
            "blank_reason": "surface snapshot 없음",
            "authority": "CONTEXT_ONLY",
            **section,
        },
        "external_position_consensus": {
            "schema": "external_position_consensus.v1",
            "status": "EMPTY",
            "as_of": None,
            "source": "Hyperliquid public leaderboard + xyz clearinghouseState",
            "source_type": "HL_HIP3_PERP",
            "rows": [],
            "registered_symbols": [],
            "unmapped_symbols": [],
            "attempted_wallets": 0,
            "successful_wallets": 0,
            "errors": [],
            "blank_reason": "surface snapshot 없음",
            "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다.",
            **section,
        },
        "stock_ownership_radar": {
            "schema": "stock_ownership_radar.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            "registered_symbols": [],
            **section,
        },
        # 벤치마크 레이스(2026-08-02): producer _benchmark_race_blank 형상 미러(§6 drift 가드).
        # 봇-off 여도 series 키가 사라지지 않는다 — 화면이 "왜 비었는지"를 blank_reason 으로 읽는다.
        "benchmark_race": {
            "schema": "benchmark_race.v1",
            "status": "EMPTY",
            "series": [],
            "anchor_date": None,
            "window_days": None,
            "fetched_at_utc": None,
            **section,
        },
        # KR 매크로(2026-08-02 · ECOS): producer _macro_kr_blank 형상 미러(§6 drift 가드).
        # 봇-off 여도 indicators/derived 키가 사라지지 않는다 — 화면이 "왜 비었는지"를
        # blank_reason 으로 읽는다(빈 패널 위장 금지).
        "macro_kr": {
            "schema": "macro_kr.v1",
            "status": "EMPTY",
            "indicators": [],
            "derived": {},
            "fetched_at_utc": None,
            **section,
        },
        # 관세청 순별 수출입(2026-08-02): producer _customs_trade_blank 형상 미러(§6 drift 가드).
        # headline/highlights/datasets 키는 봇-off 여도 사라지지 않는다 — 화면이 "왜 비었는지"를
        # blank_reason 으로 읽는다(빈 패널 위장 금지).
        "customs_trade": {
            "schema": "customs_trade.v1",
            "status": "EMPTY",
            "unit": "천달러",
            "period_semantics": "UNDETERMINED",
            "period_semantics_reason": None,
            "period_note": None,
            "headline": None,
            "highlights": [],
            "datasets": [],
            "fetched_at_utc": None,
            **section,
        },
        "sector_rs": {
            "sectors": [],
            "market": None,
            "ref_date": None,
            "asof": None,
            "age_minutes": None,
            "freshness": "unknown",
            **section,
        },
        "sector_flow": {
            "sectors": [],
            "market": None,
            "data_date": None,
            "asof": None,
            "source_unit": None,
            "universe_count": None,
            "covered_count": None,
            "age_minutes": None,
            "freshness": "unknown",
            **section,
        },
        "intake_funnel": {
            "candidates": None,
            "converted": None,
            "skipped_total": None,
            "intake_rate": None,
            "skipped_by_reason": {},
            "entry2_by_source": {},
            "intake_by_playbook": {},
            "trading_date": None,
            "scan_profile": None,
            "asof": None,
            "age_minutes": None,
            "freshness": "unknown",
            **section,
        },
    }
    synthetic_health = "BROKEN" if error else "OFFLINE"
    synthetic_error_code = "SNAPSHOT_BROKEN" if error else "SNAPSHOT_OFFLINE"
    for name, value in snap.items():
        if name in {
            "schema_version", "snapshot_id", "producer_revision", "producer_roots",
            "source_as_of", "section_health", "generated_at_utc", "data_status",
            "data_freshness",
        } or not isinstance(value, dict):
            continue
        value["health"] = synthetic_health
        value["source"] = "stockbot.surface.dashboard.surface_reader"
        value["as_of"] = None
        value.setdefault("blank_reason", reason or None)
        value["error_code"] = synthetic_error_code
        snap["section_health"][name] = synthetic_health
    return snap


def _age_text(minutes: float) -> str:
    """경과 시간 사람이 읽는 표기(분/시간/일). 반올림만 하고 값을 만들지 않는다."""
    if minutes < 90:
        return f"{minutes:.0f}분"
    if minutes < 60 * 48:
        return f"{minutes / 60.0:.1f}시간"
    return f"{minutes / 1440.0:.1f}일"


def _fallbacks_in_use(raw: dict[str, Any]) -> list[dict[str, str]]:
    """지금 화면이 **대체 소스·추정값**으로 채워지고 있는 자리(조용한 폴백 금지 · §3-O②).

    전부 producer 가 이미 실어 보낸 필드에서만 읽는다 — 폴백 여부를 여기서 추론하거나 만들지 않는다.
    새 폴백 축이 생기면 그 producer 가 자기 basis/플래그를 싣고 여기 한 줄이 붙는다.
    """
    out: list[dict[str, str]] = []
    estimated = sum(
        1 for row in _rows(raw.get("kr_earnings"), "rows")
        if isinstance(row, dict) and row.get("basis") != _EARNINGS_BASIS_STATUTORY
    )
    if estimated:
        out.append({
            "section": "kr_earnings",
            "detail": f"실적일 {estimated}건이 법정 공시가 아니라 과거 패턴 추정",
        })
    unconverted = [
        str(series.get("name") or series.get("key") or "")
        for series in _rows(raw.get("benchmark_race"), "series")
        if isinstance(series, dict) and series.get("basis") == _BASIS_US_UNCONVERTED
    ]
    unconverted = [name for name in unconverted if name]
    if unconverted:
        out.append({
            "section": "benchmark_race",
            "detail": (
                "환율 미확보 — 미장 축(" + ", ".join(unconverted)
                + ")이 USD 미환산이라 원화 곡선과 직접 비교 불가"
            ),
        })
    stale_prices = sum(
        1 for row in _rows(raw.get("watchlist"), "rows")
        if isinstance(row, dict) and row.get("current_price_stale")
    )
    if stale_prices:
        out.append({
            "section": "watchlist",
            "detail": f"관심종목 {stale_prices}종목의 '현재가'가 실시간이 아니라 마지막 관측값",
        })
    return out


def _data_freshness(raw: dict[str, Any], *, now: datetime | None = None) -> dict[str, Any]:
    """스냅샷 **데이터**의 상태 4단 판정(KP-4.5⑥ — 파일 판독 결과 ``data_status`` 와 별개).

    우선순위 = STALE > DEGRADED > FALLBACK > LIVE. 낡음이 가장 위인 이유: 스냅샷 자체가 과거면
    그 안의 구획 health 는 전부 "그때는 정상이었다"는 과거형이라, 신선도를 먼저 말하지 않으면 화면이
    옛 값을 현재로 판다.

    ``UNSUPPORTED`` 는 **능력** 사실(자격증명 미배선·이번 refresh 가 네트워크를 안 부름)이지 고장이
    아니므로 등급을 내리지 않고 목록·주석으로만 낸다 — 항상 몇 개는 UNSUPPORTED 라 등급에 넣으면
    등급이 상시 DEGRADED 로 굳어 신호가 죽는다(숨기는 것도 아니고 부풀리는 것도 아닌 자리).
    """
    generated = raw.get("generated_at_utc")
    parsed = parse_iso_or_none(generated)
    now = now or datetime.now(tz=UTC)
    age_minutes = round((now - parsed).total_seconds() / 60.0, 1) if parsed else None

    health = raw.get("section_health")
    health = health if isinstance(health, dict) else {}
    broken = sorted(k for k, v in health.items() if v == "BROKEN")
    stale_sections = sorted(k for k, v in health.items() if v == "STALE")
    unsupported = sorted(k for k, v in health.items() if v == "UNSUPPORTED")
    fallbacks = _fallbacks_in_use(raw)

    if age_minutes is None:
        level = FRESHNESS_STALE
        reason = "스냅샷에 생성 시각이 없어 나이를 알 수 없다(신선하다고 가정하지 않는다)."
    elif age_minutes > SNAPSHOT_STALE_AFTER_MIN:
        level = FRESHNESS_STALE
        reason = (
            f"마지막 export 로부터 {_age_text(age_minutes)} 경과 — "
            "화면의 값은 전부 그 시점의 기록이다(실시간 아님)."
        )
    elif broken or stale_sections:
        level = FRESHNESS_DEGRADED
        parts = []
        if broken:
            parts.append("손상 구획 " + ", ".join(broken))
        if stale_sections:
            parts.append("낡은 구획 " + ", ".join(stale_sections))
        reason = " · ".join(parts) + " — 나머지 구획은 정상 관측 중."
    elif fallbacks:
        level = FRESHNESS_FALLBACK
        reason = "대체 소스 사용 중 — " + " · ".join(f["detail"] for f in fallbacks)
    else:
        level = FRESHNESS_LIVE
        reason = f"마지막 export {_age_text(age_minutes)} 전 — 전 구획 정상 관측."
    if unsupported:
        reason += f" (아직 켜지지 않은 축 {len(unsupported)}개: {', '.join(unsupported)})"
    return {
        "level": level,
        "reason": reason,
        "age_minutes": age_minutes,
        "stale_after_minutes": SNAPSHOT_STALE_AFTER_MIN,
        "broken_sections": broken,
        "stale_sections": stale_sections,
        "unsupported_sections": unsupported,
        "fallbacks": fallbacks,
    }


class SurfaceReader:
    """표면 스냅샷을 read-only 로 읽어 섹션별 투영. 부재/손상 → honest offline/broken(무raise·무날조)."""

    def __init__(
        self,
        snapshot_path: str | Path,
        name_resolver: Any = None,
        us_watchlist_path: str | Path | None = None,
    ) -> None:
        self._path = Path(snapshot_path)
        # name_resolver: 코드→한글명(TickerNameResolver). None 이면 미해결(테스트=네트워크 회피, name=코드).
        self._names = name_resolver
        self._us_watchlist_path = (
            Path(us_watchlist_path) if us_watchlist_path is not None else None
        )
        # (소스 파일 신원, 완성된 투영) — 같은 파일이면 재판독·재파싱 0(S13 ④). 아래 참조.
        self._cache: tuple[tuple[Any, ...], dict[str, Any]] | None = None

    def _source_identity(self) -> tuple[Any, ...]:
        """이 투영이 읽는 **모든 파일**의 (크기, mtime_ns). 부재/stat 실패 = None 슬롯.

        스냅샷만 보면 안 된다 — :meth:`_merge_us_watchlist` 가 별도 US 원장을 합치므로, 그 파일만
        바뀐 경우(봇 off 여서 스냅샷은 영원히 그대로인 상태에서 US 관심종목을 추가한 순간)를
        놓치면 화면이 영구히 옛 목록을 말한다.

        한계(정직): Windows 의 파일시각 갱신 단위는 약 15ms 라, **같은 틱 안에서 크기까지 같은**
        내용으로 교체되면 이 신원이 그대로다(같은 전제를 쓰는 자리 =
        ``trade.observe.market_context.market_context_builder._FLOW_CACHE``). producer 의 export
        주기는 10초 이상이라 실가동에서는 닿지 않는 창이고, 판독기는 표시 전용이라 그 창에 걸려도
        다음 호출이 바로 따라잡는다.
        """
        identities: list[Any] = []
        for path in (self._path, self._us_watchlist_path):
            if path is None:
                identities.append(None)
                continue
            try:
                stat = path.stat()
            except OSError:
                identities.append(None)
                continue
            identities.append((stat.st_size, stat.st_mtime_ns))
        return tuple(identities)

    def state(self) -> dict[str, Any]:
        """표면 스냅샷 전체(섹션별 name 조인). 부재=offline·손상/구스키마=broken.

        같은 소스 신원이면 직전 투영을 그대로 돌려준다(S13 ④). 데스크 한 화면이 부팅하며 여러
        라우트를 동시에 때리는데, 스냅샷은 실측 수십~170MB 라 매 요청 재파싱이 초 단위였다.
        신원은 **읽기 전에** 찍는다 — 읽는 도중 producer 가 교체하면 새 내용이 옛 신원으로 남아
        다음 호출이 miss 되고 다시 읽는다(낡은 내용을 새 신원으로 붙드는 반대 방향이 아니다).

        반환은 최상위 얕은 복사다. 호출부가 최상위 키를 덮어써도 캐시가 오염되지 않는다. **섹션
        안(중첩)을 바꾸는 소비자는 없어야 한다** — dashboard 의 유일한 변형자였던 Toss 레인 오버레이는
        복사 후 쓰기로 바꿨고(``dashboard/app.py::_overlay_live_toss_lane``) 그 불변을 테스트가 잠근다.
        """
        identity = self._source_identity()
        cached = self._cache
        if cached is not None and cached[0] == identity:
            return dict(cached[1])
        built = self._build_state()
        self._cache = (identity, built)
        return dict(built)

    def _build_state(self) -> dict[str, Any]:
        try:
            raw = read_json_or_none(self._path)
        except (ValueError, OSError) as exc:
            return _offline_snapshot(
                data_status="broken",
                reason="",
                error=f"표면 스냅샷 손상: {exc}"[:300],
            )
        if raw is None:
            return _offline_snapshot(
                data_status="offline",
                reason="표면 스냅샷 없음(정상 — 봇 export 전).",
                error=None,
            )
        if not isinstance(raw, dict) or raw.get("schema_version") != _EXPECTED_SCHEMA:
            return _offline_snapshot(
                data_status="broken",
                reason="",
                error="표면 스냅샷 스키마 불일치(구/미지원 버전).",
            )
        # data_status = 파일 판독 결과(부재/손상/판독OK). "데이터가 신선하다"는 뜻이 아니므로
        # 표시 권위인 4단 판정을 함께 싣는다(모듈 도크스트링 · KP-4.5⑥).
        raw["data_status"] = "live"
        raw["data_freshness"] = _data_freshness(raw)
        self._merge_us_watchlist(raw)
        self._enrich_names(raw)
        return raw

    def _merge_us_watchlist(self, snap: dict[str, Any]) -> None:
        """Merge the separately partitioned US curation ledger into the Desk projection only.

        The KR scanner continues to consume only its KR store.  Market identity is added at this
        read-only seam so an identical ticker string can never be mistaken for a KR membership.
        """
        path = self._us_watchlist_path
        if path is None:
            return
        section = snap.get("watchlist")
        if not isinstance(section, dict):
            return
        try:
            doc = read_json_or_none(path)
        except (OSError, ValueError) as exc:
            section["us_error"] = f"US watchlist unreadable: {exc}"[:300]
            return
        if doc is None:
            section["us_blank_reason"] = "US 관심종목 0건(정상)."
            return
        if not isinstance(doc, dict) or doc.get("version") != 1:
            section["us_error"] = "US watchlist schema mismatch"
            return
        records = doc.get("records")
        if not isinstance(records, dict):
            section["us_error"] = "US watchlist records are not an object"
            return
        rows = section.get("rows")
        if not isinstance(rows, list):
            rows = []
            section["rows"] = rows
        active_added = 0
        for symbol, record in records.items():
            if not isinstance(symbol, str) or not isinstance(record, dict):
                section["us_error"] = "US watchlist contains an invalid record"
                return
            if record.get("active") is False:
                continue
            row = dict(record)
            row["symbol"] = symbol
            row["market"] = "US"
            rows.append(row)
            active_added += 1
        section["count"] = len(rows)
        section["us_blank_reason"] = (
            None if active_added else "US 활성 관심종목 0건(정상)."
        )

    # ── 섹션 접근자(app.py 라우트가 호출) ─────────────────────────────────────────
    def section(self, key: str) -> dict[str, Any]:
        return self.state().get(key, {})

    # ── 코드→한글명 조인(부재 시 코드 그대로 fail-soft) ────────────────────────────
    def _enrich_names(self, snap: dict[str, Any]) -> None:
        if self._names is None:
            return
        symbols: set[str] = set()
        for row in _rows(snap.get("positions"), "rows"):
            _add_symbol(symbols, row)
        for row in _rows(snap.get("watchlist"), "rows"):
            _add_symbol(symbols, row)
        for row in _rows(snap.get("candidates"), "top"):
            _add_symbol(symbols, row)
        for row in _rows(snap.get("candidates"), "items"):
            _add_symbol(symbols, row)
        for row in _rows(snap.get("stock_ownership_radar"), "rows"):
            _add_symbol(symbols, row)
        for key in ("watching", "entered"):
            for row in _rows(snap.get("scenarios"), key):
                _add_symbol(symbols, row)
        if not symbols:
            return
        nm = self._names.name_map(sorted(symbols))
        for sec_key, row_key in (
            ("positions", "rows"), ("watchlist", "rows"), ("candidates", "top"),
            ("candidates", "items"),
            ("stock_ownership_radar", "rows"),
            ("scenarios", "watching"), ("scenarios", "entered"),
        ):
            for row in _rows(snap.get(sec_key), row_key):
                sym = row.get("symbol") if isinstance(row, dict) else None
                if isinstance(sym, str) and sym:
                    row["name"] = nm.get(sym, sym)


def _rows(section: Any, key: str) -> list[Any]:
    if not isinstance(section, dict):
        return []
    rows = section.get(key)
    return rows if isinstance(rows, list) else []


def _add_symbol(acc: set[str], row: Any) -> None:
    if isinstance(row, dict):
        sym = row.get("symbol")
        if isinstance(sym, str) and sym:
            acc.add(sym)
