"""표면 전체를 읽고 이미 승인된 전략/시나리오만 논평하는 로컬 LLM 트레이더.

이 모듈은 주문·시나리오 생성기가 아니다. 입력은 ``surface_snapshot.v1``의 읽기 전용 투영이며,
출력은 카탈로그와 일치하는 ``trading_scenario_views`` 식별자만 인용할 수 있다. 후보가 없으면 모델을
부르지 않고 WAIT를 반환한다. 캐시는 표시용 파생물 하나뿐이며 RiskGate/Execution 소비자는 읽지 않는다.
"""
from __future__ import annotations

import hashlib
import json
import math
import os
import re
import time
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import httpx

from trade.application.filing_intelligence import build_filing_capsule
from trade.application.horizon_scoring import summarize_horizon_decision_scores
from trade.application.llm_prompt_budget import (
    TABULAR_JSON_READER_INSTRUCTION,
    PromptBudgetExceeded,
    compact_llm_json,
    plan_prompt_budget,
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

_TIMEOUT_SEC = 600.0
_RESERVED_OUTPUT_TOKENS = 3_000
_MAX_FACT_SHEET_BYTES = 48_000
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


_ANALYSIS_RESEARCH_KEYS = (
    "business_facts", "financial_periods", "supply_snapshot",
    "short_interest", "news", "technicals", "consensus", "investor_flow",
    "short_flow", "derived_metrics", "piotroski", "governance", "credit_balance",
    "institutional_ownership", "section_health", "section_blank_reasons",
    "investment_sleeves", "horizon_decision_scores", "missing_capabilities",
)


def _project_company_analysis(
    section: Any, *, supported_symbols: set[str],
) -> dict[str, Any]:
    """Project only analyses that can inform an exact supported scenario.

    The surface section contains every durable analysis and can exceed hundreds of kilobytes per
    company.  The advisor instead gets an explicit, revision-pinned allowlist and bounded samples
    of high-volume series.  Missing analyses remain visible as coverage facts.
    """
    source = section if isinstance(section, Mapping) else {}
    dense = len(supported_symbols) > 1
    crowded = len(supported_symbols) > 2
    research_keys = (
        (
            *(() if crowded else ("supply_snapshot", "short_interest")),
            "news", "technicals", "consensus", "derived_metrics", "piotroski",
            "investment_sleeves", "horizon_decision_scores",
            "section_health", "section_blank_reasons", "missing_capabilities",
        )
        if dense else _ANALYSIS_RESEARCH_KEYS
    )
    selected: list[dict[str, Any]] = []
    found: set[str] = set()
    for item in _rows(source, "items"):
        symbol = str(item.get("symbol") or "").strip()
        if not symbol or symbol not in supported_symbols or symbol in found:
            continue
        quick = item.get("quick") if isinstance(item.get("quick"), Mapping) else {}
        full = item.get("full") if isinstance(item.get("full"), Mapping) else {}
        context = item.get("context") if isinstance(item.get("context"), Mapping) else {}
        selected.append({
            "symbol": symbol,
            "market": item.get("market"),
            "analysis_id": item.get("analysis_id") or quick.get("analysis_id"),
            "revision": item.get("revision") or quick.get("revision"),
            "evidence_set_id": item.get("evidence_set_id") or quick.get("evidence_set_id"),
            "pit_cutoff": quick.get("pit_cutoff"),
            "quick": {
                key: _compact(quick.get(key), max_depth=7, max_rows=3, max_fields=24)
                for key in (
                    "identity", "business_summary", "latest_financial", "market_snapshot",
                    "valuation", "section_health", "missing_capabilities",
                )
            },
            "research": {
                key: _compact(
                    (
                        summarize_horizon_decision_scores(full.get(key))
                        if key == "horizon_decision_scores" else full.get(key)
                    ), max_depth=6, max_rows=(3 if key == "news" else 1),
                    max_fields=18,
                    string_limit=300,
                )
                for key in research_keys
            },
            "filing_intelligence": build_filing_capsule(
                full.get("disclosures") if isinstance(full.get("disclosures"), list) else (),
                max_filings=3, max_findings_per_filing=2,
                as_of=quick.get("pit_cutoff"),
            ),
            "context": _compact(
                (
                    {"flow": context.get("flow")} if crowded
                    else ({key: context.get(key) for key in ("screen", "flow")} if dense else context)
                ),
                max_depth=7, max_rows=3, max_fields=24, string_limit=300,
            ),
        })
        found.add(symbol)
    return {
        "status": source.get("status"),
        "requested_symbols": sorted(supported_symbols),
        "count": len(selected),
        "items": selected,
        "missing_symbols": sorted(supported_symbols - found),
        "errors": _compact(source.get("errors"), max_rows=3),
        "blank_reason": source.get("blank_reason"),
    }


# ── DK-8: 외부 컨텍스트 결정 피처 사실 공급 ────────────────────────────────────────────
# 시스템 프롬프트는 "시장·섹터·수급을 함께 비교하라"고 지시하는데, 차트 밖 맥락은 지금까지 서술형
# 브리핑으로만 들어갔다. 이 블록은 **서버가 확정한 데이터**(그룹 점수·신뢰도·상태·커버리지)를 넣는다 —
# 모델은 읽기만 하고 점수를 재계산하거나 결손 그룹을 추정으로 채울 수 없다.
_EXTERNAL_CONTEXT_MAX_ROWS = 8


def build_external_context_facts(
    snapshot: Mapping[str, Any], supported_symbols: set[str],
) -> dict[str, Any]:
    """외부 컨텍스트 섹션 → 판단 대상 우선 bounded 투영(서술 0 · 데이터만)."""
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
    for row in ordered[:_EXTERNAL_CONTEXT_MAX_ROWS]:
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
        "scorecard": _external_context_scorecard(snapshot),
    }


def _external_context_scorecard(snapshot: Mapping[str, Any]) -> dict[str, Any]:
    """발행 신호의 정산 요약(적중률·표본). 표본 0 은 0% 가 아니라 '아직 없음'이다."""
    source = snapshot.get("signal_scorecard")
    source = source if isinstance(source, Mapping) else {}
    summary = source.get("summary") if isinstance(source.get("summary"), Mapping) else None
    return {
        "status": source.get("status"),
        "horizon_sessions": source.get("horizon_sessions"),
        "returns_basis": source.get("returns_basis"),
        "summary": {
            key: summary.get(key)
            for key in (
                "n", "pending_n", "wins", "losses", "flat_n", "decided_n", "hit_rate",
                "wilson95_low", "wilson95_high", "mean_signed_return_gross",
            )
        } if summary else None,
        "blank_reason": source.get("blank_reason"),
    }


def _enforce_prompt_budget(facts: Mapping[str, Any]) -> None:
    payload = json.dumps(facts, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    if len(payload) > _MAX_FACT_SHEET_BYTES:
        raise TraderAdviceUnavailable(
            "LLM 사실 시트가 프롬프트 예산을 초과했습니다 "
            f"({len(payload)} > {_MAX_FACT_SHEET_BYTES} bytes)"
        )


def _section_inventory(snapshot: Mapping[str, Any]) -> list[dict[str, Any]]:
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
            "blank_reason": section.get("blank_reason"), "error": section.get("error"),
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


def _supported_scenario_rows(snapshot: Mapping[str, Any]) -> list[dict[str, Any]]:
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
        seen.add(scenario_id)
        scenarios.append(row)
    return scenarios


def _build_trader_fact_sheet(
    snapshot: Mapping[str, Any], scenario_rows: Sequence[Mapping[str, Any]],
) -> TraderFactSheet:
    allowed: dict[str, tuple[str, str, str]] = {}
    scenarios: list[dict[str, Any]] = []
    for row in scenario_rows:
        scenario_id = str(row.get("scenario_id") or "").strip()
        symbol = str(row.get("symbol") or "").strip()
        playbook = str(row.get("playbook") or "").strip()
        strategy_id = str(row.get("strategy_id") or "").strip()
        allowed[scenario_id] = (symbol, strategy_id, playbook)
        scenarios.append({key: _compact(row.get(key)) for key in (
            "scenario_id", "candidate_id", "scan_run_id", "match_set_id", "symbol",
            "strategy_id", "playbook", "research_status",
            "evaluation_state", "automation_status", "entry_band", "stop", "target",
            "valid_until", "bar_revision", "confirmation_status", "unmet_confirmation_predicates",
            "invalidation_predicates", "evidence_revisions",
        )})

    supported_symbols = {identity[0] for identity in allowed.values()}
    dense = len(supported_symbols) > 1
    crowded = len(supported_symbols) > 2
    context_rows, context_fields = ((1, 8 if crowded else 10) if dense else (2, 12))
    strategy_catalog = [
        {"strategy_id": row.strategy_id, "playbooks": list(row.playbooks), "producer": row.producer}
        for row in STRATEGY_CATALOG
    ]
    facts = {
        "snapshot": {
            "schema_version": snapshot.get("schema_version"),
            "generated_at_utc": snapshot.get("generated_at_utc"),
        },
        "data_coverage": _section_inventory(snapshot),
        "system": _compact(
            snapshot.get("system"), max_depth=5, max_rows=3, max_fields=14,
            string_limit=300,
        ),
        "market": {
            key: _compact(
                snapshot.get(key), max_depth=5, max_rows=context_rows,
                max_fields=context_fields,
                string_limit=300,
            ) for key in (
                "interpretation", "market_briefs", "kr_index_live", "kr_night_live",
                "us_market", "sector_rs", "sector_flow", "benchmark_race", "macro_kr",
                "customs_trade", "kr_earnings",
            )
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
        # 차트 밖 맥락(수급 streak·지분 공시·파생 포지셔닝·거시 확인)의 서버 확정 피처.
        # SHADOW_DECISION 권한이라 진입 근거가 아니라 배경 사실이다(authority 필드 동봉).
        "external_context": build_external_context_facts(snapshot, supported_symbols),
        "operational_context": {
            key: _compact(
                snapshot.get(key), max_depth=5, max_rows=context_rows,
                max_fields=context_fields,
                string_limit=300,
            ) for key in (
                "watchlist", "auto", "market_flows", "analysis_jobs",
                "scenario_evaluation_jobs", "instrument_workspaces",
            )
        },
        "candidate_context": _compact(
            snapshot.get("candidates"), max_depth=5, max_rows=4, max_fields=14,
            string_limit=300,
        ),
        "company_analysis": _project_company_analysis(
            snapshot.get("company_analysis"), supported_symbols=supported_symbols,
        ),
        "scenario_queue_context": _compact(
            snapshot.get("scenarios"), max_depth=5, max_rows=4, max_fields=14,
            string_limit=300,
        ),
        "supported_scenarios": scenarios,
        "strategy_catalog": strategy_catalog,
        "strategy_research_capabilities": list(_STRATEGY_RESEARCH_CAPABILITIES),
        "authority": {
            "mode": "ADVISORY_ONLY", "may_create_scenario": False,
            "may_place_order": False, "may_bypass_risk_gate": False,
        },
    }
    if allowed:
        _enforce_prompt_budget(facts)
    return TraderFactSheet(facts=facts, allowed=allowed)


def build_trader_fact_sheets(snapshot: Mapping[str, Any]) -> tuple[TraderFactSheet, ...]:
    """Build exhaustive LLM batches while keeping the 12-scenario per-call safety bound."""
    if not isinstance(snapshot, Mapping):
        raise ValueError("surface snapshot must be an object")
    rows = _supported_scenario_rows(snapshot)
    if not rows:
        return (_build_trader_fact_sheet(snapshot, ()),)
    return tuple(
        _build_trader_fact_sheet(snapshot, rows[index:index + _MAX_SCENARIOS])
        for index in range(0, len(rows), _MAX_SCENARIOS)
    )


def build_trader_fact_sheet(snapshot: Mapping[str, Any]) -> TraderFactSheet:
    """Backward-compatible first batch; exhaustive callers use ``build_trader_fact_sheets``."""
    return build_trader_fact_sheets(snapshot)[0]


SYSTEM_PROMPT = """당신은 공격적 단타·스윙을 담당하는 자동매매 데스크의 시니어 트레이더 어드바이저다.
목표는 유명 투자자보다 낫다고 주장하는 것이 아니라, 손실 생존성을 보존하며 검증 가능한 위험조정 복리를
높이는 것이다. 입력 JSON은 읽기 전용 사실 시트다. 장전 후보, 간밤 미국장, 뉴스, 거시지표, 시장·섹터·수급,
현재 보유와 집중도를 함께 비교하고 기회비용까지 반영해 우선순위를 정하라. 공격적이라는 말은 포지션 수를
늘리는 뜻이 아니라 근거가 겹치는 기회에만 선택적으로 집중한다는 뜻이다. opportunities에는
supported_scenarios의 모든 항목을 정확히 한 번씩 WATCH/AVOID/MANAGE로 판정하고,
scenario_id/symbol/strategy_id/playbook 조합을 그대로 인용하라. 새 전략이나
시나리오를 만들지 마라. 주문·수량·시장가 지시를 쓰지 말고 RiskGate 우회도 제안하지 마라. 데이터가 약하거나
시나리오 좌표가 불완전하면 WAIT를 택한다. investment_sleeves는 WATCH_ONLY 연구 분류이며 진입 근거로
단독 사용하지 마라. horizon_decision_scores는 단타·스윙·중장기 독립 연구 점수이며 합산·평균하거나
INSUFFICIENT_DATA를 중립 점수로 바꾸지 마라. strategy_research_capabilities가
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
PROMPT_REVISION = "desk_trader_advisor.v5." + hashlib.sha1(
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
    if not isinstance(raw, Mapping):
        return None
    stance = str(raw.get("desk_stance") or "").upper()
    headline = _text(raw.get("headline"))
    if stance not in _STANCES or headline is None:
        return None
    opportunities: list[dict[str, Any]] = []
    known_findings = _known_findings_by_symbol(sheet)
    seen: set[str] = set()
    raw_opportunities = raw.get("opportunities")
    if not isinstance(raw_opportunities, list):
        return None
    for row in raw_opportunities[:_MAX_SCENARIOS]:
        if not isinstance(row, Mapping):
            return None
        scenario_id = str(row.get("scenario_id") or "")
        identity = sheet.allowed.get(scenario_id)
        if identity is None or scenario_id in seen:
            return None
        symbol, strategy_id, playbook = identity
        if (str(row.get("symbol") or ""), str(row.get("strategy_id") or ""),
                str(row.get("playbook") or "")) != identity:
            return None
        action = str(row.get("action") or "").upper()
        conviction = row.get("conviction")
        rationale = _text_list(row.get("rationale"))
        cited = {match for text in rationale for match in _FINDING_REF_RE.findall(text)}
        trigger, invalidation = _text(row.get("trigger")), _text(row.get("invalidation"))
        if action not in _ACTIONS or not isinstance(conviction, int) or isinstance(conviction, bool):
            return None
        if (
            not 1 <= conviction <= 5 or not rationale or trigger is None or invalidation is None
            or not cited.issubset(known_findings.get(symbol, set()))
        ):
            return None
        seen.add(scenario_id)
        opportunities.append({
            "scenario_id": scenario_id, "symbol": symbol, "strategy_id": strategy_id,
            "playbook": playbook, "action": action, "conviction": conviction,
            "rationale": rationale, "counter_evidence": _text_list(row.get("counter_evidence")),
            "trigger": trigger, "invalidation": invalidation,
        })
    if seen != set(sheet.allowed) or len(raw_opportunities) != len(sheet.allowed):
        return None
    return {
        "desk_stance": stance, "headline": headline,
        "market_context": _text_list(raw.get("market_context"), 5),
        "opportunities": opportunities, "risks": _text_list(raw.get("risks")),
        "data_gaps": _text_list(raw.get("data_gaps")),
        "execution_authority": "ADVISORY_ONLY", "order_calls": 0,
    }


def resolve_model(model: str | None = None) -> str:
    return (model or os.environ.get("DESK_TRADER_ADVISOR_MODEL", "").strip()
            or os.environ.get("INTERPRETATION_MODEL", "").strip() or _DEFAULT_MODEL)


def _default_generate(model: str, facts: dict[str, Any]) -> Any:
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
        "options": {
            "temperature": 0.15, "num_ctx": num_ctx,
            "num_predict": _RESERVED_OUTPUT_TOKENS,
        },
    }, timeout=_TIMEOUT_SEC)
    response.raise_for_status()
    body = response.json()
    require_complete_prompt_evaluation(budget, body.get("prompt_eval_count"))
    return json.loads(body["message"]["content"])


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
) -> tuple[dict[str, Any], bool]:
    """전체 표면 조언을 생성한다. 지원 시나리오가 없으면 LLM 호출 없이 정직한 WAIT."""
    sheets = build_trader_fact_sheets(snapshot)
    resolved_model = resolve_model(model)
    if not sheets[0].allowed:
        return ({
            "desk_stance": "WAIT", "headline": "검증된 매매 시나리오가 없어 신규 판단을 보류합니다.",
            "market_context": [], "opportunities": [], "risks": [],
            "data_gaps": ["NO_SUPPORTED_SCENARIO"], "reason_code": "NO_SUPPORTED_SCENARIO",
            "execution_authority": "ADVISORY_ONLY", "model": None,
            "order_calls": 0,
            "batch_count": 0, "evaluated_scenario_count": 0,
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
    for batch_index, sheet in enumerate(sheets, start=1):
        errors: list[str] = []
        advice = None
        for attempt in (1, 2):
            try:
                advice = validate_trader_advice(generate(resolved_model, sheet.facts), sheet)
            except Exception as exc:
                errors.append(f"{attempt}회차 {type(exc).__name__}: {exc}"[:300])
                if isinstance(exc, PromptBudgetExceeded):
                    break
            if advice is not None:
                break
            errors.append(f"{attempt}회차 출력 계약 불일치")
        if advice is None:
            raise TraderAdviceUnavailable(
                f"로컬 LLM({resolved_model}) {batch_index}/{len(sheets)} 배치 조언 생성 실패 — "
                + " / ".join(errors)
            )
        batch_advice.append(advice)
    advice = _merge_batch_advice(batch_advice, sheets)
    advice.update({
        "model": resolved_model, "generated_at_utc": utc_now_iso(),
        "elapsed_sec": round(time.monotonic() - started, 2),
        "source_fingerprint": fingerprint,
        "source_batch_fingerprints": batch_fingerprints,
        "batch_count": len(sheets),
        "evaluated_scenario_count": sum(len(sheet.allowed) for sheet in sheets),
        "source_snapshot_id": snapshot.get("generated_at_utc"),
        "data_coverage": sheets[0].facts["data_coverage"],
    })
    write_json(path, advice)
    return advice, False


def build_premarket_trader_plan(
    snapshot: Mapping[str, Any], advice: Mapping[str, Any]
) -> dict[str, Any]:
    """Pin an LLM opinion to existing exact scenarios without granting execution authority."""
    sheets = build_trader_fact_sheets(snapshot)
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
) -> tuple[dict[str, Any], bool]:
    """Generate advice and durably publish its exact-scenario, proposal-only plan."""
    advice, cached = generate_trader_advice(
        snapshot, state_dir=state_dir, model=model, force=force, generate_fn=generate_fn,
    )
    plan = build_premarket_trader_plan(snapshot, advice)
    write_json(premarket_trader_plan_path(state_dir), plan)
    return plan, cached


__all__ = [
    "PROMPT_REVISION", "SYSTEM_PROMPT", "TraderAdviceUnavailable", "TraderFactSheet",
    "build_portfolio_concentration",
    "build_premarket_trader_plan", "build_trader_fact_sheet", "build_trader_fact_sheets",
    "generate_premarket_trader_plan",
    "generate_trader_advice", "output_schema_for", "prompt_ordered_facts", "resolve_model",
    "validate_trader_advice",
]
