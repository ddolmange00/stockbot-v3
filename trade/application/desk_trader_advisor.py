"""표면 전체를 읽고 이미 승인된 전략/시나리오만 논평하는 로컬 LLM 트레이더.

이 모듈은 주문·시나리오 생성기가 아니다. 입력은 ``surface_snapshot.v1``의 읽기 전용 투영이며,
출력은 카탈로그와 일치하는 ``trading_scenario_views`` 식별자만 인용할 수 있다. 후보가 없으면 모델을
부르지 않고 WAIT를 반환한다. 캐시는 표시용 파생물 하나뿐이며 RiskGate/Execution 소비자는 읽지 않는다.
"""
from __future__ import annotations

import hashlib
import json
import logging
import math
import os
import re
import time
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

import httpx

from trade.application.filing_intelligence import build_filing_capsule
from trade.application.horizon_scoring import summarize_horizon_decision_scores
from trade.application.llm_prompt_budget import (
    DEFAULT_MAX_CONTEXT_TOKENS,
    DEFAULT_SAFETY_MARGIN_TOKENS,
    TABULAR_JSON_READER_INSTRUCTION,
    PromptBudgetExceeded,
    compact_llm_json,
    decode_ollama_json_answer,
    plan_prompt_budget,
    prompt_required_tokens,
    require_complete_prompt_evaluation,
)
from trade.observe.market_context.interpretation_brief import _DEFAULT_MODEL, _OLLAMA_URL
from trade.shared.contracts.portfolio_ledger import (
    CONCENTRATED_NAME_FRAC,
    CONCENTRATED_TOTAL_CAP_FRAC,
    SINGLE_NAME_ENTRY_CAP_FRAC,
    position_row_market_value,
    sector_by_symbol,
)
from trade.shared.contracts.strategy_catalog import STRATEGY_CATALOG
from trade.shared.paths import desk_trader_advice_path, premarket_trader_plan_path
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.text_hygiene import injection_reason
from trade.shared.utils.time_utils import utc_now_iso

log = logging.getLogger(__name__)

_TIMEOUT_SEC = 600.0
_RESERVED_OUTPUT_TOKENS = 3_000
# 12GB GPU 의 20,480-token 창에서 역산한 사실 시트 상한(:mod:`trade.application.llm_prompt_budget`
# 의 DEFAULT_MAX_CONTEXT_TOKENS · TOKEN_ESTIMATE_CALIBRATION). **상향 금지** — 넘치면 예산이 아니라
# 투영을 줄인다(아래 ``_FIXED_LADDER`` · ``_ANALYSIS_RUNGS``).
#
# ⚠️ 이 값은 **1차 제약이 아니라 값싼 사전 필터**다. 진짜 게이트는 요청 토큰
# (:data:`_MAX_REQUEST_TOKENS`)이고, 편성은 :func:`request_context_tokens` 로 그 수량을 직접 잰다.
# 바이트/토큰 비는 한글·ASCII 혼합비에 따라 달라서(한글 3 B/token vs ASCII 4 char/token) 같은
# 48,000 B 배치가 22,484~22,641 토큰으로 흩어진다 — 2026-09-08 장전에 4배치 중 3개가
# ``PromptBudgetExceeded`` 로 죽은 근본이 이 두 수량의 분리였다.
_MAX_FACT_SHEET_BYTES = 48_000
#: 편성이 지켜야 하는 **실제** 상한 = 발사 직전 :func:`plan_prompt_budget` 이 비교하는 창 크기.
_MAX_REQUEST_TOKENS = DEFAULT_MAX_CONTEXT_TOKENS
# 배치당 시나리오 **상한**(안전 경계). 실제 배치 크기는 아래에서 요청 토큰 기준으로 이 값 이하에서
# 정해진다 — 12 는 더 이상 "항상 12개"가 아니라 천장이다.
_MAX_SCENARIOS = 12
_MAX_ROWS = 8
_ACTIONS = frozenset({"WATCH", "AVOID", "MANAGE"})
_STANCES = frozenset({"WAIT", "SELECTIVE", "RISK_OFF", "MANAGE_ONLY"})
_ACTIVE_SCENARIO_STATES = frozenset({"REQUESTED", "WATCHING", "READY"})
_STRATEGY_ID_BY_PLAYBOOK = {
    playbook: row.strategy_id for row in STRATEGY_CATALOG for playbook in row.playbooks
}
_FINDING_REF_RE = re.compile(r"\[(F-[A-Za-z0-9-]+)\]")

# Strategy-research capability truth.  This is shown to the LLM so it cannot reinterpret a daily
# proxy as an intraday fact.  PARTIAL means a real subset exists, not permission to fill the rest.
_STRATEGY_RESEARCH_CAPABILITIES = (
    {
        "axis": "actual_opening_gap_plus_catalyst", "status": "PARTIAL",
        "available": ["open_vs_prior_close", "prior_range_gap", "pit_fenced_news_catalyst"],
        "missing": ["single_combined_forward_validated_detector"],
    },
    {
        "axis": "time_adjusted_rvol_plus_sustained_order_flow", "status": "UNSUPPORTED",
        "available": ["first_5m_volume_observation", "point_in_time_execution_strength"],
        "missing": ["same_clock_historical_volume_baseline", "sustained_order_flow_series"],
    },
    {
        "axis": "earnings_surprise_persistence_revision", "status": "PARTIAL",
        "available": ["sue_premium", "earnings_surprise_drift_screener"],
        "missing": ["multi_report_estimate_revision_history"],
    },
    {
        "axis": "sector_breadth_5_20_60", "status": "UNSUPPORTED",
        "available": ["single_horizon_sector_relative_strength"],
        "missing": ["breadth_5d", "breadth_20d", "breadth_60d"],
    },
    {
        "axis": "quality_momentum", "status": "SUPPORTED",
        "available": ["piotroski", "trend_template", "relative_strength", "quality_screeners"],
        "missing": [],
    },
    {
        "axis": "corporate_action_risk", "status": "PARTIAL",
        "available": ["dart_dilution_warnings", "catastrophic_price_gap_guard"],
        "missing": ["official_complete_corporate_action_calendar"],
    },
)


class TraderAdviceUnavailable(RuntimeError):
    pass


@dataclass(frozen=True)
class TraderFactSheet:
    facts: dict[str, Any]
    allowed: dict[str, tuple[str, str, str]]  # scenario_id -> symbol, strategy_id, playbook


# ── S10-d 프롬프트 투영 예산 사다리 ─────────────────────────────────────────────────────
# 2026-09-04 실가동에서 장전 LLM 계획이 세션 내내(00:15Z~06:50Z, 150회 연속) 발행 불가였다. 원인은
# 모델도 큐도 아니라 **투영 크기**다: 배치는 ``supported_scenarios`` 만 12개 단위로 쪼갰고 배치-불변
# 고정부(market · operational_context · candidate_context · scenario_queue_context · data_coverage ·
# external_context)는 배치마다 전량 중복돼, 최대 압축 상태의 고정부만 50,959 B > 48,000 B 였다 —
# 시나리오가 1건이라도 있으면 구조적으로 발행 불가(실측 n=1 에서 104,131 B). 예산은 GPU 창 역산값이라
# 올릴 수 없으므로 **투영을 줄인다**:
#   ① 고정부는 진입 판단과 먼 축부터 순서대로 조인다(``_FIXED_SECTION_ORDER``).
#   ② 심볼당 CompanyAnalysis 는 진입 필수 축만 싣고 바이트 상한을 지킨다(``_ANALYSIS_RUNGS``).
#   ③ 배치 크기는 "12개"가 아니라 **요청 토큰 기준 최대 개수**(반감 탐색, 하한 1)다.
#      2026-09-08 수리 전에는 이 판정이 사실 시트 **바이트**였고, 발사 직전 게이트는 **토큰**이라
#      같은 48,000 B 배치가 창(22,528)을 걸쳐 4배치 중 3개가 죽었다 — 두 수량을 하나로 합쳤다
#      (``_sheet_fits`` → ``request_context_tokens``).
#   ④ pass 시간 예산·배치 천장을 넘는 시나리오와, 최대 압축에서도 안 들어가는 행 1건은 LLM
#      미판단으로 남기고 그 사실을 사유와 함께 남긴다(결정론 baseline 이 계속 그 시나리오의 운영
#      선택을 소유한다 — 조용한 탈락 아님).
_FIXED_CONTEXT_BUDGET_FRAC = 0.40        # UNMEASURED_PRIOR — 고정부 목표 상한(예산 대비 비율)
# 배치 수 **안전 천장**(운영 제어는 아래 시간 예산이 한다). 구 값 4 는 UNMEASURED_PRIOR 였고,
# 2026-09-08 실측에서 지원 시나리오 145 건 중 28 건(4배치×7)만 심사되고 117 건이 LLM 미판단으로
# 남았다. 실측 기준 재산정: 토큰 편성에서 배치당 6~7 시나리오 · 145 건 = 21~25 배치이므로
# 천장은 그 위(≈190 시나리오까지)로 두고, 실제 종료는 시간 예산이 정한다.
_MAX_BATCHES_PER_PASS = 32
# 한 pass 의 벽시계 예산 = **운영 종료 조건**(배치 수 천장이 아니다).
# 실측(2026-09-08, gemma4:12b · RTX 5070 Ti Laptop 12GB): 배치 1회 = 74~101s 이고 프롬프트가 창을
# 꽉 채울수록(≈22.4k 토큰) 100s 쪽이다. 지원 시나리오 164 건 = 23 배치 ≈ 38 분.
# 40 분 근거 = 06:30 premarket_early 스캔이 실측 최장 44분(러너 ``_PREMARKET_SCAN_BUDGET_MIN``)이라
# 계획 시작 ≈07:15, 다음 장전 슬롯 08:00 까지 45분이 남는다 — 그 창 안에서 전량 심사가 끝난다.
# 장중 슬롯(09:06→10:00 등)은 스캔 소요에 따라 예산이 먼저 끝날 수 있고, 그때 남는 것은
# **우선순위 하위**(READY·스캔 랭크 순 정렬 — :func:`_supported_scenario_rows`)이며 사유와 함께
# 미판단으로 남는다(조용한 탈락 금지 · 결정론 baseline 이 그 시나리오를 계속 소유한다).
_PASS_BUDGET_SEC = 2_400.0
# 심볼당 분석 투영 목표 상한. 진입 필수 축만 실은 최종 단계(rung 4)의 **실측 상한**에서 잡았다 —
# 2026-09-05 surface_snapshot 의 분석 30건에서 2,513~2,748 B(구 투영은 12,941~19,982 B).
# 목표이지 하드 캡이 아니다: 넘긴 심볼은 버리지 않고 company_analysis.projection.
# symbols_over_target 으로 보인다.
_MAX_ANALYSIS_BYTES_PER_SYMBOL = 2_800
BUDGET_TRUNCATION_REASON = "LLM_BUDGET_TRUNCATED"
#: 최대 압축에서도 요청 창에 안 들어가는 시나리오 1건(그 건만 미판단 — 계획은 성립).
OVERSIZED_SCENARIO_REASON = "SCENARIO_OVER_PROMPT_BUDGET"
#: pass 시간 예산 소진으로 남은 배치를 못 돈 경우(그때까지의 판단은 그대로 유효).
PASS_BUDGET_TRUNCATION_REASON = "LLM_PASS_TIME_BUDGET"
#: 배치 하나가 출력 계약 위반 등으로 실패해 그 배치의 시나리오만 미판단으로 남은 경우(다음 pass 재심사).
BATCH_FAILURE_REASON = "LLM_BATCH_FAILED"

_FIXED_CONTEXT_BUDGET_FRAC_ENV = "DESK_TRADER_FIXED_CONTEXT_FRAC"
_MAX_BATCHES_PER_PASS_ENV = "DESK_TRADER_MAX_BATCHES_PER_PASS"
_MAX_ANALYSIS_BYTES_PER_SYMBOL_ENV = "DESK_TRADER_ANALYSIS_BYTES_PER_SYMBOL"
_PASS_BUDGET_SEC_ENV = "DESK_TRADER_PASS_BUDGET_SEC"


def _json_bytes(value: Any) -> int:
    """투영 1개의 전송 바이트(예산 판정의 단일 계량자)."""
    return len(json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))


def _env_number(name: str, default: float, *, cast) -> float:
    """프로세스 env 노브(값이 있으면 파싱하고, 깨졌으면 조용히 되돌리지 않고 실패시킨다).

    ⚠️ 러너는 ``load_env(explicit_path)`` 로 설정을 읽고 **os.environ 을 채우지 않는다**
    (:func:`trade.shared.utils.env_loader.load_env`) — 러너 프로세스에서는 위 prior 가 유효값이고,
    설정 주입은 호출부가 :class:`PromptProjectionBudget` 를 넘겨야 한다. 프로세스 env 로 조정되는
    경로는 대시보드·CLI·테스트다(``resolve_model`` 과 같은 관례).
    """
    raw = os.environ.get(name, "").strip()
    if not raw:
        return default
    try:
        return cast(raw)
    except ValueError as exc:
        raise ValueError(f"{name} must be a number") from exc


@dataclass(frozen=True)
class PromptProjectionBudget:
    """한 pass 의 투영 축소·편성 노브. 요청 창(``_MAX_REQUEST_TOKENS``)과 사실 시트 상한
    (``_MAX_FACT_SHEET_BYTES``)은 **포함하지 않는다**(상향 금지 — 넘치면 투영을 줄인다)."""

    fixed_context_frac: float = _FIXED_CONTEXT_BUDGET_FRAC
    max_batches: int = _MAX_BATCHES_PER_PASS
    analysis_bytes_per_symbol: int = _MAX_ANALYSIS_BYTES_PER_SYMBOL
    #: 한 pass 의 벽시계 상한(초). 배치 수 천장이 아니라 **이 값**이 운영 종료 조건이다.
    pass_budget_sec: float = _PASS_BUDGET_SEC

    def __post_init__(self) -> None:
        if not 0.05 <= float(self.fixed_context_frac) <= 0.90:
            raise ValueError("fixed_context_frac must be within [0.05, 0.90]")
        if int(self.max_batches) < 1:
            raise ValueError("max_batches must be >= 1")
        if int(self.analysis_bytes_per_symbol) < 256:
            raise ValueError("analysis_bytes_per_symbol must be >= 256")
        if float(self.pass_budget_sec) <= 0.0:
            raise ValueError("pass_budget_sec must be > 0")

    @property
    def fixed_context_target_bytes(self) -> int:
        return int(_MAX_FACT_SHEET_BYTES * float(self.fixed_context_frac))

    @classmethod
    def resolve(cls, budget: PromptProjectionBudget | None = None) -> PromptProjectionBudget:
        if budget is not None:
            return budget
        return cls(
            fixed_context_frac=_env_number(
                _FIXED_CONTEXT_BUDGET_FRAC_ENV, _FIXED_CONTEXT_BUDGET_FRAC, cast=float,
            ),
            max_batches=int(_env_number(
                _MAX_BATCHES_PER_PASS_ENV, _MAX_BATCHES_PER_PASS, cast=int,
            )),
            analysis_bytes_per_symbol=int(_env_number(
                _MAX_ANALYSIS_BYTES_PER_SYMBOL_ENV, _MAX_ANALYSIS_BYTES_PER_SYMBOL, cast=int,
            )),
            pass_budget_sec=_env_number(
                _PASS_BUDGET_SEC_ENV, _PASS_BUDGET_SEC, cast=float,
            ),
        )


def _rows(section: Any, *keys: str) -> list[dict[str, Any]]:
    if not isinstance(section, Mapping):
        return []
    for key in keys:
        value = section.get(key)
        if isinstance(value, list):
            return [dict(row) for row in value if isinstance(row, Mapping)]
    return []


def _compact(
    value: Any, *, depth: int = 0, max_depth: int = 6,
    max_rows: int = _MAX_ROWS, max_fields: int = 20, string_limit: int = 500,
) -> Any:
    """Bound a prompt projection without silently turning deep scalar facts into ``None``."""
    if isinstance(value, str):
        return value[:string_limit]
    if value is None or isinstance(value, (bool, int, float)):
        return value
    if depth >= max_depth:
        return "TRUNCATED_AT_PROMPT_BOUNDARY"
    if isinstance(value, Mapping):
        return {
            str(key): _compact(
                child, depth=depth + 1, max_depth=max_depth, max_rows=max_rows,
                max_fields=max_fields, string_limit=string_limit,
            )
            for key, child in list(value.items())[:max_fields]
            if key not in {"chart_series", "bars", "raw", "content"}
        }
    if isinstance(value, list):
        return [
            _compact(
                child, depth=depth + 1, max_depth=max_depth, max_rows=max_rows,
                max_fields=max_fields, string_limit=string_limit,
            )
            for child in value[:max_rows]
        ]
    return value


# 스냅샷의 durable CompanyAnalysis 가 들고 있는 축 어휘(투영 여부와 무관한 **전량 목록**).
# 사실 시트에 싣지 않은 축은 항목마다 ``omitted_axes`` 로 명시한다 — 모델이 "없는 사실"과
# "이번 프롬프트에 안 실은 사실"을 구분할 수 있어야 한다(조용한 누락 금지).
_ANALYSIS_QUICK_AXES = (
    "identity", "business_summary", "latest_financial", "market_snapshot", "valuation",
    "section_health", "missing_capabilities",
)
_ANALYSIS_RESEARCH_AXES = (
    "business_facts", "financial_periods", "supply_snapshot",
    "short_interest", "news", "technicals", "consensus", "investor_flow",
    "short_flow", "derived_metrics", "piotroski", "governance", "credit_balance",
    "institutional_ownership", "section_health", "section_blank_reasons",
    "investment_sleeves", "horizon_decision_scores", "missing_capabilities",
)
_ANALYSIS_CONTEXT_AXES = (
    "context.flow", "context.screen", "context.peers", "context.external_context",
)


@dataclass(frozen=True)
class _AnalysisRung:
    """심볼 1개 분석 투영의 조임 단계.

    S10-d 이전에는 심볼 수(``dense``/``crowded``)로만 키 집합을 바꿔서 실측 심볼당 13~20KB 가
    그대로 실렸다(12심볼 = 155,303 B). 이제는 **진입 판단 필수 축**(가격·추세·밸류 요약 · 최근
    이벤트 · 리스크 플래그)만 싣고, 그래도 상한을 넘으면 아래 순서로 축을 더 뺀다. 빠진 축은
    ``omitted_axes`` 에 남는다.
    """

    quick_keys: tuple[str, ...]
    research_keys: tuple[str, ...]
    include_context_flow: bool
    max_filings: int
    max_findings: int
    news_rows: int
    max_depth: int
    max_rows: int
    max_fields: int
    string_limit: int


# 진입 판단 필수 축(1차 출처 = 실측 per-key 바이트, 2026-09-05 surface_snapshot):
#   가격/추세 = quick.market_snapshot · full.technicals · full.derived_metrics
#   밸류 요약 = quick.valuation · quick.latest_financial · quick.identity(섹터·시총)
#   최근 이벤트 = full.news · filing_intelligence(공시 finding + 결정론 게이트)
#   리스크 플래그 = full.piotroski · full.horizon_decision_scores · section_health/blank_reasons
# 빠진 축(장기 재무 시계열·지분·수급 심화)은 진입 트리거가 아니고 durable 분석에 그대로 남는다.
_ANALYSIS_QUICK_FULL = (
    "identity", "market_snapshot", "valuation", "latest_financial",
    "section_health", "missing_capabilities",
)
_ANALYSIS_QUICK_CORE = (
    "identity", "market_snapshot", "valuation", "section_health", "missing_capabilities",
)
_ANALYSIS_RESEARCH_FULL = (
    "technicals", "derived_metrics", "news", "piotroski", "horizon_decision_scores",
    "investment_sleeves", "section_blank_reasons",
)
_ANALYSIS_RESEARCH_TIGHT = (
    "technicals", "derived_metrics", "news", "piotroski", "horizon_decision_scores",
    "section_blank_reasons",
)
_ANALYSIS_RESEARCH_CORE = (
    "technicals", "derived_metrics", "news", "piotroski", "section_blank_reasons",
)
_ANALYSIS_RESEARCH_MIN = ("technicals", "derived_metrics", "section_blank_reasons")

_ANALYSIS_RUNGS: tuple[_AnalysisRung, ...] = (
    _AnalysisRung(_ANALYSIS_QUICK_FULL, _ANALYSIS_RESEARCH_FULL, True, 2, 2, 3, 5, 2, 14, 300),
    _AnalysisRung(_ANALYSIS_QUICK_FULL, _ANALYSIS_RESEARCH_FULL, True, 1, 1, 2, 4, 1, 12, 180),
    _AnalysisRung(_ANALYSIS_QUICK_CORE, _ANALYSIS_RESEARCH_TIGHT, False, 1, 1, 2, 4, 1, 10, 140),
    _AnalysisRung(_ANALYSIS_QUICK_CORE, _ANALYSIS_RESEARCH_CORE, False, 1, 1, 1, 3, 1, 8, 110),
    _AnalysisRung(_ANALYSIS_QUICK_CORE, _ANALYSIS_RESEARCH_MIN, False, 0, 0, 1, 3, 1, 6, 80),
)


def _analysis_omitted_axes(rung: _AnalysisRung) -> list[str]:
    """이 단계가 싣지 않은 축(사실 부재가 아니라 프롬프트 미적재)."""
    omitted = set(_ANALYSIS_QUICK_AXES) - set(rung.quick_keys)
    omitted |= set(_ANALYSIS_RESEARCH_AXES) - set(rung.research_keys)
    omitted |= set(_ANALYSIS_CONTEXT_AXES) - (
        {"context.flow"} if rung.include_context_flow else set()
    )
    if rung.max_filings <= 0:
        omitted.add("filing_intelligence.findings")
    # quick/full 동명 축(section_health·missing_capabilities)은 quick 에 실리면 결손이 아니다.
    omitted -= set(rung.quick_keys)
    return sorted(omitted)


#: 분석 본문의 출처 라벨(사실 시트에 그대로 실린다 — 어느 소스로 판단했는지 모델도 안다).
_ANALYSIS_BODY_FROM_STORE = "COMPANY_ANALYSIS_STORE"
_ANALYSIS_BODY_FROM_SUMMARY = "SURFACE_SUMMARY_ROW"

#: 생산자 계약 문자열의 **로컬 사본**(S13-3). ``trade.infra.surface_export`` 를 import 하면 이
#: 조언기가 표면 export 그래프 전체를 끌어온다 — 값만 복제하고 드리프트는 테스트가 잡는다
#: (``dashboard/surface_reader._CHART_SERIES_BARS_DELIVERY`` 와 같은 관례).
#: 이 값이 섹션에 실려 있으면 항목은 **요약행**이고 본문은 정본 store 가 소유한다.
_COMPANY_ANALYSIS_BODY_DELIVERY = "STOCK_ANALYSIS_API"


def _snapshot_observe_dir(snapshot: Mapping[str, Any]) -> str | None:
    """스냅샷이 스스로 각인한 durable 루트(``producer_roots.observe_dir_resolved``).

    각인이 없으면 **None** 이다 — 기본 경로로 물러서지 않는다. 격리 실행(테스트·대체 루트)에서
    저장소 기본 ``data/observe`` 를 조용히 읽는 것이 SC-0 오염의 재발 유형이다.
    """
    roots = snapshot.get("producer_roots")
    raw = roots.get("observe_dir_resolved") if isinstance(roots, Mapping) else None
    return raw.strip() if isinstance(raw, str) and raw.strip() else None


class _AnalysisBodyIndex:
    """표면 요약행 → **CompanyAnalysis 정본 본문** 복원(심볼당 1회 판독·메모).

    S13-3(2026-09-05): 표면 스냅샷의 ``company_analysis`` 항목은 요약행이 됐다(목록·가격·레벨·
    뉴스). 이 사실 시트가 쓰는 축(``derived_metrics``·``piotroski``·``horizon_decision_scores``·
    ``disclosures``)은 거기 없으므로 정본 store 에서 직접 읽는다. 대상은 **지원 시나리오 심볼**
    뿐이고(보통 한 자릿수) 실측 최대 종목 9.4ms 라, 배치 크기 이분 탐색이 같은 심볼을 여러 번
    투영해도 판독은 심볼당 1회다.

    루트는 스냅샷이 스스로 각인한 ``producer_roots.observe_dir_resolved`` 를 쓴다 — 이 모듈은
    설정을 모르고, 기본 경로로 물러서면 격리 실행(테스트·대체 루트)이 저장소 기본 ``data/observe``
    를 조용히 읽는다(SC-0 재발 유형).

    실패(루트 미각인·부재·판독 불가)는 **요약행 그대로 진행 + 사유 기록**이다. 사유는
    ``body_source``/``body_unavailable_reason`` 으로 항목마다 실려 모델과 사람이 "축이 없다"와
    "본문을 못 읽었다"를 구분한다(§3-O② 조용한 폴백 금지).
    """

    def __init__(self, snapshot: Mapping[str, Any]) -> None:
        self._observe_dir = _snapshot_observe_dir(snapshot)
        self._bodies: dict[tuple[str, str], dict[str, Any] | None] = {}
        self._reasons: dict[tuple[str, str], str] = {}
        self._store: Any = None

    def _load(self, market: str, symbol: str) -> dict[str, Any] | None:
        key = (market, symbol)
        if key in self._bodies:
            return self._bodies[key]
        body: dict[str, Any] | None = None
        if self._observe_dir is None:
            self._reasons[key] = (
                "표면 스냅샷에 producer_roots.observe_dir_resolved 각인이 없어 분석 정본 루트를 "
                "알 수 없습니다."
            )
        else:
            from trade.application.analyze_symbol import (
                build_full_analysis_view,
                build_quick_analysis_view,
            )
            from trade.application.company_analysis_store import CompanyAnalysisStore

            if self._store is None:
                self._store = CompanyAnalysisStore(self._observe_dir)
            try:
                analysis = self._store.load(market, symbol)
            except (OSError, ValueError) as exc:
                analysis = None
                self._reasons[key] = f"분석 정본 판독 실패: {type(exc).__name__}: {exc}"[:200]
            else:
                if analysis is None:
                    self._reasons[key] = "분석 정본 파일 없음(요약행만 사용)."
                else:
                    body = {
                        "analysis_id": analysis.analysis_id,
                        "revision": analysis.revision,
                        "evidence_set_id": analysis.evidence.evidence_set_id,
                        "quick": build_quick_analysis_view(analysis).to_dict(),
                        "full": build_full_analysis_view(analysis).to_dict(),
                    }
        self._bodies[key] = body
        return body

    def hydrate(self, item: Mapping[str, Any]) -> dict[str, Any]:
        """요약행 1건 → 본문이 복원된 항목(``context`` 는 요약행 소유 그대로)."""
        row = dict(item)
        symbol = str(row.get("symbol") or "").strip()
        market = str(row.get("market") or "").strip().upper() or "KR"
        body = self._load(market, symbol) if symbol else None
        if body is None:
            row["body_source"] = _ANALYSIS_BODY_FROM_SUMMARY
            reason = self._reasons.get((market, symbol))
            if reason:
                row["body_unavailable_reason"] = reason
            return row
        row.update(body)
        row["body_source"] = _ANALYSIS_BODY_FROM_STORE
        return row


def _project_one_analysis(item: Mapping[str, Any], rung: _AnalysisRung) -> dict[str, Any]:
    """분석 1건 → 한 조임 단계의 bounded 투영(순수 함수)."""
    quick = item.get("quick") if isinstance(item.get("quick"), Mapping) else {}
    full = item.get("full") if isinstance(item.get("full"), Mapping) else {}
    context = item.get("context") if isinstance(item.get("context"), Mapping) else {}
    projected: dict[str, Any] = {
        "symbol": str(item.get("symbol") or "").strip(),
        "market": item.get("market"),
        "analysis_id": item.get("analysis_id") or quick.get("analysis_id"),
        "revision": item.get("revision") or quick.get("revision"),
        "evidence_set_id": item.get("evidence_set_id") or quick.get("evidence_set_id"),
        "pit_cutoff": quick.get("pit_cutoff"),
        "quick": {
            key: _compact(
                quick.get(key), max_depth=rung.max_depth, max_rows=rung.max_rows,
                max_fields=rung.max_fields, string_limit=rung.string_limit,
            )
            for key in rung.quick_keys
        },
        "research": {
            key: _compact(
                (
                    summarize_horizon_decision_scores(full.get(key))
                    if key == "horizon_decision_scores" else full.get(key)
                ),
                max_depth=rung.max_depth,
                max_rows=(rung.news_rows if key == "news" else rung.max_rows),
                max_fields=rung.max_fields, string_limit=rung.string_limit,
            )
            for key in rung.research_keys
        },
        "filing_intelligence": _compact(
            build_filing_capsule(
                full.get("disclosures") if isinstance(full.get("disclosures"), list) else (),
                max_filings=rung.max_filings,
                max_findings_per_filing=rung.max_findings,
                as_of=quick.get("pit_cutoff"),
            ),
            max_depth=rung.max_depth + 2, max_rows=max(1, rung.max_filings),
            max_fields=rung.max_fields + 4, string_limit=rung.string_limit,
        ),
        "omitted_axes": _analysis_omitted_axes(rung),
        "projection_rung": _ANALYSIS_RUNGS.index(rung),
    }
    # 본문 출처(S13-3) — 요약행 체제에서만 실린다. "축이 없다"와 "본문을 못 읽었다"는 다른 사실이라
    # 못 읽었으면 사유까지 남긴다(전량 섹션이 오는 구 스냅샷에서는 이 키 자체가 없다 = 형상 불변).
    for key in ("body_source", "body_unavailable_reason"):
        if item.get(key):
            projected[key] = item[key]
    if rung.include_context_flow:
        projected["context"] = _compact(
            {"flow": context.get("flow")}, max_depth=rung.max_depth, max_rows=rung.max_rows,
            max_fields=rung.max_fields, string_limit=rung.string_limit,
        )
    return projected


def _project_company_analysis(
    section: Any,
    *,
    supported_symbols: set[str],
    max_bytes: int,
    bodies: _AnalysisBodyIndex | None = None,
) -> dict[str, Any]:
    """Project only analyses that can inform an exact supported scenario.

    The advisor gets an explicit, revision-pinned allowlist bounded by a per-symbol byte target:
    each analysis is tightened down :data:`_ANALYSIS_RUNGS` until it fits.  Missing analyses remain
    visible as coverage facts and dropped axes stay visible per item.

    S13-3(2026-09-05): 입력 섹션은 이제 요약행이라 여기 필요한 축(공시·파생지표·F-Score·기간
    점수)이 그 안에 없다. ``bodies`` 가 **허용된 심볼만** 정본 store 에서 본문을 복원하고, 복원
    실패는 항목의 ``body_source``/``body_unavailable_reason`` 으로 남는다(전량 섹션이 들어오는
    구 스냅샷·테스트 fixture 도 그대로 통과한다 — 그때는 요약행이 곧 전량이다).
    """
    source = section if isinstance(section, Mapping) else {}
    # 요약행 체제는 섹션이 스스로 선언한다(생산자 계약). 전량 섹션(구 스냅샷·fixture)이면 복원
    # 자체를 하지 않아 투영이 종전과 byte 단위로 같다.
    lazy_bodies = (
        bodies is not None
        and str(source.get("body_delivery") or "") == _COMPANY_ANALYSIS_BODY_DELIVERY
    )
    selected: list[dict[str, Any]] = []
    found: set[str] = set()
    over_target: list[str] = []
    summary_only: list[str] = []
    for row in _rows(source, "items"):
        symbol = str(row.get("symbol") or "").strip()
        if not symbol or symbol not in supported_symbols or symbol in found:
            continue
        item = bodies.hydrate(row) if lazy_bodies else row
        if item.get("body_source") == _ANALYSIS_BODY_FROM_SUMMARY:
            summary_only.append(symbol)
        projected: dict[str, Any] = {}
        for rung in _ANALYSIS_RUNGS:
            projected = _project_one_analysis(item, rung)
            if _json_bytes(projected) <= max_bytes:
                break
        if _json_bytes(projected) > max_bytes:
            over_target.append(symbol)
        selected.append(projected)
        found.add(symbol)
    return {
        "status": source.get("status"),
        "requested_symbols": sorted(supported_symbols),
        "count": len(selected),
        "items": selected,
        "missing_symbols": sorted(supported_symbols - found),
        "errors": _compact(source.get("errors"), max_rows=3),
        "blank_reason": source.get("blank_reason"),
        # 투영 계약을 사실로 싣는다: 각 항목은 아래 상한 안에서 조여졌고, 넘긴 심볼은 숨기지 않는다.
        "projection": {
            "per_symbol_target_bytes": max_bytes,
            "rung_count": len(_ANALYSIS_RUNGS),
            "symbols_over_target": sorted(over_target),
            # 본문을 정본에서 못 읽어 요약행만으로 투영한 심볼(0 이 정상 — 비면 숨기지 않는다).
            "symbols_without_durable_body": sorted(summary_only),
            "body_delivery": source.get("body_delivery"),
            "note": (
                "각 분석은 진입 판단 필수 축만 실은 bounded 투영이다. omitted_axes 는 "
                "'사실 없음'이 아니라 '이 프롬프트에 싣지 않음'이다. 본문 출처는 항목별 "
                "body_source 가 말한다(COMPANY_ANALYSIS_STORE = 정본 직독)."
            ),
        },
    }


# ── DK-8: 외부 컨텍스트 결정 피처 사실 공급 ────────────────────────────────────────────
# 시스템 프롬프트는 "시장·섹터·수급을 함께 비교하라"고 지시하는데, 차트 밖 맥락은 지금까지 서술형
# 브리핑으로만 들어갔다. 이 블록은 **서버가 확정한 데이터**(그룹 점수·신뢰도·상태·커버리지)를 넣는다 —
# 모델은 읽기만 하고 점수를 재계산하거나 결손 그룹을 추정으로 채울 수 없다.
_EXTERNAL_CONTEXT_MAX_ROWS = 8


def build_external_context_facts(
    snapshot: Mapping[str, Any], supported_symbols: set[str],
    *, max_rows: int = _EXTERNAL_CONTEXT_MAX_ROWS,
) -> dict[str, Any]:
    """외부 컨텍스트 섹션 → 판단 대상 우선 bounded 투영(서술 0 · 데이터만).

    ``max_rows`` 는 고정부 사다리(S10-d)가 조이는 행 상한이다. 행을 잘라도 ``row_count`` 는 전량을
    싣고 ``included_count`` 가 실제 적재분을 말한다 — 잘린 사실을 숨기지 않는다.
    """
    source = snapshot.get("external_context_features")
    source = source if isinstance(source, Mapping) else {}
    rows = [row for row in (source.get("rows") or []) if isinstance(row, Mapping)]
    ordered = sorted(
        rows,
        key=lambda row: (
            0 if str(row.get("symbol") or "") in supported_symbols else 1,
            str(row.get("symbol") or ""),
        ),
    )
    selected = []
    for row in ordered[:max(1, int(max_rows))]:
        groups = row.get("groups") if isinstance(row.get("groups"), Mapping) else {}
        selected.append({
            "symbol": row.get("symbol"),
            "market": row.get("market"),
            "aggregate_score": row.get("aggregate_score"),
            "coverage": row.get("coverage"),
            "quality_status": row.get("quality_status"),
            "evidence_count": row.get("evidence_count"),
            # 전 그룹의 status 를 그대로 싣는다 — 관측된 그룹만 보여주면 모델이 "나머지는 중립"으로
            # 읽는다(결손과 중립은 다른 사실이다).
            "groups": {
                str(name): {
                    "score": value.get("score"),
                    "confidence": value.get("confidence"),
                    "status": value.get("status"),
                }
                for name, value in sorted(groups.items())
                if isinstance(value, Mapping)
            },
        })
    return {
        "status": source.get("status"),
        "policy_version": source.get("policy_version"),
        # 권한을 사실로 실어 모델이 이 점수를 진입 근거로 승격하지 못하게 한다.
        "authority": source.get("authority"),
        "aggregate_scale": "0~100, 50=방향 없음(가중 평균 0). 100 이 매수 신호 강도가 아니다.",
        "row_count": len(rows),
        "included_count": len(selected),
        "rows": selected,
        "blank_reason": source.get("blank_reason"),
        "error": source.get("error"),
        # 사다리가 external_context 행을 조이면 스코어카드 코호트도 같이 조인다(같은 손잡이).
        "scorecard": _external_context_scorecard(
            snapshot, max_cohorts=min(_SCORECARD_MAX_COHORTS, max(1, int(max_rows))),
        ),
    }


# 적중률을 **혼자** 실으면 모델이 그 숫자를 스킬로 읽는다(2026-08 실측: 41.3% 적중은 그 3 일의
# 시장 상승비율 36~72% 를 반영한 값이고 코호트별 스킬 부호가 뒤집혔다). 그래서 기준선·독립 관측
# 수·표본 판정을 **같은 블록에서** 싣고, 읽는 규칙을 사실로 못박는다.
_SCORECARD_SUMMARY_KEYS = (
    "n", "pending_n", "wins", "losses", "flat_n", "decided_n", "hit_rate",
    "wilson95_low", "wilson95_high", "wilson95_basis", "hit_rate_basis",
    "mean_signed_return_gross",
)
# 산문(``note``/``brier_reason``)은 싣지 않는다 — 읽는 규칙은 ``reading_rule`` 한 줄이 말하고,
# 계보(universe/source/price_basis)는 사람이 보는 표면·API 가 소유한다(고정부 예산 S10-d).
_SCORECARD_BASELINE_KEYS = (
    "status", "revision", "observation_unit", "independent_sessions",
    "min_independent_sessions", "cohorts_missing_baseline", "baselined_decided_n",
    "baselined_hit_rate", "baseline_up_rate", "expected_hit_rate", "skill_pp",
    "skill_pp_mean_cohort", "cohorts_with_positive_skill", "skill_sign_mixed",
    "skill_wilson95_low", "skill_wilson95_high", "brier", "brier_status",
)
# 코호트 상세는 사실시트 예산이 있으므로 최근 것만 싣는다(전량 수치는 baseline 집계가 말한다).
_SCORECARD_MAX_COHORTS = 4
_SCORECARD_COHORT_KEYS = (
    "market", "issued_session", "outcome_session", "decided_n", "hit_rate",
    "baseline_up_rate", "skill_pp",
)
# LLM 가산 레인은 **결정적 레인과의 차이**만 보면 되므로 집계 5 개로 줄인다(같은 세션쌍·같은
# 기준선이라 나머지 필드는 위 레인과 값이 같다 — 고정부 예산 S10-d).
_SCORECARD_LLM_BASELINE_KEYS = (
    "status", "independent_sessions", "baselined_hit_rate", "skill_pp",
    "skill_pp_mean_cohort",
)


def _scorecard_lane(
    summary: Mapping[str, Any] | None, *, max_cohorts: int = _SCORECARD_MAX_COHORTS,
) -> dict[str, Any] | None:
    """한 레인의 정산 요약 + 기준선 팔 투영(서술 0 · 데이터만).

    ``max_cohorts=0`` = 집계만(LLM 가산 레인). 두 레인의 코호트는 **같은 세션쌍·같은 기준선**이라
    한 번만 실으면 되고, 고정부 프롬프트 예산(S10-d)을 두 배로 쓰지 않는다.
    """
    if not summary:
        return None
    baseline = summary.get("baseline") if isinstance(summary.get("baseline"), Mapping) else {}
    cohorts = [row for row in (baseline.get("cohorts") or []) if isinstance(row, Mapping)]
    projected = {key: summary.get(key) for key in _SCORECARD_SUMMARY_KEYS}
    keys = _SCORECARD_BASELINE_KEYS if max_cohorts > 0 else _SCORECARD_LLM_BASELINE_KEYS
    projected["baseline"] = {
        **{key: baseline.get(key) for key in keys},
        "cohort_count": baseline.get("cohort_count"),
        "included_cohorts": min(len(cohorts), max(0, max_cohorts)),
        "cohorts": [
            {key: row.get(key) for key in _SCORECARD_COHORT_KEYS}
            for row in (cohorts[-max_cohorts:] if max_cohorts > 0 else [])
        ],
    } if baseline else None
    return projected


def _external_context_scorecard(
    snapshot: Mapping[str, Any], *, max_cohorts: int = _SCORECARD_MAX_COHORTS,
) -> dict[str, Any]:
    """발행 신호의 정산 요약(적중률·기준선·표본). 표본 0 은 0% 가 아니라 '아직 없음'이다.

    ``max_cohorts`` 는 고정부 사다리가 조인다(external_context 행 상한과 같은 손잡이) — 집계와
    읽는 규칙은 어느 단계에서도 남는다.
    """
    source = snapshot.get("signal_scorecard")
    source = source if isinstance(source, Mapping) else {}
    summary = source.get("summary") if isinstance(source.get("summary"), Mapping) else None
    llm_summary = (
        source.get("llm_summary") if isinstance(source.get("llm_summary"), Mapping) else None
    )
    return {
        "status": source.get("status"),
        "horizon_sessions": source.get("horizon_sessions"),
        "returns_basis": source.get("returns_basis"),
        "baseline_status": source.get("baseline_status"),
        "independent_sessions": source.get("independent_sessions"),
        "reading_rule": (
            "hit_rate 는 스킬이 아니다 — 같은 세션쌍의 원장 기대치(expected_hit_rate)를 뺀 "
            "skill_pp 만 스킬이다. 독립 관측은 신호 건수가 아니라 세션쌍(independent_sessions)이고 "
            "min_independent_sessions 미만이면 부호를 판정하지 않는다."
        ),
        "summary": _scorecard_lane(summary, max_cohorts=max_cohorts),
        "llm_summary": _scorecard_lane(llm_summary, max_cohorts=0),
        "blank_reason": source.get("blank_reason"),
    }


def _section_inventory(
    snapshot: Mapping[str, Any], *, string_limit: int = 300,
) -> list[dict[str, Any]]:
    """섹션 인벤토리(행은 항상 전량 — 사다리는 사유 문자열 길이만 조인다)."""
    limit = max(40, int(string_limit))

    def _clip(value: Any) -> Any:
        return value[:limit] if isinstance(value, str) else value

    rows: list[dict[str, Any]] = []
    for name, value in snapshot.items():
        if name in {"schema_version", "generated_at_utc"}:
            continue
        section = value if isinstance(value, Mapping) else {}
        count = section.get("count")
        if count is None:
            for key in ("items", "rows", "watching", "entered"):
                child = section.get(key)
                if isinstance(child, list):
                    count = (count or 0) + len(child)
        rows.append({
            "section": str(name), "status": section.get("status"), "count": count,
            "blank_reason": _clip(section.get("blank_reason")),
            "error": _clip(section.get("error")),
        })
    return rows


# ── 포트폴리오 집중도 사실(DK-5 슬라이스 1) ─────────────────────────────────────────────
# 시스템 프롬프트는 "현재 보유와 집중도를 함께 비교하라"고 지시하는데 사실 시트는 보유 **행**만
# 줬다 — 지시가 요구하는 입력이 없으면 모델은 행 8개를 눈대중해 비중을 지어내거나 그 축을 통째로
# 버린다. 아래 순수 함수가 그 계산을 서버에서 확정해 넣는다(모델은 읽기만 한다).
_CONCENTRATION_SECTOR_ROWS = 6      # 섹터 행 상한(프롬프트 예산 — 총계·미상 수는 항상 동반)
_CONCENTRATION_CAP_ROWS = 5         # 캡 관측 종목 행 상한


def build_portfolio_concentration(snapshot: Mapping[str, Any]) -> dict[str, Any]:
    """보유 행 → 집중도·섹터 노출 사실 블록(순수 함수 · 프롬프트 예산 안에서 bounded).

    **분모는 투자분(보유 평가액 합계)뿐이다.** 표면 스냅샷에는 현재 자본(NAV)이 없으므로
    (``performance`` 는 peak 만 들고 있다) 자본 기준 비중은 여기서 낼 수 없다. 현금 ≥ 0 이므로
    투자분 비중은 자본 기준 비중의 **상한**이다 — 그래서 계약 캡(단일 10% · UCITS 5/10/40)과의
    비교는 "위반"이 아니라 **상한 관측**으로만 싣는다: 여기서 안 걸리면 자본 기준으로도 안 걸리고,
    여기서 걸려도 자본 기준 위반은 증명되지 않는다. 이 비대칭을 라벨로 명시해 모델이 관측을
    판정으로 승격하지 못하게 한다.

    임계도 섹터 조인도 **보유 1행 평가**도 계약 모듈을 그대로 인용한다
    (:mod:`trade.shared.contracts.portfolio_ledger` 의 캡 상수 +
    :func:`~trade.shared.contracts.portfolio_ledger.sector_by_symbol` +
    :func:`~trade.shared.contracts.portfolio_ledger.position_row_market_value`) — 조언 층이 자기
    임계·자기 조인·자기 단가 사다리를 들면 같은 집중이 화면과 LLM 에서 다르게 판정된다. 섹터 색인
    (DK-5 ⓐ)과 단가 사다리(DK-5 ⓑ)는 2026-08-17 까지 대시보드와 이 파일에 두 벌이었고 지금은 계약
    모듈 단일 구현이다. 여기서 쓰는 것은 그 4-튜플의 **평가금액 하나**이고, 나머지 3개(단가·수량·
    basis)는 화면 표시용이라 사실시트에 싣지 않는다(프롬프트 예산).

    범위: ``positions.rows`` = 봇 shadow 보유다. 수동 외부(토스) lane 은 별도 원장이라 합산하지
    않고 **건수만** 실어 빠졌다는 사실을 보이게 한다(조용한 누락 금지).
    """
    section = snapshot.get("positions")
    section = section if isinstance(section, Mapping) else {}
    rows = _rows(section, "rows")
    lanes = section.get("lanes") if isinstance(section.get("lanes"), Mapping) else {}
    manual = lanes.get("MANUAL_EXTERNAL") if isinstance(lanes, Mapping) else None
    cap_pct = round(SINGLE_NAME_ENTRY_CAP_FRAC * 100.0, 4)
    block: dict[str, Any] = {
        "basis": "INVESTED_ONLY",
        "basis_note": (
            "분모 = 보유 평가액 합계(현금 제외). 스냅샷에 현재 자본(NAV)이 없어 자본 기준 비중은 "
            "산출 불가이며, 아래 값은 자본 기준 비중의 상한이다."
        ),
        "scope": "BOT_SHADOW_POSITIONS",
        "position_count": len(rows),
        "valued_count": 0,
        "unvalued_count": 0,
        "market_value_total_krw": None,
        "top1_invested_pct": None,
        "top3_invested_pct": None,
        "hhi": None,
        "effective_positions": None,
        "single_name_cap_pct": cap_pct,
        "cap_observation": [],
        "cap_observation_count": 0,     # 행은 상한까지만 싣되 **건수는 전량**(잘린 사실 은폐 금지)
        "cap_note": (
            f"단일 {cap_pct:g}%·UCITS 5/10/40 은 목표 원장 계약이 목표비중(자본 기준)에 강제하는 "
            "값이다. 아래는 실보유의 투자분 기준 상한 관측이라 위반으로 단정하지 마라."
        ),
        "concentrated_name_threshold_pct": round(CONCENTRATED_NAME_FRAC * 100.0, 4),
        "concentrated_total_cap_pct": round(CONCENTRATED_TOTAL_CAP_FRAC * 100.0, 4),
        "concentrated_sum_invested_pct": None,
        "concentrated_symbol_count": 0,
        "sectors": [],
        "sector_count": 0,              # 행 상한과 무관한 전체 섹터 수
        "sector_known_symbol_count": 0,
        "sector_unknown_symbol_count": 0,
        "manual_external_position_count": (
            len(_rows(manual, "items")) if isinstance(manual, Mapping) else None
        ),
        "blank_reason": None,
    }
    if block["manual_external_position_count"]:
        # 0 건이면 문장을 싣지 않는다(프롬프트 예산 — 없는 사실에 바이트를 쓰지 않는다).
        block["manual_external_note"] = (
            "수동 외부(토스) 보유는 별도 원장이라 위 합계에 포함되지 않는다."
        )
    if not rows:
        block["blank_reason"] = (
            section.get("blank_reason")
            if isinstance(section.get("blank_reason"), str) and section.get("blank_reason")
            else "보유 0건 — 집중도 관측 대상이 없습니다."
        )
        return block

    values: dict[str, float] = {}
    unvalued = 0
    for row in rows:
        symbol = str(row.get("symbol") or "").strip()
        # 4-튜플 중 평가금액만 쓴다(구 스칼라 구현과 전 분기 동치 — 수량 비정상·가격 결측 → None).
        value = position_row_market_value(row)[0] if symbol else None
        if value is None:
            unvalued += 1
            continue
        values[symbol] = values.get(symbol, 0.0) + value
    block["valued_count"] = len(values)
    block["unvalued_count"] = unvalued
    total = round(math.fsum(values.values()), 2)
    if not values or total <= 0.0:
        block["blank_reason"] = (
            f"보유 {len(rows)}건의 수량·가격을 읽을 수 없어 비중을 낼 수 없습니다"
            "(0% 표로 강등하지 않습니다)."
        )
        return block

    weights = sorted(
        ((symbol, value / total) for symbol, value in values.items()),
        key=lambda item: item[1], reverse=True,
    )
    hhi = math.fsum(weight * weight for _symbol, weight in weights)
    block.update({
        "market_value_total_krw": total,
        "top1_invested_pct": round(weights[0][1] * 100.0, 2),
        "top3_invested_pct": round(
            math.fsum(weight for _symbol, weight in weights[:3]) * 100.0, 2
        ),
        "hhi": round(hhi, 6),
        "effective_positions": round(1.0 / hhi, 2) if hhi > 0.0 else None,
        "cap_observation": [
            {"symbol": symbol, "invested_pct": round(weight * 100.0, 2)}
            for symbol, weight in weights
            if weight >= SINGLE_NAME_ENTRY_CAP_FRAC
        ][:_CONCENTRATION_CAP_ROWS],
        "cap_observation_count": sum(
            1 for _symbol, weight in weights if weight >= SINGLE_NAME_ENTRY_CAP_FRAC
        ),
        "concentrated_sum_invested_pct": round(math.fsum(
            weight for _symbol, weight in weights if weight > CONCENTRATED_NAME_FRAC
        ) * 100.0, 2),
        "concentrated_symbol_count": sum(
            1 for _symbol, weight in weights if weight > CONCENTRATED_NAME_FRAC
        ),
    })

    sector_index = sector_by_symbol(snapshot)
    by_sector: dict[str, list[float]] = {}
    unknown = 0
    for symbol, weight in weights:
        sector = sector_index.get(symbol)
        if sector is None:
            unknown += 1
            continue
        by_sector.setdefault(sector, []).append(weight)
    sector_rows = sorted(
        (
            {
                "sector": sector,
                "invested_pct": round(math.fsum(items) * 100.0, 2),
                "symbol_count": len(items),
            }
            for sector, items in by_sector.items()
        ),
        key=lambda row: row["invested_pct"], reverse=True,
    )
    block.update({
        "sectors": sector_rows[:_CONCENTRATION_SECTOR_ROWS],
        "sector_count": len(sector_rows),
        "sector_known_symbol_count": len(weights) - unknown,
        "sector_unknown_symbol_count": unknown,
    })
    if unknown:
        block["sector_blank_reason"] = (
            f"섹터 미상 {unknown}종목 — 해당 종목의 CompanyAnalysis identity 가 스냅샷에 없습니다"
            "(섹터를 추정하지 않습니다)."
        )
    return block


#: 승인 매니페스트가 pin 에 요구하는 exact identity(ShadowScenarioIdentity.from_mapping 과 같은 필드).
_EXACT_IDENTITY_KEYS: tuple[str, ...] = (
    "scenario_id", "scenario_revision", "candidate_id", "scan_run_id", "match_set_id",
    "symbol", "playbook", "strategy_id", "bar_revision", "valid_until",
)


#: 후보 랭크를 못 조인한 시나리오의 정렬 키(맨 뒤 — 값을 지어내지 않는다).
_UNRANKED_SCENARIO_RANK = 10**6


def _candidate_rank_index(snapshot: Mapping[str, Any]) -> dict[str, int]:
    """candidate_id → 스캔 랭크. 후보 섹션에 없는 후보는 색인에 없다(추정 금지)."""
    index: dict[str, int] = {}
    for row in _rows(snapshot.get("candidates"), "items"):
        candidate_id = str(row.get("candidate_id") or "").strip()
        rank = row.get("rank")
        if candidate_id and isinstance(rank, int) and not isinstance(rank, bool):
            index[candidate_id] = rank
    return index


def _supported_scenario_rows(snapshot: Mapping[str, Any]) -> list[dict[str, Any]]:
    """지원 시나리오를 **결정 관련도 우선순위**로 정렬해 돌려준다.

    한 pass 가 전량을 심사하지 못할 때(시간 예산·배치 천장) 무엇이 심사되는지가 스냅샷의 우연한
    항목 순서로 정해지면 안 된다. 순위 = ①READY(확인 완료 = 진입에 가장 가까움) ②스캔 랭크
    (후보 섹션 ``candidates.items[].rank``) ③심볼 ④scenario_id — 전부 스냅샷 안의 사실이라
    같은 스냅샷이면 항상 같은 순서다(지문·캐시 안정).
    """
    scenarios: list[dict[str, Any]] = []
    seen: set[str] = set()
    for row in _rows(snapshot.get("trading_scenario_views"), "items"):
        scenario_id = str(row.get("scenario_id") or "").strip()
        symbol = str(row.get("symbol") or "").strip()
        playbook = str(row.get("playbook") or "").strip()
        strategy_id = str(row.get("strategy_id") or "").strip()
        if (
            not scenario_id
            or scenario_id in seen
            or not symbol
            or str(row.get("evaluation_state") or "") not in _ACTIVE_SCENARIO_STATES
            or _STRATEGY_ID_BY_PLAYBOOK.get(playbook) != strategy_id
        ):
            continue
        # exact identity 가 없는 행(장중 rescue 재산출 = scenario_revision·match_set_id 없음)은 LLM 에
        # 제시하지 않는다 — 승인 매니페스트가 그 행을 pin 할 수 없어 계획 전체를 죽였다(2026-09-08).
        if any(not str(row.get(key) or "").strip() for key in _EXACT_IDENTITY_KEYS):
            continue
        seen.add(scenario_id)
        scenarios.append(row)
    ranks = _candidate_rank_index(snapshot)
    scenarios.sort(key=lambda row: (
        0 if str(row.get("evaluation_state") or "") == "READY" else 1,
        ranks.get(str(row.get("candidate_id") or ""), _UNRANKED_SCENARIO_RANK),
        str(row.get("symbol") or ""),
        str(row.get("scenario_id") or ""),
    ))
    return scenarios


# ── S10-d 고정부 사다리 ─────────────────────────────────────────────────────────────────
# 배치-불변 고정부를 **진입 판단과 먼 축부터** 조인다. 한 단계(level)는 "섹션 하나를 한 칸 더 조인다"
# 이고, 목표(예산의 ``fixed_context_frac``)를 만족하는 첫 단계에서 멈춘다. 구 구현의
# ``dense``/``crowded`` 분기(심볼 수로 행·필드를 바꾸던 두 번째 조임 기제)는 이 사다리로 통합했다 —
# 같은 축을 두 규칙이 따로 조이면 어느 쪽이 실제 크기를 정하는지 알 수 없다.
# ``system``·``portfolio`` 는 사다리에 넣지 않는다: 실측 1.7KB/3.1KB 로 작고 보유·집중도는 진입
# 판단의 직접 입력이다(§ 프롬프트가 "보유와 집중도를 함께 비교하라"고 지시한다).
_MARKET_SECTION_KEYS = (
    "interpretation", "market_briefs", "kr_index_live", "kr_night_live",
    "us_market", "sector_rs", "sector_flow", "benchmark_race", "macro_kr",
    "customs_trade", "kr_earnings",
)
_OPERATIONAL_SECTION_KEYS = (
    "watchlist", "auto", "market_flows", "analysis_jobs",
    "scenario_evaluation_jobs", "instrument_workspaces",
)
#: 시장 소축 중 **스냅샷 섹션이 아닌** 것(durable 관측 파일이 SSOT). 표면 export 를 거치지 않고
#: 같은 파일을 읽으므로 화면과 사실 시트가 한 소스를 본다(사본·이원화 0).
_VIX_TERM_FACT_KEY = "vix_term_structure"


def _vix_term_facts(observe_dir: str | None, *, now: datetime | None = None) -> dict[str, Any]:
    """변동성 기간구조 소축(가중 0 · DAY_LEVEL). 실패·부재는 **사유 문자열**로 낸다.

    루트 각인이 없으면 기본 경로로 물러서지 않고 그 사실을 낸다(:func:`_snapshot_observe_dir`).
    판독 실패(손상·경합)도 사실 시트를 죽이지 않고 사유만 싣는다 — 이 축은 배경 사실이라
    한 축의 결손이 전체 프롬프트를 못 만들게 하면 안 된다.
    """
    from trade.observe.providers.vix_term_structure import (
        load_term_structure,
        project_for_facts,
    )

    # 키 순서 = 조임 사다리 계약(앞에서부터 ``max_fields`` 개만 남는다 — 최대 조임 3개).
    # 상태와 사유가 맨 앞이어야 조여도 "왜 없는지"가 살아남는다.
    if observe_dir is None:
        return {
            "status": "UNAVAILABLE",
            "blank_reason": (
                "표면 스냅샷에 producer_roots.observe_dir_resolved 각인이 없어 변동성 관측 "
                "루트를 알 수 없습니다."
            ),
            "analysis_unit": "DAY_LEVEL", "decision_weight": 0.0,
        }
    try:
        payload = load_term_structure(observe_dir)
    except (OSError, ValueError) as exc:
        return {
            "status": "BROKEN",
            "blank_reason": f"변동성 기간구조 관측 판독 실패: {type(exc).__name__}"[:200],
            "analysis_unit": "DAY_LEVEL", "decision_weight": 0.0,
        }
    return project_for_facts(payload, now=now)


#: 시장 심리 설문(AAII 주간) — VIX 기간구조와 같은 자리·같은 규약(durable 관측 파일이 SSOT).
_AAII_FACT_KEY = "aaii_sentiment"


def _aaii_facts(observe_dir: str | None, *, now: datetime | None = None) -> dict[str, Any]:
    """개인투자자 심리 소축(가중 0 · DAY_LEVEL). 실패·부재는 **사유 문자열**로 낸다.

    :func:`_vix_term_facts` 와 동형이다 — 루트 각인이 없으면 기본 경로로 물러서지 않고(SC-0 재발
    유형), 판독 실패도 사실 시트를 죽이지 않고 사유만 싣는다. 설문 자체가 주간이라 최신 관측이
    낡았는지(8일 기준)는 provider 의 투영이 판정한다.
    """
    from trade.observe.providers.aaii_sentiment import load_aaii_sentiment, project_for_facts
    from trade.shared.paths import aaii_sentiment_path

    # 키 순서 = 조임 사다리 계약(앞에서부터 ``max_fields`` 개만 남는다 — 최대 조임 3개).
    if observe_dir is None:
        return {
            "status": "UNAVAILABLE",
            "blank_reason": (
                "표면 스냅샷에 producer_roots.observe_dir_resolved 각인이 없어 심리 설문 관측 "
                "루트를 알 수 없습니다."
            ),
            "analysis_unit": "DAY_LEVEL", "decision_weight": 0.0,
        }
    try:
        payload = load_aaii_sentiment(observe_dir)
        # 판독기는 손상을 **부재로 접어** 돌려준다(생산자 계약). 이 축은 그 둘을 갈라야 한다 —
        # "아직 안 걷혔다"와 "걷었는데 못 읽는다"가 같은 문장으로 뜨면 손상이 영원히 안 보인다.
        exists = payload is None and aaii_sentiment_path(observe_dir).exists()
    except (OSError, ValueError) as exc:
        return {
            "status": "BROKEN",
            "blank_reason": f"심리 설문 관측 판독 실패: {type(exc).__name__}"[:200],
            "analysis_unit": "DAY_LEVEL", "decision_weight": 0.0,
        }
    if exists:
        return {
            "status": "BROKEN",
            "blank_reason": "심리 설문 관측 파일이 있으나 판독 실패했습니다(손상·쓰기 경합).",
            "analysis_unit": "DAY_LEVEL", "decision_weight": 0.0,
        }
    return project_for_facts(payload, now=now)


@dataclass(frozen=True)
class _SectionRung:
    max_depth: int = 5
    max_rows: int = 2
    max_fields: int = 12
    string_limit: int = 300


# 섹션별 rung 0 = S10-d 이전 동작(회귀 기준선), rung 1~3 = 점증 조임.
_FIXED_SECTION_RUNGS: dict[str, tuple[_SectionRung, ...]] = {
    "operational_context": (
        _SectionRung(5, 2, 12, 300), _SectionRung(4, 1, 8, 180),
        _SectionRung(3, 1, 5, 100), _SectionRung(2, 1, 3, 60),
    ),
    "market": (
        _SectionRung(5, 2, 12, 300), _SectionRung(4, 1, 8, 180),
        _SectionRung(3, 1, 5, 100), _SectionRung(2, 1, 3, 60),
    ),
    "candidate_context": (
        _SectionRung(5, 4, 14, 300), _SectionRung(4, 2, 10, 180),
        _SectionRung(3, 1, 6, 100), _SectionRung(2, 1, 4, 60),
    ),
    "scenario_queue_context": (
        _SectionRung(5, 4, 14, 300), _SectionRung(4, 2, 10, 180),
        _SectionRung(3, 1, 6, 100), _SectionRung(2, 1, 4, 60),
    ),
    # data_coverage 는 행을 자르지 않는다(섹션 목록 자체가 커버리지 사실) — 사유 문자열만 조인다.
    "data_coverage": (
        _SectionRung(string_limit=300), _SectionRung(string_limit=160),
        _SectionRung(string_limit=80), _SectionRung(string_limit=40),
    ),
    # external_context 는 행 상한만 조인다(그룹 status 는 행 안에서 전량 유지).
    "external_context": (
        _SectionRung(max_rows=_EXTERNAL_CONTEXT_MAX_ROWS), _SectionRung(max_rows=4),
        _SectionRung(max_rows=2), _SectionRung(max_rows=1),
    ),
}
# 조임 순서 = 진입 판단과 먼 축부터, 한 섹션을 끝까지 조인 뒤 다음 섹션으로.
_FIXED_SECTION_ORDER = (
    "operational_context", "market", "candidate_context",
    "scenario_queue_context", "data_coverage", "external_context",
)
_FIXED_LADDER: tuple[tuple[str, int], ...] = tuple(
    (section, rung)
    for section in _FIXED_SECTION_ORDER
    for rung in range(1, len(_FIXED_SECTION_RUNGS[section]))
)
_MAX_FIXED_LEVEL = len(_FIXED_LADDER)


def _fixed_rungs_at(level: int) -> dict[str, _SectionRung]:
    """level 까지 적용된 섹션별 rung(level 0 = S10-d 이전 동작)."""
    indexes = dict.fromkeys(_FIXED_SECTION_ORDER, 0)
    for section, rung in _FIXED_LADDER[:max(0, min(level, _MAX_FIXED_LEVEL))]:
        indexes[section] = max(indexes[section], rung)
    return {
        section: _FIXED_SECTION_RUNGS[section][index] for section, index in indexes.items()
    }


class _FixedContextCache:
    """스냅샷 1개에 대한 고정부 투영 캐시(level 별 1회 계산).

    배치마다 같은 고정부를 다시 만들면 193MB 스냅샷을 반복 순회한다. 배치 크기 탐색은 배치당
    여러 번 시트를 만들므로, 심볼에 의존하지 않는 부분은 여기서 한 번만 만든다.
    """

    def __init__(self, snapshot: Mapping[str, Any]) -> None:
        self._snapshot = snapshot
        self._facts: dict[int, dict[str, Any]] = {}
        self._bytes: dict[int, int] = {}
        # 분석 본문(정본 store)도 배치·조임 단계와 무관하므로 여기서 한 번만 판독한다(S13-3).
        self.analysis_bodies = _AnalysisBodyIndex(snapshot)

    def facts(self, level: int) -> dict[str, Any]:
        cached = self._facts.get(level)
        if cached is None:
            cached = self._build(level)
            self._facts[level] = cached
        return cached

    def external_rows(self, level: int) -> int:
        return _fixed_rungs_at(level)["external_context"].max_rows

    def bytes_at(self, level: int) -> int:
        """고정부 바이트(심볼 무관 프록시 — external_context 는 빈 심볼 집합으로 계량)."""
        cached = self._bytes.get(level)
        if cached is None:
            probe = build_external_context_facts(
                self._snapshot, set(), max_rows=self.external_rows(level),
            )
            cached = _json_bytes(self.facts(level)) + _json_bytes(probe)
            self._bytes[level] = cached
        return cached

    def select_level(self, target_bytes: int) -> int:
        for level in range(_MAX_FIXED_LEVEL + 1):
            if self.bytes_at(level) <= target_bytes:
                return level
        return _MAX_FIXED_LEVEL

    def _build(self, level: int) -> dict[str, Any]:
        snapshot = self._snapshot
        rungs = _fixed_rungs_at(level)
        market = rungs["market"]
        operational = rungs["operational_context"]
        candidate = rungs["candidate_context"]
        queue = rungs["scenario_queue_context"]
        return {
            "snapshot": {
                "schema_version": snapshot.get("schema_version"),
                "generated_at_utc": snapshot.get("generated_at_utc"),
            },
            "data_coverage": _section_inventory(
                snapshot, string_limit=rungs["data_coverage"].string_limit,
            ),
            "system": _compact(
                snapshot.get("system"), max_depth=5, max_rows=3, max_fields=14,
                string_limit=300,
            ),
            "market": {
                **{
                    key: _compact(
                        snapshot.get(key), max_depth=market.max_depth, max_rows=market.max_rows,
                        max_fields=market.max_fields, string_limit=market.string_limit,
                    ) for key in _MARKET_SECTION_KEYS
                },
                # 변동성 기간구조(DAY_LEVEL·가중 0) — 스냅샷 섹션이 아니라 durable 관측 파일에서
                # 읽는다. 사다리 rung 을 그대로 받아 예산 조임에 함께 참여한다.
                _VIX_TERM_FACT_KEY: _compact(
                    _vix_term_facts(_snapshot_observe_dir(snapshot)), max_depth=market.max_depth,
                    max_rows=market.max_rows, max_fields=market.max_fields,
                    string_limit=market.string_limit,
                ),
                # 개인투자자 심리 설문(DAY_LEVEL·가중 0·역발상 임계 UNMEASURED_PRIOR) — 위와 같은
                # durable 관측 파일 축이며 사다리 rung 을 그대로 받는다.
                _AAII_FACT_KEY: _compact(
                    _aaii_facts(_snapshot_observe_dir(snapshot)), max_depth=market.max_depth,
                    max_rows=market.max_rows, max_fields=market.max_fields,
                    string_limit=market.string_limit,
                ),
            },
            "portfolio": {
                "performance": _compact(
                    snapshot.get("performance"), max_depth=5, max_rows=3, max_fields=14,
                    string_limit=300,
                ),
                "positions": _compact(
                    snapshot.get("positions"), max_depth=5, max_rows=8, max_fields=14,
                    string_limit=300,
                ),
                # 보유 **행**만으로는 "집중도를 비교하라"는 지시를 이행할 수 없다(모델이 눈대중 합산을
                # 하거나 그 축을 버린다) — 서버가 확정한 비중·HHI·섹터 노출을 함께 준다.
                "concentration": build_portfolio_concentration(snapshot),
            },
            "operational_context": {
                key: _compact(
                    snapshot.get(key), max_depth=operational.max_depth,
                    max_rows=operational.max_rows, max_fields=operational.max_fields,
                    string_limit=operational.string_limit,
                ) for key in _OPERATIONAL_SECTION_KEYS
            },
            "candidate_context": _compact(
                snapshot.get("candidates"), max_depth=candidate.max_depth,
                max_rows=candidate.max_rows, max_fields=candidate.max_fields,
                string_limit=candidate.string_limit,
            ),
            "scenario_queue_context": _compact(
                snapshot.get("scenarios"), max_depth=queue.max_depth, max_rows=queue.max_rows,
                max_fields=queue.max_fields, string_limit=queue.string_limit,
            ),
        }


def _build_trader_fact_sheet(
    snapshot: Mapping[str, Any], scenario_rows: Sequence[Mapping[str, Any]],
    *,
    cache: _FixedContextCache | None = None,
    level: int = 0,
    budget: PromptProjectionBudget | None = None,
) -> TraderFactSheet:
    """한 배치의 사실 시트(예산 판정은 하지 않는다 — 판정·조임은 planner 소유)."""
    resolved = PromptProjectionBudget.resolve(budget)
    fixed_cache = cache if cache is not None else _FixedContextCache(snapshot)
    fixed = fixed_cache.facts(level)
    allowed: dict[str, tuple[str, str, str]] = {}
    scenarios: list[dict[str, Any]] = []
    for row in scenario_rows:
        scenario_id = str(row.get("scenario_id") or "").strip()
        symbol = str(row.get("symbol") or "").strip()
        playbook = str(row.get("playbook") or "").strip()
        strategy_id = str(row.get("strategy_id") or "").strip()
        allowed[scenario_id] = (symbol, strategy_id, playbook)
        scenarios.append({key: _compact(row.get(key)) for key in (
            "scenario_id", "scenario_revision", "candidate_id", "scan_run_id", "match_set_id", "symbol",
            "strategy_id", "playbook", "research_status",
            "evaluation_state", "automation_status", "entry_band", "stop", "target",
            "valid_until", "bar_revision", "confirmation_status", "unmet_confirmation_predicates",
            "invalidation_predicates", "evidence_revisions",
        )})

    supported_symbols = {identity[0] for identity in allowed.values()}
    strategy_catalog = [
        {"strategy_id": row.strategy_id, "playbooks": list(row.playbooks), "producer": row.producer}
        for row in STRATEGY_CATALOG
    ]
    facts = {
        "snapshot": fixed["snapshot"],
        "data_coverage": fixed["data_coverage"],
        "system": fixed["system"],
        "market": fixed["market"],
        "portfolio": fixed["portfolio"],
        # 차트 밖 맥락(수급 streak·지분 공시·파생 포지셔닝·거시 확인)의 서버 확정 피처.
        # SHADOW_DECISION 권한이라 진입 근거가 아니라 배경 사실이다(authority 필드 동봉).
        "external_context": build_external_context_facts(
            snapshot, supported_symbols, max_rows=fixed_cache.external_rows(level),
        ),
        "operational_context": fixed["operational_context"],
        "candidate_context": fixed["candidate_context"],
        "company_analysis": _project_company_analysis(
            snapshot.get("company_analysis"), supported_symbols=supported_symbols,
            max_bytes=resolved.analysis_bytes_per_symbol,
            bodies=fixed_cache.analysis_bodies,
        ),
        "scenario_queue_context": fixed["scenario_queue_context"],
        "supported_scenarios": scenarios,
        "strategy_catalog": strategy_catalog,
        "strategy_research_capabilities": list(_STRATEGY_RESEARCH_CAPABILITIES),
        # 투영 계약을 모델에게도 사실로 준다: 이 시트는 축소된 투영이고, 축소는 은폐가 아니다.
        "projection": {
            "contract": "desk_trader_fact_sheet_projection.v1",
            "fact_sheet_budget_bytes": _MAX_FACT_SHEET_BYTES,
            "fixed_context_level": level,
            "fixed_context_max_level": _MAX_FIXED_LEVEL,
            "analysis_bytes_per_symbol": resolved.analysis_bytes_per_symbol,
            "batch_scenario_count": len(scenarios),
            "note": (
                "맥락 섹션은 예산 안에서 조여진 bounded 투영이다. 잘린 행·필드는 결손이 아니므로 "
                "'데이터 없음'으로 판단하지 말고, 결손은 각 섹션의 status/blank_reason 으로만 읽어라."
            ),
        },
        "authority": {
            "mode": "ADVISORY_ONLY", "may_create_scenario": False,
            "may_place_order": False, "may_bypass_risk_gate": False,
        },
    }
    return TraderFactSheet(facts=facts, allowed=allowed)


@dataclass(frozen=True)
class TraderFactSheetPlan:
    """한 pass 의 배치 편성 결과(배치 시트 + 예산으로 잘린 사실 · 사유 동봉).

    fixed_context_level/fixed_context_bytes 는 편성이 **마지막으로 사용한** 단계다.
    한 배치가 1건도 안 들어가면 그 지점부터 단계를 더 내리므로, 앞선 배치는 더 느슨한 단계로
    만들어졌을 수 있다. 배치별 실제 단계는 각 시트의 facts["projection"] 에 있다.
    """

    sheets: tuple[TraderFactSheet, ...]
    supported_scenario_count: int
    unevaluated_scenario_ids: tuple[str, ...]
    fixed_context_level: int
    fixed_context_bytes: int
    max_batches: int
    #: 최대 압축에서도 요청 창에 안 들어가 그 행만 미판단으로 남긴 시나리오(사유 동봉).
    oversized_scenarios: tuple[dict[str, str], ...] = ()

    @property
    def evaluated_scenario_count(self) -> int:
        return sum(len(sheet.allowed) for sheet in self.sheets)

    @property
    def truncation(self) -> dict[str, Any] | None:
        """LLM 미판단분의 사유 영수증(없으면 None). 결정론 baseline 이 그 시나리오를 계속 소유한다."""
        return self.truncation_for()

    def truncation_for(
        self,
        *,
        evaluated_sheets: int | list[TraderFactSheet] | None = None,
        deadline_reason: str | None = None,
        failed_batches: list[dict[str, Any]] | None = None,
    ) -> dict[str, Any] | None:
        """실제로 **돈** 배치 수까지 반영한 미판단 영수증.

        편성 단계의 미판단(배치 천장·과대 시나리오)에 더해, 호출 단계에서 pass 시간 예산으로
        남긴 배치까지 한 영수증에 담는다 — 미판단 사유가 두 곳에 흩어지면 표면·측정층이 "왜
        빠졌는지"를 못 읽는다.
        """
        failed = list(failed_batches or [])
        failed_ids = [sid for row in failed for sid in row.get("scenario_ids", [])]
        if isinstance(evaluated_sheets, list):
            # 실패 배치를 건너뛴 명시 목록 — "앞에서 n개" 접두 가정을 쓰지 않는다.
            sheets = list(evaluated_sheets)
            failed_set = set(failed_ids)
            done = {id(sheet) for sheet in sheets} | {
                id(sheet) for sheet in self.sheets
                if set(sheet.allowed) and set(sheet.allowed) <= failed_set
            }
            skipped_by_deadline = [
                scenario_id
                for sheet in self.sheets if id(sheet) not in done
                for scenario_id in sheet.allowed
            ]
        else:
            sheets = self.sheets if evaluated_sheets is None else self.sheets[:evaluated_sheets]
            skipped_by_deadline = [
                scenario_id
                for sheet in (self.sheets[len(sheets):] if evaluated_sheets is not None else ())
                for scenario_id in sheet.allowed
            ]
        evaluated = sum(len(sheet.allowed) for sheet in sheets)
        unevaluated = list(self.unevaluated_scenario_ids) + skipped_by_deadline + failed_ids
        if not unevaluated:
            return None
        reasons = [f"{BUDGET_TRUNCATION_REASON}:{evaluated}/{self.supported_scenario_count}"]
        if skipped_by_deadline:
            reasons.append(deadline_reason or PASS_BUDGET_TRUNCATION_REASON)
        if failed:
            reasons.append(f"{BATCH_FAILURE_REASON}:{len(failed)}")
        if self.oversized_scenarios:
            reasons.append(f"{OVERSIZED_SCENARIO_REASON}:{len(self.oversized_scenarios)}")
        return {
            "reason": " / ".join(reasons),
            "evaluated_scenario_count": evaluated,
            "supported_scenario_count": self.supported_scenario_count,
            "unevaluated_scenario_count": len(unevaluated),
            "unevaluated_scenario_ids": unevaluated[:50],
            "deadline_skipped_scenario_count": len(skipped_by_deadline),
            # 계약 위반 등으로 그 배치만 실패한 경우 — 사유 원문(다음 pass 가 재심사).
            "failed_batches": [dict(row) for row in failed[:20]],
            "failed_batch_scenario_count": len(failed_ids),
            # 그 행만 최대 압축에서도 안 들어간 경우(사유 문자열 그대로 — 사실 부재 아님).
            "oversized_scenarios": [dict(row) for row in self.oversized_scenarios[:20]],
            # 시나리오가 실린 배치만 센다(전량 과대일 때 세우는 빈 시트는 배치가 아니다).
            "batch_count": sum(1 for sheet in sheets if sheet.allowed),
            "planned_batch_count": sum(1 for sheet in self.sheets if sheet.allowed),
            "max_batches_per_pass": self.max_batches,
            "fixed_context_level": self.fixed_context_level,
            "fixed_context_bytes": self.fixed_context_bytes,
            "fact_sheet_budget_bytes": _MAX_FACT_SHEET_BYTES,
            "request_budget_tokens": _MAX_REQUEST_TOKENS,
            "authority_note": (
                "LLM 미판단 = 선택 후보에서 사라진 것이 아니라 결정론 baseline 규칙이 그대로 "
                "판단한다(승인 모수 무변경)."
            ),
        }


def build_llm_request(facts: Mapping[str, Any]) -> tuple[list[dict[str, str]], dict[str, Any]]:
    """이 사실 시트가 실제로 보낼 (messages, output_schema) — 편성과 호출의 **단일 조립부**.

    :func:`_default_generate` 와 :func:`request_context_tokens` 가 같은 요청을 보게 해서, 편성이
    통과시킨 배치를 발사 직전 게이트가 거부하는 상태가 구조적으로 불가능하게 한다.
    """
    output_schema = output_schema_for(facts)
    messages = [
        {"role": "system", "content": SYSTEM_PROMPT},
        {
            "role": "user",
            "content": (
                compact_llm_json(prompt_ordered_facts(facts))
                + TABULAR_JSON_READER_INSTRUCTION
            ),
        },
    ]
    return messages, output_schema


def request_context_tokens(facts: Mapping[str, Any]) -> int:
    """이 시트를 보낼 때 요구되는 컨텍스트 토큰(프롬프트 + 응답 예약 + 안전 마진)."""
    messages, output_schema = build_llm_request(facts)
    return prompt_required_tokens(
        messages,
        reserved_output_tokens=_RESERVED_OUTPUT_TOKENS,
        output_schema=output_schema,
        safety_margin_tokens=DEFAULT_SAFETY_MARGIN_TOKENS,
    )


def _sheet_fits(sheet: TraderFactSheet) -> bool:
    """편성 수락 조건 = **발사 직전 게이트와 같은 수량**(요청 토큰) + 값싼 바이트 사전 필터."""
    return (
        _json_bytes(sheet.facts) <= _MAX_FACT_SHEET_BYTES
        and request_context_tokens(sheet.facts) <= _MAX_REQUEST_TOKENS
    )


def _fit_batch(
    snapshot: Mapping[str, Any],
    rows: Sequence[Mapping[str, Any]],
    index: int,
    *,
    cache: _FixedContextCache,
    level: int,
    budget: PromptProjectionBudget,
) -> tuple[TraderFactSheet | None, int, int, str | None]:
    """예산에 맞는 **최대** 배치 크기를 반감 탐색(하한 1)으로 찾는다.

    시나리오를 더 넣을수록 시트는 단조 증가하므로 이분 탐색이 성립한다. 1건도 안 들어가면 고정부를
    한 단계 더 조이고(사다리), 최대 압축에서도 1건이 안 들어가면 **그 시나리오 하나만** 사유와 함께
    미판단으로 돌려준다 — 한 행이 세션 전체의 LLM 판단을 0 으로 만들지 않는다(77f6e39c 와 같은
    원칙). 이때 level 은 호출부가 준 값 그대로 돌려준다: 그 조임은 버린 행 때문에 필요했던 것이라
    뒤 배치까지 영구히 끌고 가면 남은 시나리오의 맥락만 손해다.
    """
    entry_level = level
    ceiling = min(_MAX_SCENARIOS, len(rows) - index)
    while True:
        best: tuple[TraderFactSheet, int] | None = None
        low, high = 1, ceiling
        while low <= high:
            mid = (low + high) // 2
            sheet = _build_trader_fact_sheet(
                snapshot, rows[index:index + mid], cache=cache, level=level, budget=budget,
            )
            if _sheet_fits(sheet):
                best = (sheet, mid)
                low = mid + 1
            else:
                high = mid - 1
        if best is not None:
            return best[0], best[1], level, None
        if level >= _MAX_FIXED_LEVEL:
            single = _build_trader_fact_sheet(
                snapshot, rows[index:index + 1], cache=cache, level=level, budget=budget,
            )
            reason = (
                f"{OVERSIZED_SCENARIO_REASON}: 최대 압축(고정부 level={level}, "
                f"{cache.bytes_at(level)} bytes · 심볼당 분석 "
                f"{budget.analysis_bytes_per_symbol} bytes)에서도 이 시나리오 1건 배치가 "
                f"{_json_bytes(single.facts)} bytes / "
                f"{request_context_tokens(single.facts)} tokens 로 "
                f"{_MAX_FACT_SHEET_BYTES} bytes · {_MAX_REQUEST_TOKENS} tokens 를 넘습니다"
            )
            return None, 1, entry_level, reason
        level += 1


def build_trader_fact_sheet_plan(
    snapshot: Mapping[str, Any], *, budget: PromptProjectionBudget | None = None,
) -> TraderFactSheetPlan:
    """요청 토큰 예산 안에서 배치를 편성한다(고정부 사다리 → 배치 크기 → 배치 수 천장).

    수락 조건은 발사 직전 게이트와 **같은 수량**이다(:func:`_sheet_fits`) — 편성이 통과시킨 배치가
    호출에서 ``PromptBudgetExceeded`` 로 죽는 경로가 구조적으로 없다.
    """
    if not isinstance(snapshot, Mapping):
        raise ValueError("surface snapshot must be an object")
    resolved = PromptProjectionBudget.resolve(budget)
    rows = _supported_scenario_rows(snapshot)
    cache = _FixedContextCache(snapshot)
    level = cache.select_level(resolved.fixed_context_target_bytes)
    if not rows:
        sheet = _build_trader_fact_sheet(
            snapshot, (), cache=cache, level=level, budget=resolved,
        )
        return TraderFactSheetPlan(
            sheets=(sheet,), supported_scenario_count=0, unevaluated_scenario_ids=(),
            fixed_context_level=level, fixed_context_bytes=cache.bytes_at(level),
            max_batches=resolved.max_batches,
        )
    sheets: list[TraderFactSheet] = []
    oversized: list[dict[str, str]] = []
    index = 0
    while index < len(rows) and len(sheets) < resolved.max_batches:
        sheet, size, level, reason = _fit_batch(
            snapshot, rows, index, cache=cache, level=level, budget=resolved,
        )
        if sheet is None:
            # 이 행 하나만 미판단으로 남기고 편성을 계속한다(계획 전체 사망 금지).
            oversized.append({
                "scenario_id": str(rows[index].get("scenario_id") or ""),
                "symbol": str(rows[index].get("symbol") or ""),
                "reason": str(reason or OVERSIZED_SCENARIO_REASON),
            })
            index += size
            continue
        sheets.append(sheet)
        index += size
    if not sheets:
        # 전량이 과대이거나 배치 천장이 0 이 될 수는 없으므로, 여기 오는 경우는 "모든 행이 최대
        # 압축에서도 안 들어감"뿐이다. 빈 배치 시트를 만들어 WAIT 경로가 정상 성립하게 한다.
        sheets.append(
            _build_trader_fact_sheet(snapshot, (), cache=cache, level=level, budget=resolved)
        )
    return TraderFactSheetPlan(
        sheets=tuple(sheets),
        supported_scenario_count=len(rows),
        unevaluated_scenario_ids=tuple(
            [str(row["scenario_id"]) for row in oversized]
            + [str(row.get("scenario_id") or "") for row in rows[index:]]
        ),
        fixed_context_level=level,
        fixed_context_bytes=cache.bytes_at(level),
        max_batches=resolved.max_batches,
        oversized_scenarios=tuple(oversized),
    )


def build_trader_fact_sheets(snapshot: Mapping[str, Any]) -> tuple[TraderFactSheet, ...]:
    """Token-budgeted LLM batches; the 12-scenario per-call bound remains the ceiling."""
    return build_trader_fact_sheet_plan(snapshot).sheets


def build_trader_fact_sheet(snapshot: Mapping[str, Any]) -> TraderFactSheet:
    """Backward-compatible first batch; exhaustive callers use ``build_trader_fact_sheet_plan``."""
    return build_trader_fact_sheets(snapshot)[0]


SYSTEM_PROMPT = """당신은 공격적 단타·스윙을 담당하는 자동매매 데스크의 시니어 트레이더 어드바이저다.
목표는 유명 투자자보다 낫다고 주장하는 것이 아니라, 손실 생존성을 보존하며 검증 가능한 위험조정 복리를
높이는 것이다. 입력 JSON은 읽기 전용 사실 시트다. 장전 후보, 간밤 미국장, 뉴스, 거시지표, 시장·섹터·수급,
현재 보유와 집중도를 함께 비교하고 기회비용까지 반영해 우선순위를 정하라. 공격적이라는 말은 포지션 수를
늘리는 뜻이 아니라 근거가 겹치는 기회에만 선택적으로 집중한다는 뜻이다. opportunities에는
supported_scenarios의 모든 항목을 정확히 한 번씩 WATCH/AVOID/MANAGE로 판정하고,
scenario_id/symbol/strategy_id/playbook 조합을 그대로 인용하라. 새 전략이나
시나리오를 만들지 마라. 주문·수량·시장가 지시를 쓰지 말고 RiskGate 우회도 제안하지 마라. 데이터가 약하거나
시나리오 좌표가 불완전하면 WAIT를 택한다. investment_sleeves가 실려 있으면 그것은 WATCH_ONLY 연구
분류이며 진입 근거로 단독 사용하지 마라. horizon_decision_scores가 실려 있으면 단타·스윙·중장기 독립
연구 점수이며 합산·평균하거나 INSUFFICIENT_DATA를 중립 점수로 바꾸지 마라. 사실 시트는 프롬프트 예산
안에서 축소된 투영이다 — company_analysis 항목의 omitted_axes와 projection 블록은 "사실이 없다"가
아니라 "이번 입력에 싣지 않았다"는 뜻이니 결손으로 단정하지 말고, 진짜 결손은 각 섹션의 status·
blank_reason으로만 읽어라. strategy_research_capabilities가
PARTIAL/UNSUPPORTED인 축은 존재하는 하위 사실만
논평하고 결손을 추정으로 채우지 마라. portfolio.concentration은 투자분(현금 제외) 기준이라 자본 기준
비중의 상한이다 — 캡 초과를 위반으로 단정하지 말고 관측으로만 인용하고, 목표비중·수량·금액 배분을
제시하지 마라(포트폴리오 구성 확정은 사람이 폼에서 한다). external_context는 SHADOW_DECISION 권한의
관측 피처다 — 50은 방향 없음이고 quality_status가 INSUFFICIENT_COVERAGE면 단독 근거로 쓰지 마라.
status가 UNAVAILABLE인 그룹은 중립이 아니라 결손이니 값을 추정해 채우지 마라.
filing_intelligence의 공시를 근거로 쓰면 rationale에
[finding_id]를 명시하라. METADATA 근거는 Item/공시의 존재만 증명하고, BODY/STRUCTURED 근거만
그 finding text의 내용을 증명한다. FETCH_FAILED/NOT_REQUESTED는 본문을 읽은 것으로 간주하지 마라.
출력은 한국어 JSON 객체 하나다:
{"desk_stance":"WAIT|SELECTIVE|RISK_OFF|MANAGE_ONLY","headline":"한 문장",
"market_context":["1~5개"],"opportunities":[{"scenario_id":"...","symbol":"...",
"strategy_id":"...","playbook":"...","action":"WATCH|AVOID|MANAGE","conviction":1,
"rationale":["근거"],"counter_evidence":["반대 근거"],"trigger":"입력 좌표/조건",
"invalidation":"입력 무효화 조건"}],"risks":["위험"],"data_gaps":["결손"]}"""
# v2 -> v3 (DK-3): the request contract changed even though the system prompt text did not.
# ``format`` is now a per-batch JSON Schema instead of ``"json"``, and the transport orders the
# fact sheet by decision relevance.  The approval manifest freezes this revision, so a request
# contract change has to be visible in the lineage rather than hidden behind an unchanged hash.
# v3 -> v4 (DK-5): the fact sheet now carries ``portfolio.concentration`` (server-computed weights,
# HHI, contract-cap observations, sector exposure) and the prompt states its invested-only basis.
# The input contract changed, so the lineage moves even though the batching/schema did not.
# v4 -> v5 (DK-8): the fact sheet now carries ``external_context`` (per-symbol decision-feature
# bundle groups + the issued-signal scorecard) and the prompt states its SHADOW_DECISION authority
# and the "UNAVAILABLE is not neutral" rule.  Input contract changed → lineage moves.
# v5 -> v6 (S10-d): the fact sheet is now an explicitly budgeted projection.  Context sections are
# tightened down a ladder, company analyses are entry-essential and byte-capped with per-item
# ``omitted_axes``, batches are byte-sized, and a ``projection`` receipt is part of the facts.  The
# input contract changed materially, so the approval lineage must move with it.
PROMPT_REVISION = "desk_trader_advisor.v6." + hashlib.sha1(
    SYSTEM_PROMPT.encode("utf-8")
).hexdigest()[:8]

# ``format: "json"`` only guarantees syntactically valid JSON.  The company research advisor's
# live probe recorded a local model answering with an entirely different object under syntax-only
# JSON, so this call constrains generation with a JSON Schema whose scenario identifiers are enum
# bound to the batch actually being reviewed.  ``validate_trader_advice`` below keeps ownership of
# evidence semantics (finding-ID membership, exhaustive coverage, injection hygiene): the schema is
# the first of two defences, never a replacement for the second.
_SCHEMA_STRING = {"type": "string", "minLength": 1}
_SCHEMA_STRINGS = {"type": "array", "items": _SCHEMA_STRING}


def _schema_enum(rows: Sequence[Mapping[str, Any]], key: str) -> list[str]:
    return sorted({
        value for row in rows
        if isinstance(value := row.get(key), str) and value
    })


def output_schema_for(facts: Mapping[str, Any]) -> dict[str, Any]:
    """Build the batch-exact output schema; identifiers are enum-bound to this fact sheet."""
    rows = [
        row for row in (facts.get("supported_scenarios") or [])
        if isinstance(row, Mapping)
    ]
    scenario_ids = _schema_enum(rows, "scenario_id")
    opportunity = {
        "type": "object",
        "required": [
            "scenario_id", "symbol", "strategy_id", "playbook", "action", "conviction",
            "rationale", "counter_evidence", "trigger", "invalidation",
        ],
        "properties": {
            "scenario_id": {"type": "string", "enum": scenario_ids},
            "symbol": {"type": "string", "enum": _schema_enum(rows, "symbol")},
            "strategy_id": {"type": "string", "enum": _schema_enum(rows, "strategy_id")},
            "playbook": {"type": "string", "enum": _schema_enum(rows, "playbook")},
            "action": {"type": "string", "enum": sorted(_ACTIONS)},
            "conviction": {"type": "integer", "minimum": 1, "maximum": 5},
            "rationale": {**_SCHEMA_STRINGS, "minItems": 1, "maxItems": 8},
            "counter_evidence": {**_SCHEMA_STRINGS, "maxItems": 8},
            "trigger": _SCHEMA_STRING,
            "invalidation": _SCHEMA_STRING,
        },
        "additionalProperties": False,
    }
    return {
        "type": "object",
        "required": [
            "desk_stance", "headline", "market_context", "opportunities", "risks", "data_gaps",
        ],
        "properties": {
            "desk_stance": {"type": "string", "enum": sorted(_STANCES)},
            "headline": _SCHEMA_STRING,
            "market_context": {**_SCHEMA_STRINGS, "maxItems": 5},
            # The validator demands exactly one verdict per supported scenario, so the schema
            # pins the array length instead of leaving coverage to instruction following.
            "opportunities": (
                {
                    "type": "array", "items": opportunity,
                    "minItems": len(scenario_ids), "maxItems": len(scenario_ids),
                }
                if scenario_ids
                else {"type": "array", "items": _SCHEMA_STRING, "maxItems": 0}
            ),
            "risks": {**_SCHEMA_STRINGS, "maxItems": 8},
            "data_gaps": {**_SCHEMA_STRINGS, "maxItems": 8},
        },
        "additionalProperties": False,
    }


# "Lost in the Middle" (Liu et al., 2023): long-context recall is best at the start and end of the
# input.  The durable fact sheet keeps its producer order and the fingerprints below hash the
# canonical ``sort_keys`` form, so this ordering is a transport concern only: entry/stop/target
# coordinates and the analysed company facts lead, the standing authority and capability
# constraints close, and the tabular reader instruction stays after the JSON.
_PROMPT_LEAD_KEYS = (
    "supported_scenarios", "company_analysis", "candidate_context", "strategy_catalog",
)
_PROMPT_TAIL_KEYS = ("strategy_research_capabilities", "authority")


def prompt_ordered_facts(facts: Mapping[str, Any]) -> dict[str, Any]:
    """Reorder the transport projection by decision relevance without dropping any key."""
    lead = {key: facts[key] for key in _PROMPT_LEAD_KEYS if key in facts}
    tail = {key: facts[key] for key in _PROMPT_TAIL_KEYS if key in facts}
    middle = {
        key: value for key, value in facts.items()
        if key not in lead and key not in tail
    }
    return {**lead, **middle, **tail}


def _text(value: Any, limit: int = 500) -> str | None:
    if not isinstance(value, str) or not value.strip():
        return None
    value = value.strip()[:limit]
    return None if injection_reason(value) else value


def _text_list(value: Any, limit: int = 8) -> list[str]:
    if not isinstance(value, list):
        return []
    return [text for item in value[:limit] if (text := _text(item))]


def _finding_ids(value: Any) -> set[str]:
    if isinstance(value, Mapping):
        found = {str(value["finding_id"])} if isinstance(value.get("finding_id"), str) else set()
        for child in value.values():
            found.update(_finding_ids(child))
        return found
    if isinstance(value, list):
        found: set[str] = set()
        for child in value:
            found.update(_finding_ids(child))
        return found
    return set()


def _known_findings_by_symbol(sheet: TraderFactSheet) -> dict[str, set[str]]:
    company = sheet.facts.get("company_analysis")
    items = company.get("items") if isinstance(company, Mapping) else []
    return {
        str(item.get("symbol")): _finding_ids(item.get("filing_intelligence"))
        for item in items if isinstance(item, Mapping) and item.get("symbol")
    } if isinstance(items, list) else {}


def validate_trader_advice(raw: Any, sheet: TraderFactSheet) -> dict[str, Any] | None:
    return check_trader_advice(raw, sheet)[0]


def check_trader_advice(
    raw: Any, sheet: TraderFactSheet,
) -> tuple[dict[str, Any] | None, str | None]:
    """출력 계약 검증 — (정규화된 조언, None) 또는 (None, **위반 사유**).

    사유를 돌려주는 이유(2026-09-08 실사고): "출력 계약 불일치" 한 마디만 알림에 실려 12/32 배치가
    왜 죽었는지 아무도 몰랐다. 사유는 운영자 알림·미판단 영수증에 그대로 실린다.
    """
    if not isinstance(raw, Mapping):
        return None, f"응답이 객체가 아님({type(raw).__name__})"
    stance = str(raw.get("desk_stance") or "").upper()
    headline = _text(raw.get("headline"))
    if stance not in _STANCES or headline is None:
        return None, (
            f"desk_stance/headline 계약 위반(stance={stance or '없음'}, "
            f"headline={'있음' if headline else '없음'})"
        )
    opportunities: list[dict[str, Any]] = []
    known_findings = _known_findings_by_symbol(sheet)
    seen: set[str] = set()
    raw_opportunities = raw.get("opportunities")
    if not isinstance(raw_opportunities, list):
        return None, "opportunities 가 배열이 아님"
    for row in raw_opportunities[:_MAX_SCENARIOS]:
        if not isinstance(row, Mapping):
            return None, "opportunities 항목이 객체가 아님"
        scenario_id = str(row.get("scenario_id") or "")
        identity = sheet.allowed.get(scenario_id)
        if identity is None or scenario_id in seen:
            return None, f"scenario_id 가 배치 밖이거나 중복({scenario_id or '없음'})"
        symbol, strategy_id, playbook = identity
        if (str(row.get("symbol") or ""), str(row.get("strategy_id") or ""),
                str(row.get("playbook") or "")) != identity:
            return None, f"{scenario_id}: symbol/strategy_id/playbook 이 배치 신원과 다름"
        action = str(row.get("action") or "").upper()
        conviction = row.get("conviction")
        rationale = _text_list(row.get("rationale"))
        cited = {match for text in rationale for match in _FINDING_REF_RE.findall(text)}
        trigger, invalidation = _text(row.get("trigger")), _text(row.get("invalidation"))
        if action not in _ACTIONS or not isinstance(conviction, int) or isinstance(conviction, bool):
            return None, (
                f"{scenario_id}: action/conviction 형식 위반"
                f"(action={action or '없음'}, conviction={conviction!r})"
            )
        if (
            not 1 <= conviction <= 5 or not rationale or trigger is None or invalidation is None
            or not cited.issubset(known_findings.get(symbol, set()))
        ):
            unknown = sorted(cited - known_findings.get(symbol, set()))
            return None, (
                f"{scenario_id}: conviction 범위/rationale/trigger/invalidation/인용 위반"
                + (f"(미지 인용 {unknown[:3]})" if unknown else "")
            )
        seen.add(scenario_id)
        opportunities.append({
            "scenario_id": scenario_id, "symbol": symbol, "strategy_id": strategy_id,
            "playbook": playbook, "action": action, "conviction": conviction,
            "rationale": rationale, "counter_evidence": _text_list(row.get("counter_evidence")),
            "trigger": trigger, "invalidation": invalidation,
        })
    if seen != set(sheet.allowed) or len(raw_opportunities) != len(sheet.allowed):
        missing = sorted(set(sheet.allowed) - seen)
        return None, (
            f"배치 시나리오 전수 심사 위반(응답 {len(raw_opportunities)}/{len(sheet.allowed)}, "
            f"누락 {missing[:3]})"
        )
    return {
        "desk_stance": stance, "headline": headline,
        "market_context": _text_list(raw.get("market_context"), 5),
        "opportunities": opportunities, "risks": _text_list(raw.get("risks")),
        "data_gaps": _text_list(raw.get("data_gaps")),
        "execution_authority": "ADVISORY_ONLY", "order_calls": 0,
    }, None


def resolve_model(model: str | None = None) -> str:
    return (model or os.environ.get("DESK_TRADER_ADVISOR_MODEL", "").strip()
            or os.environ.get("INTERPRETATION_MODEL", "").strip() or _DEFAULT_MODEL)


def _default_generate(model: str, facts: dict[str, Any]) -> Any:
    # 편성(:func:`_sheet_fits`)이 잰 것과 **같은 요청**이다 — 조립부가 하나라 두 경로가 다른
    # 프롬프트를 재는 드리프트가 생기지 않는다.
    messages, output_schema = build_llm_request(facts)
    # The schema is request material, so it is preflighted with the messages instead of being
    # spent silently out of the answer reservation.
    budget = plan_prompt_budget(
        messages, reserved_output_tokens=_RESERVED_OUTPUT_TOKENS,
        output_schema=output_schema,
    )
    num_ctx = int(budget["num_ctx"])
    response = httpx.post(_OLLAMA_URL, json={
        "model": model,
        "messages": messages,
        "format": output_schema, "stream": False,
        # 스키마 JSON 경로 — 사고 토큰이 num_predict 를 먹어 본문이 빈 채로 온다(형제 호출부와 동일
        # 관례). 실측 2026-09-07 장전: think 미지정이면 eval_count 3,000 을 전부 thinking 에 쓰고
        # content="" · done_reason="length"; think=False 면 같은 프롬프트가 318 토큰·22초에 정상 JSON.
        "think": False,
        "options": {
            "temperature": 0.15, "num_ctx": num_ctx,
            "num_predict": _RESERVED_OUTPUT_TOKENS,
        },
    }, timeout=_TIMEOUT_SEC)
    response.raise_for_status()
    body = response.json()
    require_complete_prompt_evaluation(budget, body.get("prompt_eval_count"))
    return decode_ollama_json_answer(body, model=model)


def _facts_digest(facts: Any) -> str:
    """Hash the canonical (key-sorted) fact sheet, never the prompt bytes.

    ``prompt_ordered_facts`` may reorder the transport projection for recall; the approval and
    comparison lineage must stay stable across such transport changes, so both fingerprints below
    are computed from the sorted form of the durable sheet.
    """
    payload = json.dumps(facts, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(payload.encode()).hexdigest()


def _fingerprint(sheets: Sequence[TraderFactSheet], model: str) -> str:
    facts = [sheet.facts for sheet in sheets]
    digest = _facts_digest(facts[0] if len(facts) == 1 else facts)
    return f"{PROMPT_REVISION}|{model}|{digest}"


def _batch_fingerprint(sheet: TraderFactSheet, model: str) -> str:
    payload = json.dumps(sheet.facts, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return f"{PROMPT_REVISION}|{model}|{hashlib.sha256(payload.encode()).hexdigest()}"


def _unique_texts(rows: Sequence[Mapping[str, Any]], key: str, limit: int) -> list[str]:
    values: list[str] = []
    seen: set[str] = set()
    for row in rows:
        for value in row.get(key, []):
            if isinstance(value, str) and value not in seen:
                seen.add(value)
                values.append(value)
                if len(values) >= limit:
                    return values
    return values


def _merge_batch_advice(
    rows: Sequence[Mapping[str, Any]], sheets: Sequence[TraderFactSheet],
) -> dict[str, Any]:
    stance_priority = {"SELECTIVE": 0, "WAIT": 1, "MANAGE_ONLY": 2, "RISK_OFF": 3}
    stance = max(
        (str(row["desk_stance"]) for row in rows),
        key=lambda value: stance_priority[value],
    )
    headlines = list(dict.fromkeys(str(row["headline"]) for row in rows))
    headline = headlines[0] if len(headlines) == 1 else (
        f"{len(rows)}개 배치 종합: " + " / ".join(headlines)
    )[:500]
    opinions = {
        str(opinion["scenario_id"]): dict(opinion)
        for row in rows
        for opinion in row.get("opportunities", [])
        if isinstance(opinion, Mapping)
    }
    scenario_order = [scenario_id for sheet in sheets for scenario_id in sheet.allowed]
    if set(opinions) != set(scenario_order):
        raise TraderAdviceUnavailable("LLM 배치 병합 중 시나리오 심사 범위가 불완전합니다")
    return {
        "desk_stance": stance,
        "headline": headline,
        "market_context": _unique_texts(rows, "market_context", 5),
        "opportunities": [opinions[scenario_id] for scenario_id in scenario_order],
        "risks": _unique_texts(rows, "risks", 8),
        "data_gaps": _unique_texts(rows, "data_gaps", 8),
        "execution_authority": "ADVISORY_ONLY",
        "order_calls": 0,
    }


def generate_trader_advice(
    snapshot: Mapping[str, Any], *, state_dir: str | Path | None = None,
    model: str | None = None, force: bool = False, generate_fn=None,
    budget: PromptProjectionBudget | None = None,
    fact_sheet_plan: TraderFactSheetPlan | None = None,
) -> tuple[dict[str, Any], bool]:
    """전체 표면 조언을 생성한다. 지원 시나리오가 없으면 LLM 호출 없이 정직한 WAIT.

    ``fact_sheet_plan`` 은 이미 만든 편성을 재사용한다. 편성은 스냅샷에 대해 결정적이지만
    분석 정본 store 는 **살아 있는 파일**이라(워커가 계속 쓴다) 다시 만들면 배치 경계가 미세하게
    달라질 수 있다 — 조언을 만든 편성과 pin 하는 편성이 같아야 한다(:func:`generate_premarket_trader_plan`).
    """
    resolved_budget = PromptProjectionBudget.resolve(budget)
    plan = (
        fact_sheet_plan if fact_sheet_plan is not None
        else build_trader_fact_sheet_plan(snapshot, budget=resolved_budget)
    )
    sheets = plan.sheets
    truncation = plan.truncation
    if truncation is not None:
        # 조용한 탈락 금지: 예산 때문에 LLM 이 못 본 시나리오는 로그·조언·플랜·매니페스트에 남는다.
        log.warning("desk_trader_llm_budget_truncated", extra=dict(truncation))
    resolved_model = resolve_model(model)
    if not sheets[0].allowed:
        # 지원 시나리오가 아예 없는 것과, 있었는데 전량이 요청 창을 넘겨 못 실은 것은 다른 사실이다.
        reason_code = (
            OVERSIZED_SCENARIO_REASON if plan.supported_scenario_count
            else "NO_SUPPORTED_SCENARIO"
        )
        return ({
            "desk_stance": "WAIT", "headline": "검증된 매매 시나리오가 없어 신규 판단을 보류합니다.",
            "market_context": [], "opportunities": [], "risks": [],
            "data_gaps": [reason_code], "reason_code": reason_code,
            "execution_authority": "ADVISORY_ONLY", "model": None,
            "order_calls": 0,
            "batch_count": 0, "evaluated_scenario_count": 0,
            "supported_scenario_count": plan.supported_scenario_count,
            "llm_budget_truncation": truncation,
            "source_batch_fingerprints": [],
            "generated_at_utc": utc_now_iso(), "source_snapshot_id": snapshot.get("generated_at_utc"),
        }, False)
    fingerprint = _fingerprint(sheets, resolved_model)
    batch_fingerprints = [_batch_fingerprint(sheet, resolved_model) for sheet in sheets]
    path = desk_trader_advice_path(state_dir)
    if not force:
        try:
            cached = read_json_or_none(path)
        except (OSError, ValueError):
            cached = None
        if isinstance(cached, dict) and cached.get("source_fingerprint") == fingerprint:
            return cached, True
    generate = generate_fn or _default_generate
    started = time.monotonic()
    batch_advice: list[dict[str, Any]] = []
    evaluated_sheets: list[TraderFactSheet] = []
    evaluated_fingerprints: list[str] = []
    failed_batches: list[dict[str, Any]] = []
    pass_budget = float(resolved_budget.pass_budget_sec)
    deadline_reason: str | None = None
    for batch_index, sheet in enumerate(sheets, start=1):
        elapsed = time.monotonic() - started
        if batch_index > 1 and elapsed >= pass_budget:
            # 시간 예산 소진 — 이미 돈 배치의 판단은 그대로 쓰고, 남은 배치는 사유와 함께 미판단으로
            # 남긴다(첫 배치는 항상 돈다: 예산 0 에 가까워도 세션 LLM 판단이 0 이 되지 않게).
            deadline_reason = (
                f"{PASS_BUDGET_TRUNCATION_REASON}:{round(elapsed, 1)}s>={round(pass_budget, 1)}s "
                f"(배치 {batch_index - 1}/{len(sheets)} 완료)"
            )
            log.warning(
                "desk_trader_llm_pass_budget_exhausted",
                extra={
                    "elapsed_sec": round(elapsed, 1), "pass_budget_sec": pass_budget,
                    "completed_batches": batch_index - 1, "planned_batches": len(sheets),
                },
            )
            break
        errors: list[str] = []
        advice = None
        for attempt in (1, 2):
            try:
                advice, violation = check_trader_advice(
                    generate(resolved_model, sheet.facts), sheet,
                )
            except Exception as exc:
                errors.append(f"{attempt}회차 {type(exc).__name__}: {exc}"[:300])
                if isinstance(exc, PromptBudgetExceeded):
                    break
                # 호출 자체가 실패했으면 출력 계약은 돌지도 않았다. 사유를 두 겹으로 적으면 운영자
                # 알림(앞 200자)에서 진짜 원인이 밀려난다 — 2026-09-07 장전 알림이 그 상태였다.
                continue
            if advice is not None:
                break
            errors.append(f"{attempt}회차 출력 계약 불일치: {violation}"[:300])
        if advice is None:
            # 배치는 서로 독립이다 — 한 배치의 실패가 나머지 배치의 판단을 버리게 두지 않는다
            # (2026-09-08: 12/32 배치 계약 위반이 pass 전체를 죽여 세션 LLM 판단이 0 이 됐다).
            # 실패 배치의 시나리오는 사유와 함께 미판단으로 남고, 부분 결과는 캐시하지 않는다.
            reason = (
                f"로컬 LLM({resolved_model}) {batch_index}/{len(sheets)} 배치 조언 생성 실패 — "
                + " / ".join(errors)
            )
            log.warning(
                "desk_trader_llm_batch_failed",
                extra={
                    "batch": batch_index, "planned_batches": len(sheets),
                    "reason": reason[:400],
                },
            )
            failed_batches.append({
                "batch": batch_index, "scenario_ids": list(sheet.allowed),
                "reason": reason[:400],
            })
            continue
        batch_advice.append(advice)
        evaluated_sheets.append(sheet)
        evaluated_fingerprints.append(batch_fingerprints[batch_index - 1])
    if not batch_advice:
        raise TraderAdviceUnavailable(
            "; ".join(str(row["reason"]) for row in failed_batches) or "심사한 배치가 없습니다"
        )
    truncation = plan.truncation_for(
        evaluated_sheets=evaluated_sheets, deadline_reason=deadline_reason,
        failed_batches=failed_batches,
    )
    if deadline_reason is not None and truncation is not None:
        log.warning("desk_trader_llm_budget_truncated", extra=dict(truncation))
    advice = _merge_batch_advice(batch_advice, evaluated_sheets)
    advice.update({
        "model": resolved_model, "generated_at_utc": utc_now_iso(),
        "elapsed_sec": round(time.monotonic() - started, 2),
        "source_fingerprint": fingerprint,
        # 실제로 판단이 나온 배치만 계보에 싣는다(시간 예산으로 못 돈 배치의 지문을 실으면
        # 매니페스트가 심사하지 않은 입력을 심사한 것으로 각인한다).
        "source_batch_fingerprints": evaluated_fingerprints,
        "batch_count": len(evaluated_sheets),
        "failed_batches": failed_batches,
        "evaluated_scenario_count": sum(len(sheet.allowed) for sheet in evaluated_sheets),
        "supported_scenario_count": plan.supported_scenario_count,
        "llm_budget_truncation": truncation,
        "source_snapshot_id": snapshot.get("generated_at_utc"),
        "data_coverage": sheets[0].facts["data_coverage"],
    })
    if failed_batches:
        # 부분 결과는 캐시하지 않는다 — 다음 pass 가 실패 배치를 다시 심사해야 한다.
        return advice, False
    write_json(path, advice)
    return advice, False


def build_premarket_trader_plan(
    snapshot: Mapping[str, Any], advice: Mapping[str, Any],
    *, fact_sheet_plan: TraderFactSheetPlan | None = None,
) -> dict[str, Any]:
    """Pin an LLM opinion to existing exact scenarios without granting execution authority.

    ``fact_sheet_plan`` lets the producer reuse the batches it already built; rebuilding them is
    deterministic but re-walks the whole surface snapshot.
    """
    plan_source = fact_sheet_plan if fact_sheet_plan is not None else (
        build_trader_fact_sheet_plan(snapshot)
    )
    sheets = plan_source.sheets
    supported = {
        str(row.get("scenario_id")): row
        for sheet in sheets
        for row in sheet.facts["supported_scenarios"]
        if isinstance(row, Mapping)
    }
    selected: list[dict[str, Any]] = []
    rejected: list[dict[str, Any]] = []
    for opinion in advice.get("opportunities", []):
        if not isinstance(opinion, Mapping):
            continue
        scenario_id = str(opinion.get("scenario_id") or "")
        pinned = supported.get(scenario_id)
        if pinned is None:
            raise TraderAdviceUnavailable("advice references a scenario absent from its source snapshot")
        row = {
            "scenario_id": scenario_id,
            # 승인 매니페스트(ShadowScenarioIdentity.from_mapping)가 요구하는 exact identity 10필드 중
            # scenario_revision 이 빠져 있어 LLM 계획이 한 번도 승인까지 닿지 못했다(2026-09-08 실사고).
            "scenario_revision": pinned.get("scenario_revision"),
            "candidate_id": pinned.get("candidate_id"),
            "scan_run_id": pinned.get("scan_run_id"),
            "match_set_id": pinned.get("match_set_id"),
            "symbol": pinned.get("symbol"),
            "strategy_id": pinned.get("strategy_id"),
            "playbook": pinned.get("playbook"),
            "entry_band": pinned.get("entry_band"),
            "stop": pinned.get("stop"),
            "target": pinned.get("target"),
            "valid_until": pinned.get("valid_until"),
            "bar_revision": pinned.get("bar_revision"),
            "evidence_revisions": pinned.get("evidence_revisions"),
            "action": opinion.get("action"),
            "conviction": opinion.get("conviction"),
            "rationale": opinion.get("rationale"),
            "counter_evidence": opinion.get("counter_evidence"),
            "trigger": opinion.get("trigger"),
            "invalidation": opinion.get("invalidation"),
        }
        (rejected if opinion.get("action") == "AVOID" else selected).append(row)
    source_fingerprint = advice.get("source_fingerprint")
    if not source_fingerprint:
        raw = json.dumps(
            {"snapshot": [sheet.facts for sheet in sheets], "advice": dict(advice)},
            ensure_ascii=False, sort_keys=True, separators=(",", ":"),
        )
        source_fingerprint = hashlib.sha256(raw.encode()).hexdigest()
    return {
        "schema": "premarket_trader_plan.v1",
        "generated_at_utc": advice.get("generated_at_utc") or utc_now_iso(),
        "source_snapshot_id": snapshot.get("snapshot_id") or snapshot.get("generated_at_utc"),
        "source_fingerprint": source_fingerprint,
        "source_batch_fingerprints": list(advice.get("source_batch_fingerprints") or []),
        "batch_count": advice.get("batch_count", len(sheets) if supported else 0),
        "evaluated_scenario_count": advice.get(
            "evaluated_scenario_count", len(supported),
        ),
        "supported_scenario_count": advice.get(
            "supported_scenario_count", plan_source.supported_scenario_count,
        ),
        # 예산으로 LLM 이 못 본 시나리오의 영수증(없으면 None). 승인 매니페스트가 이 값을 각인한다.
        "llm_budget_truncation": (
            advice.get("llm_budget_truncation")
            if "llm_budget_truncation" in advice else plan_source.truncation
        ),
        # 모델/프롬프트와 분리된 사실 입력 해시. source_fingerprint는
        # ``prompt_revision|model|facts_sha256`` 전체 계보이고, 이 필드는 동일 사실셋을
        # 모델/프롬프트 cohort와 독립 비교하기 위한 명시 축이다.
        "facts_fingerprint": str(source_fingerprint).rsplit("|", 1)[-1],
        "prompt_revision": PROMPT_REVISION,
        "model": advice.get("model"),
        "desk_stance": advice.get("desk_stance"),
        "headline": advice.get("headline"),
        "market_context": advice.get("market_context", []),
        "selected_exact_scenarios": selected,
        "avoided_exact_scenarios": rejected,
        "risks": advice.get("risks", []),
        "data_gaps": advice.get("data_gaps", []),
        "execution_authority": "PROPOSAL_ONLY",
        "eligible_for_live": False,
        "next_gate": "EXACT_SCENARIO_ARM_AND_DETERMINISTIC_RISK_GATE",
        "order_calls": 0,
    }


def generate_premarket_trader_plan(
    snapshot: Mapping[str, Any], *, state_dir: str | Path | None = None,
    model: str | None = None, force: bool = False, generate_fn=None,
    budget: PromptProjectionBudget | None = None,
) -> tuple[dict[str, Any], bool]:
    """Generate advice and durably publish its exact-scenario, proposal-only plan."""
    # 편성은 **한 번만** 만들고 조언·pin 이 같은 것을 쓴다(살아 있는 분석 store 때문에 재편성이
    # 배치 경계를 흔들 수 있고, 그러면 조언이 인용한 시나리오가 pin 대상에서 빠질 수 있다).
    fact_sheet_plan = build_trader_fact_sheet_plan(snapshot, budget=budget)
    advice, cached = generate_trader_advice(
        snapshot, state_dir=state_dir, model=model, force=force, generate_fn=generate_fn,
        budget=budget, fact_sheet_plan=fact_sheet_plan,
    )
    plan = build_premarket_trader_plan(snapshot, advice, fact_sheet_plan=fact_sheet_plan)
    write_json(premarket_trader_plan_path(state_dir), plan)
    return plan, cached


__all__ = [
    "BUDGET_TRUNCATION_REASON",
    "OVERSIZED_SCENARIO_REASON",
    "PASS_BUDGET_TRUNCATION_REASON",
    "PROMPT_REVISION",
    "SYSTEM_PROMPT",
    "PromptProjectionBudget",
    "TraderAdviceUnavailable",
    "TraderFactSheet",
    "TraderFactSheetPlan",
    "build_llm_request",
    "build_portfolio_concentration",
    "build_premarket_trader_plan",
    "build_trader_fact_sheet",
    "build_trader_fact_sheet_plan",
    "build_trader_fact_sheets",
    "generate_premarket_trader_plan",
    "generate_trader_advice",
    "output_schema_for",
    "prompt_ordered_facts",
    "request_context_tokens",
    "resolve_model",
    "validate_trader_advice",
]
