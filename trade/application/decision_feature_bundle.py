"""Point-in-time external decision features with an explicit authority firewall."""

from __future__ import annotations

import hashlib
import json
import math
import re
import statistics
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


# PIT(도착시각) 파싱은 이 모듈이 소유한다 — 증거 어댑터 층이 같은 규칙을 다시 쓰면 cutoff 해석이
# 두 벌이 되고(naive → UTC 가정·``Z`` 처리), 그 순간 lookahead 판정이 소스마다 달라진다.
pit_instant = _instant


def _finite(value: object) -> float | None:
    try:
        result = float(value)
    except (TypeError, ValueError):
        return None
    return result if math.isfinite(result) else None


_UNUSABLE_STATUS_TOKENS = frozenset({"STALE", "BROKEN", "ERROR", "UNAVAILABLE"})


def _status_unusable(value: object) -> bool:
    """Return True for unusable evidence statuses, including case and suffix families.

    ``UNAVAILABLE_NO_CREDENTIALS``/``stale_cache``/``ERROR-TIMEOUT`` all reduce to a denied
    token, so a provider cannot smuggle unusable rows past the gate by decorating the status.
    Contract: a row **without** a ``status`` key is accepted — several providers emit rows only
    on success and never carry a status field, and the score/confidence/evidence-id gates below
    still apply. Only an explicitly unusable status is rejected here.
    """
    text = str(value or "").strip().upper()
    if not text:
        return False
    return bool({token for token in re.split(r"[^A-Z0-9]+", text) if token} & _UNUSABLE_STATUS_TOKENS)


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
    accepted: list[tuple[float, float, str, datetime]] = []
    reasons: set[str] = set()
    for row in rows:
        # PIT cutoff is decided on *arrival* time only. ``as_of_utc`` is the event instant and can
        # precede a post-cutoff arrival, so using it as a fallback would admit lookahead evidence.
        received = _instant(row.get("received_at_utc") or row.get("collected_at_utc") or "")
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
        if _status_unusable(row.get("status")):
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
        if confidence == 0:
            # A zero-confidence row carries no weight in the score yet would still mark the group
            # OBSERVED and fill coverage, so it is rejected under its own reason code.
            reasons.add("CONFIDENCE_ZERO")
            continue
        if evidence_id is None:
            reasons.add("EVIDENCE_ID_MISSING")
            continue
        accepted.append((score, confidence, evidence_id, received))
    if not accepted:
        return DecisionFeature(group, None, 0.0, (), "UNAVAILABLE", None, tuple(sorted(reasons)))
    # Every accepted row has confidence > 0 (CONFIDENCE_ZERO above), so the weight sum is always
    # positive and the weighted mean needs no unweighted fallback.
    score = statistics.fmean(
        [item[0] for item in accepted], weights=[item[1] for item in accepted]
    )
    return DecisionFeature(
        group=group,
        score=round(score, 10),
        confidence=round(statistics.fmean(item[1] for item in accepted), 10),
        evidence_ids=tuple(sorted(item[2] for item in accepted)),
        status="OBSERVED",
        # Compared and emitted as normalized UTC so mixed offsets (``+09:00`` vs ``Z``) order by
        # instant rather than by lexicographic text.
        as_of_utc=max(item[3] for item in accepted).isoformat(),
        reason_codes=tuple(sorted(reasons)),
    )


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
            # Clamp the logit before exp(): an extreme slope would otherwise raise OverflowError
            # and kill the whole bundle build. exp(700) is finite, so the probability saturates
            # at 0.0/1.0 instead of failing.
            exponent = max(-700.0, min(700.0, -(intercept + slope * aggregate)))
            probability = round(1 / (1 + math.exp(exponent)), 10)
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


def bundle_from_dict(raw: Mapping[str, Any]) -> DecisionFeatureBundle:
    """``DecisionFeatureBundle.to_dict()`` 의 유일 역함수 — 판독 SSOT.

    값 재해석·재계산 없이 타입 복원만 한다(권한·점수·품질은 생산 시점 값 그대로).
    계약 필드 결손·형 위반 = KeyError/TypeError/ValueError. 실패 계약을 달리 쓰는 호출부는
    이 함수를 감싼다 — runtime 스탬프(`trade.infra.runtime.external_context_stamp`)는 None 강등,
    판단 계층(`external_context_features`)은 그대로 raise. 복원 로직을 여기 한 곳에 둔 이유:
    두 소비자가 각자 역함수를 들고 있으면 필드 추가 시 조용히 어긋난다(§3-J).
    """
    raw_features = raw.get("features")
    if not isinstance(raw_features, Mapping):
        raise ValueError("bundle features must be an object")
    features: dict[str, DecisionFeature] = {}
    for name, feature in raw_features.items():
        if not isinstance(feature, Mapping):
            raise ValueError(f"feature must be an object: {name}")
        confidence = _finite(feature.get("confidence"))
        as_of = feature.get("as_of_utc")
        features[str(name)] = DecisionFeature(
            group=str(feature.get("group") or name),
            score=_finite(feature.get("score")),
            confidence=confidence if confidence is not None else 0.0,
            evidence_ids=tuple(str(v) for v in (feature.get("evidence_ids") or ())),
            status=str(feature.get("status") or ""),
            as_of_utc=(str(as_of) if isinstance(as_of, str) and as_of else None),
            reason_codes=tuple(str(v) for v in (feature.get("reason_codes") or ())),
        )
    coverage = _finite(raw["coverage"])
    if coverage is None:
        raise ValueError("bundle coverage must be finite")
    return DecisionFeatureBundle(
        bundle_id=str(raw["bundle_id"]),
        market=str(raw["market"]),
        symbol=str(raw["symbol"]),
        pit_cutoff_utc=str(raw["pit_cutoff_utc"]),
        authority=FeatureAuthority(str(raw["authority"])),
        policy_version=str(raw["policy_version"]),
        coverage=coverage,
        quality_status=str(raw["quality_status"]),
        features=features,
        aggregate_score=_finite(raw.get("aggregate_score")),
        calibrated_probability=_finite(raw.get("calibrated_probability")),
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
    "bundle_from_dict",
    "evaluate_eligibility",
    "pit_instant",
]
