"""universe baseline sampler (Phase 1-B P0, step 6).

rejected MISSED율은 분모 없이는 무의미하다. accept/reject 무관하게 universe 전체의
'기회 발생률(forward upside가 missed 임계 도달)'과 accepted HIT율을 같이 잡아야
스캐너가 진짜 over-filter인지, 잘 거른 건지 판단 가능.

hit = forward upside ≥ params.missed_upside_pct (accept/reject 무관 동일 정의).
- accepted ∩ hit = 잘 잡음(HIT)
- rejected ∩ hit = 놓침(MISSED)
순수 함수. forward 데이터는 주입.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.learning.measurement.reject_tracker.models import (
    RejectVerdict,
    UniverseBaseline,
    VerdictParams,
)
from stockbot.learning.measurement.reject_tracker.verdict import decisive_upside


@dataclass(frozen=True)
class SymbolForward:
    """한 종목의 accept 여부 + forward 판정(accepted도 동일 forward 계산)."""

    symbol: str
    accepted: bool
    verdict: RejectVerdict


def did_hit(v: RejectVerdict, params: VerdictParams) -> bool | None:
    """forward upside가 기회 임계 도달했나. 데이터 없으면 None(불명).

    verdict에 각인된 종목별 size-aware cost_pct를 사용 → verdict._classify(MISSED)와 정확히
    동일 기준(단일 소스). cost_pct=None인 verdict(turnover 미상)는 flat fallback.
    """
    up = decisive_upside(v)
    if up is None:
        return None
    return params.is_missed(up, cost_pct=v.cost_pct)  # net-of-cost 단일 소스(_classify와 동일)


def compute_baseline(
    forwards: list[SymbolForward],
    params: VerdictParams,
) -> UniverseBaseline:
    """universe forward 묶음 → 기저율 스냅샷.

    hit 카운트는 '판정 가능한(forward 데이터 있는)' 종목에서만 센다(unknown 불포함).
    universe_size/accepted_count/rejected_count는 unknown 포함 전체(coverage는 report가 노출).
    """
    accepted = [f for f in forwards if f.accepted]
    rejected = [f for f in forwards if not f.accepted]
    universe_hits = sum(1 for f in forwards if did_hit(f.verdict, params) is True)
    accepted_hits = sum(1 for f in accepted if did_hit(f.verdict, params) is True)
    return UniverseBaseline(
        universe_size=len(forwards),
        accepted_count=len(accepted),
        rejected_count=len(rejected),
        universe_hit_count=universe_hits,
        accepted_hit_count=accepted_hits,
    )
