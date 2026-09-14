"""미장 벤치마크(SPY) 일봉 캐시 producer — 완료봉만·증분·envelope 스키마 KR 동형.

네트워크 0: ``fetch_history`` 를 주입해 KIS 응답 형상만 재현한다.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta

from stockbot.markets.kr.market_context.krx_index_history import load_cache
from stockbot.markets.us.us_index_history import (
    US_BENCHMARK_EXCD,
    US_BENCHMARK_LABEL,
    US_BENCHMARK_SYMBOL,
    load_us_benchmark,
    refresh_us_index_history,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import us_index_history_cache_path

# 2026-07-30(목) 16:30 ET — 정규장 종료 직후. 마지막 완료 세션 = 20260730.
_NOW = datetime(2026, 7, 30, 20, 30, tzinfo=UTC)
# 2026-07-30(목) 11:00 ET — 장중. 마지막 완료 세션 = 20260729.
_INTRADAY = datetime(2026, 7, 30, 15, 0, tzinfo=UTC)


def _bars(count: int, *, end: datetime = datetime(2026, 7, 30)) -> list[DailyBar]:
    """평일만 ``count`` 개, 오름차순. 종가는 단조 증가(값 검증용 결정론)."""
    out: list[DailyBar] = []
    day = end
    while len(out) < count:
        if day.weekday() < 5:
            close = 600.0 - (end - day).days * 0.1
            out.append(DailyBar(
                date=day.strftime("%Y%m%d"), open=close - 0.5, high=close + 1.0,
                low=close - 1.0, close=close, volume=80_000_000.0,
            ))
        day -= timedelta(days=1)
    return sorted(out, key=lambda bar: bar.date)


class _Fetcher:
    def __init__(self, bars: list[DailyBar]) -> None:
        self.bars = bars
        self.calls: list[dict[str, object]] = []

    def __call__(self, client, symbol, *, target_bars, excd, max_pages):
        self.calls.append({
            "client": client, "symbol": symbol, "target_bars": target_bars,
            "excd": excd, "max_pages": max_pages,
        })
        return self.bars[-target_bars:]


def test_cold_start_writes_kr_equivalent_envelope(tmp_path) -> None:
    fetcher = _Fetcher(_bars(120))

    result = refresh_us_index_history(
        object(), state_dir=tmp_path, now=_NOW, fetch_history=fetcher,
    )

    assert result.fetched is True and result.reason is None and result.bars == 120
    assert fetcher.calls[0]["symbol"] == US_BENCHMARK_SYMBOL
    assert fetcher.calls[0]["excd"] == US_BENCHMARK_EXCD, "EXCD 는 실측 조합(AMS)으로 고정한다"
    path = us_index_history_cache_path(US_BENCHMARK_SYMBOL, tmp_path)
    envelope = json.loads(path.read_text(encoding="utf-8"))
    assert envelope["version"] == 1 and envelope["idx_name"] == US_BENCHMARK_SYMBOL
    assert envelope["bars"]["20260730"][3] == 600.0
    assert envelope["provenance"]["20260730"] == "kis_overseas_daily"
    # 국장 codec 이 그대로 읽어야 한다(스키마 이원화 0).
    assert len(load_cache(path)) == 120


def test_incomplete_today_bar_is_not_cached(tmp_path) -> None:
    """장중 조회가 준 오늘(미완료) 봉은 캐시에 굳지 않는다 — 굳으면 정정되지 않는다."""
    fetcher = _Fetcher(_bars(40))

    refresh_us_index_history(
        object(), state_dir=tmp_path, now=_INTRADAY, fetch_history=fetcher,
    )

    cache = load_cache(us_index_history_cache_path(US_BENCHMARK_SYMBOL, tmp_path))
    assert "20260730" not in cache, "미완료 세션 봉은 저장 금지"
    assert "20260729" in cache


def test_second_call_same_session_makes_zero_calls(tmp_path) -> None:
    first = _Fetcher(_bars(40))
    refresh_us_index_history(object(), state_dir=tmp_path, now=_NOW, fetch_history=first)

    second = _Fetcher(_bars(40))
    result = refresh_us_index_history(
        object(), state_dir=tmp_path, now=_NOW, fetch_history=second,
    )

    assert second.calls == [], "최신 완료봉을 이미 들고 있으면 조회 0콜"
    assert result.fetched is False and result.bars == 40


def test_next_session_tops_up_one_page_and_preserves_history(tmp_path) -> None:
    seed = _Fetcher(_bars(30, end=datetime(2026, 7, 29)))
    refresh_us_index_history(
        object(), state_dir=tmp_path, now=datetime(2026, 7, 29, 20, 30, tzinfo=UTC),
        fetch_history=seed, target_bars=30,
    )

    topup = _Fetcher(_bars(5))
    result = refresh_us_index_history(
        object(), state_dir=tmp_path, now=_NOW, fetch_history=topup, target_bars=30,
    )

    assert topup.calls[0]["target_bars"] == 100, "이력이 있으면 top-up 1페이지만 요청한다"
    assert result.bars == 31, "기존 이력은 보존하고 새 완료봉만 이어붙인다"


def test_empty_response_keeps_cache_and_reports_reason(tmp_path) -> None:
    seed = _Fetcher(_bars(30, end=datetime(2026, 7, 29)))
    refresh_us_index_history(
        object(), state_dir=tmp_path, now=datetime(2026, 7, 29, 20, 30, tzinfo=UTC),
        fetch_history=seed, target_bars=30,
    )

    result = refresh_us_index_history(
        object(), state_dir=tmp_path, now=_NOW, fetch_history=_Fetcher([]), target_bars=30,
    )

    assert result.reason == "no_usable_completed_bars" and result.bars == 30
    assert load_us_benchmark(tmp_path)[1] is not None, "실패가 기존 이력을 지우지 않는다"


def test_loader_returns_label_and_closes(tmp_path) -> None:
    refresh_us_index_history(
        object(), state_dir=tmp_path, now=_NOW, fetch_history=_Fetcher(_bars(40)),
    )

    label, closes = load_us_benchmark(tmp_path)

    assert label == US_BENCHMARK_LABEL
    assert closes is not None and closes["20260730"] == 600.0
    assert all(len(date) == 8 and date.isdigit() for date in closes)


def test_loader_is_honest_none_without_cache(tmp_path) -> None:
    assert load_us_benchmark(tmp_path) == (None, None)
