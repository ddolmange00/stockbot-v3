"""Read same-capture labor levels without declaring a regime or selecting securities."""
from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import asdict
from typing import Any

from stockbot.analysis.macro_interpretation import _number
from stockbot.shared.contracts.macro_actual import BLS_LABOR_DEFINITIONS

RULE_VERSION = "macro-labor.v1.current_series"
LIMITS = [
    "급여 일자리는 사업체조사(CES), 실업률·참가율은 가구조사(CPS)이며 모집단·정의가 다릅니다.",
    "실업률 하락은 참가율·노동공급 변화와 함께 확인해야 하며 고용수요 개선을 단독 확정하지 않습니다.",
    "평균 시간당 보수는 명목 평균이며 근로자·산업 구성 변화의 영향이 있습니다. 개인 임금·실질 구매력 개선은 별도 확인해야 합니다.",
    "주당 노동시간 평균은 산업 구성·유급 시간 등의 영향을 받습니다. 지표의 동행만으로 원인·통화정책·기업 순효과를 확정하지 않습니다.",
    "현재 공식 시계열의 같은 수집 판본이며 최초 발표값·정정 전 값·독립 원문 재검증은 아닙니다.",
]


def build_labor_context(receipt: Mapping[str, Any], *, period: str, previous_period: str,
                        payroll_change: float) -> dict[str, Any]:
    raw = receipt.get("labor_components")
    basis_valid = (isinstance(raw, Mapping) and raw.get("schema") == "macro_labor_inputs.v1"
        and raw.get("data_period") == period and raw.get("source") == "BLS_PUBLIC_DATA_API"
        and raw.get("basis") == "CURRENT_OFFICIAL_SERIES" and raw.get("seasonal_adjustment") == "SA")
    inputs = raw.get("components") if isinstance(raw, Mapping) else None
    rows = inputs if isinstance(inputs, list) else []
    components: list[dict[str, Any]] = []
    for metric, definition in BLS_LABOR_DEFINITIONS.items():
        row: dict[str, Any] = {
            "metric": metric, "definition": asdict(definition), "status": "NOT_READY",
            "reason": None, "observation": None,
        }
        matches = [item for item in rows if isinstance(item, Mapping) and item.get("metric") == metric]
        reason = None
        if not basis_valid:
            reason = "같은 실제값 수집 판본의 공식 고용 구성 입력이 없습니다"
        elif len(matches) != 1:
            reason = "공식 고용 구성 입력이 없거나 중복되어 단일 원천을 확정할 수 없습니다"
        else:
            item = matches[0]
            current = item.get("current")
            previous = item.get("previous")
            if (item.get("series_id") != definition.series_id or item.get("unit") != definition.unit
                    or item.get("survey") != definition.survey or not isinstance(current, Mapping)
                    or current.get("period") != period):
                reason = "고용 구성 입력의 시계열·단위·조사·대상 월이 공식 정의와 다릅니다"
            else:
                value = _number(current.get("value"))
                if not _valid_level(metric, value):
                    reason = "대상 월의 유효한 고용 구성 관측값이 없습니다"
                else:
                    prior = _number(previous.get("value")) if isinstance(previous, Mapping) else None
                    valid_prior = (isinstance(previous, Mapping) and previous.get("period") == previous_period
                                   and _valid_level(metric, prior))
                    prior = prior if valid_prior else None
                    change = None
                    prior_reason = "같은 수집 판본의 직전 월 관측값·기간이 없습니다" if prior is None else None
                    if prior is not None:
                        if definition.change_calculation == "MOM_PERCENT":
                            change = (value / prior - 1) * 100 if prior > 0 else None
                            if change is None:
                                prior_reason = "직전 월 보수가 0이어서 월간 변화율을 계산할 수 없습니다"
                        else:
                            change = value - prior
                        if change is not None:
                            change = round(change, 10) if math.isfinite(change) else None
                            if change is None:
                                prior_reason = "월간 변화 계산이 유한 범위를 벗어났습니다"
                    direction = "UNKNOWN" if change is None else "UP" if change > 0 else "DOWN" if change < 0 else "UNCHANGED"
                    row.update(status="OBSERVED_LEVEL", observation={
                        "value": value, "unit": definition.unit, "data_period": period,
                        "previous_value": prior, "previous_period": previous_period if prior is not None else None,
                        "change": change, "change_unit": definition.change_unit,
                        "change_calculation": definition.change_calculation,
                        "direction": direction, "change_unavailable_reason": prior_reason,
                    })
        if reason:
            row["reason"] = reason
        components.append(row)
    observed = sum(row["status"] == "OBSERVED_LEVEL" for row in components)
    directions = {row["metric"]: row["observation"]["direction"] if row["observation"] else "UNKNOWN"
                  for row in components}
    notes: list[dict[str, str]] = []
    unemployment = directions["UNEMPLOYMENT_RATE"]
    participation = directions["PARTICIPATION_RATE"]
    if unemployment == "DOWN" and participation == "DOWN":
        notes.append({"code": "UNEMPLOYMENT_DOWN_PARTICIPATION_DOWN",
                      "text": "실업률과 참가율이 함께 하락했습니다. 노동공급·분모 변화를 구분하기 전 고용수요 개선을 확정하지 않습니다."})
    if payroll_change > 0 and unemployment == "UP":
        notes.append({"code": "PAYROLL_UP_UNEMPLOYMENT_UP",
                      "text": "급여 일자리는 증가했지만 가구조사 실업률도 상승했습니다. 두 조사의 모집단 차이·노동공급 변화를 대조해야 합니다."})
    if payroll_change < 0 and unemployment == "UP":
        notes.append({"code": "PAYROLL_DOWN_UNEMPLOYMENT_UP",
                      "text": "급여 일자리 감소와 실업률 상승이 함께 관측됐습니다. 참가율·정정·다른 수요 자료를 확인하기 전 경기 국면이나 원인을 확정하지 않습니다."})
    if directions["HOURLY_EARNINGS"] == "UP" and directions["WEEKLY_HOURS"] == "DOWN":
        notes.append({"code": "AVERAGE_EARNINGS_UP_HOURS_DOWN",
                      "text": "평균 시간당 보수 상승과 평균 주당 노동시간 감소가 함께 관측됐습니다. 구성 변화·물가·총 노동소득을 확인하기 전 구매력 개선을 확정하지 않습니다."})
    return {
        "schema": "macro_labor_context.v1", "rule_version": RULE_VERSION,
        "authority": "EXPLANATION_ONLY", "trade_weight": 0,
        "status": "COMPLETE_LEVELS" if observed == len(components) else "PARTIAL" if observed else "NOT_READY",
        "data_period": period, "captured_at_utc": receipt.get("captured_at_utc"),
        "raw_sha256": receipt.get("raw_sha256"), "hash_basis": "STORED_CAPTURE_RECEIPT",
        "coverage": {"observed_levels": observed, "required_levels": len(components)},
        "components": components, "observation_notes": notes, "limits": list(LIMITS),
        "regime_status": "NOT_DETERMINED", "company_effect_status": "NOT_EVALUATED",
    }


def _valid_level(metric: str, value: float | None) -> bool:
    if value is None or value < 0:
        return False
    if metric in {"UNEMPLOYMENT_RATE", "PARTICIPATION_RATE"}:
        return value <= 100
    return True
