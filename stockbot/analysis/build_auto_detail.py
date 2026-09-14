"""Pure AUTO list/detail projections from durable evaluation requests and pinned positions."""
from __future__ import annotations

import math
from collections.abc import Iterable
from typing import Any

from stockbot.analysis.nominate_candidate import ScenarioEvaluationRequest

_LANES = ("REQUESTED", "WATCHING", "READY", "ENTERED", "REJECTED", "EXPIRED", "INVALIDATED")


def _mark_view(mark: object, entry_band: tuple[float, float]) -> dict[str, object]:
    if not isinstance(mark, dict):
        return {"current_price": None, "price_asof": None, "price_health": "MISSING",
                "distance_to_entry_pct": None}
    price = mark.get("price")
    valid = (isinstance(price, (int, float)) and not isinstance(price, bool)
             and math.isfinite(float(price)) and float(price) > 0)
    if not valid:
        return {"current_price": None, "price_asof": mark.get("asof"),
                "price_health": "MISSING", "distance_to_entry_pct": None}
    if mark.get("stale") is True:
        distance = None
        health = "STALE"
    else:
        lo, hi = entry_band
        current = float(price)
        anchor = lo if current < lo else hi if current > hi else current
        distance = (current - anchor) / anchor * 100.0
        health = "LIVE"
    return {"current_price": float(price), "price_asof": mark.get("asof"),
            "price_health": health, "distance_to_entry_pct": distance}


def _request_row(request: ScenarioEvaluationRequest, *, marks: dict[str, dict[str, Any]],
                 positions: list[dict[str, Any]]) -> dict[str, object]:
    position_present = any(
        row.get("originating_scenario_id") == request.scenario_id
        and row.get("originating_scenario_revision") == request.scenario_revision
        for row in positions if isinstance(row, dict)
    )
    return {
        "request_id": request.request_id, "symbol": request.symbol, "state": request.state.value,
        "candidate_id": request.candidate_id, "scan_run_id": request.scan_run_id,
        "analysis_id": request.analysis_id,
        "analysis_revision": request.analysis_revision, "match_set_id": request.match_set_id,
        "scenario_id": request.scenario_id, "scenario_revision": request.scenario_revision,
        "playbook": request.playbook, "entry_band": list(request.entry_band),
        "valid_until": request.valid_until,
        "supported_scenario_count": request.supported_scenario_count,
        "rejected_scenario_count": request.rejected_scenario_count,
        "position_present": position_present, "bar_revision": request.bar_revision,
        **_mark_view(marks.get(request.symbol), request.entry_band),
    }


def build_auto_section(requests: Iterable[ScenarioEvaluationRequest], *,
                       marks: dict[str, dict[str, Any]], positions: list[dict[str, Any]],
                       errors: Iterable[tuple[str, str]] = ()) -> dict[str, object]:
    error_rows = tuple(errors)
    lanes = {name: {"status": "SUPPORTED", "items": []} for name in _LANES}
    ordered = sorted(requests, key=lambda item: (item.created_at, item.request_id), reverse=True)
    for request in ordered:
        lanes[request.state.value]["items"].append(
            _request_row(request, marks=marks, positions=positions)
        )
    for name in ("ENTERED", "INVALIDATED"):
        if not lanes[name]["items"]:
            lanes[name] = {
                "status": "UNSUPPORTED",
                "items": [],
                "missing_capability": "durable scenario terminal transition producer",
            }
    status = "PARTIAL" if ordered and error_rows else "BROKEN" if error_rows else "VALID"
    return {
        "status": status, "count": len(ordered), "lanes": lanes,
        "errors": [{"file": name, "error": detail} for name, detail in error_rows],
        "blank_reason": "지정된 자동매매 평가 후보 없음." if not ordered else None,
    }


def build_auto_detail(request_id: str, requests: Iterable[ScenarioEvaluationRequest], *,
                      positions: list[dict[str, Any]],
                      marks: dict[str, dict[str, Any]] | None = None) -> dict[str, object]:
    all_requests = list(requests)
    selected = next((item for item in all_requests if item.request_id == request_id), None)
    if selected is None:
        raise KeyError(f"evaluation request not found: {request_id}")
    cohort = [item for item in all_requests if item.candidate_id == selected.candidate_id
              and item.match_set_id == selected.match_set_id]
    winner_candidates: list[tuple[str, str, ScenarioEvaluationRequest]] = []
    for item in cohort:
        if item.state.value not in {"ENTERED", "READY"}:
            continue
        event_at = next(
            (event.at for event in item.timeline if event.to_state.value in {"READY", "ENTERED"}),
            item.created_at,
        )
        winner_candidates.append((event_at, item.request_id, item))
    winner = min(winner_candidates, default=None, key=lambda row: row[:2])
    winner_request = winner[2] if winner is not None else None
    position = next((row for row in positions if isinstance(row, dict)
                     and row.get("originating_scenario_id") == selected.scenario_id
                     and row.get("originating_scenario_revision") == selected.scenario_revision), None)
    market_mark = _mark_view((marks or {}).get(selected.symbol), selected.entry_band)
    return {
        "request_id": selected.request_id, "symbol": selected.symbol,
        "execution_group_id": f"{selected.candidate_id}:{selected.match_set_id}",
        "selected_scenario": {
            "scenario_id": selected.scenario_id, "scenario_revision": selected.scenario_revision,
            "playbook": selected.playbook, "entry_band": list(selected.entry_band),
            "legs": [item.to_dict() for item in selected.legs],
            "planned_stop": selected.stop, "planned_target": selected.target,
            "invalidation_predicates": list(selected.invalidation_predicates),
        },
        "scenario_cohort": [{
            "request_id": item.request_id, "scenario_id": item.scenario_id,
            "scenario_revision": item.scenario_revision, "playbook": item.playbook,
            "state": item.state.value, "entry_band": list(item.entry_band),
            "suppressed": winner_request is not None and item.request_id != winner_request.request_id,
            "suppression_reason": (
                f"suppressed by first {winner_request.state.value} scenario {winner_request.scenario_id}"
                if winner_request is not None and item.request_id != winner_request.request_id else None
            ),
        } for item in cohort],
        "winner_request_id": winner_request.request_id if winner_request is not None else None,
        "winner_reason": (
            f"first scenario to reach {winner_request.state.value}"
            if winner_request is not None else "no scenario has reached READY"
        ),
        "position": dict(position) if position is not None else None,
        "position_status": "PINNED" if position is not None else "NOT_ENTERED",
        "market_mark": market_mark,
        "timeline": [event.to_dict() for event in selected.timeline],
    }


def build_evaluation_event_sections(
    requests: Iterable[ScenarioEvaluationRequest],
) -> dict[str, list[dict[str, object]]]:
    """Project only durable evaluation events; never infer changes from current queue state."""
    candidate_transitions: list[dict[str, object]] = []
    scenario_transitions: list[dict[str, object]] = []
    candidate_results: list[dict[str, object]] = []
    scenario_results: list[dict[str, object]] = []
    terminal = {"ENTERED", "REJECTED", "EXPIRED", "INVALIDATED"}
    for request in requests:
        for event in request.timeline:
            base = {
                "request_id": request.request_id, "symbol": request.symbol,
                "candidate_id": request.candidate_id, "scenario_id": request.scenario_id,
                "scenario_revision": request.scenario_revision,
                **event.to_dict(),
            }
            scenario_transitions.append(base)
            if event.to_state.value == "REQUESTED":
                candidate_transitions.append(base)
            if event.to_state.value in terminal:
                scenario_results.append(base)
                candidate_results.append(base)
    return {
        "candidate_transition_events": candidate_transitions,
        "scenario_transition_events": scenario_transitions,
        "candidate_result_events": candidate_results,
        "scenario_result_events": scenario_results,
    }


__all__ = ["build_auto_detail", "build_auto_section", "build_evaluation_event_sections"]
