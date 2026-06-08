"""외국계 회원사 순매수 추세 시그널 — foreign-member accumulation (soft scout).

V2 포팅: pipeline/scanners/kr_program_net_acceleration.py `_foreign_accompany` (R39.10/11).
V2 thesis = frgnmem-pchs-trend(TR FHKST644400C0)의 최근 N개 sample에서 외국계 순매수 증감
(frgn_ntby_qty_icdc) 합이 양수 = 외국계 자본 동조/누적. V2는 프로그램매매 가속의 confirmation
leg로 썼고(`icdc_sum = sum(rows[:5].frgn_ntby_qty_icdc)`, >0 = 동조), 여기서는 외국계 추세를
독립 soft 신호로 측정한다(가격강세·regime은 상위 scout/별도 신호가 합성). 학술 backing:
Lakonishok-Shleifer-Vishny (1992) "The Impact of Institutional Trading" — institutional herding
가속 = 단기 alpha. Choi-Hwang (2015) KFR — KR program/foreign flow 영향.

V3 규율(설계 §0):
- **soft 신호만**(hard gate 금지). 채택 판단은 L5 family score + trader activation.
- 임계값 calibration 대상 → config(`ForeignMemberTrendParams`). 매직넘버 코드에 박지 않음.
- honest-None: 샘플 부족(< min_samples) → None(1-sample 스파이크를 추세로 날조 금지).
- measure-then-weight: enrichment가 family_scores 비움 = 랭킹 무영향, forward 효용 측정 후
  가중(V3 ⑤). V2 단순 sign(icdc_sum)에 **부호 우세(predominance)** honesty 가드를 더해
  한 sample 큰 증감이 추세로 둔갑하는 것을 막는다(보완·업데이트).

데이터소스 무관: ForeignMemberSample 시계열(newest→oldest)을 받는 순수 함수. 라이브 어댑터
(KIS frgnmem-pchs-trend, TR FHKST644400C0)는 kis_frgnmem_provider.py. 응답은 장중 분~십분
단위 시계열(애프터아워 empty = 장중 전용, VKOSPI 선례).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass


@dataclass(frozen=True)
class ForeignMemberSample:
    """frgnmem-pchs-trend 한 시점(sample) — 외국계 순매수 증감 + 당일 누적 순매수.

    foreign_net_icdc: frgn_ntby_qty_icdc(외국계 순매수 증감, 부호 有). 비유한 → 0 취급.
    cumulative_net_qty: glob_ntby_qty(외국계 당일 누적 순매수 수량). 비유한/미제공 → None.
    time: bsop_hour(HHMMSS) — sample 식별자(정렬·디버그용).
    """

    time: str
    foreign_net_icdc: float
    cumulative_net_qty: float | None = None


@dataclass(frozen=True)
class ForeignMemberTrendParams:
    """외국계 추세 임계값 — V2 출발점, calibration 대상(설계 §6.7).

    recent_n: 합산할 최근 sample 수(V2 `_foreign_accompany` rows[:5]).
    min_samples: 이보다 적으면 추세 미측정(honest-None). 1-sample 노이즈 방지.
    min_predominance: 추세로 인정할 최소 동일부호 비율(recent_n 중). V3 honesty 가드(V2엔 없음).
    """

    recent_n: int = 5          # V2 _foreign_accompany rows[:5]
    min_samples: int = 3
    min_predominance: float = 0.6

    def __post_init__(self) -> None:
        if self.recent_n < 1:
            raise ValueError(f"recent_n must be >= 1, got {self.recent_n}")
        if not (1 <= self.min_samples <= self.recent_n):
            raise ValueError(
                f"min_samples must be in [1, recent_n={self.recent_n}], got {self.min_samples}"
            )
        if not (0.5 <= self.min_predominance <= 1.0):
            raise ValueError(
                f"min_predominance must be in [0.5, 1.0], got {self.min_predominance}"
            )


@dataclass(frozen=True)
class ForeignMemberTrendSignal:
    """외국계 회원사 순매수 추세 측정 결과 — 순수 측정값(채택 판단·가격 결합 없음).

    icdc_sum: 최근 n개 sample의 frgn_ntby_qty_icdc 합(외국계 순매수 증감 누계, V2 핵심값).
    cumulative_net_qty: 최신 sample의 glob_ntby_qty(당일 외국계 누적 순매수). None=미제공.
    n_samples: 측정에 쓴 sample 수.
    predominance: 최근 n개 중 우세 부호의 비율(0.5~1.0).
    accumulating: icdc_sum>0 AND predominance≥min AND (cumulative None 또는 >0). 외국계 누적.
    distributing: icdc_sum<0 AND predominance≥min AND (cumulative None 또는 <0). 외국계 분산.
    """

    icdc_sum: float
    cumulative_net_qty: float | None
    n_samples: int
    predominance: float
    accumulating: bool
    distributing: bool


def _finite(x: object) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


def _q(value: object) -> float:
    """비유한 → 0 (데이터 갭이 추세 판정을 조용히 왜곡하지 않게, 보수적)."""
    return float(value) if _finite(value) else 0.0


def compute_foreign_member_trend(
    samples: Sequence[ForeignMemberSample] | None,
    params: ForeignMemberTrendParams | None = None,
) -> ForeignMemberTrendSignal | None:
    """외국계 순매수 시계열(newest→oldest) → 누적/분산 추세 측정. None=샘플 부족(honest).

    최근 params.recent_n개 sample의 frgn_ntby_qty_icdc 합(icdc_sum)과 부호 우세(predominance)로
    accumulating/distributing 판정. cumulative_net_qty(최신 glob_ntby_qty)가 있으면 방향 일치까지
    요구(증감 추세와 당일 누적이 같은 방향) — 자기모순 태그 회피. 샘플이 min_samples 미만 → None.
    """
    p = params or ForeignMemberTrendParams()
    if not samples:
        return None
    recent = list(samples[: p.recent_n])
    if len(recent) < p.min_samples:
        return None

    icdc_vals = [_q(s.foreign_net_icdc) for s in recent]
    icdc_sum = math.fsum(icdc_vals)
    n = len(icdc_vals)
    pos = sum(1 for v in icdc_vals if v > 0.0)
    neg = sum(1 for v in icdc_vals if v < 0.0)
    predominance = max(pos, neg) / n

    cum_raw = recent[0].cumulative_net_qty  # 최신 sample(=index 0)의 당일 누적
    cum = float(cum_raw) if _finite(cum_raw) else None

    strong = predominance >= p.min_predominance
    accumulating = strong and icdc_sum > 0.0 and pos >= neg and (cum is None or cum > 0.0)
    distributing = strong and icdc_sum < 0.0 and neg >= pos and (cum is None or cum < 0.0)

    return ForeignMemberTrendSignal(
        icdc_sum=icdc_sum,
        cumulative_net_qty=cum,
        n_samples=n,
        predominance=predominance,
        accumulating=accumulating,
        distributing=distributing,
    )


__all__ = [
    "ForeignMemberSample",
    "ForeignMemberTrendParams",
    "ForeignMemberTrendSignal",
    "compute_foreign_member_trend",
]
