from __future__ import annotations

import json
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import pandas as pd
from trade.observe.providers.krx_supply_short_providers import (
    KrxShortInterestProvider,
    KrxSupplyFlowProvider,
)
from trade.strategy.signals.enrich.flow import ShortInterestProvider, SupplyFlowProvider


def _investor_frame() -> pd.DataFrame:
    return pd.DataFrame(
        {"외국인합계": [100.0, 200.0, 300.0], "기관합계": [50.0, 100.0, 150.0]},
        index=pd.to_datetime(["2026-07-16", "2026-07-17", "2026-07-20"]),
    )


def _short_frame() -> pd.DataFrame:
    return pd.DataFrame(
        {"비중": [2.0, 1.0], "공매도잔고": [2000.0, 1000.0]},
        index=pd.to_datetime(["2026-07-13", "2026-07-20"]),
    )


def test_krx_providers_satisfy_runtime_protocols(tmp_path) -> None:
    supply = KrxSupplyFlowProvider(tmp_path / "supply", fetch_fn=lambda *_: _investor_frame())
    short = KrxShortInterestProvider(tmp_path / "short", fetch_fn=lambda *_: _short_frame())

    assert isinstance(supply, SupplyFlowProvider)
    assert isinstance(short, ShortInterestProvider)


def test_fake_fetch_fn_runs_existing_parser_and_preserves_actual_data_date(tmp_path) -> None:
    seen: list[tuple[str, str, str]] = []

    def fetch(fromdate: str, todate: str, ticker: str):
        seen.append((fromdate, todate, ticker))
        return _investor_frame()

    provider = KrxSupplyFlowProvider(tmp_path, fetch_fn=fetch)
    rows = provider.get_investor_flows("005930", "20260721")

    assert seen == [("20260707", "20260721", "005930")]
    assert [row.date for row in rows] == ["20260716", "20260717", "20260720"]
    assert rows[-1].foreign_net == 300.0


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

    provider = KrxSupplyFlowProvider(
        tmp_path, fetch_fn=broken, max_consecutive_failures=2
    )
    with caplog.at_level("DEBUG"):
        assert provider.get_investor_flows("A", "20260721") == []
        assert provider.get_investor_flows("B", "20260721") == []
        assert provider.get_investor_flows("C", "20260721") == []

    assert calls == 2
    assert provider.had_systemic_failure is True
    assert sum("krx_supply_flow_systemic_failure" in r.message for r in caplog.records) == 1
    assert sum("krx_supply_flow_symbol_skipped" in r.message for r in caplog.records) == 2


def test_valid_empty_result_is_cached_without_tripping_breaker(tmp_path) -> None:
    calls = 0

    def empty(*_args):
        nonlocal calls
        calls += 1
        return pd.DataFrame()

    first = KrxShortInterestProvider(tmp_path, fetch_fn=empty, max_consecutive_failures=2)
    assert first.get_short_balances("A", "20260721") == []
    assert first.get_short_balances("A", "20260721") == []
    second = KrxShortInterestProvider(tmp_path, fetch_fn=empty, max_consecutive_failures=2)
    assert second.get_short_balances("A", "20260721") == []

    assert calls == 1
    assert first.had_systemic_failure is False


def test_same_key_concurrent_requests_fetch_once(tmp_path) -> None:
    calls = 0
    count_lock = threading.Lock()

    def slow(*_args):
        nonlocal calls
        with count_lock:
            calls += 1
        time.sleep(0.05)
        return _investor_frame()

    provider = KrxSupplyFlowProvider(tmp_path, fetch_fn=slow)
    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(lambda _: provider.get_investor_flows("A", "20260721"), range(2)))

    assert all(results)
    assert calls == 1


def test_old_cache_version_is_replaced_not_relabelled(tmp_path) -> None:
    path = tmp_path / "KR_supply_flow_20260721.json"
    tmp_path.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps({
            "version": 0,
            "bars": {"OLD": [{"date": "19990101", "foreign_net": 1.0, "inst_net": 1.0}]},
        }),
        encoding="utf-8",
    )
    provider = KrxSupplyFlowProvider(tmp_path, fetch_fn=lambda *_: _investor_frame())

    assert provider.get_investor_flows("NEW", "20260721")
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
    path = tmp_path / "KR_supply_flow_20260721.json"
    tmp_path.mkdir(parents=True, exist_ok=True)
    calls = 0

    def fetch(*_args):
        nonlocal calls
        calls += 1
        return _investor_frame()

    path.write_text("[]", encoding="utf-8")
    assert KrxSupplyFlowProvider(tmp_path, fetch_fn=fetch).get_investor_flows("A", "20260721")

    path.write_text(
        json.dumps({"version": 1, "bars": {"B": [{"not": "a flow row"}]}}),
        encoding="utf-8",
    )
    assert KrxSupplyFlowProvider(tmp_path, fetch_fn=fetch).get_investor_flows("B", "20260721")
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
