"""단일 greedy 레벨 클러스터 프리미티브 (P6·§9③ 이원화 해소).

``level_map._zones_from_raws`` 와 ``level_confluence.compute_level_confluence`` 가 각자 중복
구현하던 **동일 greedy 클러스터**(간격 <= tol·첫값(최저) 기준·transitive-drift 차단)를 한 곳으로
통일한다. "인접 레벨을 한 zone 으로 묶는" 규율만 공유하고, 투영(count vs weighted-strength)은 각
소비자가 소유한다 — 소스 분기(§9③) 제거.

첫값 기준(transitive-drift 차단): 다음 멤버가 클러스터의 **첫(최저) 값 + tol** 이내여야 같은 zone.
직전 최고값 기준이면 A~B·B~C 는 tol 이내지만 A~C 는 tol 초과인 레벨들이 chain 으로 한 wide zone
(폭 >2*tol)이 돼 "한 가격대" 의도를 깨고 count 를 부풀린다(deep-review 2026-06-11 MINOR). 첫값
기준 = zone 전체 폭 <= tol 보장(tight band).

순수·결정론: 입력이 **클러스터 키로 오름차순 정렬돼 있다고 가정**한다(정렬·동가 tie-break 은 소비자
소유 — level_confluence 는 값으로, level_map 은 (price, source) 로 정렬해 넘긴다). ``tol`` 은 받은
그대로 사용(degenerate ATR 시 0 으로 좁히는 판단은 소비자 소유). 빈 입력 → []. 상위 레이어 import 0.
"""
from __future__ import annotations

from collections.abc import Callable, Sequence
from typing import TypeVar

_T = TypeVar("_T")

__all__ = ["cluster_levels"]


def cluster_levels(
    values: Sequence[_T], tol: float, *, key: Callable[[_T], float] | None = None
) -> list[list[_T]]:
    """오름차순(클러스터 키 기준) 정렬된 레벨 시퀀스를 first-value greedy 로 클러스터링.

    연속 항목이 ``key(item) - key(cluster[0]) <= tol`` 이면 같은 클러스터(첫값 기준·drift 차단).
    ``key`` = 각 항목의 수치 좌표 추출자(default: 항등 — 순수 float 입력용). 반환 = 클러스터 리스트
    (각 비지 않은 입력 항목 리스트·입력 순서 유지). 빈 입력 → []. 입력을 변형하지 않는다."""
    k = key or (lambda x: x)  # type: ignore[return-value, assignment]
    if not values:
        return []
    clusters: list[list[_T]] = [[values[0]]]
    for item in values[1:]:
        if k(item) - k(clusters[-1][0]) <= tol:
            clusters[-1].append(item)
        else:
            clusters.append([item])
    return clusters
