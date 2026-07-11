"""Tests for 1분봉 → 상위 intraday TF 리샘플 (trade.observe.market_data.resample).

세션(KST 09:00) 정렬 버킷·완료 버킷만 방출(부분/형성중 제외 = look-ahead-safe)·OHLCV 집계·빈 입력·
경계·period 검증. 벽시계 미참조(완료 판정 = 이후 봉 관측 여부)."""
from __future__ import annotations

from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

import pytest
from trade.observe.market_data.kis_minute_records import MinuteBar
from trade.observe.market_data.resample import resample_minute_bars

_KST = ZoneInfo("Asia/Seoul")


def _bar(hh: int, mm: int, o: float, h: float, low: float, c: float, v: float) -> MinuteBar:
    return MinuteBar(
        timestamp=datetime(2026, 6, 4, hh, mm, tzinfo=_KST),
        open=o, high=h, low=low, close=c, volume=v,
    )


def _minute_run(start_hh: int, start_mm: int, count: int, base: float = 100.0) -> list[MinuteBar]:
    """count 개 연속 1분봉(09:00 등에서 시작). 가격은 단조 소폭 상승·거래량 100."""
    bars: list[MinuteBar] = []
    t = datetime(2026, 6, 4, start_hh, start_mm, tzinfo=_KST)
    for i in range(count):
        px = base + i
        bars.append(MinuteBar(
            timestamp=t + timedelta(minutes=i),
            open=px, high=px + 0.5, low=px - 0.5, close=px + 0.2, volume=100.0,
        ))
    return bars


def test_empty_input() -> None:
    assert resample_minute_bars([], 60) == []


def test_invalid_period_raises() -> None:
    with pytest.raises(ValueError):
        resample_minute_bars(_minute_run(9, 0, 10), 0)
    with pytest.raises(ValueError):
        resample_minute_bars(_minute_run(9, 0, 10), -60)


def test_single_partial_bucket_dropped() -> None:
    # 09:00-09:30 만 있고 그 이후 봉 미관측 → 60m 버킷 형성 중(부분) → 방출 0(look-ahead-safe).
    bars = _minute_run(9, 0, 30)  # 09:00..09:29
    assert resample_minute_bars(bars, 60) == []


def test_completed_60m_bucket_emitted_when_next_bar_seen() -> None:
    # 09:00-09:59(완료) + 10:00 봉 1개(다음 버킷 형성 중) → 09:00 버킷만 완료로 방출.
    bars = [*_minute_run(9, 0, 60), _bar(10, 0, 200.0, 201.0, 199.0, 200.5, 100.0)]
    out = resample_minute_bars(bars, 60)
    assert len(out) == 1
    z = out[0]
    assert z.timestamp == datetime(2026, 6, 4, 9, 0, tzinfo=_KST)
    assert z.period_minutes == 60
    assert z.open == 100.0                       # 첫 봉 open
    assert z.close == pytest.approx(159.2)       # 마지막(09:59) 봉 close = (100+59)+0.2
    assert z.high == pytest.approx(159.5)        # max high = 159+0.5
    assert z.low == pytest.approx(99.5)          # min low = 100-0.5
    assert z.volume == pytest.approx(6000.0)     # 60봉 * 100


def test_ohlc_aggregation_two_full_60m_buckets() -> None:
    # 09:00-10:59 = 두 완료 60m 버킷 + 11:00 witness 봉 → 09:00·10:00 두 봉 방출.
    bars = [*_minute_run(9, 0, 120), _bar(11, 0, 300.0, 301.0, 299.0, 300.0, 100.0)]
    out = resample_minute_bars(bars, 60)
    assert [b.timestamp.hour for b in out] == [9, 10]
    assert out[0].open == 100.0
    assert out[1].open == 160.0                  # 10:00 봉 open = base+60
    # 시간순 정렬
    assert out[0].timestamp < out[1].timestamp


def test_240m_bucket_session_aligned() -> None:
    # 09:00-13:00 4h 버킷: 09:00-12:59(완료·240봉) + 13:00 witness → 09:00 버킷 1개 방출.
    bars = [*_minute_run(9, 0, 240), _bar(13, 0, 500.0, 501.0, 499.0, 500.0, 100.0)]
    out = resample_minute_bars(bars, 240)
    assert len(out) == 1
    assert out[0].timestamp == datetime(2026, 6, 4, 9, 0, tzinfo=_KST)
    assert out[0].period_minutes == 240
    assert out[0].volume == pytest.approx(24000.0)  # 240봉 * 100


def test_no_lookahead_partial_last_bucket_excluded() -> None:
    # 240m: 09:00-12:59 완료 + 13:00-13:29(부분 다음 버킷) → 완료 버킷만(부분 13:00 버킷 제외).
    bars = [*_minute_run(9, 0, 240), *_minute_run(13, 0, 30)]
    out = resample_minute_bars(bars, 240)
    assert len(out) == 1
    assert out[0].timestamp.hour == 9


def test_input_not_mutated_and_deterministic() -> None:
    bars = [*_minute_run(9, 0, 60), _bar(10, 0, 200.0, 201.0, 199.0, 200.5, 100.0)]
    snapshot = list(bars)
    a = resample_minute_bars(bars, 60)
    b = resample_minute_bars(bars, 60)
    assert bars == snapshot   # 입력 무변형
    assert a == b             # 결정론
