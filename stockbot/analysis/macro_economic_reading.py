"""Observed economic factor plus conditional paths; no stock selection or trading authority."""
from __future__ import annotations

import math
import re
from collections.abc import Mapping
from dataclasses import asdict
from typing import Any

from stockbot.analysis.macro_interpretation import _instant, _number, _reported_scalar
from stockbot.analysis.macro_labor_context import build_labor_context
from stockbot.shared.contracts.macro_actual import ACTUAL_RECEIPT_FIELDS, BLS_ACTUAL_DEFINITIONS

RULE_VERSION = "macro-economic.v1.official_current_series"


def _receipt_view(value: Any) -> Any:
    if isinstance(value, Mapping):
        return {key: _receipt_view(child) for key, child in value.items()}
    if isinstance(value, (list, tuple)):
        return [_receipt_view(child) for child in value]
    return _reported_scalar(value)


def build_economic_reading(event: Mapping[str, Any], *, as_of: str | None) -> dict[str, Any]:
    kind = str(event.get("kind") or "UNKNOWN").upper()
    definition = BLS_ACTUAL_DEFINITIONS.get(kind)
    receipt = event.get("actual_receipt")
    receipt = dict(receipt) if isinstance(receipt, Mapping) else None
    root: dict[str, Any] = {
        "schema": "macro_economic_reading.v1", "rule_version": RULE_VERSION,
        "authority": "EXPLANATION_ONLY", "trade_weight": 0,
        "event_id": event.get("event_id"), "pit_cutoff": as_of,
        "status": "NOT_READY", "reason": None, "definition": asdict(definition) if definition else None,
        "observation": None, "source_receipt": _receipt_view(receipt), "hypotheses": [],
        "other_factors": {"growth": "UNKNOWN", "inflation": "UNKNOWN", "employment": "UNKNOWN"},
        "company_link_status": "NOT_EVALUATED_EXPOSURES_REQUIRED",
        "limits": ["단일 지표로 경제 국면·정책금리 경로를 확정하지 않습니다.",
                   "현재 공식 시계열의 수집 시점 값이며 최초 발표값·독립 원문 재검증은 아닙니다.",
                   "기업별 수요·통화·차입·헤지·현금흐름·가격·수급·유동성·전략 자격 대조가 남아 있습니다."],
    }

    def unavailable(reason: str) -> dict[str, Any]:
        root["reason"] = reason
        return root

    if definition is None:
        return unavailable("이 지표의 경제적 정의·단위 생산 계약이 아직 연결되지 않았습니다")
    if receipt is None or receipt.get("schema") != "macro_actual_receipt.v1":
        return unavailable("현재 실제값과 함께 수집된 원천 판본·시각 근거가 없습니다")
    digest = receipt.get("raw_sha256")
    if (receipt.get("hash_basis") != "STORED_CAPTURE_RECEIPT" or not isinstance(digest, str)
            or not re.fullmatch(r"[0-9a-f]{64}", digest)):
        return unavailable("실제값의 수집 영수증 지문을 확인할 수 없습니다")
    values = receipt.get("values")
    if not isinstance(values, Mapping) or any(values.get(key) != event.get(key) for key in ACTUAL_RECEIPT_FIELDS):
        return unavailable("현재 실제값·기간·단위·원천 정의가 같은 수집 판본으로 묶이지 않았습니다")
    if (event.get("actual_source") != "BLS_PUBLIC_DATA_API"
            or event.get("actual_basis") != "CURRENT_OFFICIAL_SERIES"
            or event.get("actual_series_id") != definition.series_id
            or event.get("actual_calculation") != definition.calculation
            or event.get("unit") != definition.unit or event.get("country") not in {"US", "USD"}):
        return unavailable("공식 시계열·계산법·국가·단위 정의가 지원 계약과 다릅니다")
    cutoff = _instant(as_of)
    captured = _instant(receipt.get("captured_at_utc"))
    released = _instant(event.get("released_at_utc"))
    if cutoff is None or captured is None or released is None or not released <= captured <= cutoff:
        return unavailable("발표·실제값 수집·판단 기준시점 순서를 확인할 수 없습니다")
    period = event.get("data_period")
    if (not isinstance(period, str) or not re.fullmatch(r"\d{4}-(?:0[1-9]|1[0-2])", period)
            or _instant(f"{period}-01T00:00:00Z") is None):
        return unavailable("월간 대상 기간을 확인할 수 없습니다")
    if period >= released.strftime("%Y-%m"):
        return unavailable("대상 월이 발표 월 이전 완료 기간이라는 근거가 없습니다")
    actual = _number(event.get("actual"))
    if actual is None:
        return unavailable("유효한 실제값이 없습니다")

    year, month = map(int, period.split("-"))
    previous_period = f"{year - 1:04d}-12" if month == 1 else f"{year:04d}-{month - 1:02d}"
    previous = _number(event.get("actual_previous_current_series"))
    change = actual - previous if previous is not None else None
    prior_valid = event.get("actual_previous_period") == previous_period and change is not None and math.isfinite(change)
    change = change if prior_valid else None
    previous = previous if prior_valid else None
    pace = "LOWER" if change is not None and change < 0 else "HIGHER" if change is not None and change > 0 else "UNCHANGED" if change == 0 else "UNKNOWN"
    if definition.dimension == "PAYROLL_EMPLOYMENT":
        state = "EMPLOYMENT_INCREASED" if actual > 0 else "EMPLOYMENT_DECREASED" if actual < 0 else "EMPLOYMENT_UNCHANGED"
        text = "급여 일자리는 증가했습니다" if actual > 0 else "급여 일자리는 감소했습니다" if actual < 0 else "급여 일자리 순증감은 0입니다"
        if actual > 0 and pace == "LOWER":
            text += "; 증가폭은 직전 달보다 작지만 일자리 감소를 뜻하지 않습니다"
        elif actual < 0 and pace == "HIGHER":
            text += "; 감소폭이 줄어도 증가로 바뀐 것은 아닙니다"
        hypotheses = [{
            "title": "고용수요 약화·금리 하락 경로",
            "condition": "고용 감소·증가폭 둔화가 실업률·참가율·임금·다른 수요 자료에서도 확인될 때 검토",
            "opposite_case": "참가율·노동공급 변화나 정정으로 다른 결론이 나올 수 있으며 금리 하락만으로 기업 이익 개선을 확정하지 않습니다",
            "market_checks": ["금리 방향 대리와 실제 수익률·신용여건을 구분", "위험자산 반응·동시 발표·다음 거래일 반응 대조"],
            "company_checks": ["고객 수요와 최근 실적·이익 추정", "운전자본·차입 만기·현금흐름", "가격 부담·상대강도·정산 수급·유동성·실제 전략 조건"],
        }]
    else:
        state = "PRICES_INCREASED" if actual > 0 else "PRICES_DECREASED" if actual < 0 else "PRICES_UNCHANGED"
        text = "가격은 상승했습니다" if actual > 0 else "가격은 하락했습니다" if actual < 0 else "월간 가격 변화율은 0입니다"
        if actual > 0 and pace == "LOWER":
            text += "; 상승률이 낮아져도 가격 하락을 뜻하지 않습니다"
        hypotheses = [{
            "title": "물가 압력 완화·수요 유지 경로",
            "condition": "물가 상승률 둔화가 구성항목에서 확인되고 성장·고용·소비 수요가 유지될 때 검토",
            "opposite_case": "수요 악화가 물가를 낮추는 경우에는 기업 이익 감소가 할인율·조달비용 효과를 상쇄할 수 있습니다",
            "market_checks": ["정책 기대·명목/실질금리·달러 반응을 별도 확인", "관측 창 완료·교란·이론과 실제 반응의 불일치 대조"],
            "company_checks": ["기업별 수요·가격전가·수입 원가·통화/헤지 노출", "현금흐름·변동금리 부채·조달비용", "최근 실적·가격 부담·상대강도·정산 수급·유동성·실제 전략 조건"],
        }]
    root.update({"status": "OBSERVED_FACTOR", "observation": {
        "value": actual, "unit": definition.unit, "data_period": period, "state": state, "text": text,
        "previous_current_series": previous, "previous_period": previous_period if prior_valid else None,
        "change_from_previous": change, "pace": pace,
        "previous_unavailable_reason": None if prior_valid else "같은 수집 판본의 직전 달 계산 근거 없음 — 기존 설문 previous로 대체하지 않음",
    }, "hypotheses": hypotheses})
    if kind == "NFP":
        root["labor_context"] = build_labor_context(receipt, period=period,
            previous_period=previous_period, payroll_change=actual)
    return root
