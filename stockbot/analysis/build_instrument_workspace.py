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
from datetime import datetime
from typing import Any

from stockbot.analysis.analyze_symbol_jobs import CandidateAnalysisPin
from stockbot.analysis.daily_analysis_basis import verify_completed_daily_derivation
from stockbot.shared.contracts.chart_series import ChartSeries
from stockbot.shared.contracts.company_analysis import TECHNICALS_REFILL_MARK, MarketSnapshot


class _CandidateInputNotPreserved(ValueError):
    pass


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
    candidate_input_ref: dict[str, object] | None = None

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
            **({"candidate_input_ref": self.candidate_input_ref} if self.candidate_input_ref is not None else {}),
        }


def _text(row: dict[str, Any], key: str) -> str | None:
    value = row.get(key)
    return value if isinstance(value, str) and value.strip() else None


def _analysis_market(analysis: dict[str, Any]) -> tuple[str | None, str | None, dict[str, Any] | None]:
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
                return bar, pit_cutoff, market
    return None, pit_cutoff, None


def _candidate_input_reference(
    snapshot: dict[str, Any], *, symbol: str, market: str, pit_cutoff: str,
    archive: dict[str, ChartSeries], candidates: tuple[dict[str, Any], ...],
) -> dict[str, object]:
    """Original research inputs, separately from exact trading-candidate refs.

    An archive body proves the raw→completed membership and values. A display
    index or same-symbol candidate alone cannot make this relationship ready.
    """
    parsed = MarketSnapshot.from_dict(snapshot)
    source = parsed.candidate_source
    basis = parsed.daily_basis
    if source is None or source.input_document is None or basis is None:
        raise _CandidateInputNotPreserved("candidate input document was not preserved")
    pin = CandidateAnalysisPin.from_dict(json.loads(source.input_document))
    if pin.to_dict() != json.loads(source.input_document):
        raise ValueError("candidate input document has unknown or altered pin fields")
    cutoff = _parsed_utc(pit_cutoff)
    price_clock = _parsed_utc(pin.current_price_asof)
    if market != "KR" or cutoff is None or price_clock is None or price_clock > cutoff:
        raise ValueError("candidate original input market/analysis cutoff mismatch")
    if basis.status == "NOT_READY":
        raise LookupError(f"completed daily input not ready: {basis.blank_reason}")
    raw = archive.get(pin.bar_revision)
    child = archive.get(parsed.bar_revision)
    if raw is None or child is None:
        raise LookupError("candidate input raw/completed archive body missing")
    if raw.symbol != symbol or raw.market != market:
        raise ValueError("candidate original archive identity mismatch")
    verify_completed_daily_derivation(raw, child, basis)
    rows = [row for row in candidates
            if _text(row, "candidate_id") == pin.candidate_id
            and _text(row, "symbol") == symbol]
    lookup = "NOT_PRESENT"
    if len(rows) > 1:
        lookup = "AMBIGUOUS"
    elif rows:
        row = rows[0]
        lookup = "MATCHED_ORIGIN_IDENTITY" if (
            _text(row, "scan_run_id") == pin.scan_run_id
            and _text(row, "bar_revision") == pin.bar_revision
            and _parsed_utc(_text(row, "scan_price_as_of") or _text(row, "pit_cutoff"))
            == _parsed_utc(pin.candidate_pit_cutoff)
            and (_text(row, "market") in {None, market})
        ) else "DIFFERENT_ORIGIN_INPUTS"
    return {
        "schema_version": "candidate_input_reference.v1",
        "candidate_id": pin.candidate_id, "scan_run_id": pin.scan_run_id,
        "candidate_pit_cutoff": pin.candidate_pit_cutoff,
        "input_revision": source.input_revision,
        "source_bar_revision": pin.bar_revision,
        "analysis_bar_revision": parsed.bar_revision,
        "daily_basis_revision": basis.revision,
        "price_as_of": pin.current_price_asof,
        "interpretation": source.interpretation,
        "relation": "ORIGINAL_INPUT_TO_COMPLETED_RESEARCH",
        "archive_membership": "VERIFIED",
        "calendar_evidence": "RECORDED_PRODUCER_RECEIPT_NOT_REOBSERVED",
        "display_candidate_status": lookup,
    }


def _error(errors: list[dict[str, str]], symbol: str, code: str, detail: str) -> None:
    errors.append({"symbol": symbol, "code": code, "detail": detail[:300]})


def _warning(warnings: list[dict[str, str]], symbol: str, code: str, detail: str) -> None:
    warnings.append({"symbol": symbol, "code": code, "detail": detail[:300]})


def _parsed_utc(value: str | None) -> datetime | None:
    """Parse a stored ISO timestamp.  Naive/unparseable values stay unknown (never assumed UTC)."""
    if value is None:
        return None
    try:
        parsed = datetime.fromisoformat(value)
    except ValueError:
        return None
    return parsed if parsed.tzinfo is not None else None


def _scan_origin(candidate_id: str | None) -> tuple[str, str] | None:
    """Split the single candidate_id shape both markets emit: ``<scan_run_id>:<symbol>``.

    Producers = stockbot/app/scan/scan_orchestrator.py and
    stockbot/shared/observe/us_candidate_writer.py.  Anything that does not parse is treated as unknown
    lineage by the caller, not as temporal coexistence.
    """
    if candidate_id is None:
        return None
    scan_run_id, separator, candidate_symbol = candidate_id.rpartition(":")
    if not separator or not scan_run_id or not candidate_symbol:
        return None
    return scan_run_id, candidate_symbol


def _created_before(row: dict[str, Any], analysis_cutoff: datetime | None) -> bool:
    """True only when the scenario provably predates the analysis anchor now on file."""
    created_at = _parsed_utc(_text(row, "created_at"))
    return analysis_cutoff is not None and created_at is not None and created_at <= analysis_cutoff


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
    chart_series: Iterable[ChartSeries] = (),
) -> dict[str, object]:
    """Build one reference workspace per valid CompanyAnalysis anchor."""
    charts = tuple(row for row in chart_items if isinstance(row, dict))
    candidates = tuple(row for row in candidate_rows if isinstance(row, dict))
    watchlist = tuple(row for row in watchlist_rows if isinstance(row, dict))
    scenarios = tuple(row for row in scenario_rows if isinstance(row, dict))
    positions = tuple(row for row in position_rows if isinstance(row, dict))
    archive: dict[str, ChartSeries] = {}
    ambiguous_archive: set[str] = set()
    for series in chart_series:
        if not isinstance(series, ChartSeries):
            continue
        if series.bar_set_id in archive:
            ambiguous_archive.add(series.bar_set_id)
        else:
            archive[series.bar_set_id] = series
    for key in ambiguous_archive:
        archive.pop(key)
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
        bar_revision, pit_cutoff, snapshot = _analysis_market(analysis)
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

        same_symbol_candidates = [row for row in candidates if _text(row, "symbol") == symbol
                                  and _text(row, "market") in {None, market}]
        candidate_source = snapshot.get("candidate_source") if snapshot is not None else None
        candidate_input_ref = None
        if isinstance(candidate_source, dict):
            try:
                candidate_input_ref = _candidate_input_reference(
                    snapshot, symbol=symbol, market=market, pit_cutoff=pit_cutoff,
                    archive=archive, candidates=candidates,
                )
            except _CandidateInputNotPreserved as exc:
                _warning(warnings, symbol, "CANDIDATE_INPUT_NOT_PRESERVED", str(exc))
            except LookupError as exc:
                _warning(warnings, symbol, "CANDIDATE_INPUT_NOT_READY", str(exc))
            except (TypeError, ValueError, KeyError) as exc:
                _error(errors, symbol, "CANDIDATE_INPUT_LINEAGE_INVALID", str(exc))
        elif candidate_source is not None:
            _error(errors, symbol, "CANDIDATE_INPUT_LINEAGE_INVALID", "candidate source is not an object")
        exact_candidates = [
            row for row in same_symbol_candidates
            if bar_revision is not None and _text(row, "bar_revision") == bar_revision
            and (candidate_source is None or (
                isinstance(candidate_source, dict)
                and _text(row, "candidate_id") == _text(candidate_source, "candidate_id")
                and _text(row, "scan_run_id") == _text(candidate_source, "scan_run_id")
                and _parsed_utc(_text(row, "scan_price_as_of") or _text(row, "pit_cutoff"))
                == _parsed_utc(_text(candidate_source, "candidate_pit_cutoff"))
                and (candidate_source.get("schema_version") != "candidate_analysis_source.v2"
                     or candidate_input_ref is not None)
            ))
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
        # 시나리오 링크도 후보 링크와 같은 잣대를 쓴다: 같은 종목의 **더 이른** 스캔·분석을 pin 한
        # 것은 정상적 시간 공존이지 끊긴 계보가 아니다.  스캔은 매 회차 새 candidate_id 를 발급하고
        # (``f"{run_id}:{symbol}"``) 분석은 종목당 1파일을 덮어쓰므로, 어제 만든 시나리오가 오늘의
        # 신원과 다른 것은 구조상 정상이다.  no-fallback 계약은 그대로다 — 링크는 여전히 만들지
        # 않고(scenario_refs 미편입) 등급만 warning 이라 섹션이 "연구 데이터가 손상됐다"고
        # 거짓말하지 않는다.
        analysis_cutoff = _parsed_utc(pit_cutoff)
        for row in scenarios:
            if _text(row, "symbol") != symbol:
                continue
            row_candidate_id = _text(row, "candidate_id")
            if (
                candidate_ref is not None
                and row_candidate_id != candidate_ref["candidate_id"]
            ):
                origin = _scan_origin(row_candidate_id)
                if (
                    origin is not None
                    and origin[1] == symbol
                    and origin[0] != candidate_ref["scan_run_id"]
                ):
                    _warning(
                        warnings, symbol, "SCENARIO_FROM_EARLIER_SCAN",
                        f"scenario pins scan {origin[0]}; workspace candidate is from scan "
                        f"{candidate_ref['scan_run_id']}",
                    )
                else:
                    _error(
                        errors, symbol, "SCENARIO_CANDIDATE_MISMATCH",
                        "scenario candidate_id differs from exact workspace candidate",
                    )
                continue
            if _text(row, "evidence_set_id") != evidence_set_id:
                if _created_before(row, analysis_cutoff):
                    _warning(
                        warnings, symbol, "SCENARIO_FROM_EARLIER_ANALYSIS",
                        "scenario evidence_set_id predates the stored analysis revision",
                    )
                else:
                    _error(
                        errors, symbol, "SCENARIO_EVIDENCE_MISMATCH",
                        "scenario evidence_set_id differs",
                    )
                continue
            if (
                _text(row, "analysis_id") != analysis_id
                or _text(row, "analysis_revision") != analysis_revision
            ):
                if analysis_revision == f"{_text(row, 'analysis_revision')}{TECHNICALS_REFILL_MARK}":
                    # Same evidence set and pit_cutoff (checked above); the stored revision only
                    # added the technicals derived from the same pinned bars afterwards. The
                    # scenario pins the analysis as it was before that: earlier, not broken.
                    _warning(
                        warnings, symbol, "SCENARIO_FROM_PRE_REFILL_ANALYSIS",
                        "scenario pins the analysis before its technicals were refilled",
                    )
                elif _created_before(row, analysis_cutoff):
                    _warning(
                        warnings, symbol, "SCENARIO_FROM_EARLIER_ANALYSIS",
                        "scenario analysis revision predates the stored analysis revision",
                    )
                else:
                    _error(
                        errors, symbol, "SCENARIO_ANALYSIS_MISMATCH",
                        "scenario analysis revision differs",
                    )
                continue
            if bar_revision is None or _text(row, "bar_revision") != bar_revision:
                # 장중 재스캔이 봉 캐시를 갱신하면 bar_revision 이 바뀐다(2026-09-08 실측 755건) —
                # 시나리오가 그 이전 봉을 pin 한 것은 시간 공존이지 손상이 아니다(§3-K: 후보·분석
                # 링크와 같은 판정). 링크는 여전히 넣지 않는다(no-fallback), 등급만 warning.
                _warning(
                    warnings, symbol, "SCENARIO_FROM_EARLIER_BARS",
                    "scenario bar revision differs from the current bar set",
                )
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
            **({"candidate_input_ref": candidate_input_ref} if candidate_input_ref is not None else {}),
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
            candidate_input_ref=candidate_input_ref,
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
