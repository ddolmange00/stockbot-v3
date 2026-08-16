"""Identity-only InstrumentWorkspace projection for human and machine consumers.

The workspace never owns company facts, bars, scenarios, or positions.  It only records exact
references into their owning stores.  Same-symbol fallback is deliberately rejected whenever a
revision-bearing relationship is available.
"""
from __future__ import annotations

import hashlib
import json
from collections.abc import Iterable
from dataclasses import dataclass
from typing import Any


@dataclass(frozen=True)
class AnalysisReference:
    analysis_id: str
    analysis_revision: str
    evidence_set_id: str

    def to_dict(self) -> dict[str, str]:
        return {
            "analysis_id": self.analysis_id,
            "analysis_revision": self.analysis_revision,
            "evidence_set_id": self.evidence_set_id,
        }


@dataclass(frozen=True)
class InstrumentWorkspace:
    workspace_id: str
    symbol: str
    market: str
    pit_cutoff: str
    analysis_ref: AnalysisReference
    chart_ref: dict[str, object] | None
    candidate_ref: dict[str, object] | None
    watchlist_ref: dict[str, object] | None
    scenario_refs: tuple[dict[str, object], ...]
    position_refs: tuple[dict[str, object], ...]

    def to_dict(self) -> dict[str, object]:
        return {
            "workspace_id": self.workspace_id,
            "symbol": self.symbol,
            "market": self.market,
            "pit_cutoff": self.pit_cutoff,
            "analysis_ref": self.analysis_ref.to_dict(),
            "chart_ref": self.chart_ref,
            "candidate_ref": self.candidate_ref,
            "watchlist_ref": self.watchlist_ref,
            "scenario_refs": list(self.scenario_refs),
            "position_refs": list(self.position_refs),
        }


def _text(row: dict[str, Any], key: str) -> str | None:
    value = row.get(key)
    return value if isinstance(value, str) and value.strip() else None


def _analysis_market(analysis: dict[str, Any]) -> tuple[str | None, str | None]:
    pit_cutoff = None
    for view_name in ("quick", "full"):
        view = analysis.get(view_name)
        if not isinstance(view, dict):
            continue
        pit_cutoff = pit_cutoff or _text(view, "pit_cutoff")
        market = view.get("market_snapshot")
        if isinstance(market, dict):
            bar = _text(market, "bar_revision")
            if bar is not None:
                return bar, pit_cutoff
    return None, pit_cutoff


def _error(errors: list[dict[str, str]], symbol: str, code: str, detail: str) -> None:
    errors.append({"symbol": symbol, "code": code, "detail": detail[:300]})


def _warning(warnings: list[dict[str, str]], symbol: str, code: str, detail: str) -> None:
    warnings.append({"symbol": symbol, "code": code, "detail": detail[:300]})


def _workspace_id(payload: dict[str, object]) -> str:
    encoded = json.dumps(payload, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return "workspace_" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


def build_instrument_workspace_section(
    *,
    analysis_items: Iterable[dict[str, Any]],
    chart_items: Iterable[dict[str, Any]],
    candidate_rows: Iterable[dict[str, Any]],
    watchlist_rows: Iterable[dict[str, Any]],
    scenario_rows: Iterable[dict[str, Any]],
    position_rows: Iterable[dict[str, Any]],
) -> dict[str, object]:
    """Build one reference workspace per valid CompanyAnalysis anchor."""
    charts = tuple(row for row in chart_items if isinstance(row, dict))
    candidates = tuple(row for row in candidate_rows if isinstance(row, dict))
    watchlist = tuple(row for row in watchlist_rows if isinstance(row, dict))
    scenarios = tuple(row for row in scenario_rows if isinstance(row, dict))
    positions = tuple(row for row in position_rows if isinstance(row, dict))
    errors: list[dict[str, str]] = []
    warnings: list[dict[str, str]] = []
    workspaces: list[InstrumentWorkspace] = []

    for analysis in analysis_items:
        if not isinstance(analysis, dict):
            continue
        symbol = _text(analysis, "symbol")
        market = _text(analysis, "market")
        analysis_id = _text(analysis, "analysis_id")
        analysis_revision = _text(analysis, "revision")
        evidence_set_id = _text(analysis, "evidence_set_id")
        bar_revision, pit_cutoff = _analysis_market(analysis)
        if None in (symbol, market, analysis_id, analysis_revision, evidence_set_id, pit_cutoff):
            _error(errors, symbol or "UNKNOWN", "ANALYSIS_IDENTITY_MISSING", "analysis anchor incomplete")
            continue
        assert symbol is not None and market is not None
        assert analysis_id is not None and analysis_revision is not None
        assert evidence_set_id is not None and pit_cutoff is not None

        chart_ref = None
        if bar_revision is not None:
            exact_charts = [
                row for row in charts
                if _text(row, "bar_set_id") == bar_revision
                and _text(row, "symbol") == symbol
                and _text(row, "market") == market
            ]
            if len(exact_charts) == 1:
                chart_ref = {"bar_set_id": bar_revision}
            else:
                _error(
                    errors, symbol, "CHART_REVISION_MISSING",
                    f"exact chart {bar_revision} not present" if not exact_charts
                    else f"exact chart {bar_revision} is ambiguous",
                )

        same_symbol_candidates = [row for row in candidates if _text(row, "symbol") == symbol]
        exact_candidates = [
            row for row in same_symbol_candidates
            if bar_revision is not None and _text(row, "bar_revision") == bar_revision
        ]
        candidate_ref = None
        if len(exact_candidates) == 1:
            row = exact_candidates[0]
            candidate_ref = {
                "candidate_id": _text(row, "candidate_id"),
                "scan_run_id": _text(row, "scan_run_id"),
                "candidate_pit_cutoff": (
                    _text(row, "scan_price_as_of") or _text(row, "pit_cutoff")
                ),
                "bar_revision": bar_revision,
                "match_set_id": (
                    _text(row["scenario_match_set"], "match_set_id")
                    if isinstance(row.get("scenario_match_set"), dict) else None
                ),
            }
            if candidate_ref["candidate_id"] is None or candidate_ref["scan_run_id"] is None:
                candidate_ref = None
                _error(errors, symbol, "CANDIDATE_IDENTITY_MISSING", "exact-bar candidate lacks identity")
        elif len(exact_candidates) > 1:
            _error(
                errors, symbol, "CANDIDATE_REVISION_AMBIGUOUS",
                f"multiple candidates pin analysis bar {bar_revision or 'MISSING'}",
            )
        elif same_symbol_candidates:
            # A CompanyAnalysis can be refreshed manually long after the scanner produced its
            # candidate.  Same symbol + a different immutable bar revision is therefore normal
            # temporal coexistence, not damaged lineage.  Keep the strict no-fallback contract by
            # leaving candidate_ref empty, but expose the non-link as a warning so the section
            # health does not claim that otherwise valid research data is corrupt.
            _warning(
                warnings, symbol, "CANDIDATE_NOT_PINNED",
                f"latest candidate does not pin analysis bar {bar_revision or 'MISSING'}",
            )

        active_memberships = [
            row for row in watchlist
            if _text(row, "symbol") == symbol and row.get("active", True) is True
        ]
        watchlist_ref = None
        if len(active_memberships) == 1:
            row = active_memberships[0]
            watchlist_ref = {
                "active": True,
                "registered_at": row.get("registered_at"),
                "classification": row.get("classification"),
                "action_state": row.get("action_state"),
                "registration_provenance": (
                    row.get("registration_provenance")
                    if isinstance(row.get("registration_provenance"), dict) else None
                ),
            }
        elif len(active_memberships) > 1:
            _error(errors, symbol, "WATCHLIST_MEMBERSHIP_AMBIGUOUS", "multiple active memberships")

        scenario_refs: list[dict[str, object]] = []
        for row in scenarios:
            if _text(row, "symbol") != symbol:
                continue
            if (
                candidate_ref is not None
                and _text(row, "candidate_id") != candidate_ref["candidate_id"]
            ):
                _error(
                    errors, symbol, "SCENARIO_CANDIDATE_MISMATCH",
                    "scenario candidate_id differs from exact workspace candidate",
                )
                continue
            if _text(row, "evidence_set_id") != evidence_set_id:
                _error(errors, symbol, "SCENARIO_EVIDENCE_MISMATCH", "scenario evidence_set_id differs")
                continue
            if (
                _text(row, "analysis_id") != analysis_id
                or _text(row, "analysis_revision") != analysis_revision
            ):
                _error(errors, symbol, "SCENARIO_ANALYSIS_MISMATCH", "scenario analysis revision differs")
                continue
            if bar_revision is None or _text(row, "bar_revision") != bar_revision:
                _error(errors, symbol, "SCENARIO_BAR_MISMATCH", "scenario bar revision differs")
                continue
            trading_view_id = _text(row, "trading_scenario_view_id")
            if trading_view_id is None:
                _error(
                    errors, symbol, "TRADING_SCENARIO_VIEW_MISSING",
                    "exact scenario has no TradingScenarioView reference",
                )
                continue
            scenario_refs.append({
                "request_id": _text(row, "request_id"),
                "trading_scenario_view_id": trading_view_id,
                "scenario_id": _text(row, "scenario_id"),
                "scenario_revision": _text(row, "scenario_revision"),
                "state": row.get("state"),
            })

        scenario_keys = {
            (row["scenario_id"], row["scenario_revision"])
            for row in scenario_refs
            if row["scenario_id"] is not None and row["scenario_revision"] is not None
        }
        position_refs: list[dict[str, object]] = []
        for row in positions:
            if _text(row, "symbol") != symbol:
                continue
            lane = _text(row, "_position_lane") or _text(row, "ownership") or "BOT_SHADOW"
            position_id = _text(row, "position_id") or _text(row, "trade_id") or _text(row, "run_id")
            if lane == "MANUAL_EXTERNAL":
                position_refs.append({
                    "position_id": position_id,
                    "lane": lane,
                    "link_status": "EXTERNAL_UNLINKED",
                    "originating_scenario_id": None,
                    "originating_scenario_revision": None,
                    "bar_revision": None,
                })
                continue
            scenario_key = (
                _text(row, "originating_scenario_id"),
                _text(row, "originating_scenario_revision"),
            )
            if scenario_key not in scenario_keys or _text(row, "bar_revision") != bar_revision:
                _error(
                    errors, symbol, "POSITION_SCENARIO_MISMATCH",
                    "bot position does not pin an accepted workspace scenario/bar revision",
                )
                continue
            position_refs.append({
                "position_id": position_id,
                "lane": lane,
                "link_status": "PINNED",
                "originating_scenario_id": scenario_key[0],
                "originating_scenario_revision": scenario_key[1],
                "bar_revision": bar_revision,
            })

        identity_payload: dict[str, object] = {
            "symbol": symbol,
            "market": market,
            "analysis_id": analysis_id,
            "analysis_revision": analysis_revision,
            "evidence_set_id": evidence_set_id,
            "bar_revision": bar_revision,
            "candidate_ref": candidate_ref,
            "scenario_refs": scenario_refs,
            "position_refs": position_refs,
        }
        workspaces.append(InstrumentWorkspace(
            workspace_id=_workspace_id(identity_payload),
            symbol=symbol,
            market=market,
            pit_cutoff=pit_cutoff,
            analysis_ref=AnalysisReference(analysis_id, analysis_revision, evidence_set_id),
            chart_ref=chart_ref,
            candidate_ref=candidate_ref,
            watchlist_ref=watchlist_ref,
            scenario_refs=tuple(scenario_refs),
            position_refs=tuple(position_refs),
        ))

    status = "PARTIAL" if workspaces and errors else "BROKEN" if errors else "VALID" if workspaces else "EMPTY"
    return {
        "status": status,
        "count": len(workspaces),
        "items": [item.to_dict() for item in workspaces],
        "errors": errors,
        "warnings": warnings,
        "blank_reason": "저장된 종목분석 없음." if not workspaces and not errors else None,
    }


__all__ = [
    "AnalysisReference",
    "InstrumentWorkspace",
    "build_instrument_workspace_section",
]
