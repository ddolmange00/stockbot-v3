"""EOD 강제청산 판정 — 단타 전략의 장마감 하드컷 (flow/13 S01-Q2, 2026-07-03).

**대표님 지시 [[feedback-dynamic-entry-exit-20260703]] 정합**: 단타(intraday) 전략은 오버나이트로
넘기지 않고 연속체결 종료(15:20) 직전 강제청산한다. research S01-01 Q3(KAIS 2022 실증): 마감
동시호가(15:20-15:30)는 체결 없이 주문만·구간39 반전(-0.0267%) → **15:19 하드컷**(연속 유동성 내
청산·동시호가 반전 회피). 단타/스윙 구분은 ``StrategySpec.eod_flatten``(전략 선언).

순수 판정 — 시각만 본다. 날짜/휴장 판정은 호출부(세션 게이트)가 담당. 어느 전략이 대상인지도
호출부(position.strategy_id → resolve_strategy_id().eod_flatten). 루프 레벨 배선(shadow
_run_shadow_step·live order_tick PROTECT)은 stale-protection 선례 동형.
"""
from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime, time

from stockbot.markets.kr.calendar.market_session import KR_CONTINUOUS_OPEN, KST

_KST = KST  # canonical tz SSOT(market_session.py) — 리터럴 재선언 금지

# 연속체결 종료 = 15:20(market_session.KR_CONTINUOUS_CLOSE). 컷은 그 1분 전(= CONTINUOUS_CLOSE-1분)
# — 15:19 까지는 연속 유동성이 있어 시장가 청산 슬리피지 통제 가능(15:20~ 동시호가는 단일가·체결
# 우선순위 통제 불가). 15:19 는 정책값(SSOT 세션시각과 1분 차이라 리터럴 유지, 관계만 명시).
_DEFAULT_CUTOFF = time(15, 19)
# 파싱 범위 하한(개장 09:00 = KR_CONTINUOUS_OPEN) — cutoff 가 개장 전이면 종일 청산이라 오설정.
_KR_OPEN = KR_CONTINUOUS_OPEN


@dataclass(frozen=True)
class EodFlattenParams:
    """장마감 강제청산 컷오프(KST). env ``EOD_FLATTEN_HHMM``("1519") 로 조정 — [09:00, 15:20) 범위."""

    cutoff: time = _DEFAULT_CUTOFF

    def __post_init__(self) -> None:
        from stockbot.markets.kr.calendar.market_session import KR_CONTINUOUS_CLOSE

        if not (_KR_OPEN <= self.cutoff < KR_CONTINUOUS_CLOSE):
            raise ValueError(
                f"EodFlattenParams.cutoff must be in [09:00, {KR_CONTINUOUS_CLOSE}), got {self.cutoff}"
            )


def eod_flatten_due(now: datetime, params: EodFlattenParams) -> bool:
    """now(any tz·KST 변환) 시각이 컷오프 이상이면 True. 날짜/휴장/세션 게이트는 호출부."""
    return now.astimezone(_KST).time() >= params.cutoff


def parse_eod_flatten_params(raw: str | None) -> EodFlattenParams:
    """env ``EOD_FLATTEN_HHMM``("1519") → EodFlattenParams. 빈값=기본(15:19). 형식 오류=boot fail-loud."""
    if not raw or not raw.strip():
        return EodFlattenParams()
    s = raw.strip()
    if len(s) != 4 or not s.isdigit():
        raise ValueError(f"EOD_FLATTEN_HHMM must be HHMM (4 digits), got {raw!r}")
    hh, mm = int(s[:2]), int(s[2:])
    if not (0 <= hh <= 23 and 0 <= mm <= 59):
        raise ValueError(f"EOD_FLATTEN_HHMM invalid time, got {raw!r}")
    return EodFlattenParams(cutoff=time(hh, mm))  # 범위검증은 __post_init__
