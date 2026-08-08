from __future__ import annotations

import json
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import pandas as pd
from trade.observe.providers.krx_supply_short_providers import (
    DailySeriesProvider,
    KrxShortInterestProvider,
)
from trade.strategy.signals.enrich.flow import ShortInterestProvider
from trade.strategy.signals.flow_signals.short_interest import ShortBalanceDay


def _short_frame() -> pd.DataFrame:
    return pd.DataFrame(
        {"비중": [2.0, 1.0], "공매도잔고": [2000.0, 1000.0]},
        index=pd.to_datetime(["2026-07-13", "2026-07-20"]),
    )


class _DefaultWindowProvider(DailySeriesProvider[ShortBalanceDay]):
    """기본 lookback(=수급 창)을 쓰는 소스중립 더블.

    RD-8.9 로 ``KrxSupplyFlowProvider``(pykrx 수급 폴백)를 삭제한 뒤, 기반 클래스의 **기본 창**을
    쓰는 프로덕션 서브클래스가 이 파일에 남아 있지 않다. 공시 지연이 다른 두 창(수급 기본 vs
    공매도 확장)의 대조 계약은 계속 지켜야 하므로 더블로 고정한다.
    """

    name = "default_window_probe"
    capabilities = frozenset({"probe"})
    _cache_prefix = "KR_default_window_probe"
    _failure_event = "default_window_probe"

    def _fetch(self, symbol: str, start: str, end: str):
        return self._fetch_fn(start, end, symbol) if self._fetch_fn else ()

    def _deserialize(self, row: dict) -> ShortBalanceDay:
        return ShortBalanceDay(**row)


def test_krx_short_provider_satisfies_runtime_protocol(tmp_path) -> None:
    short = KrxShortInterestProvider(tmp_path / "short", fetch_fn=lambda *_: _short_frame())

    assert isinstance(short, ShortInterestProvider)


def test_fake_fetch_fn_runs_existing_parser_and_preserves_actual_data_date(tmp_path) -> None:
    seen: list[tuple[str, str, str]] = []

    def fetch(fromdate: str, todate: str, ticker: str):
        seen.append((fromdate, todate, ticker))
        return _short_frame()

    provider = KrxShortInterestProvider(tmp_path, fetch_fn=fetch)
    rows = provider.get_short_balances("005930", "20260721")

    assert seen == [("20260626", "20260721", "005930")]
    assert [row.date for row in rows] == ["20260713", "20260720"]
    assert rows[-1].short_ratio_pct == 1.0


def test_memory_and_disk_daily_cache_avoid_same_day_refetch(tmp_path) -> None:
    calls = 0

    def fetch(*_args):
        nonlocal calls
        calls += 1
        return _short_frame()

    first = KrxShortInterestProvider(tmp_path, fetch_fn=fetch)
    assert first.get_short_balances("005930", "20260721")
    assert first.get_short_balances("005930", "20260721")
    second = KrxShortInterestProvider(tmp_path, fetch_fn=fetch)
    assert second.get_short_balances("005930", "20260721")

    assert calls == 1


def test_individual_failure_skips_and_consecutive_failures_trip_once(tmp_path, caplog) -> None:
    calls = 0

    def broken(*_args):
        nonlocal calls
        calls += 1
        raise RuntimeError("MDC unavailable")

    provider = KrxShortInterestProvider(
        tmp_path, fetch_fn=broken, max_consecutive_failures=2
    )
    with caplog.at_level("DEBUG"):
        assert provider.get_short_balances("A", "20260721") == []
        assert provider.get_short_balances("B", "20260721") == []
        assert provider.get_short_balances("C", "20260721") == []

    assert calls == 2
    assert provider.had_systemic_failure is True
    assert sum("krx_short_interest_systemic_failure" in r.message for r in caplog.records) == 1
    assert sum("krx_short_interest_symbol_skipped" in r.message for r in caplog.records) == 2


def test_empty_response_is_not_cached_and_counts_as_failure(tmp_path) -> None:
    """**빈 응답은 성공이 아니다**(safety-audit F1 · 2026-07-21).

    이 테스트는 구 계약(`test_valid_empty_result_is_cached_without_tripping_breaker`)을 대체한다.
    구 테스트는 "빈 결과를 캐시하고 breaker 를 걸지 않는다"를 계약으로 박아놨는데, 그것이 정확히
    결함이었다 — 파서 계약상 KRX 의 지배적 실패 형태가 **예외가 아니라 빈 프레임**이기 때문이다
    (krx_short_interest.py). 빈 응답을 성공 처리하면 ①breaker 무력화 ②일 캐시 오염(KRX 복구
    후에도 그날 내내 빈 값 서빙) ③넷 타임아웃 반복으로 스캔 지연 폭증 이 동시에 일어난다.

    정상적으로 데이터가 없는 종목(신규상장·거래정지)도 실패로 세는 것은 의도된 보수 선택이다 —
    이 계층에서 둘을 구분할 수 없고, 오판 대가가 비대칭이다(빈 값을 사실로 박으면 조용히 알파가
    사라진다). 상위 후보는 유동성·이력 필터를 통과한 종목이라 연속 3건이 진짜 무데이터일 확률은 낮다.
    """
    calls = 0

    def empty(*_args):
        nonlocal calls
        calls += 1
        return pd.DataFrame()

    first = KrxShortInterestProvider(tmp_path, fetch_fn=empty, max_consecutive_failures=2)
    assert first.get_short_balances("A", "20260721") == []
    assert first.get_short_balances("B", "20260721") == []
    # 2연속 빈 응답 = max_consecutive_failures 도달 → breaker 발동
    assert first.had_systemic_failure is True, "빈 응답이 breaker 를 걸지 못함"

    # 디스크에 "확인된 빈 값"이 박히지 않아야 한다 — 새 provider 는 재조회한다(KRX 복구 시 회복 가능)
    before = calls
    second = KrxShortInterestProvider(tmp_path, fetch_fn=empty, max_consecutive_failures=2)
    second.get_short_balances("A", "20260721")
    assert calls > before, "빈 응답이 일 캐시에 영속됨 — KRX 복구 후에도 그날 내내 빈 값 서빙"


def test_short_provider_uses_wider_window_for_publication_lag(tmp_path) -> None:
    """공매도는 공시 지연(실측 T+6)이 커서 supply 와 같은 창을 쓰면 lookback_days=5 가 요구하는
    6행을 못 채우고 compute_short_signal 이 조용히 더 짧은 구간으로 폴백한다(safety-audit F2)."""
    from trade.observe.providers.krx_supply_short_providers import (
        _SHORT_LOOKBACK_CALENDAR_DAYS,
        _SUPPLY_LOOKBACK_CALENDAR_DAYS,
    )

    seen: list[str] = []

    def capture(fromdate, _todate, _ticker):  # 파서 계약: fetch_fn(fromdate, todate, ticker)
        seen.append(fromdate)
        return pd.DataFrame()  # 빈 응답 = 실패 경로(창 계산만 검증)

    KrxShortInterestProvider(tmp_path, fetch_fn=capture).get_short_balances("A", "20260721")
    _DefaultWindowProvider(tmp_path, fetch_fn=capture)._get("A", "20260721")

    assert _SHORT_LOOKBACK_CALENDAR_DAYS > _SUPPLY_LOOKBACK_CALENDAR_DAYS
    assert seen[0] < seen[1], "공매도 조회 창이 수급보다 넓지 않음(공시 지연 미반영)"


def test_same_key_concurrent_requests_fetch_once(tmp_path) -> None:
    calls = 0
    count_lock = threading.Lock()

    def slow(*_args):
        nonlocal calls
        with count_lock:
            calls += 1
        time.sleep(0.05)
        return _short_frame()

    provider = KrxShortInterestProvider(tmp_path, fetch_fn=slow)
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
    provider = KrxShortInterestProvider(tmp_path, fetch_fn=lambda *_: _short_frame())

    assert provider.get_short_balances("NEW", "20260721")
    stored = json.loads(path.read_text(encoding="utf-8"))

    assert stored["version"] == 1
    assert set(stored["bars"]) == {"NEW"}


def test_disk_write_failure_keeps_fetched_rows_and_memory_cache(tmp_path, monkeypatch) -> None:
    import trade.observe.providers.krx_supply_short_providers as module

    calls = 0

    def fetch(*_args):
        nonlocal calls
        calls += 1
        return _short_frame()

    monkeypatch.setattr(module, "write_json", lambda *_a, **_kw: (_ for _ in ()).throw(OSError("disk")))
    provider = KrxShortInterestProvider(tmp_path, fetch_fn=fetch)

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
        return _short_frame()

    path.write_text("[]", encoding="utf-8")
    assert KrxShortInterestProvider(tmp_path, fetch_fn=fetch).get_short_balances("A", "20260721")

    path.write_text(
        json.dumps({"version": 1, "bars": {"B": [{"not": "a short row"}]}}),
        encoding="utf-8",
    )
    assert KrxShortInterestProvider(tmp_path, fetch_fn=fetch).get_short_balances("B", "20260721")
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
        return _short_frame()

    monkeypatch.setattr(Path, "mkdir", fail_target)
    provider = KrxShortInterestProvider(cache_dir, fetch_fn=fetch)

    assert provider.get_short_balances("A", "20260721")
    assert provider.get_short_balances("A", "20260721")
    assert calls == 1
