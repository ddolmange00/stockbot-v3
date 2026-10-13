"""종목 핵심 수치의 판정 블록(`metric_evaluations.v1`) — 같은 섹터 동료 대비 · 자기 연간 이력 대비.

왜: 데스크 종목분석 요약은 "PER 13.8배" 같은 원값만으로는 좋은지 나쁜지 알 수 없다(2026-09-27 대표님).
판정은 화면이 만들면 안 된다(UI = 백엔드 사실의 투영) — 그래서 이 모듈이 규칙·표본·판본을 같이 싣는 판정을
생산하고, `scripts/ops/data_jobs/analysis_scores.py` 가 분석 정본마다 저장한다.

입력은 저장된 분석 정본(`company_analysis.v1`) 원문 dict 뿐이다(시계·네트워크·쓰기 0, 순수). 새 재무 공식은
영업이익률 하나(= 영업이익 ÷ 매출 × 100, 같은 기간 · 매출 > 0)뿐이고 나머지는 정본에 저장된 값을 그대로 쓴다.

규칙(`RULE_VERSION` 이 판본 — 바꾸면 판본을 올린다):

* 비교군 = 같은 시장 · 같은 ``identity.sector`` 의 분석 정본(표본 = 그 지표가 유한수인 종목 수, 자기 포함).
  표본이 ``MIN_SECTOR_SAMPLE`` 미만이면 ``NOT_READY`` + 사유(0·빈값으로 두지 않는다).
* 백분위 = 자기를 뺀 동료 중 자기보다 작은 값의 수 + 같은 값 수의 절반, ÷ (표본 - 1) × 100 (중간순위, 0~100).
  ``rank_high`` = 값이 큰 순서의 순위(1 = 최대).
* 위치 = 백분위 ≥ ``HIGH_AT`` → ``HIGH`` · ≤ ``LOW_AT`` → ``LOW`` · 그 사이 ``MIDDLE`` (값의 크기, 좋고 나쁨 아님).
* 판정 = 지표별 방향 규칙(`direction`)으로 위치를 옮긴다 — ``HIGHER_IS_FAVORABLE``: HIGH=유리·LOW=불리,
  ``LOWER_IS_FAVORABLE``: LOW=유리·HIGH=불리, ``NONE``(가격 위치·시총·변동성처럼 좋고 나쁨이 없는 값): 판정 null.
* 자기 이력 = 연간 재무 기간(ANNUAL, 회계연도 순) 값의 같은 백분위 · 위치 · 판정. 기간이 ``MIN_SELF_SAMPLE``
  미만이면 ``NOT_READY``. 과거 시계열이 정본에 없는 지표(PER·PBR 등)는 ``NOT_READY`` + 사유.
* 기준 시각(`as_of`) = 판정에 쓴 모든 입력(자기 + 동료 정본 ``pit_cutoff``) 중 가장 늦은 시각 — 동료 값은 각
  종목의 최신 저장 정본이라 기준 시각이 제각각이고, 판정 전체는 그 가장 늦은 시각에야 알 수 있다(look-ahead 없음).

PER·PBR 은 0 이하(적자·자본잠식)면 비교에서 뺀다(음수 배수는 크기 비교가 뜻이 없다) — 자기 값이 0 이하면
``NOT_READY`` + 사유. 피오트로스키는 9항목을 모두 관측한 종목끼리만 비교한다.
"""

from __future__ import annotations

import hashlib
import json
import math
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass
from datetime import UTC, datetime
from typing import Any

SCHEMA = "metric_evaluations.v1"
RULE_VERSION = "metric-eval.2026-09-27.1"
MIN_SECTOR_SAMPLE = 8
MIN_SELF_SAMPLE = 3
HIGH_AT = 66.67
LOW_AT = 33.33

HIGHER = "HIGHER_IS_FAVORABLE"
LOWER = "LOWER_IS_FAVORABLE"
NONE = "NONE"

RULES = {
    "group": "같은 시장 · 같은 identity.sector 의 저장 분석 정본(표본 = 그 지표가 유한수인 종목, 자기 포함)",
    "percentile": "자기를 뺀 동료 중 (작은 값 수 + 같은 값 수 ÷ 2) ÷ (표본 - 1) × 100 — 중간순위 0~100",
    "rank_high": "값이 큰 순서의 순위(1 = 최대)",
    "position": f"백분위 ≥ {HIGH_AT} → HIGH · ≤ {LOW_AT} → LOW · 그 사이 MIDDLE",
    "verdict": "HIGHER_IS_FAVORABLE: HIGH=FAVORABLE·LOW=UNFAVORABLE · LOWER_IS_FAVORABLE: 반대 · NONE: null · MIDDLE=NEUTRAL",
    "self_history": "연간(ANNUAL) 재무 기간 값의 같은 백분위(회계연도 순)",
    "min_sector_sample": MIN_SECTOR_SAMPLE,
    "min_self_sample": MIN_SELF_SAMPLE,
    "as_of": "판정에 쓴 입력(자기 + 동료 정본 pit_cutoff) 중 가장 늦은 시각",
    "positive_only": "PER·PBR 은 0 이하 값을 비교에서 뺀다",
}


def _finite(value: Any) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    number = float(value)
    return number if math.isfinite(number) else None


def _utc(value: Any) -> str | None:
    """ISO 시각 → RFC3339 UTC(`…Z`). 시간대가 없거나 해석 불가면 None."""
    if not isinstance(value, str) or len(value) <= 10:
        return None
    try:
        moment = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    if moment.tzinfo is None:
        return None
    return moment.astimezone(UTC).isoformat().replace("+00:00", "Z")


@dataclass(frozen=True)
class Observation:
    """한 종목의 지표 값 하나(또는 없는 사유)."""

    value: float | None
    reason: str | None = None
    as_of: str | None = None
    period: str | None = None
    unit: str | None = None


def _annual_periods(doc: Mapping[str, Any]) -> list[Mapping[str, Any]]:
    rows = [
        p
        for p in (doc.get("financial_periods") or [])
        if isinstance(p, Mapping) and p.get("period_type") == "ANNUAL" and isinstance(p.get("fiscal_year"), int)
    ]
    rows.sort(key=lambda p: p["fiscal_year"])
    # 같은 회계연도가 둘이면(범위 다름) 처음 것 — 정본 순서를 믿지 않고 연도로만 정렬한다.
    seen: set[int] = set()
    unique = []
    for p in rows:
        if p["fiscal_year"] in seen:
            continue
        seen.add(p["fiscal_year"])
        unique.append(p)
    return unique


def _operating_margin(period: Mapping[str, Any]) -> float | None:
    revenue = _finite(period.get("revenue"))
    profit = _finite(period.get("operating_profit"))
    if revenue is None or profit is None or revenue <= 0:
        return None
    return profit / revenue * 100.0


PeriodValue = Callable[[Mapping[str, Any]], float | None]


def _period_field(key: str) -> PeriodValue:
    return lambda period: _finite(period.get(key))


@dataclass(frozen=True)
class MetricSpec:
    key: str
    unit: str
    direction: str
    observe: Callable[[Mapping[str, Any]], Observation]
    #: 연간 이력 값(없으면 자기 이력 비교 없음 — ``history_reason``).
    history: PeriodValue | None = None
    history_reason: str | None = None
    positive_only: bool = False


def _valuation(key: str) -> Callable[[Mapping[str, Any]], Observation]:
    def observe(doc: Mapping[str, Any]) -> Observation:
        valuation = doc.get("valuation")
        if not isinstance(valuation, Mapping):
            return Observation(None, "분석 정본에 밸류에이션 없음")
        value = _finite(valuation.get(key))
        as_of = _utc(valuation.get("as_of"))
        if value is None:
            return Observation(None, f"분석 정본 밸류에이션에 {key.upper()} 값 없음", as_of)
        return Observation(value, None, as_of)

    return observe


def _latest_annual(read: PeriodValue, label: str) -> Callable[[Mapping[str, Any]], Observation]:
    def observe(doc: Mapping[str, Any]) -> Observation:
        periods = _annual_periods(doc)
        if not periods:
            return Observation(None, "연간 재무 기간 없음")
        latest = periods[-1]
        period = latest.get("period") if isinstance(latest.get("period"), str) else str(latest["fiscal_year"])
        as_of = _utc(doc.get("pit_cutoff"))
        value = read(latest)
        if value is None:
            return Observation(None, f"최근 연간({period})에 {label} 값 없음", as_of, period)
        return Observation(value, None, as_of, period)

    return observe


def _piotroski(doc: Mapping[str, Any]) -> Observation:
    p = doc.get("piotroski")
    if not isinstance(p, Mapping):
        return Observation(None, "분석 정본에 피오트로스키 없음")
    score = _finite(p.get("f_score"))
    coverage = _finite(p.get("coverage"))
    period = p.get("current_period") if isinstance(p.get("current_period"), str) else None
    as_of = _utc(doc.get("pit_cutoff"))
    if score is None:
        return Observation(None, "피오트로스키 점수 없음", as_of, period)
    if coverage != 9:
        shown = "?" if coverage is None else f"{coverage:g}"
        return Observation(None, f"9항목 중 {shown}항목만 관측 — 전 항목 관측 종목끼리만 비교", as_of, period)
    return Observation(score, None, as_of, period)


def _drawdown(doc: Mapping[str, Any]) -> Observation:
    derived = doc.get("derived_metrics")
    drawdown = derived.get("drawdown") if isinstance(derived, Mapping) else None
    if not isinstance(drawdown, Mapping):
        return Observation(None, "분석 정본에 고점 대비 낙폭 없음")
    value = _finite(drawdown.get("drawdown_from_close_pct"))
    as_of = _utc(derived.get("as_of")) if isinstance(derived, Mapping) else None
    if value is None:
        return Observation(None, "고점 대비 낙폭 값 없음", as_of)
    return Observation(value, None, as_of)


def _market_cap(doc: Mapping[str, Any]) -> Observation:
    identity = doc.get("identity") if isinstance(doc.get("identity"), Mapping) else {}
    for key, unit in (("market_cap_krw", "KRW"), ("market_cap_usd", "USD")):
        value = _finite(identity.get(key))
        if value is not None and value > 0:
            return Observation(value, None, _utc(doc.get("pit_cutoff")), None, unit)
    return Observation(None, "기업 정보에 시가총액 없음")


def _technical(key: str) -> Callable[[Mapping[str, Any]], Observation]:
    def observe(doc: Mapping[str, Any]) -> Observation:
        technicals = doc.get("technicals")
        if not isinstance(technicals, Mapping):
            return Observation(None, "분석 정본에 기술지표 없음")
        value = _finite(technicals.get(key))
        as_of = _utc(technicals.get("as_of"))
        if value is None:
            return Observation(None, "기술지표에 값 없음", as_of)
        return Observation(value, None, as_of)

    return observe


_NO_HISTORY = "과거 시계열 없음 — 분석 정본은 최신 한 값만 저장"

METRICS: tuple[MetricSpec, ...] = (
    MetricSpec("per", "x", LOWER, _valuation("per"), history_reason=_NO_HISTORY, positive_only=True),
    MetricSpec("pbr", "x", LOWER, _valuation("pbr"), history_reason=_NO_HISTORY, positive_only=True),
    MetricSpec("roa_pct", "pct", HIGHER, _latest_annual(_period_field("roa_pct"), "ROA"), _period_field("roa_pct")),
    MetricSpec("operating_margin_pct", "pct", HIGHER, _latest_annual(_operating_margin, "영업이익률"), _operating_margin),
    MetricSpec("gross_margin_pct", "pct", HIGHER, _latest_annual(_period_field("gross_margin_pct"), "매출총이익률"), _period_field("gross_margin_pct")),
    MetricSpec("revenue_yoy_pct", "pct", HIGHER, _latest_annual(_period_field("revenue_yoy_pct"), "매출 증가율"), _period_field("revenue_yoy_pct")),
    MetricSpec("debt_ratio_pct", "pct", LOWER, _latest_annual(_period_field("debt_ratio_pct"), "부채비율"), _period_field("debt_ratio_pct")),
    MetricSpec("current_ratio_pct", "pct", HIGHER, _latest_annual(_period_field("current_ratio_pct"), "유동비율"), _period_field("current_ratio_pct")),
    MetricSpec("interest_coverage", "x", HIGHER, _latest_annual(_period_field("interest_coverage"), "이자보상배율"), _period_field("interest_coverage")),
    MetricSpec("piotroski_f_score", "score", HIGHER, _piotroski, history_reason=_NO_HISTORY),
    MetricSpec("drawdown_from_close_pct", "pct", NONE, _drawdown, history_reason=_NO_HISTORY),
    MetricSpec("market_cap", "currency", NONE, _market_cap, history_reason=_NO_HISTORY),
    MetricSpec("realized_vol_annual_pct", "pct", NONE, _technical("realized_vol_annual_pct"), history_reason=_NO_HISTORY),
)


@dataclass(frozen=True)
class Peer:
    """비교군에 들어가는 한 종목의 요약(원문 dict 를 오래 들고 있지 않게)."""

    symbol: str
    sector: str | None
    pit_cutoff: str | None
    observations: Mapping[str, Observation]


def summarize(doc: Mapping[str, Any]) -> Peer:
    identity = doc.get("identity") if isinstance(doc.get("identity"), Mapping) else {}
    sector = identity.get("sector") if isinstance(identity.get("sector"), str) and identity.get("sector") else None
    return Peer(
        symbol=str(identity.get("symbol") or ""),
        sector=sector,
        pit_cutoff=_utc(doc.get("pit_cutoff")),
        observations={spec.key: spec.observe(doc) for spec in METRICS},
    )


def _percentile(value: float, others: Iterable[float]) -> tuple[float, int, int]:
    """(백분위, 값이 큰 순 순위, 표본) — 표본은 자기 포함."""
    others = list(others)
    less = sum(1 for v in others if v < value)
    equal = sum(1 for v in others if v == value)
    greater = len(others) - less - equal
    n = len(others) + 1
    pct = (less + equal / 2.0) / (n - 1) * 100.0 if n > 1 else 50.0
    return round(pct, 1), greater + 1, n


def _position(pct: float) -> str:
    if pct >= HIGH_AT:
        return "HIGH"
    if pct <= LOW_AT:
        return "LOW"
    return "MIDDLE"


def _verdict(direction: str, position: str) -> str | None:
    if direction == NONE:
        return None
    if position == "MIDDLE":
        return "NEUTRAL"
    favorable = (position == "HIGH") == (direction == HIGHER)
    return "FAVORABLE" if favorable else "UNFAVORABLE"


def _median(values: list[float]) -> float:
    ordered = sorted(values)
    mid = len(ordered) // 2
    return ordered[mid] if len(ordered) % 2 else (ordered[mid - 1] + ordered[mid]) / 2.0


def _eligible(spec: MetricSpec, obs: Observation) -> float | None:
    if obs.value is None:
        return None
    if spec.positive_only and obs.value <= 0:
        return None
    return obs.value


def _sector_block(spec: MetricSpec, me: Peer, obs: Observation, peers: list[Peer]) -> tuple[dict[str, Any], list[str]]:
    base: dict[str, Any] = {
        "status": "NOT_READY",
        "group_basis": "SECTOR",
        "group": me.sector,
        "sample": None,
        "min_sample": MIN_SECTOR_SAMPLE,
        "percentile": None,
        "rank_high": None,
        "median": None,
        "position": None,
        "verdict": None,
        "peer_as_of_min": None,
        "peer_as_of_max": None,
        "blank_reason": None,
    }
    mine = _eligible(spec, obs)
    if mine is None:
        base["blank_reason"] = obs.reason or "0 이하 값은 비교에서 뺌"
        return base, []
    if me.sector is None:
        base["blank_reason"] = "섹터 없음 — 기업 정보에 섹터 칸 없음"
        return base, []
    group = [
        p for p in peers
        if p.symbol != me.symbol and p.sector == me.sector and _eligible(spec, p.observations[spec.key]) is not None
    ]
    values = [_eligible(spec, p.observations[spec.key]) for p in group]
    others = [v for v in values if v is not None]
    if spec.key == "market_cap":
        # 통화가 다른 시총은 비교하지 않는다(같은 시장이면 같은 통화지만 방어).
        unit = obs.unit
        paired = [(p, v) for p, v in zip(group, values, strict=True) if p.observations[spec.key].unit == unit and v is not None]
        group = [p for p, _ in paired]
        others = [v for _, v in paired]
    base["sample"] = len(others) + 1
    if len(others) + 1 < MIN_SECTOR_SAMPLE:
        base["blank_reason"] = f"같은 섹터에 값 있는 종목 {len(others) + 1}개 — 최소 {MIN_SECTOR_SAMPLE}개"
        return base, []
    pct, rank, n = _percentile(mine, others)
    position = _position(pct)
    stamps = sorted(s for s in (p.pit_cutoff for p in group) if s)
    base.update(
        {
            "status": "READY",
            "sample": n,
            "percentile": pct,
            "rank_high": rank,
            "median": _median([*others, mine]),
            "position": position,
            "verdict": _verdict(spec.direction, position),
            "peer_as_of_min": stamps[0] if stamps else None,
            "peer_as_of_max": stamps[-1] if stamps else None,
        }
    )
    return base, stamps


def _self_block(spec: MetricSpec, doc: Mapping[str, Any], obs: Observation) -> dict[str, Any]:
    base: dict[str, Any] = {
        "status": "NOT_READY",
        "sample": None,
        "min_sample": MIN_SELF_SAMPLE,
        "periods": [],
        "values": [],
        "percentile": None,
        "position": None,
        "verdict": None,
        "blank_reason": None,
    }
    if spec.history is None:
        base["blank_reason"] = spec.history_reason or _NO_HISTORY
        return base
    if obs.value is None:
        base["blank_reason"] = obs.reason
        return base
    series = []
    for period in _annual_periods(doc):
        value = spec.history(period)
        if value is not None:
            label = period.get("period") if isinstance(period.get("period"), str) else str(period["fiscal_year"])
            series.append((label, value))
    base["periods"] = [label for label, _ in series]
    base["values"] = [value for _, value in series]
    base["sample"] = len(series)
    if len(series) < MIN_SELF_SAMPLE or series[-1][0] != obs.period:
        base["blank_reason"] = f"연간 값 {len(series)}개 — 최소 {MIN_SELF_SAMPLE}개(최근 연도 포함)"
        return base
    pct, _, _ = _percentile(series[-1][1], [v for _, v in series[:-1]])
    position = _position(pct)
    base.update({"status": "READY", "percentile": pct, "position": position, "verdict": _verdict(spec.direction, position)})
    return base


def evaluate(doc: Mapping[str, Any], peers: list[Peer]) -> dict[str, Any]:
    """분석 정본 하나의 판정 블록. ``peers`` = 같은 시장의 모든 정본 요약(자기 포함해도 된다 — 기호로 뺀다)."""
    me = summarize(doc)
    identity = doc.get("identity") if isinstance(doc.get("identity"), Mapping) else {}
    market = identity.get("market")
    stamps: list[str] = [me.pit_cutoff] if me.pit_cutoff else []
    metrics = []
    for spec in METRICS:
        obs = me.observations[spec.key]
        sector, used = _sector_block(spec, me, obs, peers)
        stamps.extend(used)
        unit = obs.unit if spec.unit == "currency" else spec.unit
        metrics.append(
            {
                "metric": spec.key,
                "unit": unit,
                "direction": spec.direction,
                "value": obs.value,
                "period": obs.period,
                "as_of": obs.as_of,
                "status": "READY" if obs.value is not None else "NOT_READY",
                "blank_reason": obs.reason,
                "sector": sector,
                "self_history": _self_block(spec, doc, obs),
            }
        )
    universe = [p for p in peers if p.symbol != me.symbol]
    body = {
        "schema": SCHEMA,
        "rule_version": RULE_VERSION,
        "as_of": max(stamps) if stamps else None,
        "universe": {"market": market, "source": "company_analysis 저장 정본", "count": len(universe) + 1},
        "rules": RULES,
        "metrics": metrics,
    }
    body["digest"] = hashlib.sha256(json.dumps(body, sort_keys=True, ensure_ascii=False).encode("utf-8")).hexdigest()[:16]
    return body
