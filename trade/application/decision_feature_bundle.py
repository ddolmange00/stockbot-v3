"""Point-in-time external decision features with an explicit authority firewall."""

from __future__ import annotations

import hashlib
import json
import math
from collections.abc import Mapping, Sequence
from dataclasses import asdict, dataclass
from datetime import UTC, datetime
from enum import StrEnum
from typing import Any

from trade.application.external_context_policy import validate_external_context_policy


class FeatureAuthority(StrEnum):
    OBSERVE_ONLY = "OBSERVE_ONLY"
    SHADOW_DECISION = "SHADOW_DECISION"
    PAPER_DECISION = "PAPER_DECISION"
    LIVE_DECISION = "LIVE_DECISION"


@dataclass(frozen=True)
class DecisionFeature:
    group: str
    score: float | None
    confidence: float
    evidence_ids: tuple[str, ...]
    status: str
    as_of_utc: str | None
    reason_codes: tuple[str, ...] = ()


@dataclass(frozen=True)
class DecisionFeatureBundle:
    bundle_id: str
    market: str
    symbol: str
    pit_cutoff_utc: str
    authority: FeatureAuthority
    policy_version: str
    coverage: float
    quality_status: str
    features: Mapping[str, DecisionFeature]
    aggregate_score: float | None
    calibrated_probability: float | None

    def to_dict(self) -> dict[str, Any]:
        return {
            **asdict(self),
            "schema": "decision_feature_bundle.v1",
            "authority": self.authority.value,
            "features": {
                name: asdict(feature) for name, feature in sorted(self.features.items())
            },
        }


@dataclass(frozen=True)
class DecisionEligibility:
    scan: bool
    analysis: bool
    rank: bool
    watchlist: bool
    entry: bool
    reason_codes: tuple[str, ...]


def _instant(value: object) -> datetime | None:
    text = str(value or "").strip()
    if not text:
        return None
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=UTC)
    return parsed.astimezone(UTC)


def _finite(value: object) -> float | None:
    try:
        result = float(value)
    except (TypeError, ValueError):
        return None
    return result if math.isfinite(result) else None


def _evidence_id(row: Mapping[str, Any]) -> str | None:
    for key in ("evidence_id", "event_id", "post_id", "relation_id", "signal_id"):
        value = str(row.get(key) or "").strip()
        if value:
            return value
    return None


def _feature(
    group: str,
    rows: Sequence[Mapping[str, Any]],
    *,
    symbol: str,
    cutoff: datetime,
) -> DecisionFeature:
    accepted: list[tuple[float, float, str, str | None]] = []
    reasons: set[str] = set()
    for row in rows:
        received_text = str(
            row.get("received_at_utc") or row.get("collected_at_utc") or row.get("as_of_utc") or ""
        )
        received = _instant(received_text)
        if received is None:
            reasons.add("RECEIVED_AT_MISSING")
            continue
        if received > cutoff:
            reasons.add("EVIDENCE_AFTER_CUTOFF")
            continue
        mapped_symbol = str(row.get("symbol") or "").strip().upper()
        mapped_symbols = {
            str(value).strip().upper() for value in row.get("mapped_symbols") or []
        }
        if mapped_symbol and mapped_symbol != symbol and symbol not in mapped_symbols:
            reasons.add("SYMBOL_MISMATCH")
            continue
        if str(row.get("status") or "").upper() in {"STALE", "BROKEN", "ERROR", "UNAVAILABLE"}:
            reasons.add("EVIDENCE_UNUSABLE")
            continue
        score = _finite(row.get("score"))
        confidence = _finite(row.get("confidence"))
        evidence_id = _evidence_id(row)
        if score is None or not -1 <= score <= 1:
            reasons.add("SCORE_INVALID")
            continue
        if confidence is None or not 0 <= confidence <= 1:
            reasons.add("CONFIDENCE_INVALID")
            continue
        if evidence_id is None:
            reasons.add("EVIDENCE_ID_MISSING")
            continue
        accepted.append((score, confidence, evidence_id, received_text or None))
    if not accepted:
        return DecisionFeature(group, None, 0.0, (), "UNAVAILABLE", None, tuple(sorted(reasons)))
    confidence_total = sum(item[1] for item in accepted)
    score = (
        sum(item[0] * item[1] for item in accepted) / confidence_total
        if confidence_total > 0
        else statistics_mean(item[0] for item in accepted)
    )
    return DecisionFeature(
        group=group,
        score=round(score, 10),
        confidence=round(confidence_total / len(accepted), 10),
        evidence_ids=tuple(sorted(item[2] for item in accepted)),
        status="OBSERVED",
        as_of_utc=max((item[3] or "" for item in accepted), default="") or None,
        reason_codes=tuple(sorted(reasons)),
    )


def statistics_mean(values: Any) -> float:
    items = list(values)
    return sum(items) / len(items)


def build_decision_feature_bundle(
    *,
    symbol: str,
    market: str,
    pit_cutoff: str,
    sources: Mapping[str, Sequence[Mapping[str, Any]]],
    policy: Mapping[str, Any],
) -> DecisionFeatureBundle:
    normalized_policy = validate_external_context_policy(policy)
    cutoff = _instant(pit_cutoff)
    if cutoff is None:
        raise ValueError("pit_cutoff must be an ISO-8601 instant")
    normalized_symbol = symbol.strip().upper()
    if not normalized_symbol:
        raise ValueError("symbol is required")
    features = {
        group: _feature(
            group,
            [row for row in sources.get(group, ()) if isinstance(row, Mapping)],
            symbol=normalized_symbol,
            cutoff=cutoff,
        )
        for group in normalized_policy["groups"]
    }
    total_weight = sum(group["weight"] for group in normalized_policy["groups"].values())
    observed_weight = sum(
        normalized_policy["groups"][name]["weight"]
        for name, feature in features.items()
        if feature.score is not None
    )
    coverage = observed_weight / total_weight
    mandatory_missing = [
        name for name, group in normalized_policy["groups"].items()
        if group["mandatory_for_entry"] and features[name].score is None
    ]
    quality = (
        "INSUFFICIENT_COVERAGE"
        if coverage < normalized_policy["min_entry_coverage"] or mandatory_missing
        else "USABLE"
    )
    weighted_score = sum(
        normalized_policy["groups"][name]["weight"] * feature.score
        for name, feature in features.items()
        if feature.score is not None
    )
    aggregate = (
        round(50.0 + 50.0 * weighted_score / observed_weight, 8)
        if observed_weight > 0
        else None
    )
    calibration = normalized_policy.get("calibration")
    probability = None
    if isinstance(calibration, Mapping) and aggregate is not None:
        slope = _finite(calibration.get("slope"))
        intercept = _finite(calibration.get("intercept"))
        if slope is not None and intercept is not None:
            probability = round(1 / (1 + math.exp(-(intercept + slope * aggregate))), 10)
    canonical = {
        "market": market.strip().upper(),
        "symbol": normalized_symbol,
        "pit_cutoff_utc": cutoff.isoformat(),
        "authority": normalized_policy["authority"],
        "policy_version": normalized_policy["version"],
        "coverage": round(coverage, 10),
        "quality_status": quality,
        "features": {name: asdict(feature) for name, feature in sorted(features.items())},
        "aggregate_score": aggregate,
        "calibrated_probability": probability,
    }
    bundle_id = "dfb_" + hashlib.sha256(
        json.dumps(canonical, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")
    ).hexdigest()[:24]
    return DecisionFeatureBundle(
        bundle_id=bundle_id,
        market=canonical["market"],
        symbol=normalized_symbol,
        pit_cutoff_utc=canonical["pit_cutoff_utc"],
        authority=FeatureAuthority(normalized_policy["authority"]),
        policy_version=normalized_policy["version"],
        coverage=canonical["coverage"],
        quality_status=quality,
        features=features,
        aggregate_score=aggregate,
        calibrated_probability=probability,
    )


def evaluate_eligibility(bundle: DecisionFeatureBundle) -> DecisionEligibility:
    usable = bundle.quality_status == "USABLE" and bundle.aggregate_score is not None
    shadow_or_higher = bundle.authority in {
        FeatureAuthority.SHADOW_DECISION,
        FeatureAuthority.PAPER_DECISION,
        FeatureAuthority.LIVE_DECISION,
    }
    entry = usable and bundle.authority in {
        FeatureAuthority.PAPER_DECISION, FeatureAuthority.LIVE_DECISION,
    }
    reasons = []
    if not usable:
        reasons.append(bundle.quality_status)
    if not entry:
        reasons.append(f"AUTHORITY_{bundle.authority.value}")
    return DecisionEligibility(
        scan=bundle.aggregate_score is not None,
        analysis=bundle.aggregate_score is not None,
        rank=usable and shadow_or_higher,
        watchlist=usable and shadow_or_higher,
        entry=entry,
        reason_codes=tuple(reasons),
    )


__all__ = [
    "DecisionEligibility",
    "DecisionFeature",
    "DecisionFeatureBundle",
    "FeatureAuthority",
    "build_decision_feature_bundle",
    "evaluate_eligibility",
]
