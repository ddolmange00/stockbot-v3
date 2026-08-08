"""Pure human-readable projection of one durable scenario evaluation request."""
from __future__ import annotations

import hashlib
import json
from collections.abc import Iterable
from dataclasses import dataclass
from typing import Any

from trade.application.nominate_candidate import ScenarioEvaluationRequest
from trade.shared.contracts.strategy_catalog import STRATEGY_CATALOG

_STRATEGY_ID_BY_PLAYBOOK = {
    playbook: row.strategy_id
    for row in STRATEGY_CATALOG
    for playbook in row.playbooks
}


class TradingScenarioViewError(ValueError):
    pass


@dataclass(frozen=True)
class TradingScenarioView:
    view_id: str
    request_id: str
    candidate_id: str
    scan_run_id: str
    match_set_id: str
    symbol: str
    scenario_id: str
    playbook: str
    strategy_id: str | None
    scenario_revision: str
    analysis_id: str
    analysis_revision: str
    evidence_set_id: str
    bar_revision: str
    research_status: str
    evaluation_state: str
    automation_status: str
    entry_band: tuple[float, float]
    stop: float
    target: float | None
    valid_until: str
    confirmation_predicates: tuple[str, ...]
    confirmation_status: str
    unmet_confirmation_predicates: tuple[str, ...]
    invalidation_predicates: tuple[str, ...]
    evidence_revisions: dict[str, str]

    def to_dict(self) -> dict[str, object]:
        return {
            "view_id": self.view_id,
            "request_id": self.request_id,
            "candidate_id": self.candidate_id,
            "scan_run_id": self.scan_run_id,
            "match_set_id": self.match_set_id,
            "symbol": self.symbol,
            "scenario_id": self.scenario_id,
            "playbook": self.playbook,
            "strategy_id": self.strategy_id,
            "scenario_revision": self.scenario_revision,
            "analysis_id": self.analysis_id,
            "analysis_revision": self.analysis_revision,
            "evidence_set_id": self.evidence_set_id,
            "bar_revision": self.bar_revision,
            "research_status": self.research_status,
            "evaluation_state": self.evaluation_state,
            "automation_status": self.automation_status,
            "entry_band": list(self.entry_band),
            "stop": self.stop,
            "target": self.target,
            "valid_until": self.valid_until,
            "confirmation_predicates": list(self.confirmation_predicates),
            "confirmation_status": self.confirmation_status,
            "unmet_confirmation_predicates": list(self.unmet_confirmation_predicates),
            "invalidation_predicates": list(self.invalidation_predicates),
            "evidence_revisions": dict(self.evidence_revisions),
        }


def _research_status(analysis: dict[str, Any]) -> str:
    health_rows = None
    for view_name in ("quick", "full"):
        view = analysis.get(view_name)
        if isinstance(view, dict) and isinstance(view.get("section_health"), list):
            health_rows = view["section_health"]
            break
    statuses = {
        str(row[1])
        for row in health_rows or []
        if isinstance(row, list) and len(row) == 2
    }
    if not statuses:
        return "UNKNOWN"
    if statuses & {"BROKEN", "ERROR"}:
        return "BROKEN"
    if "STALE" in statuses:
        return "STALE"
    if statuses - {"LIVE"}:
        return "PARTIAL"
    return "VALID"


def build_trading_scenario_view(
    request: ScenarioEvaluationRequest,
    *,
    analysis: dict[str, Any],
    satisfied_confirmation_predicates: Iterable[str] = (),
    automation_status: str = "NOT_ARMED",
) -> TradingScenarioView:
    if not isinstance(request, ScenarioEvaluationRequest):
        raise TradingScenarioViewError("request must be ScenarioEvaluationRequest")
    if (
        analysis.get("symbol") != request.symbol
        or analysis.get("analysis_id") != request.analysis_id
        or analysis.get("revision") != request.analysis_revision
        or analysis.get("evidence_set_id") != request.evidence_set_id
    ):
        raise TradingScenarioViewError("analysis identity does not match scenario request")
    satisfied = tuple(dict.fromkeys(str(value) for value in satisfied_confirmation_predicates))
    unknown = set(satisfied) - set(request.confirmation_predicates)
    if unknown:
        raise TradingScenarioViewError("satisfied confirmation is not part of scenario contract")
    if automation_status not in {"NOT_ARMED", "ARMED"}:
        raise TradingScenarioViewError("automation_status must be explicit NOT_ARMED or ARMED")
    unmet = tuple(
        value for value in request.confirmation_predicates if value not in set(satisfied)
    )
    evidence_revisions = {
        "evidence_set_id": request.evidence_set_id,
        "bar_revision": request.bar_revision,
        "scenario_revision": request.scenario_revision,
    }
    identity = {
        "request_id": request.request_id,
        "analysis_revision": request.analysis_revision,
        "evidence_revisions": evidence_revisions,
        "evaluation_state": request.state.value,
        "automation_status": automation_status,
    }
    encoded = json.dumps(identity, sort_keys=True, separators=(",", ":"))
    return TradingScenarioView(
        view_id="scenario_view_" + hashlib.sha256(encoded.encode()).hexdigest()[:24],
        request_id=request.request_id,
        candidate_id=request.candidate_id,
        scan_run_id=request.scan_run_id,
        match_set_id=request.match_set_id,
        symbol=request.symbol,
        scenario_id=request.scenario_id,
        playbook=request.playbook,
        strategy_id=_STRATEGY_ID_BY_PLAYBOOK.get(request.playbook),
        scenario_revision=request.scenario_revision,
        analysis_id=request.analysis_id,
        analysis_revision=request.analysis_revision,
        evidence_set_id=request.evidence_set_id,
        bar_revision=request.bar_revision,
        research_status=_research_status(analysis),
        evaluation_state=request.state.value,
        automation_status=automation_status,
        entry_band=request.entry_band,
        stop=request.stop,
        target=request.target,
        valid_until=request.valid_until,
        confirmation_predicates=request.confirmation_predicates,
        confirmation_status=(
            "OBSERVED"
            if request.confirmation_contract_version == "predicate_refs.v1"
            else "LEGACY_MISSING"
        ),
        unmet_confirmation_predicates=unmet,
        invalidation_predicates=request.invalidation_predicates,
        evidence_revisions=evidence_revisions,
    )


def build_trading_scenario_views_section(
    requests: Iterable[ScenarioEvaluationRequest],
    *,
    analysis_items: Iterable[dict[str, Any]],
) -> dict[str, object]:
    analyses = {
        (
            item.get("analysis_id"),
            item.get("revision"),
            item.get("evidence_set_id"),
        ): item
        for item in analysis_items
        if isinstance(item, dict)
    }
    items: list[dict[str, object]] = []
    errors: list[dict[str, str]] = []
    for request in requests:
        analysis = analyses.get((
            request.analysis_id,
            request.analysis_revision,
            request.evidence_set_id,
        ))
        if analysis is None:
            errors.append({
                "request_id": request.request_id,
                "code": "ANALYSIS_IDENTITY_MISSING",
                "detail": "exact analysis revision/evidence_set_id not present",
            })
            continue
        try:
            items.append(build_trading_scenario_view(request, analysis=analysis).to_dict())
        except TradingScenarioViewError as exc:
            errors.append({
                "request_id": request.request_id,
                "code": "SCENARIO_VIEW_INVALID",
                "detail": str(exc)[:300],
            })
    status = "PARTIAL" if items and errors else "BROKEN" if errors else "VALID" if items else "EMPTY"
    return {
        "status": status,
        "count": len(items),
        "items": items,
        "errors": errors,
        "blank_reason": "자동매매 평가 시나리오 없음." if not items and not errors else None,
    }


__all__ = [
    "TradingScenarioView",
    "TradingScenarioViewError",
    "build_trading_scenario_view",
    "build_trading_scenario_views_section",
]
