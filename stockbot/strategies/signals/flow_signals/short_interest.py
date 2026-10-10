"""공매도 잔고 시그널 — 급증(리스크) / 급감(커버=스퀴즈 연료) (Phase 1-B P2, soft).

설계서 §2 L2: "공매도/대차 변화 Scout — 급증=리스크, 급감+가격강세=squeeze 후보".
학술 근거(V2 kr_short_squeeze): Lamont-Stein (2004) · Diether-Lee-Werner (2009 RFS) ·
Senchack-Starks (1993) — 공매도 잔고 역전/커버가 향후 수익 예측. GameStop 2021 사례.

V3 규율(설계서 §0, V2와의 차이):
- **soft 신호만**(hard gate 금지). 설계 §6.3: 공매도 과열도 hard 제외 안 함 — 국장
  squeeze 기회 보존. 페널티/가점 크기는 calibration(매직넘버 박지 않음).
- **이 모듈은 short-side 절반만 측정**한다. V2 는 거래량 폭발·양봉·시총·가격강세를 한
  스캐너에 묶었지만(hard gate 다발), V3 는 책임을 분리 — 가격강세 결합(진짜 squeeze
  확인)은 상위 scout 가 OHLCV 와 합성, 시총은 universe 필터가 담당.
- honest-None: 데이터 부족(<2일)·prior 비중 0/비유한 → None(날조 금지).

핵심 지표 = **공매도 잔고 비중(short interest ratio = 공매도잔고/상장주식수)의 상대 변화**.
  rel_change = (current - prior) / prior   (+ = 잔고 급증=리스크, - = 급감=커버)
  cover_drop = (prior - current) / prior   (+ = 커버 진행, V2 _MIN_SHORT_COVER_REL_DROP)

데이터소스 무관: ShortBalanceDay 시퀀스를 받는 순수 함수. ⚠️ **현재 이 함수에 먹일 라이브
어댑터가 없다**(DK-18 S8, 2026-09-03): 유일 소스였던 KRX MDC 공매도 잔고를 owner 결정으로
폐기했고 KIS/Open API 는 잔고를 제공하지 않는다(실측 부재). 스캔은 축을 omit 하고 사유를 남기며
(``SHORT_INTEREST_SOURCE_UNAVAILABLE``) 종목분석은 ``EvidenceHealth.UNSUPPORTED`` 로 비운다.
이 순수 함수는 소스가 생기면 그대로 재사용할 계약으로 남긴다.

⚠️ **KIS `daily-short-sale`(FHPST04830000)을 이 함수에 먹이지 말 것**(SH-8.12 실측 판정).
그 TR 은 공매도 *거래*(그날 체결량/거래량 비중)이고 여기 입력은 공매도 *잔고*(미상환/상장주식수)다.
거래 비중의 급감은 **커버가 아니다** — 신규 공매도 유입이 줄었을 뿐 잔고는 그대로일 수 있어,
위 cover_meets/surge_risk 해석이 통째로 거짓이 된다. KIS 공매도 거래는 별도 타입
(`kis_supply_short_providers.ShortSaleDay`)으로 분리돼 있고, 잔고의 유일 소스는 KRX 다.
KIS 에 공매도 *잔고* TR 이 있는지는 미확인(2026-07-22 기준 probe 한 것은 daily-short-sale 뿐).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass


@dataclass(frozen=True)
class ShortBalanceDay:
    """하루치 공매도 잔고. short_ratio_pct = 비중(공매도잔고/상장주식수, % 단위).

    balance_qty = 공매도잔고 수량(주) — magnitude 보조(없으면 NaN 허용).
    date = YYYYMMDD.
    """

    date: str
    short_ratio_pct: float
    balance_qty: float = math.nan


@dataclass(frozen=True)
class ShortInterestParams:
    """공매도 잔고 임계값 — V2 출발점, calibration 대상(설계 §6.7).

    lookback_days: 상대 변화를 재는 기준일 수(현재 vs lookback 전).
    cover_drop_threshold: cover_drop 이 이 값 이상이면 cover_meets(커버 후보 half-signal).
    surge_threshold: rel_change 가 이 값 이상이면 surge_risk(공매도 급증 리스크 태그).
    """

    lookback_days: int = 5  # V2 5일 누적
    cover_drop_threshold: float = 0.30  # V2 _MIN_SHORT_COVER_REL_DROP
    surge_threshold: float = 0.30

    def __post_init__(self) -> None:
        if self.lookback_days < 1:
            raise ValueError(f"lookback_days must be >= 1, got {self.lookback_days}")
        if not (self.cover_drop_threshold > 0):
            raise ValueError("cover_drop_threshold must be > 0")
        if not (self.surge_threshold > 0):
            raise ValueError("surge_threshold must be > 0")


@dataclass(frozen=True)
class ShortSignal:
    """공매도 잔고 측정 결과 — short-side 절반(채택 판단·가격 결합 없음).

    current_ratio_pct / prior_ratio_pct: 최신 / lookback 전 비중. 부족·비유한 → None.
    rel_change: (current-prior)/prior. + = 잔고 급증(리스크), - = 급감(커버). prior<=0/부족 → None.
    cover_drop: (prior-current)/prior = -rel_change. + = 커버 진행(스퀴즈 연료).
    cover_meets: cover_drop >= params.cover_drop_threshold (커버 후보 half-signal, **gate 아님**).
    surge_risk: rel_change >= params.surge_threshold (공매도 급증 리스크 태그).
    latest_balance_qty: 최신 공매도 잔고 수량(주), 비유한 → None.
    """

    current_ratio_pct: float | None
    prior_ratio_pct: float | None
    rel_change: float | None
    cover_drop: float | None
    cover_meets: bool
    surge_risk: bool
    latest_balance_qty: float | None
    data_as_of: str | None = None


def _finite(x: object) -> bool:
    return isinstance(x, (int, float)) and math.isfinite(x)


def compute_short_signal(
    days: Sequence[ShortBalanceDay],
    params: ShortInterestParams | None = None,
) -> ShortSignal:
    """공매도 잔고 시계열 → short-side 측정.

    days: **오름차순**(오래된 → 최신). 마지막 = 최신 거래일.
    빈/단일/비유한 → honest-None(전부 None / False).
    """
    p = params or ShortInterestParams()

    none_result = ShortSignal(
        current_ratio_pct=None,
        prior_ratio_pct=None,
        rel_change=None,
        cover_drop=None,
        cover_meets=False,
        surge_risk=False,
        latest_balance_qty=None,
        data_as_of=None,
    )

    if not days:
        return none_result

    latest = days[-1]
    current = latest.short_ratio_pct if _finite(latest.short_ratio_pct) else None
    latest_qty = latest.balance_qty if _finite(latest.balance_qty) else None

    # "lookback 전" = 최신 + lookback 개 관측이 있어야 한다. 부족하면 가장 오래된 것과 비교하지 않는다
    # (대표님 2026-10-10 — 두 관측을 "5관측 전 대비"로 판정하던 결함, Rust 커널과 같은 규칙).
    if current is None or len(days) < p.lookback_days + 1:
        return ShortSignal(
            current_ratio_pct=current,
            prior_ratio_pct=None,
            rel_change=None,
            cover_drop=None,
            cover_meets=False,
            surge_risk=False,
            latest_balance_qty=latest_qty,
            data_as_of=latest.date,
        )

    # lookback 전 일자. 비유한 prior 는 변화 계산 불가.
    prior_idx = len(days) - 1 - p.lookback_days
    prior = days[prior_idx].short_ratio_pct
    if not _finite(prior) or prior <= 0:
        return ShortSignal(
            current_ratio_pct=current,
            prior_ratio_pct=prior if _finite(prior) else None,
            rel_change=None,
            cover_drop=None,
            cover_meets=False,
            surge_risk=False,
            latest_balance_qty=latest_qty,
            data_as_of=latest.date,
        )

    rel_change = (current - prior) / prior
    cover_drop = -rel_change

    return ShortSignal(
        current_ratio_pct=current,
        prior_ratio_pct=prior,
        rel_change=rel_change,
        cover_drop=cover_drop,
        cover_meets=cover_drop >= p.cover_drop_threshold,
        surge_risk=rel_change >= p.surge_threshold,
        latest_balance_qty=latest_qty,
        data_as_of=latest.date,
    )


__all__ = [
    "ShortBalanceDay",
    "ShortInterestParams",
    "ShortSignal",
    "compute_short_signal",
]
