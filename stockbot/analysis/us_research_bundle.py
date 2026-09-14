"""Pure assembly helpers for the seven-source US research bundle."""
from __future__ import annotations

import hashlib
import json
from datetime import date

from stockbot.shared.contracts.chart_series import ChartSeries
from stockbot.shared.contracts.us_research import (
    US_RESEARCH_COMPONENT_KEYS,
    UsResearchComponent,
    UsResearchMetric,
    UsResearchRecord,
    UsResearchSnapshot,
)

_LABELS = {
    "capital_quality": ("자본배분·이익의 질", "SEC EDGAR companyfacts", "10-Q / 10-K"),
    "equity_supply": ("희석·주식 공급 파이프라인", "SEC filings", "event-driven"),
    "segment_facts": ("사업부·지역·제품 공시", "SEC inline XBRL", "10-Q / 10-K"),
    "earnings_history": ("실적 surprise·가격 반응", "Finnhub + pinned daily bars", "quarterly"),
    "fails_to_deliver": ("인도 실패 잔고", "SEC Fails-to-Deliver", "semi-monthly publication"),
    "sector_official": ("섹터 공식 데이터", "US official sector APIs", "source-specific"),
    "fund_holdings": ("등록펀드 공개 보유", "SEC Form N-PORT", "quarterly bulk"),
}


def unavailable_component(key: str, reason: str, *, broken: bool = False) -> UsResearchComponent:
    label, source, cadence = _LABELS[key]
    return UsResearchComponent(
        key=key, label=label, source=source, cadence=cadence,
        health="BROKEN" if broken else "UNSUPPORTED", as_of=None, revision=None,
        blank_reason=reason,
    )


def build_earnings_history_component(
    rows: list[dict], *, chart_series: ChartSeries, observed_at: str,
) -> UsResearchComponent:
    bars = chart_series.bars
    records: list[UsResearchRecord] = []
    for row in rows:
        event = str(row.get("date") or "")
        try:
            date.fromisoformat(event)
        except ValueError:
            continue
        hour = str(row.get("hour") or "").lower()
        baseline_candidates = [bar for bar in bars if bar.date < event]
        reaction_candidates = [bar for bar in bars if bar.date >= event]
        if hour != "bmo":
            baseline_candidates = [bar for bar in bars if bar.date <= event]
            reaction_candidates = [bar for bar in bars if bar.date > event]
        baseline = baseline_candidates[-1].close if baseline_candidates else None
        metrics: list[UsResearchMetric] = []
        for key, label in (
            ("eps_actual", "EPS 실제"), ("eps_estimate", "EPS 예상"),
            ("revenue_actual", "매출 실제"), ("revenue_estimate", "매출 예상"),
        ):
            value = row.get(key)
            if isinstance(value, (int, float)) and not isinstance(value, bool):
                metrics.append(UsResearchMetric(key, label, float(value), "USD"))
        actual, estimate = row.get("eps_actual"), row.get("eps_estimate")
        if isinstance(actual, (int, float)) and isinstance(estimate, (int, float)) and estimate != 0:
            metrics.append(UsResearchMetric(
                "eps_surprise_pct", "EPS surprise", (float(actual) - float(estimate)) / abs(float(estimate)) * 100.0, "%"
            ))
        if baseline is not None:
            for horizon in (1, 5, 20):
                if len(reaction_candidates) >= horizon:
                    value = (reaction_candidates[horizon - 1].close / baseline - 1.0) * 100.0
                    metrics.append(UsResearchMetric(
                        f"reaction_{horizon}d_pct", f"발표 후 {horizon}거래일", value, "%"
                    ))
        metrics.extend((
            UsResearchMetric("hour", "발표 시각", hour or "unknown"),
            UsResearchMetric("bar_revision", "가격봉 revision", chart_series.bar_set_id),
        ))
        records.append(UsResearchRecord(
            record_id=f"earnings:{row.get('symbol')}:{event}", kind="EARNINGS_EVENT",
            title=f"{event} 실적 발표", period=event,
            source_url="https://finnhub.io/docs/api/earnings-calendar",
            metrics=tuple(metrics),
            note=("BMO는 발표일 직전 종가, AMC/시각불명은 발표일 종가를 기준으로 이후 완료 일봉 반응을 계산했습니다."),
        ))
    raw = json.dumps([row.to_dict() for row in records], sort_keys=True, separators=(",", ":"))
    revision = "earnings_history_" + hashlib.sha256(raw.encode()).hexdigest()[:24]
    return UsResearchComponent(
        key="earnings_history", label="실적 surprise·가격 반응",
        source="Finnhub earnings calendar + pinned KIS daily bars", cadence="quarterly",
        health="LIVE", as_of=observed_at, revision=revision, records=tuple(records),
        blank_reason=(None if records else "과거 발표일·실제/예상치 행이 없습니다."),
        coverage=min(1.0, len(records) / 4),
    )


def build_us_research_snapshot(
    components: list[UsResearchComponent], *, observed_at: str,
) -> UsResearchSnapshot:
    by_key = {component.key: component for component in components}
    ordered = tuple(by_key[key] for key in US_RESEARCH_COMPONENT_KEYS)
    usable = [item for item in ordered if item.health in {"LIVE", "STALE"}]
    if not usable:
        raise ValueError("US research has no usable component")
    content = [
        {
            "key": item.key, "health": item.health, "revision": item.revision,
            "as_of": item.as_of, "record_ids": [row.record_id for row in item.records],
        }
        for item in ordered
    ]
    revision = "us_research_" + hashlib.sha256(json.dumps(
        content, sort_keys=True, separators=(",", ":"),
    ).encode()).hexdigest()[:24]
    return UsResearchSnapshot(
        observed_at=observed_at, source_revision=revision, components=ordered,
    )


__all__ = [
    "build_earnings_history_component", "build_us_research_snapshot", "unavailable_component",
]
