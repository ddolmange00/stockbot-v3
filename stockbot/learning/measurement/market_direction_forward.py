"""W6-e — 시장축(방향) **일 단위 관측** forward 정산기.

정산할 대상이 둘이다.

1. ``regime_plan`` 이 사전 등록한 국면 판정(``data/learning/regime_plan/judgment_log.jsonl``).
   :mod:`trade.strategy.regime_plan` 은 판정을 append-only 로 등록하면서 정산 계약을 문자열로
   못박아 뒀지만(``"bull→지수 +5/+21세션 수익>0 · bear→<0 · sideways→|수익|<밴드"``)
   ``settlement_blank_reason`` 이 "정산기 미구현(DK-17⑤ 후속)" 이었다 — 등록만 쌓이고 아무도
   채점하지 않았다. 이 모듈이 그 계약을 **그대로** 이행한다.
2. W6-e 가 새로 생산하는 시장 내부지표 일 원장(``market_internals_history_path`` — 20/50/200일선
   위 비율·52주 신고/신저·세션간 A/D·쏠림 HHI). 이것들이 지수 forward 수익과 **어떤 관계라도**
   있는지는 아직 아무도 모른다. 여기서 재되, 결론은 표본이 찰 때까지 내지 않는다.

## 관측 단위 = DAY (per-stock 경로 금지)

시장 폭·국면은 그날 모든 종목에 동일한 값이라 **종목 간 대조가 없다**. 그래서 per-candidate
태그 경로(``reject_tracker.tag_day_stratified``)로 보내면 안 된다 — 그 검정은 같은 날 종목
사이의 처치/대조 2x2 를 만드는 것이라 DAY_LEVEL 신호에는 정의 자체가 성립하지 않는다
(:mod:`trade.learn.measurement.reject_tracker.signal_unit_registry` 상단 규율 · ``breadth.py``
NOTE). 여기서는 **하루가 한 관측**이고, 표본 수는 후보 수가 아니라 날 수다.

## 새 모듈인 이유(§7-6 최후 수단 판정)

기존 ``measurement/`` 정산기는 전부 관측 단위가 종목이다: ``candidate_grade_forward``(후보별
rank-IC) · ``core_screen_forward``(스크린 종목별) · ``reject_tracker/*``(후보 태그).
``reject_tracker/breadth_cohort`` 만 DAY 단위지만 그 측정 대상은 "우리가 고른 종목의 적중률"
이라 지수 방향과 다른 사실이고, 패키지도 후보/기각 전용이다. 시장 지수 방향 판정을 그 안에
넣으면 후보 없는 로직이 후보 패키지에 들어가 다음 사람이 못 찾는다. 그래서 형제 모듈로 둔다.

## 계약은 원장에서 읽는다 (사후 지표 갈아타기 차단)

지평(``horizons_sessions``)·기준 세션(``asof_session``)·판정 라벨(``trend_state``)은 **등록
행이 이미 들고 있는 값**이다. 이 모듈이 고르지 않는다(``candidate_grade_forward`` 와 같은 규율).
이 모듈이 추가로 고정하는 것은 두 개뿐이고 둘 다 결과를 보기 전에 박는다:

* ``sideways`` 판정의 "밴드" — 등록 시점까지의 **실현변동성**으로 만든다
  (``band = coefficient * sigma_daily(window) * sqrt(h)``). 고정 %(예: ±2%)는 변동성 국면이
  바뀌면 같은 판정을 다른 잣대로 재는 것이라 쓰지 않는다. 계수·창은 :class:`MarketDirectionContract`.
* 최소 관측 = 60 **일**(``min_observation_days``). 그 전에는 어떤 방향 주장도 하지 않는다
  (``INSUFFICIENT_SAMPLE``) — 표본 3 개로 "적중률 33%" 를 말하는 것이 이 프로젝트가 반복해서
  당한 사고다.

## 정직성 제약(값을 만들지 않는다)

* **Brier 는 확률 예보가 있을 때만** 낸다. 현재 판정 원장은 라벨(bull/sideways/bear)만 싣고
  확률을 싣지 않으므로 Brier 는 ``None`` + 사유 :data:`BRIER_NO_PROBABILITY` 다. 라벨을
  1.0/0.0 으로 캐스팅해 Brier 를 만들어내면 "우리는 100% 확신했다"는 없던 예보를 채점하는 것이다.
  행에 ``direction_probability``(상승 확률)가 들어오는 순간 자동으로 채점된다.
* **겹치는 창은 독립이 아니다.** h=5 판정을 매일 등록하면 5일 forward 창이 4/5 겹친다. 그래서
  ``observed_days`` 와 별도로 ``independent_windows = observed_days // h`` 를 함께 낸다. 유의성
  주장(t/p)은 이 모듈이 내지 않는다 — 겹친 표본에 검정을 걸면 반보수적으로 부풀려진다.
* 미도래 지평·결측 종가는 ``PENDING``/``DROP`` 으로 남기고 부분 표본으로 결론내지 않는다.

가중 0 · 주문 무접촉 · 순수 계산 + 판독 전용 I/O(측정물).
"""
from __future__ import annotations

import json
import math
import statistics
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from itertools import pairwise
from pathlib import Path
from typing import Any

from stockbot.learning.information_coefficient import spearman_ic

MARKET_DIRECTION_FORWARD_SCHEMA = "market_direction_forward.v1"
#: 리포트 파일명(판정 원장과 같은 디렉터리 — 같은 계보를 한자리에서 읽게).
MARKET_DIRECTION_FORWARD_FILENAME = "market_direction_forward.json"

#: 정산 상태 — 지평 미도래(다음 실행에서 다시 본다).
PENDING_HORIZON_NOT_ARRIVED = "horizon_not_arrived"
#: 기준 세션 종가가 지수 원장에 없다(그 날짜 봉 부재) — 채점 불가.
DROP_BASE_CLOSE_MISSING = "base_close_missing"
#: 등록 행에 판정 라벨/기준 세션/지평이 없다(구 스키마) — 채점 불가.
DROP_MALFORMED_ROW = "malformed_row"
#: Brier 미산출 사유 — 확률 예보가 원장에 없다(라벨만 있다).
BRIER_NO_PROBABILITY = "NO_PROBABILITY_FORECAST"

VERDICT_INSUFFICIENT_SAMPLE = "INSUFFICIENT_SAMPLE"
VERDICT_MEASURED = "MEASURED"

#: 방향 판정이 아닌 라벨(밴드 안 머무름을 재는 것이지 상승/하락을 맞히는 것이 아니다).
NON_DIRECTIONAL_LABEL = "sideways"


@dataclass(frozen=True)
class MarketDirectionContract:
    """결과를 보기 전에 고정하는 판정 계약. 이 값들을 사후에 바꾸면 측정이 아니다."""

    board: str = "KOSPI"
    basis: str = "CLOSE_TO_CLOSE"
    observation_unit: str = "DAY"
    min_observation_days: int = 60
    #: sideways 밴드 = coefficient * (기준 세션까지의 일간 실현변동성) * sqrt(h)
    sideways_band_sigma_window: int = 60
    sideways_band_coefficient: float = 0.5

    def to_dict(self) -> dict[str, Any]:
        return {
            "board": self.board,
            "basis": self.basis,
            "observation_unit": self.observation_unit,
            "min_observation_days": self.min_observation_days,
            "sideways_band_sigma_window": self.sideways_band_sigma_window,
            "sideways_band_coefficient": self.sideways_band_coefficient,
            "direction_rule": (
                "bull → 지수 h세션 수익 > 0 · bear → < 0 · sideways → |수익| < 밴드 "
                "(regime_plan.build_regime_plan measurement.contract 원문)"
            ),
        }


@dataclass(frozen=True)
class JudgmentOutcome:
    """등록 판정 1건 x 지평 1개의 채점 결과."""

    judgment_id: str
    asof_session: str          # 판정 기준 완료 세션(YYYY-MM-DD)
    trading_date: str
    label: str                 # trend_state
    horizon_sessions: int
    forward_session: str | None
    forward_return_pct: float | None
    band_pct: float | None     # sideways 판정에만 의미
    hit: bool | None
    status: str                # "settled" | PENDING_* | DROP_*
    #: 등록 행이 실은 상승 확률(0~1). 현재 regime_plan 은 라벨만 싣는다 → 항상 None.
    #: 값이 실리기 시작하면 Brier 가 자동으로 채점된다(라벨을 1.0/0.0 으로 캐스팅하지 않는다).
    direction_probability: float | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "judgment_id": self.judgment_id,
            "asof_session": self.asof_session,
            "trading_date": self.trading_date,
            "label": self.label,
            "horizon_sessions": self.horizon_sessions,
            "forward_session": self.forward_session,
            "forward_return_pct": self.forward_return_pct,
            "band_pct": self.band_pct,
            "hit": self.hit,
            "status": self.status,
            "direction_probability": self.direction_probability,
        }


@dataclass(frozen=True)
class HorizonVerdict:
    """한 지평의 집계 — 결론은 표본이 찰 때까지 내지 않는다."""

    horizon_sessions: int
    observed_days: int
    independent_windows: int
    settled: int
    pending: int
    dropped: int
    hit_rate: float | None
    base_rate_up: float | None       # 같은 채점 집합의 상승 기저율(비교 기준)
    brier: float | None
    brier_blank_reason: str | None
    by_label: dict[str, dict[str, Any]]
    internals_ic: dict[str, float | None]
    status: str

    def to_dict(self) -> dict[str, Any]:
        return {
            "horizon_sessions": self.horizon_sessions,
            "observed_days": self.observed_days,
            "independent_windows": self.independent_windows,
            "settled": self.settled,
            "pending": self.pending,
            "dropped": self.dropped,
            "hit_rate": self.hit_rate,
            "base_rate_up": self.base_rate_up,
            "brier": self.brier,
            "brier_blank_reason": self.brier_blank_reason,
            "by_label": self.by_label,
            "internals_ic": self.internals_ic,
            "status": self.status,
        }


@dataclass(frozen=True)
class MarketDirectionReport:
    schema_version: str
    generated_at_utc: str
    contract: dict[str, Any]
    horizons: list[dict[str, Any]]
    outcomes: list[dict[str, Any]]
    blank_reason: str | None = None
    overlap_caveat: str = (
        "겹치는 forward 창은 독립 표본이 아니다 — observed_days 가 아니라 "
        "independent_windows 가 유효 표본 수의 상한이다. 이 리포트는 유의성(t/p)을 내지 않는다."
    )
    internals_days: int = 0
    internals_metrics: tuple[str, ...] = field(default_factory=tuple)

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "generated_at_utc": self.generated_at_utc,
            "contract": self.contract,
            "overlap_caveat": self.overlap_caveat,
            "internals_days": self.internals_days,
            "internals_metrics": list(self.internals_metrics),
            "horizons": self.horizons,
            "outcomes": self.outcomes,
            "blank_reason": self.blank_reason,
        }


# ── 판독 ────────────────────────────────────────────────────────────────────

def read_judgment_log(path: str | Path) -> list[dict[str, Any]]:
    """append-only 판정 원장 → 행 리스트. 부재 = []. 손상 행은 건너뛴다(전체를 죽이지 않는다)."""
    try:
        text = Path(path).read_text(encoding="utf-8")
    except OSError:
        return []
    rows: list[dict[str, Any]] = []
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            row = json.loads(line)
        except ValueError:
            continue
        if isinstance(row, dict):
            rows.append(row)
    return rows


def read_internals_history(path: str | Path) -> dict[str, dict[str, Any]]:
    """시장 내부지표 일 원장 → ``{세션(YYYY-MM-DD): {지표: 값}}``. 부재/손상 = {}."""
    try:
        payload = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    sessions = payload.get("sessions") if isinstance(payload, dict) else None
    if not isinstance(sessions, dict):
        return {}
    return {
        str(session): value
        for session, value in sessions.items()
        if isinstance(value, dict)
    }


# ── 순수 계산 ───────────────────────────────────────────────────────────────

def _finite(value: object) -> bool:
    return (
        isinstance(value, (int, float))
        and not isinstance(value, bool)
        and math.isfinite(value)
    )


def realized_sigma_pct(closes: Sequence[float], window: int) -> float | None:
    """기준 세션까지의 일간 로그수익 표준편차(%). 표본 부족/비정상 = None(밴드 없음)."""
    usable = [float(c) for c in closes if _finite(c) and c > 0]
    if len(usable) < 3:
        return None
    tail = usable[-(window + 1):]
    if len(tail) < 3:
        return None
    rets = [math.log(b / a) for a, b in pairwise(tail)]
    if len(rets) < 2:
        return None
    try:
        sigma = statistics.stdev(rets)
    except statistics.StatisticsError:
        return None
    return sigma * 100.0 if math.isfinite(sigma) else None


def settle_judgment_rows(
    rows: Sequence[Mapping[str, Any]],
    closes_by_session: Mapping[str, float],
    *,
    contract: MarketDirectionContract | None = None,
) -> list[JudgmentOutcome]:
    """등록 행 x 지평 → 채점. ``closes_by_session`` = 지수 종가(세션 오름차순 dict).

    기준가 = 판정 행의 ``asof_session`` 종가다. 그 세션은 **판정 시점에 이미 완료된 세션**이라
    look-ahead 가 구조적으로 불가능하다(등록 시각 이후의 봉을 기준으로 삼지 않는다).
    """
    c = contract or MarketDirectionContract()
    sessions = sorted(closes_by_session)
    position = {session: i for i, session in enumerate(sessions)}
    closes = [float(closes_by_session[s]) for s in sessions]
    outcomes: list[JudgmentOutcome] = []
    for row in rows:
        judgment_id = row.get("judgment_id")
        asof = row.get("asof_session")
        label = row.get("trend_state")
        horizons = row.get("horizons_sessions")
        if not (
            isinstance(judgment_id, str)
            and isinstance(asof, str)
            and isinstance(label, str)
            and isinstance(horizons, list)
            and horizons
        ):
            outcomes.append(
                JudgmentOutcome(
                    judgment_id=str(judgment_id or ""),
                    asof_session=str(asof or ""),
                    trading_date=str(row.get("trading_date") or ""),
                    label=str(label or ""),
                    horizon_sessions=0,
                    forward_session=None,
                    forward_return_pct=None,
                    band_pct=None,
                    hit=None,
                    status=DROP_MALFORMED_ROW,
                )
            )
            continue
        trading_date = str(row.get("trading_date") or "")
        probability = row.get("direction_probability")
        base_index = position.get(asof)
        for raw_h in horizons:
            if not isinstance(raw_h, int) or isinstance(raw_h, bool) or raw_h < 1:
                continue
            if base_index is None:
                outcomes.append(
                    JudgmentOutcome(
                        judgment_id=judgment_id, asof_session=asof, trading_date=trading_date,
                        label=label, horizon_sessions=raw_h, forward_session=None,
                        forward_return_pct=None, band_pct=None, hit=None,
                        status=DROP_BASE_CLOSE_MISSING,
                    )
                )
                continue
            target = base_index + raw_h
            if target >= len(sessions):
                outcomes.append(
                    JudgmentOutcome(
                        judgment_id=judgment_id, asof_session=asof, trading_date=trading_date,
                        label=label, horizon_sessions=raw_h, forward_session=None,
                        forward_return_pct=None, band_pct=None, hit=None,
                        status=PENDING_HORIZON_NOT_ARRIVED,
                    )
                )
                continue
            base_close = closes[base_index]
            if base_close <= 0:
                outcomes.append(
                    JudgmentOutcome(
                        judgment_id=judgment_id, asof_session=asof, trading_date=trading_date,
                        label=label, horizon_sessions=raw_h, forward_session=None,
                        forward_return_pct=None, band_pct=None, hit=None,
                        status=DROP_BASE_CLOSE_MISSING,
                    )
                )
                continue
            forward_pct = (closes[target] / base_close - 1.0) * 100.0
            band = None
            if label == NON_DIRECTIONAL_LABEL:
                sigma = realized_sigma_pct(
                    closes[: base_index + 1], c.sideways_band_sigma_window
                )
                band = (
                    c.sideways_band_coefficient * sigma * math.sqrt(raw_h)
                    if sigma is not None else None
                )
            hit: bool | None
            if label == "bull":
                hit = forward_pct > 0.0
            elif label == "bear":
                hit = forward_pct < 0.0
            elif label == NON_DIRECTIONAL_LABEL:
                hit = abs(forward_pct) < band if band is not None else None
            else:
                hit = None
            outcomes.append(
                JudgmentOutcome(
                    judgment_id=judgment_id,
                    asof_session=asof,
                    trading_date=trading_date,
                    label=label,
                    horizon_sessions=raw_h,
                    forward_session=sessions[target],
                    forward_return_pct=round(forward_pct, 6),
                    band_pct=round(band, 6) if band is not None else None,
                    hit=hit,
                    status="settled",
                    direction_probability=(
                        float(probability) if _finite(probability) else None
                    ),
                )
            )
    return outcomes


def _internals_ic(
    outcomes: Sequence[JudgmentOutcome],
    internals: Mapping[str, Mapping[str, Any]],
    horizon: int,
) -> dict[str, float | None]:
    """내부지표 x 같은 세션의 지수 forward 수익 → Spearman IC(일 단위 관측).

    지표별로 **그 지표가 실값인 날만** 짝을 만든다(결측을 0 으로 채우지 않는다). 짝이 2 미만이거나
    한쪽 분산이 0 이면 ``spearman_ic`` 가 None 을 낸다(날조 0.0 금지).
    """
    per_session: dict[str, float] = {}
    for outcome in outcomes:
        if outcome.horizon_sessions != horizon or outcome.status != "settled":
            continue
        if outcome.forward_return_pct is None:
            continue
        per_session.setdefault(outcome.asof_session, outcome.forward_return_pct)
    metrics: set[str] = set()
    for values in internals.values():
        metrics.update(k for k, v in values.items() if _finite(v))
    out: dict[str, float | None] = {}
    for metric in sorted(metrics):
        scores: list[float] = []
        forwards: list[float] = []
        for session, forward in sorted(per_session.items()):
            value = (internals.get(session) or {}).get(metric)
            if not _finite(value):
                continue
            scores.append(float(value))
            forwards.append(forward)
        out[metric] = spearman_ic(scores, forwards) if len(scores) >= 2 else None
    return out


def summarize_horizon(
    outcomes: Sequence[JudgmentOutcome],
    horizon: int,
    *,
    internals: Mapping[str, Mapping[str, Any]] | None = None,
    contract: MarketDirectionContract | None = None,
) -> HorizonVerdict:
    """한 지평 집계. 표본이 계약 하한 미만이면 ``INSUFFICIENT_SAMPLE``(수치는 내되 결론 없음)."""
    c = contract or MarketDirectionContract()
    rows = [o for o in outcomes if o.horizon_sessions == horizon]
    settled = [o for o in rows if o.status == "settled" and o.hit is not None]
    pending = sum(1 for o in rows if o.status.startswith("horizon_"))
    dropped = sum(
        1 for o in rows if o.status not in ("settled",) and not o.status.startswith("horizon_")
    )
    # 하루에 여러 번 등록될 수 있다(장중 갱신) — 관측 단위는 세션이라 세션으로 센다.
    days = sorted({o.asof_session for o in settled})
    hits = [o.hit for o in settled if o.hit is not None]
    ups = [o.forward_return_pct for o in settled if o.forward_return_pct is not None]
    by_label: dict[str, dict[str, Any]] = {}
    for label in sorted({o.label for o in settled}):
        label_rows = [o for o in settled if o.label == label]
        label_hits = [o.hit for o in label_rows if o.hit is not None]
        by_label[label] = {
            "settled": len(label_rows),
            "days": len({o.asof_session for o in label_rows}),
            "hit_rate": (
                sum(1 for h in label_hits if h) / len(label_hits) if label_hits else None
            ),
        }
    # Brier = mean((p_up - 실제상승)^2). 확률 예보가 실린 행에서만 — 없으면 None + 사유.
    scored = [
        o for o in settled
        if o.direction_probability is not None and o.forward_return_pct is not None
    ]
    if scored:
        brier: float | None = sum(
            (o.direction_probability - (1.0 if o.forward_return_pct > 0 else 0.0)) ** 2
            for o in scored
        ) / len(scored)
        brier_reason: str | None = None
    else:
        brier = None
        brier_reason = BRIER_NO_PROBABILITY
    status = (
        VERDICT_MEASURED if len(days) >= c.min_observation_days else VERDICT_INSUFFICIENT_SAMPLE
    )
    return HorizonVerdict(
        horizon_sessions=horizon,
        observed_days=len(days),
        independent_windows=len(days) // horizon if horizon > 0 else 0,
        settled=len(settled),
        pending=pending,
        dropped=dropped,
        hit_rate=(sum(1 for h in hits if h) / len(hits) if hits else None),
        base_rate_up=(sum(1 for r in ups if r > 0) / len(ups) if ups else None),
        brier=brier,
        brier_blank_reason=brier_reason,
        by_label=by_label,
        internals_ic=(
            _internals_ic(outcomes, internals, horizon) if internals else {}
        ),
        status=status,
    )


def build_market_direction_report(
    rows: Sequence[Mapping[str, Any]],
    closes_by_session: Mapping[str, float],
    *,
    generated_at_utc: str,
    internals: Mapping[str, Mapping[str, Any]] | None = None,
    contract: MarketDirectionContract | None = None,
) -> MarketDirectionReport:
    """판정 원장 + 지수 종가(+ 선택 내부지표 일 원장) → 리포트. 순수(I/O 0)."""
    c = contract or MarketDirectionContract()
    if not rows:
        return MarketDirectionReport(
            schema_version=MARKET_DIRECTION_FORWARD_SCHEMA,
            generated_at_utc=generated_at_utc,
            contract=c.to_dict(),
            horizons=[],
            outcomes=[],
            blank_reason="판정 원장이 비었다 — regime_plan 이 아직 판정을 등록하지 않았다",
        )
    if not closes_by_session:
        return MarketDirectionReport(
            schema_version=MARKET_DIRECTION_FORWARD_SCHEMA,
            generated_at_utc=generated_at_utc,
            contract=c.to_dict(),
            horizons=[],
            outcomes=[],
            blank_reason=f"{c.board} 지수 종가 원장이 비었다 — 채점 불가(추정 금지)",
        )
    outcomes = settle_judgment_rows(rows, closes_by_session, contract=c)
    horizons = sorted({o.horizon_sessions for o in outcomes if o.horizon_sessions > 0})
    metrics: set[str] = set()
    for values in (internals or {}).values():
        metrics.update(k for k, v in values.items() if _finite(v))
    return MarketDirectionReport(
        schema_version=MARKET_DIRECTION_FORWARD_SCHEMA,
        generated_at_utc=generated_at_utc,
        contract=c.to_dict(),
        internals_days=len(internals or {}),
        internals_metrics=tuple(sorted(metrics)),
        horizons=[
            summarize_horizon(outcomes, h, internals=internals, contract=c).to_dict()
            for h in horizons
        ],
        outcomes=[o.to_dict() for o in outcomes],
    )


# ── I/O 래퍼(워커 슬롯이 부르는 진입점) ─────────────────────────────────────

def settle_market_direction_forward(
    *,
    generated_at_utc: str,
    state_dir: str | Path | None = None,
    learning_dir: str | Path | None = None,
    contract: MarketDirectionContract | None = None,
) -> MarketDirectionReport:
    """판정 원장·지수 캐시·내부지표 원장을 읽어 리포트를 만들고 영속한다. 네트워크 0·주문 0.

    입력은 전부 이미 축적된 봇 산출물이다(재계산·재수집 0):
    ``judgment_log.jsonl`` · ``index_history_cache_path(board)`` · ``market_internals_history_path``.
    """
    from stockbot.markets.kr.market_context.krx_index_history import cache_to_bars, load_cache
    from stockbot.shared.paths import (
        DATA_LEARNING_DIR,
        REGIME_PLAN_JUDGMENT_LOG_FILENAME,
        index_history_cache_path,
        market_internals_history_path,
        regime_plan_dir,
    )
    from stockbot.shared.utils.atomic_json import write_json

    c = contract or MarketDirectionContract()
    # env 오버라이드 해석은 호출부(워커 슬롯)가 ``resolve_learning_dir(settings)`` 로 하고 그
    # 결과를 넘긴다 — 이 함수는 settings 를 모른다(측정물은 주입받은 루트만 쓴다).
    learning_root = learning_dir if learning_dir is not None else DATA_LEARNING_DIR
    plan_dir = regime_plan_dir(learning_root)
    rows = read_judgment_log(Path(plan_dir) / REGIME_PLAN_JUDGMENT_LOG_FILENAME)
    bars = cache_to_bars(load_cache(index_history_cache_path(c.board, state_dir)))
    closes = {
        f"{bar.date[:4]}-{bar.date[4:6]}-{bar.date[6:8]}": bar.close
        for bar in bars
        if bar.close > 0
    }
    internals = read_internals_history(market_internals_history_path(state_dir))
    report = build_market_direction_report(
        rows, closes, generated_at_utc=generated_at_utc, internals=internals, contract=c
    )
    Path(plan_dir).mkdir(parents=True, exist_ok=True)
    write_json(Path(plan_dir) / MARKET_DIRECTION_FORWARD_FILENAME, report.to_dict())
    return report


__all__ = [
    "BRIER_NO_PROBABILITY",
    "DROP_BASE_CLOSE_MISSING",
    "DROP_MALFORMED_ROW",
    "MARKET_DIRECTION_FORWARD_FILENAME",
    "MARKET_DIRECTION_FORWARD_SCHEMA",
    "PENDING_HORIZON_NOT_ARRIVED",
    "VERDICT_INSUFFICIENT_SAMPLE",
    "VERDICT_MEASURED",
    "HorizonVerdict",
    "JudgmentOutcome",
    "MarketDirectionContract",
    "MarketDirectionReport",
    "build_market_direction_report",
    "read_internals_history",
    "read_judgment_log",
    "realized_sigma_pct",
    "settle_judgment_rows",
    "settle_market_direction_forward",
    "summarize_horizon",
]
