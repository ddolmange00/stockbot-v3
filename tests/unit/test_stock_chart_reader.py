"""진입 위치 차트 OHLCV reader (StockChartReader·S6b).

pykrx 네트워크 없이 fetch_fn 주입으로 테스트(백그라운드 적재→캐시). offline-honest(빈 candles)·fail-soft.
"""
from __future__ import annotations

import time
from datetime import UTC, datetime

from dashboard.stock_chart_reader import StockChartReader

_NOW = datetime(2026, 6, 27, 6, 0, 0, tzinfo=UTC)


def _candles():
    return [
        {"time": "2026-06-25", "open": 70000.0, "high": 72000.0, "low": 69500.0, "close": 71500.0, "volume": 1000.0},
        {"time": "2026-06-26", "open": 71500.0, "high": 73000.0, "low": 71000.0, "close": 72800.0, "volume": 1200.0},
    ]


def _wait_until(pred, timeout=2.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if pred():
            return True
        time.sleep(0.01)
    return False


def test_pending_then_cached():
    calls: list[tuple[str, str, str]] = []

    def fetch(sym, fromd, tod):
        calls.append((sym, fromd, tod))
        return _candles()

    r = StockChartReader(fetch_fn=fetch, now_fn=lambda: _NOW)
    first = r.candles("005930")
    assert first["symbol"] == "005930"
    assert first["available"] is False and first["candles"] == []  # 미적재=pending(논블로킹)
    assert first["source"] == "pending"
    # 백그라운드 적재 완료 후 캐시 hit
    assert _wait_until(lambda: r.candles("005930")["available"] is True)
    out = r.candles("005930")
    assert out["available"] is True and out["source"] == "cache"
    assert len(out["candles"]) == 2
    assert out["candles"][0]["time"] == "2026-06-25"
    assert calls and calls[0][0] == "005930"


def test_non_code_symbol_no_fetch():
    called = []
    r = StockChartReader(fetch_fn=lambda *a: called.append(a) or _candles(), now_fn=lambda: _NOW)
    out = r.candles("KOSPI")  # 6자리 숫자 아님 → fetch 트리거 안 함
    assert out["available"] is False and out["candles"] == []
    time.sleep(0.05)
    assert called == []


def test_fetch_failure_is_fail_soft():
    def boom(sym, fromd, tod):
        raise RuntimeError("pykrx down")

    r = StockChartReader(fetch_fn=boom, now_fn=lambda: _NOW)
    out = r.candles("005930")
    assert out["available"] is False  # 예외→빈 candles(대시보드 안 막힘)
    # 적재 시도가 끝나고도 여전히 미적재(cooldown)
    assert _wait_until(lambda: "005930" not in r._inflight)
    assert r.candles("005930")["available"] is False


def test_daily_cache_refetch_once_per_day():
    n = {"c": 0}

    def fetch(sym, fromd, tod):
        n["c"] += 1
        return _candles()

    r = StockChartReader(fetch_fn=fetch, now_fn=lambda: _NOW)
    r.candles("005930")
    assert _wait_until(lambda: r.candles("005930")["available"] is True)
    # 같은 날 재요청 → 재fetch 안 함(fetched_day 동일)
    for _ in range(3):
        r.candles("005930")
    time.sleep(0.05)
    assert n["c"] == 1
