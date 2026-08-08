"""표면 전체를 읽고 이미 승인된 전략/시나리오만 논평하는 로컬 LLM 트레이더.

이 모듈은 주문·시나리오 생성기가 아니다. 입력은 ``surface_snapshot.v1``의 읽기 전용 투영이며,
출력은 카탈로그와 일치하는 ``trading_scenario_views`` 식별자만 인용할 수 있다. 후보가 없으면 모델을
부르지 않고 WAIT를 반환한다. 캐시는 표시용 파생물 하나뿐이며 RiskGate/Execution 소비자는 읽지 않는다.
"""
from __future__ import annotations

import hashlib
import json
import os
import time
from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import httpx

from trade.observe.market_context.interpretation_brief import _DEFAULT_MODEL, _OLLAMA_URL
from trade.shared.contracts.strategy_catalog import STRATEGY_CATALOG
from trade.shared.paths import desk_trader_advice_path, premarket_trader_plan_path
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.text_hygiene import injection_reason
from trade.shared.utils.time_utils import utc_now_iso

_TIMEOUT_SEC = 600.0
_NUM_CTX = 8192
_MAX_SCENARIOS = 12
_MAX_ROWS = 8
_ACTIONS = frozenset({"WATCH", "AVOID", "MANAGE"})
_STANCES = frozenset({"WAIT", "SELECTIVE", "RISK_OFF", "MANAGE_ONLY"})
_STRATEGY_ID_BY_PLAYBOOK = {
    playbook: row.strategy_id for row in STRATEGY_CATALOG for playbook in row.playbooks
}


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


def _compact(value: Any, *, depth: int = 0) -> Any:
    """프롬프트가 700KB 스냅샷 원문으로 비대해지지 않게 구조와 최신 표본만 보존한다."""
    if depth >= 4:
        return None
    if isinstance(value, Mapping):
        return {
            str(key): _compact(child, depth=depth + 1)
            for key, child in list(value.items())[:20]
            if key not in {"chart_series", "bars", "raw", "content"}
        }
    if isinstance(value, list):
        return [_compact(child, depth=depth + 1) for child in value[:_MAX_ROWS]]
    if isinstance(value, str):
        return value[:500]
    return value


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


def build_trader_fact_sheet(snapshot: Mapping[str, Any]) -> TraderFactSheet:
    if not isinstance(snapshot, Mapping):
        raise ValueError("surface snapshot must be an object")
    allowed: dict[str, tuple[str, str, str]] = {}
    scenarios: list[dict[str, Any]] = []
    for row in _rows(snapshot.get("trading_scenario_views"), "items")[:_MAX_SCENARIOS]:
        scenario_id = str(row.get("scenario_id") or "").strip()
        symbol = str(row.get("symbol") or "").strip()
        playbook = str(row.get("playbook") or "").strip()
        strategy_id = str(row.get("strategy_id") or "").strip()
        if not scenario_id or not symbol or _STRATEGY_ID_BY_PLAYBOOK.get(playbook) != strategy_id:
            continue
        allowed[scenario_id] = (symbol, strategy_id, playbook)
        scenarios.append({key: _compact(row.get(key)) for key in (
            "scenario_id", "candidate_id", "scan_run_id", "match_set_id", "symbol",
            "strategy_id", "playbook", "research_status",
            "evaluation_state", "automation_status", "entry_band", "stop", "target",
            "valid_until", "bar_revision", "confirmation_status", "unmet_confirmation_predicates",
            "invalidation_predicates", "evidence_revisions",
        )})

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
        "system": _compact(snapshot.get("system")),
        "market": {
            key: _compact(snapshot.get(key)) for key in (
                "interpretation", "market_briefs", "kr_index_live", "kr_night_live",
                "us_market", "sector_rs", "sector_flow", "benchmark_race", "macro_kr",
                "customs_trade", "kr_earnings",
            )
        },
        "portfolio": {
            "performance": _compact(snapshot.get("performance")),
            "positions": _compact(snapshot.get("positions")),
        },
        "operational_context": {
            key: _compact(snapshot.get(key)) for key in (
                "watchlist", "auto", "market_flows", "analysis_jobs",
                "scenario_evaluation_jobs", "instrument_workspaces",
            )
        },
        "candidate_context": _compact(snapshot.get("candidates")),
        "company_analysis": _compact(snapshot.get("company_analysis")),
        "scenario_queue_context": _compact(snapshot.get("scenarios")),
        "supported_scenarios": scenarios,
        "strategy_catalog": strategy_catalog,
        "authority": {
            "mode": "ADVISORY_ONLY", "may_create_scenario": False,
            "may_place_order": False, "may_bypass_risk_gate": False,
        },
    }
    return TraderFactSheet(facts=facts, allowed=allowed)


SYSTEM_PROMPT = """당신은 공격적 단타·스윙을 담당하는 자동매매 데스크의 시니어 트레이더 어드바이저다.
목표는 유명 투자자보다 낫다고 주장하는 것이 아니라, 손실 생존성을 보존하며 검증 가능한 위험조정 복리를
높이는 것이다. 입력 JSON은 읽기 전용 사실 시트다. 장전 후보, 간밤 미국장, 뉴스, 거시지표, 시장·섹터·수급,
현재 보유와 집중도를 함께 비교하고 기회비용까지 반영해 우선순위를 정하라. 공격적이라는 말은 포지션 수를
늘리는 뜻이 아니라 근거가 겹치는 기회에만 선택적으로 집중한다는 뜻이다. opportunities에는
supported_scenarios에 있는 scenario_id/symbol/strategy_id/playbook 조합만 그대로 인용하라. 새 전략이나
시나리오를 만들지 마라. 주문·수량·시장가 지시를 쓰지 말고 RiskGate 우회도 제안하지 마라. 데이터가 약하거나
시나리오 좌표가 불완전하면 WAIT를 택한다.
출력은 한국어 JSON 객체 하나다:
{"desk_stance":"WAIT|SELECTIVE|RISK_OFF|MANAGE_ONLY","headline":"한 문장",
"market_context":["1~5개"],"opportunities":[{"scenario_id":"...","symbol":"...",
"strategy_id":"...","playbook":"...","action":"WATCH|AVOID|MANAGE","conviction":1,
"rationale":["근거"],"counter_evidence":["반대 근거"],"trigger":"입력 좌표/조건",
"invalidation":"입력 무효화 조건"}],"risks":["위험"],"data_gaps":["결손"]}"""
PROMPT_REVISION = "desk_trader_advisor.v1." + hashlib.sha1(
    SYSTEM_PROMPT.encode("utf-8")
).hexdigest()[:8]


def _text(value: Any, limit: int = 500) -> str | None:
    if not isinstance(value, str) or not value.strip():
        return None
    value = value.strip()[:limit]
    return None if injection_reason(value) else value


def _text_list(value: Any, limit: int = 8) -> list[str]:
    if not isinstance(value, list):
        return []
    return [text for item in value[:limit] if (text := _text(item))]


def validate_trader_advice(raw: Any, sheet: TraderFactSheet) -> dict[str, Any] | None:
    if not isinstance(raw, Mapping):
        return None
    stance = str(raw.get("desk_stance") or "").upper()
    headline = _text(raw.get("headline"))
    if stance not in _STANCES or headline is None:
        return None
    opportunities: list[dict[str, Any]] = []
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
        trigger, invalidation = _text(row.get("trigger")), _text(row.get("invalidation"))
        if action not in _ACTIONS or not isinstance(conviction, int) or isinstance(conviction, bool):
            return None
        if not 1 <= conviction <= 5 or not rationale or trigger is None or invalidation is None:
            return None
        seen.add(scenario_id)
        opportunities.append({
            "scenario_id": scenario_id, "symbol": symbol, "strategy_id": strategy_id,
            "playbook": playbook, "action": action, "conviction": conviction,
            "rationale": rationale, "counter_evidence": _text_list(row.get("counter_evidence")),
            "trigger": trigger, "invalidation": invalidation,
        })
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
    response = httpx.post(_OLLAMA_URL, json={
        "model": model,
        "messages": [{"role": "system", "content": SYSTEM_PROMPT},
                     {"role": "user", "content": json.dumps(facts, ensure_ascii=False)}],
        "format": "json", "stream": False,
        "options": {"temperature": 0.15, "num_ctx": _NUM_CTX},
    }, timeout=_TIMEOUT_SEC)
    response.raise_for_status()
    return json.loads(response.json()["message"]["content"])


def _fingerprint(sheet: TraderFactSheet, model: str) -> str:
    payload = json.dumps(sheet.facts, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return f"{PROMPT_REVISION}|{model}|{hashlib.sha256(payload.encode()).hexdigest()}"


def generate_trader_advice(
    snapshot: Mapping[str, Any], *, state_dir: str | Path | None = None,
    model: str | None = None, force: bool = False, generate_fn=None,
) -> tuple[dict[str, Any], bool]:
    """전체 표면 조언을 생성한다. 지원 시나리오가 없으면 LLM 호출 없이 정직한 WAIT."""
    sheet = build_trader_fact_sheet(snapshot)
    resolved_model = resolve_model(model)
    if not sheet.allowed:
        return ({
            "desk_stance": "WAIT", "headline": "검증된 매매 시나리오가 없어 신규 판단을 보류합니다.",
            "market_context": [], "opportunities": [], "risks": [],
            "data_gaps": ["NO_SUPPORTED_SCENARIO"], "reason_code": "NO_SUPPORTED_SCENARIO",
            "execution_authority": "ADVISORY_ONLY", "model": None,
            "order_calls": 0,
            "generated_at_utc": utc_now_iso(), "source_snapshot_id": snapshot.get("generated_at_utc"),
        }, False)
    fingerprint = _fingerprint(sheet, resolved_model)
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
    errors: list[str] = []
    advice = None
    for attempt in (1, 2):
        try:
            advice = validate_trader_advice(generate(resolved_model, sheet.facts), sheet)
        except Exception as exc:
            errors.append(f"{attempt}회차 {type(exc).__name__}: {exc}"[:300])
        if advice is not None:
            break
        errors.append(f"{attempt}회차 출력 계약 불일치")
    if advice is None:
        raise TraderAdviceUnavailable(
            f"로컬 LLM({resolved_model}) 트레이더 조언 생성 실패 — " + " / ".join(errors)
        )
    advice.update({
        "model": resolved_model, "generated_at_utc": utc_now_iso(),
        "elapsed_sec": round(time.monotonic() - started, 2),
        "source_fingerprint": fingerprint,
        "source_snapshot_id": snapshot.get("generated_at_utc"),
        "data_coverage": sheet.facts["data_coverage"],
    })
    write_json(path, advice)
    return advice, False


def build_premarket_trader_plan(
    snapshot: Mapping[str, Any], advice: Mapping[str, Any]
) -> dict[str, Any]:
    """Pin an LLM opinion to existing exact scenarios without granting execution authority."""
    sheet = build_trader_fact_sheet(snapshot)
    supported = {
        str(row.get("scenario_id")): row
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
            {"snapshot": sheet.facts, "advice": dict(advice)},
            ensure_ascii=False, sort_keys=True, separators=(",", ":"),
        )
        source_fingerprint = hashlib.sha256(raw.encode()).hexdigest()
    return {
        "schema": "premarket_trader_plan.v1",
        "generated_at_utc": advice.get("generated_at_utc") or utc_now_iso(),
        "source_snapshot_id": snapshot.get("snapshot_id") or snapshot.get("generated_at_utc"),
        "source_fingerprint": source_fingerprint,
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
    "build_premarket_trader_plan", "build_trader_fact_sheet", "generate_premarket_trader_plan",
    "generate_trader_advice", "resolve_model",
    "validate_trader_advice",
]
