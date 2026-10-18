"""Deterministic interpretation of macro surprises and observed market reactions."""

from __future__ import annotations

import math
from collections.abc import Mapping
from datetime import UTC, datetime
from typing import Any

from stockbot.shared.contracts.macro_reaction import MACRO_REACTION_AXES

INTERPRETATION_POLICY_VERSION = "macro-interpretation.v3.reaction_receipt"
POLICY: dict[str, dict[str, Any]] = {
    "CPI": {"label": "소비자물가", "lower_is_policy_easing": True},
    "CORE_CPI": {"label": "근원 소비자물가", "lower_is_policy_easing": True},
    "CORE_CPI_MOM": {"label": "근원 소비자물가", "lower_is_policy_easing": True},
    "PPI": {"label": "생산자물가", "lower_is_policy_easing": True},
    "PCE": {"label": "개인소비지출 물가", "lower_is_policy_easing": True},
    "NFP": {"label": "고용", "lower_is_policy_easing": True, "nonlinear": True},
    "UNEMPLOYMENT": {"label": "실업률", "nonlinear": True},
    "AVERAGE_HOURLY_EARNINGS_MOM": {"label": "시간당 임금", "lower_is_policy_easing": True},
}


def _number(value: object) -> float | None:
    if isinstance(value, bool):
        return None
    try:
        result = float(value)
    except (TypeError, ValueError, OverflowError):
        return None
    return result if math.isfinite(result) else None


def _instant(value: object) -> datetime | None:
    try:
        parsed = datetime.fromisoformat(str(value).replace("Z", "+00:00"))
    except ValueError:
        return None
    return parsed.astimezone(UTC) if parsed.tzinfo is not None else None


def _reported_scalar(value: object) -> object:
    if isinstance(value, float) and not math.isfinite(value):
        return {"invalid_numeric_value": "NaN" if math.isnan(value) else "+Infinity" if value > 0 else "-Infinity"}
    return value


def usable_consensus(event: Mapping[str, Any]) -> tuple[float | None, str | None]:
    """An expectation must have its own observed capture strictly before the release."""
    consensus = _number(event.get("survey_consensus"))
    if consensus is None:
        # 2026-10-18 부터 설문 원천을 수집하지 않는다(official_macro_releases 모듈 설명).
        return None, (
            "설문 예상치 없음 — 수집하는 설문 원천이 없음"
            "(ForexFactory 는 약관이 복제·재배포를 금지해 2026-10-18 에 멈춤)"
        )
    captured = _instant(event.get("consensus_captured_at_utc"))
    released = _instant(event.get("released_at_utc") or event.get("scheduled_at_utc"))
    if captured is None:
        return None, "설문 예상치 수집 시각 없음 — 발표 전 값인지 확인 불가"
    if released is None:
        return None, "발표 기준 시각 미확인 — 발표 전 예상인지 확인 불가"
    if captured >= released:
        return None, "설문 예상치가 발표 뒤에 수집됨 — 예상으로 쓰지 않음"
    return consensus, None


def usable_nowcast(event: Mapping[str, Any], *, as_of: str | None = None) -> tuple[float | None, str | None]:
    """A model's own capture, not the ledger's first schedule arrival, proves availability."""
    value = _number(event.get("model_nowcast"))
    if value is None:
        return None, "모델 예측 없음"
    captured = _instant(event.get("model_nowcast_captured_at_utc"))
    released = _instant(event.get("released_at_utc") or event.get("scheduled_at_utc"))
    if captured is None:
        return None, "모델 예측 수집 시각 없음 — 발표 전 값인지 확인 불가"
    if as_of is not None:
        cutoff = _instant(as_of)
        if cutoff is None or captured > cutoff:
            return None, "모델 예측 수집 시각이 조회 시점에 확인되지 않음"
    if released is None:
        return None, "발표 기준 시각 미확인 — 발표 전 모델 예측인지 확인 불가"
    if captured >= released:
        return None, "모델 예측이 발표 뒤에 수집됨 — 발표 전 예상으로 쓰지 않음"
    published = _instant(event.get("model_nowcast_as_of"))
    if published is not None and published > captured:
        return None, "모델 판본 시각이 수집 시각보다 늦음 — 시각 근거 불일치"
    return value, None


def _reaction_confirmation(reactions: Mapping[str, object]) -> str:
    observed = {key: _number(reactions.get(key)) for key in ("US2Y", "DXY", "NQ", "BTC")}
    observed = {key: value for key, value in observed.items() if value is not None}
    if not observed:
        return "UNOBSERVED"
    expected_positive = {"NQ", "BTC"}
    supportive = 0
    opposing = 0
    for key, value in observed.items():
        matches = value > 0 if key in expected_positive else value < 0
        if matches:
            supportive += 1
        elif value != 0:
            opposing += 1
    directional = {key for key, value in observed.items() if value != 0}
    cross_asset = bool(directional & {"NQ", "BTC"}) and bool(directional & {"US2Y", "DXY"})
    if supportive >= 2 and opposing == 0:
        return "CONFIRMED_RISK_ON" if cross_asset else "PARTIAL_REACTION"
    if opposing >= 2 and supportive == 0:
        return "CONFIRMED_RISK_OFF" if cross_asset else "PARTIAL_REACTION"
    if supportive and opposing:
        return "MIXED_REACTION"
    return "FLAT_REACTION" if not supportive and not opposing else "PARTIAL_REACTION"


def validate_macro_reactions(
    event: Mapping[str, Any], reactions: Mapping[str, object], *, as_of: str | None = None,
) -> tuple[dict[str, float], dict[str, Any]]:
    """Verify the recorded measurement, never infer a yield unit from an axis name.

    v1 receipts prove recorded clocks under that declared producer contract; they do not
    contain endpoint closes for independent arithmetic. v2 also verifies the retained closes,
    sign and unit. Neither is an independent re-fetch or verification of the raw source body.
    """
    released = _instant(event.get("released_at_utc"))
    captured = _instant(event.get("reaction_captured_at_utc"))
    cutoff = _instant(as_of) if as_of is not None else captured
    policy = event.get("reaction_policy_version")
    legacy = policy == "macro-reaction.v1"
    supported = legacy or policy == "macro-reaction.v2.measurement_receipt"
    timeline = event.get("reaction_timeline")
    provenance = event.get("reaction_baselines")
    timeline = timeline if isinstance(timeline, Mapping) else {}
    provenance = provenance if isinstance(provenance, Mapping) else {}
    eligible: dict[str, float] = {}
    axes: list[dict[str, Any]] = []
    explanations = {
        "MEASUREMENT_POLICY_UNVERIFIED": "측정 판본을 확인할 수 없음",
        "OBSERVATION_CLOCK_UNVERIFIED": "발표·수집·조회 시각 근거 부족",
        "REACTION_CAPTURE_AFTER_CUTOFF": "조회 시점 뒤에 수집된 반응",
        "REACTION_CAPTURE_BEFORE_RELEASE": "반응 수집 시각이 발표보다 이름",
        "BASELINE_UNVERIFIED": "발표 전 기준봉 가격·시각 근거 부족",
        "BASELINE_OUTSIDE_PRE_RELEASE_WINDOW": "기준봉이 발표 전 허용 구간 밖에 있음",
        "MEASUREMENT_UNIT_OR_SOURCE_MISMATCH": "측정 단위·원천·부호 계약 불일치",
        "SOURCE_RECEIPT_MISSING": "원천 수신 해시 근거 부족",
        "WINDOW_VALUE_UNAVAILABLE": "해당 관측 창 값 없음",
        "WINDOW_CLOCK_UNVERIFIED": "관측 창 봉의 종료 시각 근거 부족",
        "ENDPOINT_OUTSIDE_DECLARED_WINDOW": "관측 봉이 표시된 시간 창을 덮지 않음",
        "WINDOW_NOT_YET_AVAILABLE": "수집·조회 시점에 관측 창이 아직 완료되지 않음",
        "ENDPOINT_PRICE_UNVERIFIED": "관측 창의 종료 가격 근거 부족",
        "MEASUREMENT_ARITHMETIC_MISMATCH": "보존 가격으로 계산한 변화율과 보고값 불일치",
        "HEADLINE_TIMELINE_MISMATCH": "대표 반응값과 +30분 값 불일치",
    }
    for spec in MACRO_REACTION_AXES:
        if spec.axis not in reactions and spec.axis not in timeline:
            continue
        points = timeline.get(spec.axis)
        receipt = provenance.get(spec.axis)
        points = points if isinstance(points, Mapping) else {}
        receipt = receipt if isinstance(receipt, Mapping) else {}
        baseline = _number(receipt.get("baseline_close"))
        baseline_end = _number(receipt.get("baseline_bar_end_epoch"))
        issue = None
        if not supported:
            issue = "MEASUREMENT_POLICY_UNVERIFIED"
        elif released is None or captured is None or cutoff is None:
            issue = "OBSERVATION_CLOCK_UNVERIFIED"
        elif captured > cutoff:
            issue = "REACTION_CAPTURE_AFTER_CUTOFF"
        elif captured < released:
            issue = "REACTION_CAPTURE_BEFORE_RELEASE"
        elif baseline is None or baseline <= 0 or baseline_end is None or not baseline_end.is_integer():
            issue = "BASELINE_UNVERIFIED"
        elif not released.timestamp() - 2700 <= baseline_end <= released.timestamp():
            issue = "BASELINE_OUTSIDE_PRE_RELEASE_WINDOW"
        elif not legacy and (receipt.get("measurement") != spec.to_dict()
                or any(type(receipt["measurement"].get(key)) is not int
                       for key in ("sign_multiplier", "bar_interval_seconds"))):
            issue = "MEASUREMENT_UNIT_OR_SOURCE_MISMATCH"
        elif not legacy and (not isinstance(receipt.get("raw_sha256"), str)
                or len(receipt["raw_sha256"]) != 64
                or any(c not in "0123456789abcdef" for c in receipt["raw_sha256"])):
            issue = "SOURCE_RECEIPT_MISSING"
        ends = receipt.get("point_bar_end_epochs")
        closes = receipt.get("point_closes")
        ends = ends if isinstance(ends, Mapping) else {}
        closes = closes if isinstance(closes, Mapping) else {}
        windows = []
        for minutes in (5, 30):
            key = str(minutes)
            value = _number(points.get(key))
            endpoint = _number(ends.get(key))
            why = issue
            if why is None and value is None:
                why = "WINDOW_VALUE_UNAVAILABLE"
            if why is None and (endpoint is None or not endpoint.is_integer()):
                why = "WINDOW_CLOCK_UNVERIFIED"
            if why is None:
                horizon = released.timestamp() + minutes * 60
                if not horizon - 300 < endpoint <= horizon:
                    why = "ENDPOINT_OUTSIDE_DECLARED_WINDOW"
                elif horizon > captured.timestamp() or horizon > cutoff.timestamp():
                    why = "WINDOW_NOT_YET_AVAILABLE"
            close = _number(closes.get(key))
            if why is None and not legacy:
                if close is None or close <= 0:
                    why = "ENDPOINT_PRICE_UNVERIFIED"
                elif not math.isclose(value, round((close / baseline - 1) * 100, 4)
                        * spec.sign_multiplier, rel_tol=0, abs_tol=1e-8):
                    why = "MEASUREMENT_ARITHMETIC_MISMATCH"
            windows.append({"minutes": minutes, "value": value if why is None else None,
                "raw_value": _reported_scalar(points.get(key)), "bar_end_epoch": _reported_scalar(ends.get(key)),
                "status": "RECORDED_LEGACY" if why is None and legacy else "VERIFIED_RECEIPT" if why is None else "UNVERIFIED",
                "reason": why, "reason_label": explanations.get(why), "endpoint_close": _reported_scalar(closes.get(key))})
        headline = windows[-1]
        headline_value = _number(reactions.get(spec.axis))
        if headline["value"] is not None and headline_value == headline["value"]:
            eligible[spec.axis] = headline_value
        elif headline["value"] is not None:
            headline["status"] = "UNVERIFIED"
            headline["reason"] = "HEADLINE_TIMELINE_MISMATCH"
            headline["reason_label"] = explanations[headline["reason"]]
            headline["value"] = None
        axes.append({"axis": spec.axis, "measurement": spec.to_dict() if supported else None,
            "baseline_close": _reported_scalar(receipt.get("baseline_close")),
            "baseline_bar_end_epoch": _reported_scalar(receipt.get("baseline_bar_end_epoch")),
            "raw_sha256": receipt.get("raw_sha256"), "windows": windows})
    missing_axes = sorted({spec.axis for spec in MACRO_REACTION_AXES} - {axis["axis"] for axis in axes})
    observed_windows = any(window["reason"] is None for axis in axes for window in axis["windows"])
    complete = bool(axes) and not missing_axes and len(eligible) == len(axes) and all(
        window["reason"] is None for axis in axes for window in axis["windows"])
    status = ("RECORDED_LEGACY" if complete and legacy else "VERIFIED_RECEIPT" if complete
              else "PARTIAL" if eligible or observed_windows else "UNVERIFIED" if axes or reactions or timeline else "UNOBSERVED")
    return eligible, {"schema": "macro_reaction_validation.v1", "scope": "RECORDED_RECEIPT",
        "as_of": as_of, "producer_policy_version": policy,
        "reaction_captured_at_utc": event.get("reaction_captured_at_utc"),
        "status": status, "status_label": {"RECORDED_LEGACY": "구 판본의 기록된 시각 근거",
            "VERIFIED_RECEIPT": "보존된 측정 영수증 대조 완료", "PARTIAL": "일부 측정 근거만 충족",
            "UNVERIFIED": "측정 근거 확인 불가", "UNOBSERVED": "반응 관측 없음"}[status],
        "verification_limit": "원천 응답 원문의 독립 재검증·사건 인과관계 입증은 포함하지 않음",
        "axes": axes,
        "missing_axes": missing_axes,
        "unsupported_axes": sorted((set(reactions) | set(timeline)) - {spec.axis for spec in MACRO_REACTION_AXES})}


def interpret_macro_release(
    event: Mapping[str, Any],
    reactions: Mapping[str, object],
    *, as_of: str | None = None,
) -> dict[str, Any]:
    from stockbot.analysis.macro_economic_reading import build_economic_reading

    kind = str(event.get("kind") or "UNKNOWN").upper()
    spec = POLICY.get(kind, {"label": kind})
    actual = _number(event.get("actual"))
    consensus, consensus_reason = usable_consensus(event)
    nowcast, nowcast_reason = usable_nowcast(event, as_of=as_of)
    previous_initial = _number(event.get("previous_initial"))
    previous_revised = _number(event.get("previous_revised"))
    surprise = round(actual - consensus, 10) if actual is not None and consensus is not None else None
    revision = (
        round(previous_revised - previous_initial, 10)
        if previous_initial is not None and previous_revised is not None
        else None
    )
    eligible_reactions, reaction_validation = validate_macro_reactions(event, reactions, as_of=as_of)
    confirmation = _reaction_confirmation(eligible_reactions)
    if not eligible_reactions and reaction_validation["status"] != "UNOBSERVED":
        confirmation = "PARTIAL_REACTION" if reaction_validation["status"] == "PARTIAL" else "REACTION_UNVERIFIED"
    label = str(spec["label"])
    if actual is None:
        summary = f"{label} 실제값이 아직 확인되지 않았습니다."
        what_changed = "ACTUAL_UNAVAILABLE"
    elif surprise is None:
        summary = f"{label} 실제값 {actual:g}; 발표 전 비교 기준이 없어 상대 판단은 보류합니다."
        what_changed = "ACTUAL_WITHOUT_CONSENSUS"
    elif surprise < 0:
        summary = f"{label}가 설문예상보다 {abs(surprise):g} 낮았습니다."
        what_changed = "BELOW_CONSENSUS"
    elif surprise > 0:
        summary = f"{label}가 설문예상보다 {surprise:g} 높았습니다."
        what_changed = "ABOVE_CONSENSUS"
    else:
        summary = f"{label}가 설문예상과 같았습니다."
        what_changed = "MATCHED_CONSENSUS"
    return {
        "schema": "macro_release_analysis.v1",
        "event_id": event.get("event_id"),
        "kind": kind,
        "what_changed": what_changed,
        "surprise": surprise,
        "consensus_unavailable_reason": consensus_reason,
        "model_nowcast": nowcast,
        "model_nowcast_raw": _reported_scalar(event.get("model_nowcast")),
        "model_nowcast_unavailable_reason": nowcast_reason,
        "revision": revision,
        "components": dict(event.get("components") or {}),
        "transmission": eligible_reactions,
        "raw_transmission": {key: _reported_scalar(value) for key, value in reactions.items()},
        "reaction_validation": reaction_validation,
        "confirmation": confirmation,
        "summary": summary,
        "counter_case": (
            "금리 방향 대리·달러와 위험자산의 가격 동행을 대조한 결과이며 발표의 인과관계나 기업 수혜를 입증하지 않습니다."
        ),
        "invalidates_at": event.get("next_revision_at_utc"),
        "reaction_quality": event.get("reaction_quality") or (
            "OBSERVED" if eligible_reactions else "PARTIAL" if reaction_validation["status"] == "PARTIAL"
            else "UNVERIFIED" if reaction_validation["status"] == "UNVERIFIED" else "UNOBSERVED"),
        "policy_version": INTERPRETATION_POLICY_VERSION,
        "economic_reading": build_economic_reading(event, as_of=as_of),
    }


__all__ = ["INTERPRETATION_POLICY_VERSION", "POLICY", "interpret_macro_release", "usable_consensus", "usable_nowcast", "validate_macro_reactions"]
