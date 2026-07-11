"""1분봉 → 상위 intraday TF(60m/240m) 리샘플 (P7 멀티TF 좌표 원료).

KIS 는 4h/1h 네이티브 봉을 주지 않으므로, 이미 페치한 1분봉(``MinuteBar``)을 세션 정렬 버킷으로
집계해 상위 TF 봉을 만든다(증분 API 비용 0). **60m/240m 레벨 생산은 이번 슬라이스가 아니다** —
이 유틸(봉 집계)까지만. 소비 TF 선택·레벨 산출은 S3 매트릭스 소관.

look-ahead-safe (load-bearing):
  - 버킷은 KST **09:00 세션 오픈 정렬**(09:00-10:00·10:00-11:00 … / 09:00-13:00·13:00-17:00).
  - **완료 버킷만 방출**: 버킷 window 를 넘어선 봉이 입력에 관측됐을 때만(= 마지막 봉 timestamp >=
    버킷 end) 그 버킷을 완료로 본다. 벽시계 미참조 — 아직 형성 중인 trailing 버킷(그 이후 봉 미관측)은
    부분 버킷이라 제외한다(detect_swings 가 trailing active leg 를 버리는 것과 동형). 세션 종료 직후
    complete 버킷도 이후 봉이 없으면 보수적으로 제외될 수 있다(look-ahead 안전의 대가·의도된 정직).
  - 날짜 경계: 버킷 키는 (거래일, 버킷 idx) — 다중 날짜 입력이 한 버킷으로 병합되지 않는다.

순수·결정론: 입력 정렬 사본만 사용(입력 무변형)·I/O 0·매직넘버는 세션 오픈(09:00) 규제 상수뿐.
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from datetime import datetime, timedelta

from trade.observe.market_data.kis_minute_records import MinuteBar

__all__ = ["ResampledBar", "resample_minute_bars"]

# KR 정규장 오픈(KST 09:00) = 세션 정렬 버킷의 anchor. 규제 상수(KRX)라 추정 아님(원칙 A).
_SESSION_OPEN_MINUTE = 9 * 60  # 09:00 = 540분


@dataclass(frozen=True)
class ResampledBar:
    """세션 정렬 상위 TF OHLCV 봉 하나. ``timestamp`` = 버킷 시작(tz-aware KST)·``period_minutes`` =
    집계 폭(60/240). ``MinuteBar`` 와 구조 동형(timestamp/OHLC/volume)이라 분봉 소비자와 호환."""

    timestamp: datetime      # 버킷 시작 시각(tz-aware, 예: 09:00)
    open: float
    high: float
    low: float
    close: float
    volume: float
    period_minutes: int      # 버킷 폭(진단·소비자 TF 라벨링)


def resample_minute_bars(
    bars: Sequence[MinuteBar], period_minutes: int
) -> list[ResampledBar]:
    """1분봉(chronological) → ``period_minutes`` 폭 세션 정렬 봉. **완료 버킷만** 시간순 반환.

    ``period_minutes`` <= 0 → ValueError. 빈 입력 → []. 부분(형성 중) 버킷은 제외(look-ahead-safe).
    OHLC 집계: open=버킷 첫 봉 open·high=max·low=min·close=버킷 마지막 봉 close·volume=Σ.
    """
    if period_minutes <= 0:
        raise ValueError(f"period_minutes must be > 0, got {period_minutes}")
    if not bars:
        return []

    ordered = sorted(bars, key=lambda b: b.timestamp)  # 입력 무변형(정렬 사본)
    last_ts = ordered[-1].timestamp  # 관측된 최신 봉 — 버킷 완료 판정의 witness

    # 버킷 키 = (버킷 시작 시각). 시작 시각 = 그 봉의 거래일 09:00 + idx*period(idx = 09:00 기준 floor).
    buckets: dict[datetime, list[MinuteBar]] = {}
    order: list[datetime] = []
    for b in ordered:
        anchor = b.timestamp.replace(
            hour=0, minute=0, second=0, microsecond=0
        ) + timedelta(minutes=_SESSION_OPEN_MINUTE)
        delta_min = int((b.timestamp - anchor).total_seconds() // 60)
        idx = delta_min // period_minutes  # floor(음수=장전 봉은 별 버킷·병합 방지)
        start = anchor + timedelta(minutes=idx * period_minutes)
        if start not in buckets:
            buckets[start] = []
            order.append(start)
        buckets[start].append(b)

    out: list[ResampledBar] = []
    for start in sorted(order):
        members = buckets[start]
        end = start + timedelta(minutes=period_minutes)
        if last_ts < end:
            continue  # 아직 window 밖 봉 미관측 = 형성 중 버킷(부분) → 제외
        out.append(
            ResampledBar(
                timestamp=start,
                open=members[0].open,
                high=max(m.high for m in members),
                low=min(m.low for m in members),
                close=members[-1].close,
                volume=sum(m.volume for m in members),
                period_minutes=period_minutes,
            )
        )
    return out
