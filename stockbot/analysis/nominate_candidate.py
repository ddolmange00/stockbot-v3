"""Durable operator nomination into scenario evaluation; this module cannot create orders."""
from __future__ import annotations

import math
import uuid
from collections.abc import Mapping
from copy import deepcopy
from dataclasses import dataclass, replace
from datetime import datetime
from enum import StrEnum
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.company_analysis import AnalysisReprocessingReceipt
from stockbot.shared.contracts.daily_analysis_basis import DailyAnalysisBasis
from stockbot.shared.contracts.scenario_match import (
    ScenarioLeg,
    ScenarioMatchContractError,
    ScenarioMatchStatus,
    parse_scenario_match_set,
)
from stockbot.shared.paths import scenario_evaluation_path, scenario_evaluations_dir
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.time_utils import MARKET_TIMEZONES, market_trading_date

SCHEMA_VERSION = "scenario_evaluation.v2"
#: 판독 호환 스키마.  ``v2`` 는 ``pinned_analysis``(요청 시점 분석 투영)를 추가했을 뿐이라 ``v1``
#: 기록은 그대로 읽힌다(``pinned_analysis=None`` → 소비자는 지난 기록으로 분류).  구 기록을 거부하면
#: 이미 영속된 평가 요청이 통째로 판독 불가가 되므로 버전 상수는 **쓰기**만 올린다.
SUPPORTED_SCHEMA_VERSIONS = frozenset({"scenario_evaluation.v1", SCHEMA_VERSION})
ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT = "analysis_candidate_consistency.v3.reprocessing_availability"

#: ``pinned_analysis`` 의 신원 키(요청 필드와 1:1 대조 대상).
PINNED_ANALYSIS_IDENTITY_KEYS = ("symbol", "analysis_id", "revision", "evidence_set_id")
#: 동결하는 구획 건강 행 상한.  분석 1건의 구획 수는 십수 개지만 손상 문서가 요청 파일을 부풀리지
#: 못하게 상한을 둔다(초과분은 잘리고, 잘렸다는 사실은 ``section_health_truncated`` 로 남는다).
PINNED_ANALYSIS_MAX_SECTION_ROWS = 64


class EvaluationRequestError(ValueError):
    pass


class EvaluationRequestState(StrEnum):
    REQUESTED = "REQUESTED"
    WATCHING = "WATCHING"
    READY = "READY"
    ENTERED = "ENTERED"
    REJECTED = "REJECTED"
    EXPIRED = "EXPIRED"
    INVALIDATED = "INVALIDATED"


TERMINAL_EVALUATION_STATES = frozenset({
    EvaluationRequestState.ENTERED,
    EvaluationRequestState.REJECTED,
    EvaluationRequestState.EXPIRED,
    EvaluationRequestState.INVALIDATED,
})
_LEGAL = {
    EvaluationRequestState.REQUESTED: frozenset({
        EvaluationRequestState.WATCHING, EvaluationRequestState.REJECTED,
        EvaluationRequestState.EXPIRED, EvaluationRequestState.INVALIDATED,
    }),
    EvaluationRequestState.WATCHING: frozenset({
        EvaluationRequestState.READY, EvaluationRequestState.REJECTED,
        EvaluationRequestState.EXPIRED, EvaluationRequestState.INVALIDATED,
    }),
    EvaluationRequestState.READY: frozenset({
        EvaluationRequestState.ENTERED, EvaluationRequestState.REJECTED,
        EvaluationRequestState.EXPIRED, EvaluationRequestState.INVALIDATED,
    }),
}


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise EvaluationRequestError(f"{name} is required")
    return value


def project_pinned_analysis(analysis: Mapping[str, Any]) -> dict[str, Any]:
    """요청 시점 분석 문서 → 표시와 시각 검증에 필요한 최소 동결 투영.

    ``CompanyAnalysisStore`` 는 내용 주소별 과거 판본을 보존하지만 표면의 current 조회는 최신
    분석만 나열한다. 요청 시점 신원/구획 건강과 market/PIT/완료 basis/보정 영수증을 얼려 두면
    current가 바뀐 뒤에도 그 당시 행을 표시하고 새 승인에서 같은 시각 검사를 반복할 수 있다.

    재무/수급/가격 값/전체 후보 원문은 복사하지 않는다. 정본 전문과 content ID의 독립 대조는
    원래 archive가 소유하며 이 투영은 전체 원문 검증을 대신하지 않는다.
    """
    rows: list[list[str]] = []
    truncated = False
    pair = _analysis_market_view(analysis)
    views = (pair[2],) if pair is not None else tuple(analysis.get(name) for name in ("quick", "full"))
    for view in views:
        if not isinstance(view, Mapping) or not isinstance(view.get("section_health"), list):
            continue
        for item in view["section_health"]:
            if not isinstance(item, (list, tuple)) or len(item) != 2:
                continue  # 손상 행은 지어내지 않고 버린다(등급 없는 구획 = 판정 불가)
            if len(rows) >= PINNED_ANALYSIS_MAX_SECTION_ROWS:
                truncated = True
                break
            rows.append([str(item[0]), str(item[1])])
        break
    projection: dict[str, Any] = {
        key: _text(analysis.get(key), f"pinned analysis {key}")
        for key in PINNED_ANALYSIS_IDENTITY_KEYS
    }
    projection["analysis_consistency_contract"] = ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT
    projection["quick"] = {"section_health": rows}
    # Freeze the facts needed to re-check decision-time consistency after a new analysis is
    # published. Do not copy prices/flows, financials, or the full candidate input document.
    if pair is not None:
        snapshot, _health, view = pair
        projection["market"] = analysis.get("market")
        projection["quick"]["market_snapshot"] = deepcopy({key: snapshot[key] for key in (
            "bar_revision", "analysis_bar_revision", "bar_revision_match", "price_as_of", "daily_basis",
        ) if key in snapshot})
        for key in ("pit_cutoff", "reprocessing"):
            if key in view:
                projection["quick"][key] = deepcopy(view[key])
    if truncated:
        projection["section_health_truncated"] = True
    return projection


def _parse_pinned_analysis(raw: object) -> dict[str, Any] | None:
    """영속 기록의 ``pinned_analysis`` 판독.  부재 = ``None``(구 기록), 비-객체 = 계약 위반."""
    if raw is None:
        return None
    if not isinstance(raw, dict):
        raise EvaluationRequestError("pinned_analysis must be an object")
    return dict(raw)


def _iso(value: object, name: str) -> str:
    text = _text(value, name)
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError as exc:
        raise EvaluationRequestError(f"{name} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise EvaluationRequestError(f"{name} must include timezone")
    return text


@dataclass(frozen=True)
class AnalysisCandidateConsistency:
    """Verdict on whether one stored analysis may back an approval row for one candidate.

    ``price_bars_health`` is carried out of the check so every consumer can **record** the
    human freshness label without letting it decide anything.
    """

    ok: bool
    code: str
    reason: str
    market: str | None = None
    bar_revision: str | None = None
    price_as_of: str | None = None
    price_bars_health: str | None = None
    contract_version: str = ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT


def _analysis_market_view(
    analysis: Mapping[str, Any],
) -> tuple[Mapping[str, Any], dict[str, str], Mapping[str, Any]] | None:
    """Return the first (market_snapshot, section_health) pair from the same analysis view.

    Reading the snapshot from ``quick`` and the health from ``full`` would pair a revision with
    another view's provenance, so both come from one view or the analysis is treated as missing.
    """
    for view_name in ("quick", "full"):
        view = analysis.get(view_name)
        if not isinstance(view, Mapping):
            continue
        snapshot = view.get("market_snapshot")
        if not isinstance(snapshot, Mapping) or not isinstance(
            snapshot.get("bar_revision"), str
        ):
            continue
        raw_health = view.get("section_health")
        health = {
            str(row[0]): str(row[1])
            for row in raw_health or ()
            if isinstance(row, (list, tuple)) and len(row) == 2
        } if isinstance(raw_health, (list, tuple)) else {}
        return snapshot, health, view
    return None


# 봉 집합 동일성이 증명된 match 값(stockbot.shared.contracts.chart_series.BarRevisionMatch) — 이 둘일 때만
# "분석 스냅샷이 후보 컷오프보다 이르다"를 stale 로 읽지 않는다.
_SAME_BARS_MATCHES = frozenset({"SAME_REVISION", "SAME_BAR_SET"})


def check_analysis_candidate_consistency(
    analysis: Mapping[str, Any],
    *,
    candidate_bar_revision: str,
    candidate_asof: str,
) -> AnalysisCandidateConsistency:
    """Single definition of "this analysis is exact for this candidate" (SSOT).

    Approval consistency is **bar identity plus decision-time identity**, not a freshness label:

    * The candidate pins one ``bar_revision``. That revision *is* the as-of of the decision, and
      the analysis was computed on top of those very bars, so equal revisions means the two
      records describe the same market state — that is the whole of consistency.
    * The analysis market snapshot must not be older than the candidate cutoff (it would then
      describe a state the scan had already moved past) and must fall on the same exchange
      trading day (a later session's snapshot is different-day evidence, not this decision's).

    ``price_bars`` health (LIVE/STALE by :data:`MARK_STALE_AFTER_SECONDS`) is a **human freshness
    label about wall-clock age of the mark**, not a statement about which bars were used.  The
    analysis worker is asynchronous by contract, so demanding LIVE demanded that a candidate-pinned
    analysis be produced within 300s of the scan cutoff while simultaneously demanding it reuse the
    scan's pinned bars — mutually unsatisfiable, which is why no approval row was ever produced.
    The label is returned for the record instead of gating.
    """
    pair = _analysis_market_view(analysis)
    if pair is None:
        return AnalysisCandidateConsistency(
            ok=False,
            code="ANALYSIS_MARKET_SNAPSHOT_MISSING",
            reason="analysis market bar revision is required",
        )
    snapshot, health, view = pair
    bar_revision = str(snapshot["bar_revision"])
    price_bars_health = health.get("price_bars")
    for name in ("quick", "full"):
        other = analysis.get(name)
        if isinstance(other, Mapping) and "reprocessing" in other and other["reprocessing"] != view.get("reprocessing"):
            return AnalysisCandidateConsistency(
                ok=False, code="ANALYSIS_REPROCESSING_VIEW_MISMATCH",
                reason="selected analysis view omits or differs from the correction receipt",
                bar_revision=bar_revision, price_bars_health=price_bars_health,
            )
    if "reprocessing" in view:
        try:
            correction = AnalysisReprocessingReceipt.from_dict(view["reprocessing"])
        except (TypeError, ValueError) as exc:
            return AnalysisCandidateConsistency(
                ok=False, code="ANALYSIS_REPROCESSING_INVALID", reason=str(exc),
                bar_revision=bar_revision, price_bars_health=price_bars_health,
            )
        if correction.schema_version == "analysis_reprocessing.v2":
            return AnalysisCandidateConsistency(
                ok=False, code="ANALYSIS_SOURCE_RESTORATION_RESEARCH_ONLY",
                reason="retrospective source restoration requires a fresh strategy analysis; it cannot qualify a candidate",
                bar_revision=bar_revision, price_bars_health=price_bars_health,
            )
    # New producers retain the raw revision when completion is unavailable. Equality of that
    # raw ID must never turn their explicit NOT_READY receipt into usable completed evidence.
    # Historical producers without a receipt keep their existing identity checks.
    if "daily_basis" in snapshot:
        try:
            basis = DailyAnalysisBasis.from_dict(snapshot["daily_basis"])
            if basis.market != analysis.get("market"):
                raise ValueError("completed daily basis market differs from analysis")
            if basis.status == "NOT_READY":
                return AnalysisCandidateConsistency(
                    ok=False, code="DAILY_BASIS_NOT_READY",
                    reason=basis.blank_reason or "completed daily evidence is not ready",
                    bar_revision=bar_revision, price_bars_health=price_bars_health,
                )
            if any(reason == "CALENDAR_UNKNOWN" for _, reason in basis.exclusions):
                raise ValueError("completed daily basis contains unknown session boundaries")
            if basis.completed_bar_revision != snapshot.get("analysis_bar_revision", bar_revision):
                raise ValueError("completed daily basis differs from analysis bar revision")
        except (AttributeError, KeyError, TypeError, ValueError) as exc:
            return AnalysisCandidateConsistency(
                ok=False, code="DAILY_BASIS_INVALID", reason=str(exc),
                bar_revision=bar_revision, price_bars_health=price_bars_health,
            )
    if bar_revision != candidate_bar_revision:
        return AnalysisCandidateConsistency(
            ok=False,
            code="BAR_REVISION_MISMATCH",
            reason="analysis bar revision does not match candidate bar revision",
            bar_revision=bar_revision,
            price_bars_health=price_bars_health,
        )
    if price_bars_health is None:
        return AnalysisCandidateConsistency(
            ok=False,
            code="PRICE_BARS_HEALTH_MISSING",
            reason="analysis price_bars health is required",
            bar_revision=bar_revision,
        )
    market = analysis.get("market")
    if not isinstance(market, str) or market not in MARKET_TIMEZONES:
        return AnalysisCandidateConsistency(
            ok=False,
            code="ANALYSIS_MARKET_UNSUPPORTED",
            reason="analysis market is required for the trading-day comparison",
            bar_revision=bar_revision,
            price_bars_health=price_bars_health,
        )
    price_as_of = snapshot.get("price_as_of")
    try:
        analysis_at = datetime.fromisoformat(_iso(price_as_of, "analysis price_as_of"))
        candidate_at = datetime.fromisoformat(_iso(candidate_asof, "candidate as-of"))
    except EvaluationRequestError as exc:
        return AnalysisCandidateConsistency(
            ok=False,
            code="PRICE_AS_OF_INVALID",
            reason=str(exc),
            market=market,
            bar_revision=bar_revision,
            price_bars_health=price_bars_health,
        )
    common = {
        "market": market,
        "bar_revision": bar_revision,
        "price_as_of": str(price_as_of),
        "price_bars_health": price_bars_health,
    }
    if "pit_cutoff" in view:
        try:
            information_cutoff = datetime.fromisoformat(_iso(view["pit_cutoff"], "analysis PIT cutoff"))
        except EvaluationRequestError as exc:
            return AnalysisCandidateConsistency(
                ok=False, code="ANALYSIS_PIT_INVALID", reason=str(exc), **common,
            )
        if information_cutoff > candidate_at:
            return AnalysisCandidateConsistency(
                ok=False, code="ANALYSIS_PIT_AFTER_CANDIDATE",
                reason="analysis information cutoff follows the candidate decision cutoff", **common,
            )
    if "reprocessing" in view:
        try:
            receipt = AnalysisReprocessingReceipt.from_dict(view["reprocessing"])
            original_cutoff = datetime.fromisoformat(_iso(view.get("pit_cutoff"), "analysis PIT cutoff"))
            corrected_at = datetime.fromisoformat(receipt.reprocessed_at.replace("Z", "+00:00"))
            if ("daily_basis" not in snapshot or receipt.basis_revision != basis.revision
                    or receipt.parent_analysis_id == analysis.get("analysis_id")
                    or corrected_at < original_cutoff):
                raise ValueError("reprocessing receipt differs from the analysis basis/parent/clock")
        except (AttributeError, KeyError, TypeError, ValueError) as exc:
            return AnalysisCandidateConsistency(
                ok=False, code="ANALYSIS_REPROCESSING_INVALID", reason=str(exc), **common,
            )
        if corrected_at > candidate_at:
            return AnalysisCandidateConsistency(
                ok=False, code="ANALYSIS_REPROCESSED_AFTER_CANDIDATE",
                reason="retrospective correction was unavailable at the candidate decision cutoff",
                **common,
            )
    if "daily_basis" in snapshot and datetime.fromisoformat(basis.cutoff.replace("Z", "+00:00")) > analysis_at:
        return AnalysisCandidateConsistency(
            ok=False, code="DAILY_BASIS_AFTER_PRICE",
            reason="completed daily evidence was unavailable at the analysis price clock",
            **common,
        )
    # DK-18 S10-b: "컷오프보다 앞선다"가 "스캔이 이미 지나친 상태"를 뜻하는 것은 두 기록이 *다른 봉*에
    # 있을 때뿐이다. 투영이 봉 집합 byte 동일(SAME_BAR_SET — evaluate_scenarios_jobs 가 양쪽 revision 을
    # 실제로 로드해 증명)임을 각인했으면 벽시계가 이른 것은 stale 이 아니라 look-ahead 가 더 적은 것이다.
    # 실측 2026-09-04 KR_INTRADAY: 같은 봉 155건이 이 분기에서만 거부됐다(같은 거래일 검사는 아래 그대로).
    if analysis_at < candidate_at and snapshot.get("bar_revision_match") not in _SAME_BARS_MATCHES:
        return AnalysisCandidateConsistency(
            ok=False,
            code="PRICE_AS_OF_BEFORE_CANDIDATE",
            reason="analysis market snapshot precedes the candidate decision cutoff",
            **common,
        )
    if market_trading_date(market, analysis_at) != market_trading_date(market, candidate_at):
        return AnalysisCandidateConsistency(
            ok=False,
            code="PRICE_AS_OF_OTHER_TRADING_DAY",
            reason="analysis market snapshot is from a different trading day",
            **common,
        )
    return AnalysisCandidateConsistency(
        ok=True,
        code="EXACT",
        reason="analysis pins the candidate bar revision on the same trading day",
        **common,
    )


@dataclass(frozen=True)
class EvaluationEvent:
    from_state: EvaluationRequestState | None
    to_state: EvaluationRequestState
    at: str
    reason: str
    evidence_revision: str

    def __post_init__(self) -> None:
        _iso(self.at, "event at")
        _text(self.reason, "event reason")
        _text(self.evidence_revision, "evidence_revision")

    def to_dict(self) -> dict[str, object]:
        return {
            "from_state": self.from_state.value if self.from_state else None,
            "to_state": self.to_state.value,
            "at": self.at,
            "reason": self.reason,
            "evidence_revision": self.evidence_revision,
        }

    @classmethod
    def from_dict(cls, raw: object) -> EvaluationEvent:
        if not isinstance(raw, dict):
            raise EvaluationRequestError("evaluation event must be an object")
        return cls(
            from_state=(
                None if raw.get("from_state") is None
                else EvaluationRequestState(str(raw["from_state"]))
            ),
            to_state=EvaluationRequestState(str(raw["to_state"])),
            at=str(raw["at"]), reason=str(raw["reason"]),
            evidence_revision=str(raw["evidence_revision"]),
        )


@dataclass(frozen=True)
class ScenarioEvaluationRequest:
    request_id: str
    actor: str
    symbol: str
    candidate_id: str
    scan_run_id: str
    analysis_id: str
    analysis_revision: str
    evidence_set_id: str
    match_set_id: str
    scenario_id: str
    scenario_revision: str
    playbook: str
    supported_scenario_count: int
    rejected_scenario_count: int
    legs: tuple[ScenarioLeg, ...]
    entry_band: tuple[float, float]
    stop: float
    target: float | None
    valid_until: str
    invalidation_predicates: tuple[str, ...]
    data_quality_status: str
    bar_revision: str
    price: float
    price_asof: str
    distance_to_entry_pct: float
    state: EvaluationRequestState
    created_at: str
    timeline: tuple[EvaluationEvent, ...]
    confirmation_predicates: tuple[str, ...] = ()
    confirmation_contract_version: str | None = None
    # Recorded human freshness label of the backing analysis price_bars section (LIVE/STALE).
    # Additive and never a gate: consistency is bar identity (check_analysis_candidate_consistency).
    # Records written before this field exist read back as None.
    analysis_price_bars_health: str | None = None
    # 요청이 만들어진 순간의 분석 투영(:func:`project_pinned_analysis`).  저장소의 분석이 재분석으로
    # 교체돼도 이 행이 근거를 잃지 않게 하는 **동결 사본**이며, 신원 4키는 요청 필드와 일치해야 한다.
    # v1 기록은 None 으로 읽히고 소비자는 그 경우 지난 기록(expired_lineage)으로 계속 분류한다.
    pinned_analysis: dict[str, Any] | None = None
    schema_version: str = SCHEMA_VERSION

    def __post_init__(self) -> None:
        if self.schema_version not in SUPPORTED_SCHEMA_VERSIONS:
            raise EvaluationRequestError("unsupported scenario evaluation schema")
        for name in (
            "request_id", "actor", "symbol", "candidate_id", "scan_run_id", "analysis_id",
            "analysis_revision", "evidence_set_id", "match_set_id", "scenario_id",
            "scenario_revision", "playbook", "bar_revision",
        ):
            _text(getattr(self, name), name)
        _iso(self.valid_until, "valid_until")
        _iso(self.created_at, "created_at")
        _iso(self.price_asof, "price_asof")
        lo, hi = self.entry_band
        if not all(math.isfinite(value) and value > 0 for value in (lo, hi, self.stop, self.price)):
            raise EvaluationRequestError("price coordinates must be finite and positive")
        if lo > hi or self.stop >= lo:
            raise EvaluationRequestError("entry band must satisfy stop < low <= high")
        if self.target is not None and (not math.isfinite(self.target) or self.target <= hi):
            raise EvaluationRequestError("target must be above entry band")
        if not self.invalidation_predicates:
            raise EvaluationRequestError("invalidation predicates are required")
        if (
            len(set(self.confirmation_predicates)) != len(self.confirmation_predicates)
            or any(not isinstance(value, str) or not value.strip() for value in self.confirmation_predicates)
        ):
            raise EvaluationRequestError("confirmation predicates must be unique non-empty strings")
        if (
            self.confirmation_contract_version is not None
            and self.confirmation_contract_version != "predicate_refs.v1"
        ):
            raise EvaluationRequestError("unsupported confirmation contract version")
        if self.analysis_price_bars_health is not None:
            _text(self.analysis_price_bars_health, "analysis_price_bars_health")
        if self.pinned_analysis is not None:
            # 동결 사본이 다른 분석을 가리키면 화면이 남의 근거로 이 행을 렌더한다 — fail-loud.
            expected = {
                "symbol": self.symbol,
                "analysis_id": self.analysis_id,
                "revision": self.analysis_revision,
                "evidence_set_id": self.evidence_set_id,
            }
            for key in PINNED_ANALYSIS_IDENTITY_KEYS:
                if self.pinned_analysis.get(key) != expected[key]:
                    raise EvaluationRequestError(
                        "pinned analysis identity does not match the request"
                    )
        if self.supported_scenario_count < 1 or self.rejected_scenario_count < 0:
            raise EvaluationRequestError("scenario counts are invalid")
        if not self.legs or not all(isinstance(item, ScenarioLeg) for item in self.legs):
            raise EvaluationRequestError("at least one typed scenario leg is required")
        if not self.timeline or self.timeline[-1].to_state is not self.state:
            raise EvaluationRequestError("timeline must end at current state")

    def to_dict(self) -> dict[str, object]:
        return {
            "schema_version": self.schema_version,
            "request_id": self.request_id, "actor": self.actor, "symbol": self.symbol,
            "candidate_id": self.candidate_id, "scan_run_id": self.scan_run_id,
            "analysis_id": self.analysis_id, "analysis_revision": self.analysis_revision,
            "evidence_set_id": self.evidence_set_id, "match_set_id": self.match_set_id,
            "scenario_id": self.scenario_id, "scenario_revision": self.scenario_revision,
            "playbook": self.playbook,
            "supported_scenario_count": self.supported_scenario_count,
            "rejected_scenario_count": self.rejected_scenario_count,
            "legs": [item.to_dict() for item in self.legs],
            "entry_band": list(self.entry_band), "stop": self.stop,
            "target": self.target, "valid_until": self.valid_until,
            "invalidation_predicates": list(self.invalidation_predicates),
            "confirmation_predicates": list(self.confirmation_predicates),
            "confirmation_contract_version": self.confirmation_contract_version,
            "analysis_price_bars_health": self.analysis_price_bars_health,
            "pinned_analysis": None if self.pinned_analysis is None else dict(self.pinned_analysis),
            "data_quality_status": self.data_quality_status, "bar_revision": self.bar_revision,
            "price": self.price, "price_asof": self.price_asof,
            "distance_to_entry_pct": self.distance_to_entry_pct,
            "state": self.state.value, "created_at": self.created_at,
            "timeline": [event.to_dict() for event in self.timeline],
        }

    @classmethod
    def from_dict(cls, raw: object) -> ScenarioEvaluationRequest:
        if not isinstance(raw, dict):
            raise EvaluationRequestError("scenario evaluation must be an object")
        try:
            band = raw["entry_band"]
            if not isinstance(band, list) or len(band) != 2:
                raise EvaluationRequestError("entry_band must contain two prices")
            return cls(
                schema_version=str(raw["schema_version"]), request_id=str(raw["request_id"]),
                actor=str(raw["actor"]), symbol=str(raw["symbol"]),
                candidate_id=str(raw["candidate_id"]), scan_run_id=str(raw["scan_run_id"]),
                analysis_id=str(raw["analysis_id"]), analysis_revision=str(raw["analysis_revision"]),
                evidence_set_id=str(raw["evidence_set_id"]), match_set_id=str(raw["match_set_id"]),
                scenario_id=str(raw["scenario_id"]), scenario_revision=str(raw["scenario_revision"]),
                playbook=str(raw["playbook"]),
                supported_scenario_count=int(raw["supported_scenario_count"]),
                rejected_scenario_count=int(raw["rejected_scenario_count"]),
                legs=tuple(ScenarioLeg.from_dict(item) for item in raw["legs"]),
                entry_band=(float(band[0]), float(band[1])),
                stop=float(raw["stop"]), target=None if raw.get("target") is None else float(raw["target"]),
                valid_until=str(raw["valid_until"]),
                invalidation_predicates=tuple(str(v) for v in raw["invalidation_predicates"]),
                confirmation_predicates=tuple(
                    str(v) for v in raw.get("confirmation_predicates", ())
                ),
                confirmation_contract_version=(
                    None
                    if raw.get("confirmation_contract_version") is None
                    else str(raw["confirmation_contract_version"])
                ),
                analysis_price_bars_health=(
                    None
                    if raw.get("analysis_price_bars_health") is None
                    else str(raw["analysis_price_bars_health"])
                ),
                pinned_analysis=_parse_pinned_analysis(raw.get("pinned_analysis")),
                data_quality_status=str(raw["data_quality_status"]), bar_revision=str(raw["bar_revision"]),
                price=float(raw["price"]), price_asof=str(raw["price_asof"]),
                distance_to_entry_pct=float(raw["distance_to_entry_pct"]),
                state=EvaluationRequestState(str(raw["state"])), created_at=str(raw["created_at"]),
                timeline=tuple(EvaluationEvent.from_dict(v) for v in raw["timeline"]),
            )
        except (KeyError, TypeError, ValueError) as exc:
            if isinstance(exc, EvaluationRequestError):
                raise
            raise EvaluationRequestError(f"corrupt scenario evaluation: {exc}") from exc


@dataclass(frozen=True)
class ScenarioEvaluationCatalog:
    requests: tuple[ScenarioEvaluationRequest, ...]
    errors: tuple[tuple[str, str], ...]


class ScenarioEvaluationStore:
    def __init__(self, state_dir: str | Path) -> None:
        self._state_dir = Path(state_dir)

    def load(self, request_id: str) -> ScenarioEvaluationRequest | None:
        raw = read_json_state(scenario_evaluation_path(self._state_dir, request_id))
        if raw is JsonStateRead.MISSING:
            return None
        if raw is JsonStateRead.UNREADABLE:
            raise EvaluationRequestError(f"unreadable evaluation request: {request_id}")
        request = ScenarioEvaluationRequest.from_dict(raw)
        if request.request_id != request_id:
            raise EvaluationRequestError("request_id does not match filename")
        return request

    def create(self, request: ScenarioEvaluationRequest) -> ScenarioEvaluationRequest:
        existing = self.load(request.request_id)
        if existing is not None:
            if existing != request:
                raise EvaluationRequestError("request_id already exists with different payload")
            return existing
        write_json(scenario_evaluation_path(self._state_dir, request.request_id), request.to_dict())
        return request

    def transition(
        self, request_id: str, state: EvaluationRequestState, *, at: str,
        reason: str, evidence_revision: str,
    ) -> ScenarioEvaluationRequest:
        current = self.load(request_id)
        if current is None:
            raise EvaluationRequestError(f"evaluation request not found: {request_id}")
        _text(evidence_revision, "evidence_revision")
        if current.state is state:
            return current
        if (
            current.state in TERMINAL_EVALUATION_STATES
            or state not in _LEGAL.get(current.state, frozenset())
        ):
            raise EvaluationRequestError(f"illegal evaluation transition {current.state} -> {state}")
        event = EvaluationEvent(current.state, state, at, reason, evidence_revision)
        updated = replace(current, state=state, timeline=(*current.timeline, event))
        write_json(scenario_evaluation_path(self._state_dir, request_id), updated.to_dict())
        return updated

    def load_all(self) -> ScenarioEvaluationCatalog:
        root = scenario_evaluations_dir(self._state_dir)
        if not root.exists():
            return ScenarioEvaluationCatalog((), ())
        requests: list[ScenarioEvaluationRequest] = []
        errors: list[tuple[str, str]] = []
        for path in sorted(root.glob("*.json")):
            try:
                item = self.load(path.stem)
            except EvaluationRequestError as exc:
                errors.append((path.name, str(exc)[:300]))
                continue
            if item is not None:
                requests.append(item)
        return ScenarioEvaluationCatalog(tuple(requests), tuple(errors))


def _transition_toward(
    store: ScenarioEvaluationStore,
    request: ScenarioEvaluationRequest,
    target: EvaluationRequestState,
    *,
    at: str,
    reason: str,
    evidence_revision: str,
) -> ScenarioEvaluationRequest:
    current = request
    if target is EvaluationRequestState.READY and current.state is EvaluationRequestState.REQUESTED:
        current = store.transition(
            current.request_id, EvaluationRequestState.WATCHING, at=at,
            reason="exact scenario revision attached before ready",
            evidence_revision=evidence_revision,
        )
    if target is EvaluationRequestState.ENTERED:
        if current.state is EvaluationRequestState.REQUESTED:
            current = store.transition(
                current.request_id, EvaluationRequestState.WATCHING, at=at,
                reason="originating scenario confirmed by position lineage",
                evidence_revision=evidence_revision,
            )
        if current.state is EvaluationRequestState.WATCHING:
            current = store.transition(
                current.request_id, EvaluationRequestState.READY, at=at,
                reason="originating scenario passed entry gate before position creation",
                evidence_revision=evidence_revision,
            )
    if current.state is target:
        return current
    return store.transition(
        current.request_id, target, at=at, reason=reason,
        evidence_revision=evidence_revision,
    )


def apply_scenario_queue_transitions(
    state_dir: str | Path, transitions: Any,
) -> int:
    """Apply durable queue transition facts to matching evaluation requests."""
    store = ScenarioEvaluationStore(state_dir)
    requests = store.load_all().requests
    by_scenario: dict[str, list[ScenarioEvaluationRequest]] = {}
    for request in requests:
        by_scenario.setdefault(request.scenario_id, []).append(request)
    state_map = {
        # DK-18 S5-⑤: ``WATCH`` is the state a freshly re-intaken record sits in for most of the
        # session, and it was the one pre-position state with no mapping - so a row created before
        # any band movement stayed ``REQUESTED`` and the approval join excluded it.
        "WATCH": EvaluationRequestState.WATCHING,
        "APPROACH": EvaluationRequestState.WATCHING,
        "RETEST_ARMED": EvaluationRequestState.WATCHING,
        "IN_BAND": EvaluationRequestState.WATCHING,
        "TRIGGERED": EvaluationRequestState.READY,
        "EXPIRED": EvaluationRequestState.EXPIRED,
        "ABORTED": EvaluationRequestState.INVALIDATED,
    }
    changed = 0
    for transition in transitions:
        target = state_map.get(getattr(getattr(transition, "to_state", None), "value", ""))
        if target is None:
            continue
        for request in by_scenario.get(str(getattr(transition, "scenario_id", "")), []):
            if request.state in TERMINAL_EVALUATION_STATES:
                continue
            _transition_toward(
                store, request, target, at=str(transition.at),
                reason=str(getattr(transition, "reason", None) or f"queue {target.value.lower()}"),
                evidence_revision=request.scenario_revision,
            )
            changed += 1
    return changed


def mark_evaluation_entered(
    state_dir: str | Path, *, scenario_id: str | None, scenario_revision: str | None,
    bar_revision: str | None, position_id: str, at: str,
) -> int:
    """Close matching evaluation as ENTERED from an all-or-none position lineage fact."""
    if not all((scenario_id, scenario_revision, bar_revision)):
        return 0
    store = ScenarioEvaluationStore(state_dir)
    changed = 0
    for request in store.load_all().requests:
        if request.scenario_id != scenario_id or request.scenario_revision != scenario_revision:
            continue
        if request.bar_revision != bar_revision or request.state in TERMINAL_EVALUATION_STATES:
            continue
        _transition_toward(
            store, request, EvaluationRequestState.ENTERED, at=at,
            reason="position created from exact originating scenario revision",
            evidence_revision=f"position:{position_id}:{bar_revision}",
        )
        changed += 1
    return changed


def nominate_candidate(
    state_dir: str | Path, *, candidate: dict[str, Any], analysis: dict[str, Any],
    scenario_id: str, expected_analysis_revision: str, actor: str, now: datetime,
    request_id: str | None = None,
    initial_state: EvaluationRequestState = EvaluationRequestState.REQUESTED,
) -> ScenarioEvaluationRequest:
    """Pin current analysis + one supported scenario into a non-order evaluation request.

    ``initial_state`` is the *honest* state of the row at creation, not a promotion shortcut:

    * ``REQUESTED`` - nobody is tracking this scenario yet (a manual/operator nomination whose
      scenario has no live queue record).
    * ``WATCHING`` - **the scenario queue already holds a live pre-position record for this exact
      scenario id**, so the row is not "waiting to be picked up"; the tracker is running.
    * ``READY`` - the queue record already reached ``TRIGGERED`` (the entry authority confirmed the
      trigger), which is the same fact ``apply_scenario_queue_transitions`` writes.

    Creating a queue-anchored row as ``REQUESTED`` was a lie about the durable state and it made
    the approval join reject the row (``EVALUATION_STATE_INELIGIBLE``) until a queue transition
    happened to fire after publication - which for a record sitting in ``WATCH`` never came.
    """
    symbol = _text(candidate.get("symbol"), "candidate symbol")
    if analysis.get("symbol") != symbol:
        raise EvaluationRequestError("analysis symbol does not match candidate")
    actual_revision = _text(analysis.get("revision"), "analysis revision")
    if actual_revision != expected_analysis_revision:
        raise EvaluationRequestError("analysis revision changed before nomination")
    bar_revision = _text(candidate.get("bar_revision"), "bar_revision")
    price_asof = _iso(candidate.get("current_price_asof"), "current_price_asof")
    # ``current_price_asof`` is the candidate's decision as-of; the shadow preparer pins it to the
    # scan ``pit_cutoff`` so this is the same instant the candidate evidence was cut at.
    consistency = check_analysis_candidate_consistency(
        analysis, candidate_bar_revision=bar_revision, candidate_asof=price_asof,
    )
    if not consistency.ok:
        raise EvaluationRequestError(consistency.reason)
    if candidate.get("evidence_status") != "VALID":
        raise EvaluationRequestError("candidate data quality is not VALID")
    if candidate.get("current_price_stale") is True:
        raise EvaluationRequestError("price evidence is stale")
    try:
        match_set = parse_scenario_match_set(candidate.get("scenario_match_set"))
    except ScenarioMatchContractError as exc:
        raise EvaluationRequestError(str(exc)) from exc
    selected = next((item for item in match_set.outcomes if item.scenario_id == scenario_id), None)
    if selected is None:
        raise EvaluationRequestError("scenario_id is not present in current match set")
    if selected.status is not ScenarioMatchStatus.SUPPORTED:
        raise EvaluationRequestError("only a SUPPORTED scenario can be nominated")
    if bar_revision not in selected.evidence_keys:
        raise EvaluationRequestError("scenario does not pin candidate bar revision")
    if not selected.invalidation:
        raise EvaluationRequestError("scenario invalidation predicates are required")
    if selected.entry is None or selected.stop is None:
        raise EvaluationRequestError("scenario entry and stop are required")
    if datetime.fromisoformat(selected.valid_until.replace("Z", "+00:00")) <= now:
        raise EvaluationRequestError("scenario is already expired")
    price = candidate.get("current_price")
    if isinstance(price, bool) or not isinstance(price, (int, float)) or not math.isfinite(price):
        raise EvaluationRequestError("fresh current price is required")
    if initial_state not in {
        EvaluationRequestState.REQUESTED,
        EvaluationRequestState.WATCHING,
        EvaluationRequestState.READY,
    }:
        raise EvaluationRequestError("initial evaluation state must be REQUESTED/WATCHING/READY")
    created = now.isoformat()
    initial = EvaluationEvent(
        None, initial_state, created,
        (
            "operator nominated supported scenario for evaluation"
            if initial_state is EvaluationRequestState.REQUESTED
            else f"scenario queue is tracking this scenario ({initial_state.value})"
        ),
        selected.revision,
    )
    entry = float(selected.entry)
    supported_count = sum(
        item.status is ScenarioMatchStatus.SUPPORTED for item in match_set.outcomes
    )
    request = ScenarioEvaluationRequest(
        request_id=request_id or f"evaluation-{uuid.uuid4().hex}", actor=actor, symbol=symbol,
        candidate_id=match_set.candidate_id, scan_run_id=match_set.scan_run_id,
        analysis_id=_text(analysis.get("analysis_id"), "analysis_id"),
        analysis_revision=actual_revision,
        evidence_set_id=_text(analysis.get("evidence_set_id"), "evidence_set_id"),
        match_set_id=match_set.match_set_id, scenario_id=selected.scenario_id,
        scenario_revision=selected.revision, playbook=selected.playbook,
        supported_scenario_count=supported_count,
        rejected_scenario_count=len(match_set.outcomes) - supported_count,
        legs=selected.legs,
        entry_band=(entry, entry), stop=float(selected.stop),
        target=None if selected.target is None else float(selected.target),
        valid_until=selected.valid_until,
        confirmation_predicates=tuple(ref.predicate_id for ref in selected.confirmation),
        confirmation_contract_version="predicate_refs.v1",
        invalidation_predicates=tuple(ref.predicate_id for ref in selected.invalidation),
        analysis_price_bars_health=consistency.price_bars_health,
        # 그 순간의 분석을 함께 얼린다 — 재분석이 저장소 레코드를 덮어써도 이 행의 근거는 남는다.
        pinned_analysis=project_pinned_analysis(analysis),
        data_quality_status="VALID", bar_revision=bar_revision, price=float(price),
        price_asof=price_asof, distance_to_entry_pct=(float(price) - entry) / entry * 100.0,
        state=initial_state, created_at=created, timeline=(initial,),
    )
    return ScenarioEvaluationStore(state_dir).create(request)


__all__ = [
    "ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT", "PINNED_ANALYSIS_IDENTITY_KEYS",
    "PINNED_ANALYSIS_MAX_SECTION_ROWS", "SCHEMA_VERSION", "SUPPORTED_SCHEMA_VERSIONS",
    "TERMINAL_EVALUATION_STATES",
    "AnalysisCandidateConsistency",
    "EvaluationEvent", "EvaluationRequestError", "EvaluationRequestState",
    "ScenarioEvaluationCatalog", "ScenarioEvaluationRequest", "ScenarioEvaluationStore",
    "apply_scenario_queue_transitions", "check_analysis_candidate_consistency",
    "mark_evaluation_entered", "nominate_candidate", "project_pinned_analysis",
]
