"""Support-level confluence clustering — S3 (지지선 '단일 vs 범위' 답: 범위/zone).

대표님 질문2 직답: 단일 지지선(이평선 OR 피보나치 OR 전저점)보다, 여러 지지가 가까이 겹치는
**confluence zone(범위)** 이 더 robust한가 — 이를 측정 가능하게 하는 분류축이다. 여러 specialist가
emit한 support 후보(MA50/MA20/recent_low/52w·anchored_vwap 등)를 ATR-비례 톨러런스로 클러스터링해,
"몇 개의 독립 지지가 한 가격대에 겹치는가(confluence_count)"를 측정한다. measure-first(원칙 G):
confluence_count↑ → forward 바운스 hit↑ 인지는 V3 forward 측정으로만 확정(검색 수치 70%/40%는
블로그 출처라 가중 근거 금지·방향성만). 랭킹 가중 아님 — 측정 cohort 그룹핑용.

순수: stdlib only, no I/O, 매직넘버 0(ConfluenceParams). honest: 빈/무효 입력 → 빈 결과.
라운드넘버 confluence는 KR 호가단위(가격대별 상이)가 얽혀 별도(후속) — 현재는 명시 support 소스만.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass


@dataclass(frozen=True)
class ConfluenceParams:
    # 두 지지가 ATR의 이 배수 이내면 같은 zone(겹침). 0.5 ATR = 통상 1일 변동의 절반 — 보수적
    # (너무 넓으면 무관한 레벨이 한 zone으로 뭉침). 매직넘버 아님(측정 후 재보정, §G).
    tolerance_atr_mult: float = 0.5
    min_count_for_confluence: int = 2   # 2개 이상 겹쳐야 "confluence"(단일 레벨과 구분)


@dataclass(frozen=True)
class ConfluenceZone:
    lo: float          # zone 하단(클러스터 최저 레벨)
    hi: float          # zone 상단(클러스터 최고 레벨)
    center: float      # 클러스터 레벨들의 평균
    count: int         # 이 zone에 겹친 독립 support 수


@dataclass(frozen=True)
class ConfluenceResult:
    zones: tuple[ConfluenceZone, ...]          # count 내림차순, 동률은 center 오름차순(결정론)
    max_count: int                             # 가장 많이 겹친 zone의 count(없으면 0)
    nearest_support_zone: ConfluenceZone | None  # 현재가 아래(또는 동일) 가장 가까운 confluence zone
    # 현재가 위(또는 동일) 가장 가까운 confluence zone — break-ABOVE 저항 밀집도(A-2-6 resistance
    # confluence). 차트패턴 16종이 emit하는 돌파 기준(box_top/pivot/neckline/52w high/flag_upper…)이
    # 한 가격대에 몇 개나 겹치는가 = "돌파해야 할 벽의 두께" 측정축. support와 대칭(center>=price 최소).
    nearest_resistance_zone: ConfluenceZone | None = None


def _finite_pos(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x) and x > 0


def compute_level_confluence(
    levels: Sequence[float],
    *,
    price: float,
    atr: float,
    params: ConfluenceParams | None = None,
) -> ConfluenceResult:
    """support 후보 레벨들을 ATR-비례 톨러런스로 클러스터링 → confluence zone들.

    ``levels``: 여러 specialist가 emit한 support 좌표(중복/무효 허용 — 정제 내부 처리).
    ``atr``: 클러스터 톨러런스의 절대 스케일(ATR x tol_mult 이내 = 같은 zone). atr<=0/비유한 →
    톨러런스 0(정확히 같은 값만 묶임) = 보수(과병합 회피). 결정론: 정렬 후 greedy 인접 그룹핑.
    """
    p = params or ConfluenceParams()
    # NO set-dedup(deep-review 2026-06-11 MINOR): 서로 다른 specialist가 EXACT 동일 support를
    # emit하면 가장 강한 corroboration인데, set-dedup은 그걸 1로 합쳐 confluence 0으로 떨궈 측정
    # cohort서 제외했다(측정편향). 호출자(ranker)는 vote별 _LEVEL_MIN_KEYS dict로 source당 1개씩만
    # 넣어 same-source 중복이 구조적으로 없으므로, 정렬만 하고 dedup하지 않는다(cross-source 보존).
    valid = sorted(float(x) for x in levels if _finite_pos(x))
    if not valid:
        return ConfluenceResult(
            zones=(), max_count=0, nearest_support_zone=None, nearest_resistance_zone=None
        )
    tol = atr * p.tolerance_atr_mult if (_finite_pos(atr)) else 0.0

    # 클러스터: 다음 레벨이 현 클러스터 **첫값(최저) + tol 이내**면 같은 zone(deep-review 2026-06-11
    # MINOR transitive-drift 차단). 직전 최고값 기준이면 A~B,B~C 이내지만 A~C가 tol 초과인 레벨들이
    # chain으로 한 zone(폭 >2x tol)이 돼 "한 가격대" 의도를 깨고 count를 부풀린다. 첫값 기준 = zone
    # 전체 폭 ≤ tol 보장(tight band).
    clusters: list[list[float]] = [[valid[0]]]
    for lv in valid[1:]:
        if lv - clusters[-1][0] <= tol:
            clusters[-1].append(lv)
        else:
            clusters.append([lv])

    zones = [
        ConfluenceZone(lo=c[0], hi=c[-1], center=math.fsum(c) / len(c), count=len(c))
        for c in clusters
        if len(c) >= p.min_count_for_confluence  # 단일 레벨은 confluence 아님(제외)
    ]
    # count 내림차순, 동률 center 오름차순(결정론)
    zones.sort(key=lambda z: (-z.count, z.center))
    max_count = max((z.count for z in zones), default=0)

    # 현재가 아래(지지)·동일가 포함 가장 가까운 confluence zone. 판정은 zone **전체**가 한쪽에
    # 있어야 한다(z.hi <= price) — center만 보면 price를 가로지르는 straddle zone([99,101]@100)이
    # support와 resistance에 동시에 잡혀 측정축을 오염시킨다(Codex 2026-06-14 MAJOR: 99는 이미 돌파된
    # 레벨인데 101과 묶여 '돌파 벽 count2'로 기록). price가 클러스터 '안'에 있으면 깨끗한 floor도
    # ceiling도 아니므로 양쪽에서 제외(=straddle은 confluence 판정 보류). 동일가 터치(hi==price)는 지지.
    # zero-width exact touch(lo==hi==price)는 양쪽 inclusive라 둘 다 잡힌다 — 의도(현재가 정확히 그
    # 레벨 위면 즉시 floor이자 ceiling). measure-zero·ranker가 support/resistance 소스셋을 분리 호출하므로
    # 한 입력이 양 측정축을 오염시키는 경로 없음(Codex 2026-06-14 확인). 분리 필요 시 resistance만
    # z.lo > price로 좁히면 됨(현재는 대칭 inclusive 유지).
    nearest = None
    nearest_resistance = None
    if _finite_pos(price):
        below = [z for z in zones if z.hi <= price]
        if below:
            nearest = max(below, key=lambda z: z.center)
        # 현재가 위(저항)·동일가 포함 가장 가까운 confluence zone(zone 전체가 price 이상: z.lo >= price)
        above = [z for z in zones if z.lo >= price]
        if above:
            nearest_resistance = min(above, key=lambda z: z.center)
    return ConfluenceResult(
        zones=tuple(zones), max_count=max_count, nearest_support_zone=nearest,
        nearest_resistance_zone=nearest_resistance,
    )
