"""US-only, revision-pinned Shadow approval contract.

This manifest never grants live-order authority and is deliberately separate from the KR
premarket approval ledger. It binds one US candidate revision, one validated CompanyAnalysis
revision, and one US strategy revision before a new counterfactual scenario may be registered.
"""
from __future__ import annotations

import hashlib
import json
from collections.abc import Sequence
from dataclasses import asdict, dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from trade.shared.contracts.candidate_schema import CandidateItem
from trade.shared.contracts.company_analysis import parse_company_analysis
from trade.shared.contracts.shadow_comparison import ShadowComparisonArm, shadow_comparison_arm
from trade.shared.paths import company_analysis_path
from trade.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json

from us_trade.entry.us_scenario import UsShadowSizing
from us_trade.strategy.us_catalog import UsStrategySeed

# v2 (U7-j): 후보 단면의 degradation cohort를 승인 manifest와 등록 저널 계보까지 보존한다.
# v1은 이 축을 잃어 붕괴 단면의 성과가 정상 단면에 합쳐질 수 있으므로 새 reader에서 fail-closed다.
US_APPROVAL_SCHEMA = "us_approved_shadow_scenario_manifest.v2"
US_APPROVAL_FILENAME = "us_shadow_approval.json"
US_COMPARISON_SCHEMA = "shadow_selection_comparison.v1"
DEGRADED_COHORT_TAG = "degraded_cohort"


class UsShadowApprovalError(ValueError):
    pass


def _aware(value: str, field: str) -> datetime:
    try:
        parsed = datetime.fromisoformat(str(value).replace("Z", "+00:00"))
    except ValueError as exc:
        raise UsShadowApprovalError(f"{field} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise UsShadowApprovalError(f"{field} must include a timezone")
    return parsed.astimezone(UTC)


def _text(value: object, field: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise UsShadowApprovalError(f"{field} is required")
    return value.strip()


def _manifest_id(body: dict[str, Any]) -> str:
    encoded = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return "us-shadow-approval-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


def _normalized_cohort_tags(values: Sequence[str]) -> tuple[str, ...]:
    tags = tuple(_text(value, f"cohort_tags[{index}]") for index, value in enumerate(values))
    if len(tags) != len(set(tags)):
        raise UsShadowApprovalError("cohort_tags must be unique")
    return tags


def _is_degraded_cohort(tags: Sequence[str]) -> bool:
    return any(tag == DEGRADED_COHORT_TAG or tag.startswith(f"{DEGRADED_COHORT_TAG}:") for tag in tags)


def _cohort_contract_valid(raw: dict[str, Any]) -> bool:
    tags = raw.get("cohort_tags")
    degraded = raw.get("degraded_cohort")
    return (
        isinstance(tags, list)
        and all(isinstance(tag, str) and bool(tag.strip()) for tag in tags)
        and len(tags) == len(set(tags))
        and isinstance(degraded, bool)
        and degraded is _is_degraded_cohort(tags)
    )


def strategy_revision(seed: UsStrategySeed) -> str:
    encoded = json.dumps(asdict(seed), sort_keys=True, separators=(",", ":"), default=sorted)
    return "us-strategy-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


def scenario_revision(
    candidate: CandidateItem,
    seed: UsStrategySeed,
    sizing: UsShadowSizing,
    *,
    trading_date: str,
) -> str:
    """Pin every deterministic scenario input, including risk sizing assumptions."""
    evidence = candidate.candidate_evidence
    payload = {
        "builder_revision": "us_scenario_builder_v3",
        "trading_date": trading_date,
        "symbol": candidate.symbol,
        "candidate_id": evidence.candidate_id if evidence is not None else None,
        "candidate_bar_revision": evidence.bar_revision if evidence is not None else None,
        "capture_price": candidate.capture_price,
        "prior_high": candidate.key_levels.prior_high,
        "prior_low": candidate.key_levels.prior_low,
        "confirmed_swing_support": candidate.key_levels.support,
        "atr_at_scan": candidate.atr_at_scan,
        "strategy_revision": strategy_revision(seed),
        "sizing": asdict(sizing),
    }
    encoded = json.dumps(payload, sort_keys=True, separators=(",", ":"))
    return "us-scenario-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


@dataclass(frozen=True)
class UsAnalysisIdentity:
    symbol: str
    revision: str
    bar_revision: str
    pit_cutoff: str


def load_us_analysis_identity(
    observe_dir: str | Path, symbol: str,
) -> UsAnalysisIdentity | None:
    raw = read_json_state(company_analysis_path(observe_dir, "US", symbol))
    if raw in (JsonStateRead.MISSING, JsonStateRead.UNREADABLE) or not isinstance(raw, dict):
        return None
    try:
        analysis = parse_company_analysis(raw)
    except (TypeError, ValueError):
        return None
    if analysis.identity.market != "US" or analysis.identity.symbol != symbol:
        return None
    price_receipts = [
        receipt for receipt in analysis.evidence.sections
        if receipt.section in {"price_bars", "price_supply"}
    ]
    if len(price_receipts) != 1 or price_receipts[0].health.value != "LIVE":
        return None
    bar_revision = None
    if analysis.technicals is not None:
        bar_revision = analysis.technicals.bar_revision
    elif analysis.market_snapshot is not None:
        bar_revision = analysis.market_snapshot.bar_revision
    if not bar_revision:
        return None
    return UsAnalysisIdentity(
        symbol=symbol,
        revision=analysis.revision,
        bar_revision=bar_revision,
        pit_cutoff=analysis.pit_cutoff,
    )


@dataclass(frozen=True)
class UsShadowApprovalIdentity:
    candidate_id: str
    scan_run_id: str
    candidate_bar_revision: str
    symbol: str
    strategy_id: str
    strategy_revision: str
    scenario_revision: str
    analysis_revision: str
    analysis_bar_revision: str
    analysis_pit_cutoff: str
    valid_until: str

    def __post_init__(self) -> None:
        for name in (
            "candidate_id", "scan_run_id", "candidate_bar_revision", "symbol",
            "strategy_id", "strategy_revision", "analysis_revision",
            "scenario_revision", "analysis_bar_revision",
        ):
            _text(getattr(self, name), name)
        _aware(self.analysis_pit_cutoff, "analysis_pit_cutoff")
        _aware(self.valid_until, "valid_until")

    @classmethod
    def from_facts(
        cls,
        candidate: CandidateItem,
        seed: UsStrategySeed,
        analysis: UsAnalysisIdentity,
        sizing: UsShadowSizing,
        *,
        trading_date: str,
        valid_until: str,
    ) -> UsShadowApprovalIdentity:
        evidence = candidate.candidate_evidence
        if evidence is None or evidence.market != "US" or evidence.symbol != candidate.symbol:
            raise UsShadowApprovalError("US candidate exact evidence is missing")
        if analysis.symbol != candidate.symbol:
            raise UsShadowApprovalError("US analysis symbol mismatch")
        return cls(
            candidate_id=evidence.candidate_id,
            scan_run_id=evidence.scan_run_id,
            candidate_bar_revision=evidence.bar_revision,
            symbol=candidate.symbol,
            strategy_id=seed.strategy_id,
            strategy_revision=strategy_revision(seed),
            scenario_revision=scenario_revision(
                candidate, seed, sizing, trading_date=trading_date,
            ),
            analysis_revision=analysis.revision,
            analysis_bar_revision=analysis.bar_revision,
            analysis_pit_cutoff=analysis.pit_cutoff,
            valid_until=valid_until,
        )

    def to_dict(self) -> dict[str, str]:
        return asdict(self)


def publish_us_shadow_approval(
    identities: list[UsShadowApprovalIdentity] | tuple[UsShadowApprovalIdentity, ...],
    *,
    state_dir: str | Path,
    generated_at: datetime,
    source_plan_id: str,
    source_model: str,
    source_prompt_revision: str,
    source_fact_fingerprint: str,
    comparison_universe: Sequence[tuple[int, UsShadowApprovalIdentity]] | None = None,
    cohort_tags: Sequence[str] = (),
) -> dict[str, Any]:
    if generated_at.tzinfo is None:
        raise UsShadowApprovalError("generated_at must be timezone-aware")
    source = _text(source_plan_id, "source_plan_id")
    normalized_cohort_tags = _normalized_cohort_tags(cohort_tags)
    symbols = [identity.symbol for identity in identities]
    if len(symbols) != len(set(symbols)):
        raise UsShadowApprovalError("approval symbols must be unique")
    generated = generated_at.astimezone(UTC)
    universe = list(comparison_universe or (
        (index, identity) for index, identity in enumerate(identities, 1)
    ))
    universe.sort(key=lambda item: (item[0], item[1].symbol, item[1].scenario_revision))
    universe_symbols = [identity.symbol for _rank, identity in universe]
    if len(universe_symbols) != len(set(universe_symbols)):
        raise UsShadowApprovalError("comparison universe symbols must be unique")
    selected_revisions = {identity.scenario_revision for identity in identities}
    universe_rows = [
        {**identity.to_dict(), "candidate_rank": rank}
        for rank, identity in universe
    ]
    universe_payload = json.dumps(
        universe_rows, sort_keys=True, separators=(",", ":"), ensure_ascii=False,
    )
    universe_fingerprint = (
        "us-shadow-universe-" + hashlib.sha256(universe_payload.encode()).hexdigest()[:24]
    )

    def arm(rows: list[dict[str, Any]], rule: str) -> dict[str, Any]:
        return {
            "active": bool(rows),
            "selection_rule": rule,
            "scenarios": [{**row, "priority": index} for index, row in enumerate(rows, 1)],
        }

    comparison = {
        "schema": US_COMPARISON_SCHEMA,
        "universe_fingerprint": universe_fingerprint,
        "eligible_count": len(universe_rows),
        "arms": {
            ShadowComparisonArm.DETERMINISTIC_BASELINE.value: arm(
                universe_rows,
                "candidate_rank_asc_then_symbol_scenario.v1",
            ),
            ShadowComparisonArm.ELIGIBLE_NOT_SELECTED.value: arm(
                [
                    row for row in universe_rows
                    if row["scenario_revision"] not in selected_revisions
                ],
                "eligible_universe_minus_exact_llm_selection.v1",
            ),
        },
    }
    expiries = [
        _aware(identity.valid_until, "valid_until")
        for _rank, identity in universe
    ]
    body: dict[str, Any] = {
        "schema": US_APPROVAL_SCHEMA,
        "generated_at_utc": generated.isoformat(),
        "source_plan_id": source,
        "source_model": _text(source_model, "source_model"),
        "source_prompt_revision": _text(source_prompt_revision, "source_prompt_revision"),
        "source_fact_fingerprint": _text(
            source_fact_fingerprint, "source_fact_fingerprint"
        ),
        "degraded_cohort": _is_degraded_cohort(normalized_cohort_tags),
        "cohort_tags": list(normalized_cohort_tags),
        "decision_source": "LLM_DESK",
        "market": "US",
        "active": bool(identities),
        "expires_at": min(expiries).isoformat() if expiries else generated.isoformat(),
        "scenarios": [identity.to_dict() for identity in identities],
        "comparison": comparison,
        "execution_authority": "SHADOW_ONLY",
        "eligible_for_live": False,
        "order_calls": 0,
    }
    body["manifest_id"] = _manifest_id(body)
    path = Path(state_dir) / US_APPROVAL_FILENAME
    write_json(path, body)
    return body


def deactivate_us_shadow_approval(
    state_dir: str | Path, *, now: datetime, reason: str,
) -> dict[str, Any]:
    """Fail-closed replacement used when the US plan producer cannot prove a current plan."""
    digest = hashlib.sha256(str(reason).encode()).hexdigest()[:24]
    return publish_us_shadow_approval(
        (),
        state_dir=state_dir,
        generated_at=now,
        source_plan_id=f"us-plan-deactivated-{digest}",
        source_model="NO_MODEL",
        source_prompt_revision="us-shadow-deactivated.v1",
        source_fact_fingerprint=f"deactivated-{digest}",
        comparison_universe=(),
    )


class UsShadowComparisonGate:
    """Authorize an exact identity against one independent comparison arm."""

    def __init__(self, state_dir: str | Path, arm: str | ShadowComparisonArm) -> None:
        self._path = Path(state_dir) / US_APPROVAL_FILENAME
        self._arm = shadow_comparison_arm(arm)

    def _manifest(self, *, now: datetime) -> tuple[dict[str, Any] | None, str | None]:
        if now.tzinfo is None:
            return None, "approval_clock_invalid"
        raw = read_json_state(self._path)
        if raw in (JsonStateRead.MISSING, JsonStateRead.UNREADABLE) or not isinstance(raw, dict):
            return None, "approval_manifest_missing"
        manifest_id = raw.get("manifest_id")
        body = {key: value for key, value in raw.items() if key != "manifest_id"}
        if not isinstance(manifest_id, str) or _manifest_id(body) != manifest_id:
            return None, "approval_manifest_tampered"
        if (
            raw.get("schema") != US_APPROVAL_SCHEMA
            or raw.get("market") != "US"
            or raw.get("execution_authority") != "SHADOW_ONLY"
            or raw.get("eligible_for_live") is not False
            or raw.get("order_calls") != 0
            or not _cohort_contract_valid(raw)
        ):
            return None, "approval_manifest_invalid"
        try:
            if now.astimezone(UTC) >= _aware(str(raw.get("expires_at")), "expires_at"):
                return None, "approval_manifest_expired"
        except UsShadowApprovalError:
            return None, "approval_manifest_invalid"
        comparison = raw.get("comparison")
        arms = comparison.get("arms") if isinstance(comparison, dict) else None
        arm = arms.get(self._arm.value) if isinstance(arms, dict) else None
        if (
            not isinstance(comparison, dict)
            or comparison.get("schema") != US_COMPARISON_SCHEMA
            or not isinstance(arm, dict)
        ):
            return None, "comparison_manifest_invalid"
        return raw, None

    def authorize(self, identity: UsShadowApprovalIdentity, *, now: datetime) -> str | None:
        raw, reason = self._manifest(now=now)
        if raw is None:
            return reason
        comparison = raw["comparison"]
        arm = comparison["arms"][self._arm.value]
        rows = arm.get("scenarios")
        if arm.get("active") is not True or not isinstance(rows, list):
            return "comparison_arm_inactive"
        expected = identity.to_dict()
        exact = [
            row for row in rows
            if isinstance(row, dict)
            and all(row.get(key) == value for key, value in expected.items())
        ]
        return None if len(exact) == 1 else "exact_us_comparison_approval_missing"

    def selection_lineage(
        self, identity: UsShadowApprovalIdentity, *, now: datetime,
    ) -> dict[str, object] | None:
        if self.authorize(identity, now=now) is not None:
            return None
        raw = read_json_state(self._path)
        if not isinstance(raw, dict):
            return None
        comparison = raw["comparison"]
        return {
            "cohort": self._arm.value,
            "manifest_id": raw.get("manifest_id"),
            "model": raw.get("source_model"),
            "prompt_revision": raw.get("source_prompt_revision"),
            "fact_fingerprint": raw.get("source_fact_fingerprint"),
            "plan_fingerprint": raw.get("source_plan_id"),
            "universe_fingerprint": comparison.get("universe_fingerprint"),
            "degraded_cohort": raw.get("degraded_cohort"),
            "cohort_tags": list(raw.get("cohort_tags") or ()),
        }


class UsShadowApprovalGate:
    def __init__(self, state_dir: str | Path) -> None:
        self._path = Path(state_dir) / US_APPROVAL_FILENAME

    def authorize(
        self, identity: UsShadowApprovalIdentity, *, now: datetime,
    ) -> str | None:
        """Return None when approved, otherwise a stable fail-closed reason."""
        if now.tzinfo is None:
            return "approval_clock_invalid"
        raw = read_json_state(self._path)
        if raw in (JsonStateRead.MISSING, JsonStateRead.UNREADABLE) or not isinstance(raw, dict):
            return "approval_manifest_missing"
        if (
            raw.get("schema") != US_APPROVAL_SCHEMA
            or raw.get("market") != "US"
            or raw.get("decision_source") != "LLM_DESK"
            or not isinstance(raw.get("source_model"), str)
            or not isinstance(raw.get("source_prompt_revision"), str)
            or not isinstance(raw.get("source_fact_fingerprint"), str)
            or raw.get("active") is not True
            or raw.get("execution_authority") != "SHADOW_ONLY"
            or raw.get("eligible_for_live") is not False
            or raw.get("order_calls") != 0
            or not _cohort_contract_valid(raw)
        ):
            return "approval_manifest_invalid"
        manifest_id = raw.get("manifest_id")
        body = {key: value for key, value in raw.items() if key != "manifest_id"}
        if not isinstance(manifest_id, str) or _manifest_id(body) != manifest_id:
            return "approval_manifest_tampered"
        try:
            if now.astimezone(UTC) >= _aware(str(raw.get("expires_at")), "expires_at"):
                return "approval_manifest_expired"
            if now.astimezone(UTC) >= _aware(identity.valid_until, "valid_until"):
                return "approval_identity_expired"
        except UsShadowApprovalError:
            return "approval_manifest_invalid"
        rows = raw.get("scenarios")
        if not isinstance(rows, list):
            return "approval_manifest_invalid"
        exact = [row for row in rows if isinstance(row, dict) and row == identity.to_dict()]
        return None if len(exact) == 1 else "exact_us_approval_missing"

    def selection_lineage(
        self, identity: UsShadowApprovalIdentity, *, now: datetime,
    ) -> dict[str, object] | None:
        """승인된 exact identity의 LLM 계보. 승인 실패/손상은 None."""
        if self.authorize(identity, now=now) is not None:
            return None
        raw = read_json_state(self._path)
        if not isinstance(raw, dict):
            return None
        return {
            "cohort": "LLM_SELECTED",
            "manifest_id": raw.get("manifest_id"),
            "model": raw.get("source_model"),
            "prompt_revision": raw.get("source_prompt_revision"),
            "fact_fingerprint": raw.get("source_fact_fingerprint"),
            "plan_fingerprint": raw.get("source_plan_id"),
            "degraded_cohort": raw.get("degraded_cohort"),
            "cohort_tags": list(raw.get("cohort_tags") or ()),
        }


__all__ = [
    "DEGRADED_COHORT_TAG",
    "US_APPROVAL_FILENAME",
    "US_APPROVAL_SCHEMA",
    "US_COMPARISON_SCHEMA",
    "UsAnalysisIdentity",
    "UsShadowApprovalError",
    "UsShadowApprovalGate",
    "UsShadowApprovalIdentity",
    "UsShadowComparisonGate",
    "deactivate_us_shadow_approval",
    "load_us_analysis_identity",
    "publish_us_shadow_approval",
    "scenario_revision",
    "strategy_revision",
]
