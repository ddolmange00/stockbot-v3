"""Pure human-readable projection of one durable scenario evaluation request."""
from __future__ import annotations

import hashlib
import json
from collections.abc import Iterable
from dataclasses import dataclass
from datetime import datetime
from typing import Any

from stockbot.analysis.nominate_candidate import (
    TERMINAL_EVALUATION_STATES,
    ScenarioEvaluationRequest,
)
from stockbot.shared.contracts.strategy_catalog import STRATEGY_CATALOG

_STRATEGY_ID_BY_PLAYBOOK = {
    playbook: row.strategy_id
    for row in STRATEGY_CATALOG
    for playbook in row.playbooks
}


class TradingScenarioViewError(ValueError):
    pass


#: 근거 분석의 출처 축(행에 각인 — 저장소 현 레코드 vs 요청이 얼려 둔 투영).
ANALYSIS_SOURCE_STORE = "STORE"
ANALYSIS_SOURCE_PINNED = "PINNED_AT_REQUEST"
_ANALYSIS_SOURCES = frozenset({ANALYSIS_SOURCE_STORE, ANALYSIS_SOURCE_PINNED})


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
    #: 이 행의 근거 분석을 **어디서** 읽었나. ``STORE`` = 분석 저장소의 현 레코드,
    #: ``PINNED_AT_REQUEST`` = 요청이 그 순간 얼려 둔 투영(재분석으로 저장소 레코드가 교체된 경우).
    #: 화면이 두 출처를 같은 것으로 보이게 하지 않도록 행에 각인한다.
    analysis_source: str = "STORE"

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
            "analysis_source": self.analysis_source,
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
    analysis_source: str = "STORE",
) -> TradingScenarioView:
    if not isinstance(request, ScenarioEvaluationRequest):
        raise TradingScenarioViewError("request must be ScenarioEvaluationRequest")
    if analysis_source not in _ANALYSIS_SOURCES:
        raise TradingScenarioViewError("analysis_source must be STORE or PINNED_AT_REQUEST")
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
        analysis_source=analysis_source,
    )


def _closed_and_expired(request: ScenarioEvaluationRequest, now: datetime) -> bool:
    """True when the request can no longer act: terminal state **and** past its own validity.

    Anything the clock cannot prove (naive ``now``, unparseable ``valid_until``) stays False so the
    row keeps its error grade — the honest direction is "still a defect", never "quietly excused".
    """
    if request.state not in TERMINAL_EVALUATION_STATES or now.tzinfo is None:
        return False
    try:
        valid_until = datetime.fromisoformat(request.valid_until)
    except ValueError:
        return False
    return valid_until.tzinfo is not None and valid_until < now


def build_trading_scenario_views_section(
    requests: Iterable[ScenarioEvaluationRequest],
    *,
    analysis_items: Iterable[dict[str, Any]],
    now: datetime,
) -> dict[str, object]:
    analysis_rows = [item for item in analysis_items if isinstance(item, dict)]
    analyses = {
        (
            item.get("analysis_id"),
            item.get("revision"),
            item.get("evidence_set_id"),
        ): item
        for item in analysis_rows
    }
    symbols_on_file = {item.get("symbol") for item in analysis_rows}
    items: list[dict[str, object]] = []
    errors: list[dict[str, str]] = []
    # CompanyAnalysisStore 는 종목당 1파일을 덮어쓴다 — 재분석이 돌면 옛 analysis_id 는 사라진다.
    # 이미 만료·종결된 요청이 그 옛 신원을 pin 하고 있는 것은 계보 손상이 아니라 **지난 기록**이며,
    # 살아있는 요청(WATCHING 등)의 신원 부재만 실제 결함이다.  둘을 한 errors 배열에 섞으면 지난
    # 기록만으로 섹션이 BROKEN 이 되어 헤더가 "손상"이라 거짓말한다.  숨기지 않고 분류한다.
    # R3 이후: 요청이 ``pinned_analysis``(v2)를 들고 있으면 저장소 조회가 빗나가도 그 동결 투영으로
    # 렌더한다 — 아래 분류(errors/expired_lineage)에 남는 것은 그 투영조차 없는 **구 v1 기록**뿐이다.
    expired_lineage: list[dict[str, str]] = []
    for request in requests:
        analysis = analyses.get((
            request.analysis_id,
            request.analysis_revision,
            request.evidence_set_id,
        ))
        analysis_source = ANALYSIS_SOURCE_STORE
        if analysis is None and request.pinned_analysis is not None:
            # R3: 저장소 레코드는 재분석으로 교체됐지만 **그 순간의 근거는 요청에 얼려져 있다**.
            # 화면에서 행을 지우는 대신 얼린 투영으로 렌더하고 출처를 각인한다(숨김 아닌 해결).
            analysis = request.pinned_analysis
            analysis_source = ANALYSIS_SOURCE_PINNED
        if analysis is None:
            reason = (
                "ANALYSIS_ID_SUPERSEDED" if request.symbol in symbols_on_file
                else "ANALYSIS_ABSENT_FOR_SYMBOL"
            )
            if _closed_and_expired(request, now):
                expired_lineage.append({
                    "request_id": request.request_id,
                    "symbol": request.symbol,
                    "reason": reason,
                })
            else:
                errors.append({
                    "request_id": request.request_id,
                    "code": "ANALYSIS_IDENTITY_MISSING",
                    "detail": "exact analysis revision/evidence_set_id not present",
                })
            continue
        try:
            items.append(
                build_trading_scenario_view(
                    request, analysis=analysis, analysis_source=analysis_source,
                ).to_dict()
            )
        except TradingScenarioViewError as exc:
            errors.append({
                "request_id": request.request_id,
                "code": "SCENARIO_VIEW_INVALID",
                "detail": str(exc)[:300],
            })
    status = "PARTIAL" if items and errors else "BROKEN" if errors else "VALID" if items else "EMPTY"
    if items or errors:
        blank_reason = None
    elif expired_lineage:
        blank_reason = (
            "저장된 평가 시나리오가 모두 만료·종결됐고, 그 근거 분석은 재분석으로 교체됐습니다."
        )
    else:
        blank_reason = "자동매매 평가 시나리오 없음."
    return {
        "status": status,
        "count": len(items),
        "items": items,
        "errors": errors,
        "expired_lineage": expired_lineage,
        "blank_reason": blank_reason,
    }


__all__ = [
    "ANALYSIS_SOURCE_PINNED",
    "ANALYSIS_SOURCE_STORE",
    "TradingScenarioView",
    "TradingScenarioViewError",
    "build_trading_scenario_view",
    "build_trading_scenario_views_section",
]
