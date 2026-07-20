from __future__ import annotations

import json
from pathlib import Path
from types import SimpleNamespace

from trade.observe.providers.kis_krx_fallback import KisKrxFallbackBackend
from trade.observe.providers.krx_ohlcv_cache import MarketOhlcvCache


def _stock_row(date: str, close: int) -> dict[str, str]:
    return {
        "stck_bsop_date": date,
        "stck_oprc": str(close - 2),
        "stck_hgpr": str(close + 3),
        "stck_lwpr": str(close - 4),
        "stck_clpr": str(close),
        "acml_vol": "1000000",
    }


def _index_row(date: str, close: int = 3000) -> dict[str, str]:
    return {
        "stck_bsop_date": date,
        "bstp_nmix_oprc": str(close - 2),
        "bstp_nmix_hgpr": str(close + 3),
        "bstp_nmix_lwpr": str(close - 4),
        "bstp_nmix_prpr": str(close),
        "acml_vol": "1000000",
    }


class _FakeClient:
    def __init__(self) -> None:
        self.config = SimpleNamespace(
            tr_ids=SimpleNamespace(daily_chart="FHKST03010100", index_chart="FHKUP03500100")
        )
        self.calls: list[tuple[str, dict[str, str]]] = []

    def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
        self.calls.append((tr_id, dict(params)))
        if tr_id == "FHKUP03500100":
            return {"output2": [_index_row("20260717"), _index_row("20260716")]}
        if params["FID_INPUT_DATE_2"] >= "20260716":
            return {
                "output1": {"hts_avls": "2500"},
                "output2": [_stock_row("20260717", 103), _stock_row("20260716", 100)],
            }
        return {"output1": {"hts_avls": "2500"}, "output2": []}


def _membership(cache_dir: Path) -> None:
    cache_dir.mkdir(parents=True)
    (cache_dir / "KR_20260716.json").write_text(
        json.dumps(
            {
                "version": 1,
                "bars": {
                    "005930": [99, 101, 98, 100, 1000000],
                    "000660": [199, 201, 198, 200, 1000000],
                },
            }
        ),
        encoding="utf-8",
    )


def test_by_ticker_sweeps_membership_once_and_serves_all_dates(tmp_path: Path) -> None:
    cache_dir = tmp_path / "market"
    _membership(cache_dir)
    client = _FakeClient()
    backend = KisKrxFallbackBackend(
        client,
        cache_dir=cache_dir,
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )

    rows16 = backend.by_ticker("20260716", "KR")
    rows17 = backend.by_ticker("20260717", "KR")

    assert set(rows16) == {"005930", "000660"}
    assert rows17["005930"].close == 103
    assert rows17["005930"].market_cap_krw == 250_000_000_000
    stock_calls = [call for call in client.calls if call[0] == "FHKST03010100"]
    assert len(stock_calls) == 2


def test_calendar_comes_from_kis_index_and_updates_existing_cache(tmp_path: Path) -> None:
    cache_dir = tmp_path / "market"
    _membership(cache_dir)
    index_path = tmp_path / "kospi.json"
    index_path.write_text(
        json.dumps({"version": 1, "idx_name": "코스피", "bars": {"20260715": [1, 2, 1, 2]}}),
        encoding="utf-8",
    )
    backend = KisKrxFallbackBackend(
        _FakeClient(),
        cache_dir=cache_dir,
        index_cache_path=index_path,
        today_yyyymmdd="20260720",
    )

    assert backend.calendar("20260715", "20260720") == ["20260715", "20260716", "20260717"]
    payload = json.loads(index_path.read_text(encoding="utf-8"))
    assert payload["bars"]["20260716"] == [2998.0, 3003.0, 2996.0, 3000.0]
    assert payload["bars"]["20260717"] == [2998.0, 3003.0, 2996.0, 3000.0]


def test_history_pages_backwards_without_refetching_first_page(tmp_path: Path) -> None:
    cache_dir = tmp_path / "market"
    _membership(cache_dir)

    class _PagedClient(_FakeClient):
        def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
            self.calls.append((tr_id, dict(params)))
            if tr_id == "FHKUP03500100":
                return {"output2": [_index_row("20260717")]}
            end = params["FID_INPUT_DATE_2"]
            if end >= "20260716":
                rows = [_stock_row("20260717", 103), _stock_row("20260716", 100)]
            elif end == "20260715":
                rows = [_stock_row("20260715", 98), _stock_row("20260714", 97)]
            else:
                rows = []
            return {"output1": {"hts_avls": "2500"}, "output2": rows}

    client = _PagedClient()
    backend = KisKrxFallbackBackend(
        client,
        cache_dir=cache_dir,
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )
    backend.by_ticker("20260716", "KR")

    bars = backend.history("20260714", "20260720", "005930")

    assert [bar.date for bar in bars] == ["20260714", "20260715", "20260716", "20260717"]
    symbol_calls = [params for tr, params in client.calls if tr == "FHKST03010100" and params["FID_INPUT_ISCD"] == "005930"]
    assert [call["FID_INPUT_DATE_2"] for call in symbol_calls] == ["20260720", "20260715"]


def test_sweep_write_through_is_market_cache_compatible(tmp_path: Path) -> None:
    cache_dir = tmp_path / "market"
    _membership(cache_dir)
    backend = KisKrxFallbackBackend(
        _FakeClient(),
        cache_dir=cache_dir,
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )
    backend.by_ticker("20260717", "KR")

    payload = json.loads((cache_dir / "KR_20260717.json").read_text(encoding="utf-8"))
    assert payload == {
        "version": 1,
        "bars": {
            "000660": [101.0, 106.0, 99.0, 103.0, 1000000.0],
            "005930": [101.0, 106.0, 99.0, 103.0, 1000000.0],
        },
    }
    cache = MarketOhlcvCache(cache_dir, ("KR",))
    assert cache.warm(["20260717"]) == 0
    assert cache.history_fetch("20260717", "20260717", "005930")[0].close == 103


def test_one_symbol_failure_does_not_restart_or_kill_the_whole_sweep(tmp_path: Path) -> None:
    cache_dir = tmp_path / "market"
    _membership(cache_dir)

    class _OneBrokenClient(_FakeClient):
        def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
            if tr_id == "FHKST03010100" and params["FID_INPUT_ISCD"] == "000660":
                self.calls.append((tr_id, dict(params)))
                raise RuntimeError("one symbol unavailable")
            return super().query(tr_id=tr_id, path=path, params=params)

    client = _OneBrokenClient()
    backend = KisKrxFallbackBackend(
        client,
        cache_dir=cache_dir,
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )

    assert set(backend.by_ticker("20260717", "KR")) == {"005930"}
    assert len([call for call in client.calls if call[0] == "FHKST03010100"]) == 2
    assert not (cache_dir / "KR_20260717.json").exists()


def test_systemic_failure_stops_sweep_and_writes_no_partial_cache(tmp_path: Path) -> None:
    cache_dir = tmp_path / "market"
    _membership(cache_dir)

    class _BrokenClient(_FakeClient):
        def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
            self.calls.append((tr_id, dict(params)))
            raise RuntimeError("KIS unavailable")

    client = _BrokenClient()
    backend = KisKrxFallbackBackend(
        client,
        cache_dir=cache_dir,
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
        max_consecutive_failures=2,
    )

    import pytest

    with pytest.raises(RuntimeError, match="systemic failure"):
        backend.by_ticker("20260717", "KR")
    assert len(client.calls) == 2
    assert not (cache_dir / "KR_20260717.json").exists()


def test_missing_market_cap_marks_sweep_incomplete_and_prevents_write(tmp_path: Path) -> None:
    cache_dir = tmp_path / "market"
    _membership(cache_dir)

    class _MissingCapClient(_FakeClient):
        def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
            payload = super().query(tr_id=tr_id, path=path, params=params)
            if tr_id == "FHKST03010100" and params["FID_INPUT_ISCD"] == "000660":
                payload["output1"] = {}
            return payload

    backend = KisKrxFallbackBackend(
        _MissingCapClient(),
        cache_dir=cache_dir,
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )

    assert set(backend.by_ticker("20260717", "KR")) == {"005930"}
    assert not (cache_dir / "KR_20260717.json").exists()


def test_repeated_empty_payloads_trip_systemic_breaker(tmp_path: Path) -> None:
    cache_dir = tmp_path / "market"
    _membership(cache_dir)

    class _EmptyClient(_FakeClient):
        def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
            self.calls.append((tr_id, dict(params)))
            return {"output1": {"hts_avls": "2500"}, "output2": []}

    client = _EmptyClient()
    backend = KisKrxFallbackBackend(
        client,
        cache_dir=cache_dir,
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
        max_consecutive_failures=2,
    )

    import pytest

    with pytest.raises(RuntimeError, match="systemic failure"):
        backend.by_ticker("20260717", "KR")
    assert len(client.calls) == 2
    assert not (cache_dir / "KR_20260717.json").exists()
