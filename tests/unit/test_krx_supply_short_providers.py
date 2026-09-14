"""``DailySeriesProvider`` 계약 — 일 캐시·프로세스락·scan-scoped breaker(소스 중립).

DK-18 S8 최종 purge(2026-09-03): 이 파일의 구 주제였던 ``_SeriesProbe``(공매도 잔고)는
유일 소스인 KRX MDC 와 함께 삭제됐다. 그러나 기반 클래스의 계약은 **여전히 프로덕션 계약**이다 —
``kis_supply_short_providers.KisSupplyFlowProvider`` 가 같은 캐시·락·breaker 를 쓴다. 그래서 주제를
기반 클래스로 올리고, 두 lookback 창(수급 기본 / 확장)을 쓰는 더블로 계약을 고정한다.

특히 **빈 응답은 성공이 아니다**(safety-audit F1) 계약은 여기서만 전수 검증된다.
"""
from __future__ import annotations

import json
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from stockbot.markets.kr.sources.krx_supply_short_providers import DailySeriesProvider
from stockbot.strategies.signals.flow_signals.short_interest import ShortBalanceDay


def _rows() -> list[ShortBalanceDay]:
    return [
        ShortBalanceDay(date="20260713", short_ratio_pct=2.0, balance_qty=2000.0),
        ShortBalanceDay(date="20260720", short_ratio_pct=1.0, balance_qty=1000.0),
    ]


class _SeriesProbe(DailySeriesProvider[ShortBalanceDay]):
    """소스 중립 더블 — ``_fetch``/``_deserialize`` 훅만 채운 프로덕션 동형 서브클래스."""

    name = "series_probe"
    capabilities = frozenset({"probe"})
    _cache_prefix = "KR_short_interest"
    _failure_event = "series_probe"

    def _fetch(self, symbol: str, start: str, end: str):
        return self._fetch_fn(start, end, symbol) if self._fetch_fn else ()

    def _deserialize(self, row: dict) -> ShortBalanceDay:
        return ShortBalanceDay(**row)

    def get_short_balances(self, symbol: str, trading_date: str):
        return list(self._get(symbol, trading_date))


class _WideWindowProbe(_SeriesProbe):
    """공시 지연이 큰 축이 쓰던 확장 창 — 창 인자가 fetch 범위에 실제로 반영되는지 고정."""

    _cache_prefix = "KR_wide_probe"
    _failure_event = "wide_probe"

    def __init__(self, *args, **kwargs) -> None:
        kwargs.setdefault("lookback_calendar_days", 25)
        super().__init__(*args, **kwargs)


def test_injected_fetch_receives_the_lookback_window_and_rows_keep_their_dates(tmp_path) -> None:
    seen: list[tuple[str, str, str]] = []

    def fetch(fromdate: str, todate: str, ticker: str):
        seen.append((fromdate, todate, ticker))
        return _rows()

    provider = _SeriesProbe(tmp_path, fetch_fn=fetch)
    rows = provider.get_short_balances("005930", "20260721")

    assert seen == [("20260707", "20260721", "005930")]  # 기본 창 = 14 캘린더일
    assert [row.date for row in rows] == ["20260713", "20260720"]
    assert rows[-1].short_ratio_pct == 1.0


def test_wider_lookback_window_is_honored_for_lagging_publications(tmp_path) -> None:
    """공시 지연이 큰 축은 더 넓은 창을 받아야 한다 — 창 인자가 fetch 범위에 실제로 반영되는지.

    구 계약은 공매도 잔고(실측 T+6)가 수급보다 넓은 창을 쓰는 것이었다. 그 provider 는 소스와
    함께 삭제됐지만 **창 인자가 무시되면 조용히 짧은 구간을 재는** 결함 클래스는 그대로다.
    """
    seen: list[str] = []

    def capture(fromdate, _todate, _ticker):
        seen.append(fromdate)
        return []

    _SeriesProbe(tmp_path, fetch_fn=capture).get_short_balances("A", "20260721")
    _WideWindowProbe(tmp_path, fetch_fn=capture).get_short_balances("A", "20260721")

    assert seen == ["20260707", "20260626"]
    assert seen[1] < seen[0], "확장 창이 기본 창보다 넓지 않음"


def test_memory_and_disk_daily_cache_avoid_same_day_refetch(tmp_path) -> None:
    calls = 0

    def fetch(*_args):
        nonlocal calls
        calls += 1
        return _rows()

    first = _SeriesProbe(tmp_path, fetch_fn=fetch)
    assert first.get_short_balances("005930", "20260721")
    assert first.get_short_balances("005930", "20260721")
    second = _SeriesProbe(tmp_path, fetch_fn=fetch)
    assert second.get_short_balances("005930", "20260721")

    assert calls == 1


def test_individual_failure_skips_and_consecutive_failures_trip_once(tmp_path, caplog) -> None:
    calls = 0

    def broken(*_args):
        nonlocal calls
        calls += 1
        raise RuntimeError("MDC unavailable")

    provider = _SeriesProbe(
        tmp_path, fetch_fn=broken, max_consecutive_failures=2
    )
    with caplog.at_level("DEBUG"):
        assert provider.get_short_balances("A", "20260721") == []
        assert provider.get_short_balances("B", "20260721") == []
        assert provider.get_short_balances("C", "20260721") == []

    assert calls == 2
    assert provider.had_systemic_failure is True
    assert sum("series_probe_systemic_failure" in r.message for r in caplog.records) == 1
    assert sum("series_probe_symbol_skipped" in r.message for r in caplog.records) == 2


def test_empty_response_is_not_cached_and_counts_as_failure(tmp_path) -> None:
    """**빈 응답은 성공이 아니다**(safety-audit F1 · 2026-07-21).

    이 테스트는 구 계약(`test_valid_empty_result_is_cached_without_tripping_breaker`)을 대체한다.
    구 테스트는 "빈 결과를 캐시하고 breaker 를 걸지 않는다"를 계약으로 박아놨는데, 그것이 정확히
    결함이었다 — 외부 소스의 지배적 실패 형태가 **예외가 아니라 빈 응답**이기 때문이다.
    빈 응답을 성공 처리하면 ①breaker 무력화 ②일 캐시 오염(소스 복구 후에도 그날 내내 빈 값
    서빙) ③넷 타임아웃 반복으로 스캔 지연 폭증 이 동시에 일어난다.

    정상적으로 데이터가 없는 종목(신규상장·거래정지)도 실패로 세는 것은 의도된 보수 선택이다 —
    이 계층에서 둘을 구분할 수 없고, 오판 대가가 비대칭이다(빈 값을 사실로 박으면 조용히 알파가
    사라진다). 상위 후보는 유동성·이력 필터를 통과한 종목이라 연속 3건이 진짜 무데이터일 확률은 낮다.
    """
    calls = 0

    def empty(*_args):
        nonlocal calls
        calls += 1
        return []

    first = _SeriesProbe(tmp_path, fetch_fn=empty, max_consecutive_failures=2)
    assert first.get_short_balances("A", "20260721") == []
    assert first.get_short_balances("B", "20260721") == []
    # 2연속 빈 응답 = max_consecutive_failures 도달 → breaker 발동
    assert first.had_systemic_failure is True, "빈 응답이 breaker 를 걸지 못함"

    # 디스크에 "확인된 빈 값"이 박히지 않아야 한다 — 새 provider 는 재조회한다(소스 복구 시 회복 가능)
    before = calls
    second = _SeriesProbe(tmp_path, fetch_fn=empty, max_consecutive_failures=2)
    second.get_short_balances("A", "20260721")
    assert calls > before, "빈 응답이 일 캐시에 영속됨 — 소스 복구 후에도 그날 내내 빈 값 서빙"


def test_same_key_concurrent_requests_fetch_once(tmp_path) -> None:
    calls = 0
    count_lock = threading.Lock()

    def slow(*_args):
        nonlocal calls
        with count_lock:
            calls += 1
        time.sleep(0.05)
        return _rows()

    provider = _SeriesProbe(tmp_path, fetch_fn=slow)
    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(lambda _: provider.get_short_balances("A", "20260721"), range(2)))

    assert all(results)
    assert calls == 1


def test_old_cache_version_is_replaced_not_relabelled(tmp_path) -> None:
    path = tmp_path / "KR_short_interest_20260721.json"
    tmp_path.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps({
            "version": 0,
            "bars": {"OLD": [{"date": "19990101", "short_ratio_pct": 1.0, "balance_qty": 1.0}]},
        }),
        encoding="utf-8",
    )
    provider = _SeriesProbe(tmp_path, fetch_fn=lambda *_: _rows())

    assert provider.get_short_balances("NEW", "20260721")
    stored = json.loads(path.read_text(encoding="utf-8"))

    assert stored["version"] == 1
    assert set(stored["bars"]) == {"NEW"}


def test_disk_write_failure_keeps_fetched_rows_and_memory_cache(tmp_path, monkeypatch) -> None:
    import stockbot.markets.kr.sources.krx_supply_short_providers as module

    calls = 0

    def fetch(*_args):
        nonlocal calls
        calls += 1
        return _rows()

    monkeypatch.setattr(module, "write_json", lambda *_a, **_kw: (_ for _ in ()).throw(OSError("disk")))
    provider = _SeriesProbe(tmp_path, fetch_fn=fetch)

    assert provider.get_short_balances("A", "20260721")
    assert provider.get_short_balances("A", "20260721")
    assert calls == 1


def test_non_dict_or_malformed_cache_is_refetched_and_repaired(tmp_path) -> None:
    path = tmp_path / "KR_short_interest_20260721.json"
    tmp_path.mkdir(parents=True, exist_ok=True)
    calls = 0

    def fetch(*_args):
        nonlocal calls
        calls += 1
        return _rows()

    path.write_text("[]", encoding="utf-8")
    assert _SeriesProbe(tmp_path, fetch_fn=fetch).get_short_balances("A", "20260721")

    path.write_text(
        json.dumps({"version": 1, "bars": {"B": [{"not": "a short row"}]}}),
        encoding="utf-8",
    )
    assert _SeriesProbe(tmp_path, fetch_fn=fetch).get_short_balances("B", "20260721")
    assert calls == 2


def test_cache_lock_setup_failure_degrades_to_memory_and_network(tmp_path, monkeypatch) -> None:
    cache_dir = tmp_path / "blocked"
    calls = 0
    original_mkdir = Path.mkdir

    def fail_target(self, *args, **kwargs):
        if self == cache_dir:
            raise PermissionError("blocked cache")
        return original_mkdir(self, *args, **kwargs)

    def fetch(*_args):
        nonlocal calls
        calls += 1
        return _rows()

    monkeypatch.setattr(Path, "mkdir", fail_target)
    provider = _SeriesProbe(cache_dir, fetch_fn=fetch)

    assert provider.get_short_balances("A", "20260721")
    assert provider.get_short_balances("A", "20260721")
    assert calls == 1
