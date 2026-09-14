"""forward 가격 계산 — reject_time 이후 window max (Phase 1-B P0).

look-ahead 차단이 이 모듈의 존재 이유:
reject_time '이후' bar만 본다. 일봉 High나 reject 이전 분봉을 섞으면
'거른 뒤 기회'가 아닌 것을 missed로 집계한다(09:30 reject인데 09:05 High).

순수 함수. bar는 주입(라이브 KIS 분봉 어댑터는 거래일 probe 후 배선).
MinuteBar 덕타이핑: timestamp(tz-aware datetime) / high / low.
"""
from __future__ import annotations

import math
from datetime import datetime, timedelta
from typing import Protocol

from stockbot.learning.measurement.reject_tracker.models import ForwardWindow


class MinuteBarLike(Protocol):
    timestamp: datetime  # tz-aware
    high: float
    low: float


def _finite_pos(x: float) -> bool:
    return isinstance(x, (int, float)) and math.isfinite(x) and x > 0


def _parse_reject_time(reject_time: str) -> datetime:
    dt = datetime.fromisoformat(reject_time)
    if dt.tzinfo is None:
        raise ValueError(f"reject_time must be tz-aware, got naive {reject_time!r}")
    return dt


def compute_forward_windows(
    reference_price: float,
    reject_time: str,
    bars: list[MinuteBarLike],
    window_minutes: tuple[int, ...],
) -> tuple[ForwardWindow, ...]:
    """reject_time 이후 각 윈도우의 max_upside/max_drawdown 계산.

    - reject_time 이후(strict >) bar만 사용 = look-ahead 차단.
    - 윈도우 M = (reject_time, reject_time + M분].
    - 윈도우에 봉이 0개면 bar_count=0, upside/drawdown=0.0(verdict가 degraded 처리).
    - 비유한/비양수 high/low 봉은 skip(날조 금지, transient gap).
    """
    if not _finite_pos(reference_price):
        raise ValueError(f"reference_price must be finite > 0, got {reference_price!r}")
    if not window_minutes or any(m <= 0 for m in window_minutes):
        raise ValueError("window_minutes must be non-empty positives")

    ref_dt = _parse_reject_time(reject_time)

    # reject_time 이후의 유효 봉만 한 번 추린다(이후 윈도우별 슬라이스).
    after: list[tuple[datetime, float, float]] = []
    for b in bars:
        ts = b.timestamp
        if ts.tzinfo is None:
            raise ValueError("bar.timestamp must be tz-aware")
        if ts <= ref_dt:
            continue  # look-ahead 차단: reject 이전/동시 봉 제외
        if not _finite_pos(b.high) or not _finite_pos(b.low):
            continue  # 깨진 봉 skip
        after.append((ts, float(b.high), float(b.low)))

    windows: list[ForwardWindow] = []
    for m in window_minutes:
        end = ref_dt + timedelta(minutes=m)
        in_window = [(h, low) for (ts, h, low) in after if ts <= end]
        if not in_window:
            windows.append(ForwardWindow(m, 0.0, 0.0, 0))
            continue
        max_up = max((h - reference_price) / reference_price * 100.0 for h, _ in in_window)
        max_dd = min((low - reference_price) / reference_price * 100.0 for _, low in in_window)
        windows.append(ForwardWindow(m, max_up, max_dd, len(in_window)))
    return tuple(windows)


def compute_eod(
    reference_price: float,
    daily_high: float,
    daily_low: float,
) -> tuple[float, float] | None:
    """일봉 OHLC 보조 verdict용 (eod_max_upside_pct, eod_max_drawdown_pct).

    ⚠️ EOD는 reject_time 이전 가격동작을 포함할 수 있다 → 시간버킷 대용 아님,
    보조 verdict로만(verdict_source=eod). 깨진 입력 → None.
    """
    if not _finite_pos(reference_price) or not _finite_pos(daily_high) or not _finite_pos(daily_low):
        return None
    up = (daily_high - reference_price) / reference_price * 100.0
    dd = (daily_low - reference_price) / reference_price * 100.0
    return (up, dd)
