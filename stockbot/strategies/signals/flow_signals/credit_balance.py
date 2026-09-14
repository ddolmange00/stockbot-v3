"""신용잔고 급감 시그널 — forced-deleveraging 압력 해소(contrarian/clearing) (soft scout).

V2 포팅: `pipeline/scanners/kr_credit_balance_drop.py` (R39.7). V2 thesis =
신용잔고(margin balance)가 전일 대비 ≥5% 급감 = forced cover / 매도 청산 시그널
(squeeze 가능). 학술: Diether-Lee-Werner (2009 RFS) short squeeze + KR 신용시장 특성.

V2 게이트(원본): 신용잔고 drop ≥ -5% · 당일 양봉 · vrat ≥ 1.5 · regime BULL.
이 모듈은 **신용잔고 절반만** 측정한다 — V2 는 양봉·거래량·regime 을 한 스캐너에
hard-gate 로 묶었지만, V3 책임분리상 가격강세(양봉)는 상위 scout 가 OHLCV 와 합성하고
regime 은 별도 신호다. 여기서는 신용잔고 시계열만 받아 drop%·streak 을 '측정'한다.

V3 규율(설계서 §0):
- **soft 신호만**(hard gate 금지) — 매력도이지 거래불가 사실이 아니다. 채택 판단은
  L5 family score + trader activation. 신용잔고 급감 단독으로 진입/차단하지 않는다.
- 임계값은 calibration 대상이라 config(`CreditBalanceParams`)로 분리 — 매직넘버를 코드에
  박지 않는다(V2 _MIN_DROP_PCT=0.05 는 출발점, reject_tracker 효용 측정으로 보정, §6.7).
- honest-None: 데이터 부재/부족(<2일)·prior ≤0/비유한 → None(날조 금지).

핵심 지표 = 신용잔고 magnitude 의 전일 대비 변화율.
  drop_pct = (prev - current) / prev   (+ = 잔고 급감=청산압력 해소, - = 잔고 증가)

⚠️ magnitude 선택(2026-08-02 재probe 로 정정): V2 는 **절대 융자잔고금액**(whol_loan_rmnd_amt)으로
drop% 를 쟀고, V3 는 한동안 ``whol_loan_gvrt`` 를 "잔고율"로 오인해 magnitude 로 썼다. 실측
산술로 ``gvrt`` 는 **공여율(신규 신용매수/거래량 = 유량)** 임이 확정돼(kis_credit_provider
모듈 docstring 의 3일치 검산), 라이브 어댑터는 **융자 잔고 주식수**(whol_loan_rmnd_stcn)를
magnitude 로 쓴다. 금액이 아니라 주식수인 이유: 금액은 주가 하락만으로도 줄어 "잔고 급감"이
가짜로 발화한다(급락일이 곧 신호가 되는 역효과). 주식수는 가격과 무관한 순수 저량이다.
따라서 Track2 forward verdict 는 이 태그를 'credit balance SHARE-COUNT drop' cohort 로 측정한다.
순수 함수는 magnitude 가 무엇이든(주식수든 금액이든) 한 시계열 안에서 단위가 일관되기만 하면
sign·상대크기로 drop% 를 측정한다(어댑터의 계약).

데이터소스 무관: CreditBalanceDay 시퀀스를 받는 순수 함수. 라이브 어댑터(KIS
daily-credit-balance, TR FHPST04760000)는 kis_credit_provider.py.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass


@dataclass(frozen=True)
class CreditBalanceDay:
    """하루치 신용(융자)잔고. balance = 잔고 magnitude(주식수 또는 금액, 부호 양수 가정).

    어댑터는 한 시계열 안에서 동일 단위를 채운다(라이브=잔고 주식수 whol_loan_rmnd_stcn).
    drop% 판정은 비율(prev 대비 current)만 보므로 단위가 일관되면 결과 불변.
    date = YYYYMMDD.
    """

    date: str
    balance: float  # 신용잔고 magnitude (라이브=잔고 주식수 whol_loan_rmnd_stcn, V2=절대 잔고금액)


@dataclass(frozen=True)
class CreditBalanceParams:
    """신용잔고 급감 임계값 — V2 출발점, calibration 대상(설계 §6.7).

    min_drop_pct: 전일 대비 drop_pct 가 이 값 이상이면 qualifies(soft 태그 편의 플래그).
                  V2 _MIN_DROP_PCT=0.05 (-5% 이상 급감).
    streak_cap: drop streak 포화 상한(보관용 — 여기서는 측정만; 매우 긴 streak 이 선형
                가중을 지배하지 않도록 L5 가중 단계가 참고).
    """

    min_drop_pct: float = 0.05  # V2 _MIN_DROP_PCT (-5%)
    streak_cap: int = 5

    def __post_init__(self) -> None:
        if not (0.0 < self.min_drop_pct < 1.0):
            raise ValueError(
                f"min_drop_pct must be in (0, 1), got {self.min_drop_pct}"
            )
        if self.streak_cap < 1:
            raise ValueError(f"streak_cap must be >= 1, got {self.streak_cap}")


@dataclass(frozen=True)
class CreditBalanceSignal:
    """신용잔고 급감 측정 결과 — 순수 측정값(채택 판단·가격 결합 없음).

    current_balance / prev_balance: 최신 / 직전 거래일 잔고. 부족·비유한 → None.
    drop_pct: (prev-current)/prev. + = 급감(청산압력 해소), - = 증가. prev<=0/부족 → None.
    drop_streak: 최신부터 전일 대비 잔고가 연속 감소한 일수(>0 인 일이 이어진 횟수).
    qualifies: drop_pct >= params.min_drop_pct (soft 태그용 편의 플래그, **gate 아님**).
    """

    current_balance: float | None
    prev_balance: float | None
    drop_pct: float | None
    drop_streak: int
    qualifies: bool


def _finite(x: object) -> bool:
    return isinstance(x, (int, float)) and math.isfinite(x)


def _drop_streak(days: Sequence[CreditBalanceDay]) -> int:
    """최신(마지막)부터 전일 대비 잔고가 연속 감소한 일수. 첫 비-감소/비유한에서 중단.

    인접 쌍 (older=days[i-1], newer=days[i]) 에서 newer < older 이면 감소 1일.
    비유한/0 prior 는 streak 중단(데이터 갭이 streak 을 조용히 잇지 않게, 보수적).
    """
    streak = 0
    for i in range(len(days) - 1, 0, -1):
        newer = days[i].balance
        older = days[i - 1].balance
        if not (_finite(newer) and _finite(older)) or older <= 0:
            break
        if newer < older:
            streak += 1
        else:
            break
    return streak


def compute_credit_balance_signal(
    days: Sequence[CreditBalanceDay],
    params: CreditBalanceParams | None = None,
) -> CreditBalanceSignal:
    """일별 신용잔고 시계열 → 급감 측정.

    days: **오름차순**(오래된 → 최신). 마지막 = 최신 거래일.
    빈/단일/비유한 → honest-None(전부 None / 0 / False).
    """
    p = params or CreditBalanceParams()

    none_result = CreditBalanceSignal(
        current_balance=None,
        prev_balance=None,
        drop_pct=None,
        drop_streak=0,
        qualifies=False,
    )

    if not days:
        return none_result

    latest = days[-1]
    current = latest.balance if _finite(latest.balance) else None
    if current is None or len(days) < 2:
        return CreditBalanceSignal(
            current_balance=current,
            prev_balance=None,
            drop_pct=None,
            drop_streak=0,
            qualifies=False,
        )

    prev = days[-2].balance
    if not _finite(prev) or prev <= 0:
        return CreditBalanceSignal(
            current_balance=current,
            prev_balance=prev if _finite(prev) else None,
            drop_pct=None,
            drop_streak=0,
            qualifies=False,
        )

    drop_pct = (prev - current) / prev
    streak = _drop_streak(days)

    return CreditBalanceSignal(
        current_balance=current,
        prev_balance=prev,
        drop_pct=drop_pct,
        drop_streak=streak,
        qualifies=drop_pct >= p.min_drop_pct,
    )


__all__ = [
    "CreditBalanceDay",
    "CreditBalanceParams",
    "CreditBalanceSignal",
    "compute_credit_balance_signal",
]
