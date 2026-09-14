"""P0 over-filter report (Phase 1-B P0, step 7).

핵심 질문: "스캐너가 뭘 놓치고 있고, 무슨 게이트 때문인가."
- rejected MISSED율 (known verdict 기준)
- vs universe 기회 기저율 vs accepted HIT율 (분모 — 단독 MISSED율은 무의미)
- blocked_gate별 분해 + 게이트 완화 시 회수/admit 추정

게이트 G 완화 = G에서 막힌 종목을 admit(상한: downstream에서 일부 재차단 가능).
recoverable_missed_per_100_admitted = 100 * (G에서 막힌 hit) / (G에서 막힌 전체).
downstream 미평가 비율을 같이 노출(원칙 A: 회수는 상한일 뿐임을 숨기지 않음).

순수 집계. to_dict로 Discord/JSONL 직렬화.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.learning.measurement.reject_tracker.models import (
    Gate,
    RejectRecord,
    RejectVerdict,
    UniverseBaseline,
    Verdict,
    VerdictParams,
)


def _rate(num: int, den: int) -> float | None:
    return None if den <= 0 else num / den


@dataclass(frozen=True)
class GateReport:
    gate: Gate
    is_hard: bool
    blocked_count: int          # G에서 막힌 수 = G 완화 시 admit(상한)
    missed_count: int           # 그중 hit(회수가능, 상한)
    good_count: int
    neutral_count: int
    unknown_count: int
    downstream_known_count: int  # downstream까지 평가된 수(귀속 깨끗한 비율)
    recoverable_missed_per_100_admitted: float | None

    def to_dict(self) -> dict:
        return {
            "gate": self.gate.value,
            "is_hard": self.is_hard,
            "blocked_count": self.blocked_count,
            "missed_count": self.missed_count,
            "good_count": self.good_count,
            "neutral_count": self.neutral_count,
            "unknown_count": self.unknown_count,
            "downstream_known_count": self.downstream_known_count,
            "recoverable_missed_per_100_admitted": self.recoverable_missed_per_100_admitted,
        }


@dataclass(frozen=True)
class P0Report:
    label: str
    total_rejects: int
    known_rejects: int           # verdict != UNKNOWN
    unknown_rejects: int
    missed_rejects: int
    good_rejects: int
    neutral_rejects: int
    rejected_missed_rate: float | None       # missed / known
    universe_opportunity_rate: float | None  # universe_hit / universe_size
    accepted_hit_rate: float | None          # accepted_hit / accepted_count
    # turnover 미상으로 flat 왕복비용 fallback한 reject 수(size-aware 미적용). 구record(turnover 영속
    # 이전)거나 scan-time turnover 무효 시 발생. 높으면 size-aware vs flat 차이가 실제론 안 먹은 것 →
    # MISSED율 해석 시 caveat(원칙 ⑥ data-honest). flat이 size-aware 최저보다 낮을 수 있음(Codex MAJOR).
    cost_flat_fallback_count: int = 0
    per_gate: tuple[GateReport, ...] = ()

    def to_dict(self) -> dict:
        return {
            "label": self.label,
            "total_rejects": self.total_rejects,
            "known_rejects": self.known_rejects,
            "unknown_rejects": self.unknown_rejects,
            "missed_rejects": self.missed_rejects,
            "good_rejects": self.good_rejects,
            "neutral_rejects": self.neutral_rejects,
            "rejected_missed_rate": self.rejected_missed_rate,
            "universe_opportunity_rate": self.universe_opportunity_rate,
            "accepted_hit_rate": self.accepted_hit_rate,
            "cost_flat_fallback_count": self.cost_flat_fallback_count,
            "per_gate": [g.to_dict() for g in self.per_gate],
        }


def build_report(
    label: str,
    pairs: list[tuple[RejectRecord, RejectVerdict]],
    params: VerdictParams,
    *,
    baseline: UniverseBaseline | None = None,
) -> P0Report:
    """(RejectRecord, RejectVerdict) 묶음 → P0Report.

    record와 verdict는 symbol/reject_time이 일치해야 함(배선 버그 방어).
    """
    for rec, v in pairs:
        if rec.symbol != v.symbol or rec.reject_time != v.reject_time:
            raise ValueError(
                f"record/verdict mismatch: {rec.symbol}@{rec.reject_time} "
                f"vs {v.symbol}@{v.reject_time}"
            )

    missed = sum(1 for _, v in pairs if v.verdict is Verdict.MISSED_OPPORTUNITY)
    good = sum(1 for _, v in pairs if v.verdict is Verdict.GOOD_REJECT)
    neutral = sum(1 for _, v in pairs if v.verdict is Verdict.NEUTRAL)
    unknown = sum(1 for _, v in pairs if v.verdict is Verdict.UNKNOWN)
    total = len(pairs)
    known = total - unknown
    # size-aware 비용이 실제 적용된 비율 표면화: turnover 미상 → flat fallback(구record/무효).
    flat_fallback = sum(1 for rec, _ in pairs if rec.turnover_krw is None)

    per_gate: list[GateReport] = []
    for gate in Gate:
        bucket = [(rec, v) for rec, v in pairs if rec.blocked_gate is gate]
        if not bucket:
            continue
        g_missed = sum(1 for _, v in bucket if v.verdict is Verdict.MISSED_OPPORTUNITY)
        g_good = sum(1 for _, v in bucket if v.verdict is Verdict.GOOD_REJECT)
        g_neutral = sum(1 for _, v in bucket if v.verdict is Verdict.NEUTRAL)
        g_unknown = sum(1 for _, v in bucket if v.verdict is Verdict.UNKNOWN)
        g_downstream = sum(1 for rec, _ in bucket if rec.downstream_evaluated())
        per_gate.append(
            GateReport(
                gate=gate,
                is_hard=gate.is_hard,
                blocked_count=len(bucket),
                missed_count=g_missed,
                good_count=g_good,
                neutral_count=g_neutral,
                unknown_count=g_unknown,
                downstream_known_count=g_downstream,
                recoverable_missed_per_100_admitted=(
                    None if len(bucket) == 0 else 100.0 * g_missed / len(bucket)
                ),
            )
        )

    universe_rate = None
    accepted_rate = None
    if baseline is not None:
        if baseline.universe_hit_count is not None:
            universe_rate = _rate(baseline.universe_hit_count, baseline.universe_size)
        if baseline.accepted_hit_count is not None:
            accepted_rate = _rate(baseline.accepted_hit_count, baseline.accepted_count)

    return P0Report(
        label=label,
        total_rejects=total,
        known_rejects=known,
        unknown_rejects=unknown,
        missed_rejects=missed,
        good_rejects=good,
        neutral_rejects=neutral,
        rejected_missed_rate=_rate(missed, known),
        universe_opportunity_rate=universe_rate,
        accepted_hit_rate=accepted_rate,
        cost_flat_fallback_count=flat_fallback,
        per_gate=tuple(per_gate),
    )
