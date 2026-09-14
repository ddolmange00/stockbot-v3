"""TickerNameResolver — KIS 종목 마스터 직독 이름 해소 (RD-8.9 · 네트워크 0 · 스레드 0).

구 구현은 pykrx ``get_market_ticker_name`` 을 백그라운드 스레드로 호출해 **첫 요청엔 코드가
그대로 나오고** 다음 갱신에서야 이름이 붙었다. 이제 소스가 로컬 마스터 캐시(UniverseReader 와
동일 파일)라 첫 호출에 즉시 해소된다. 이 파일은 그 계약과 디스크 캐시 계약을 고정한다.
"""
from __future__ import annotations

import json

from stockbot.shared.paths import kis_sector_master_cache_path
from stockbot.surface.dashboard.ticker_names import TickerNameResolver
from stockbot.surface.dashboard.universe_reader import UniverseReader


class _Master:
    def __init__(self, names: dict[str, str]) -> None:
        self._names = names
        self.calls = 0

    def names(self) -> dict[str, str]:
        self.calls += 1
        return dict(self._names)


class _BrokenMaster:
    def names(self) -> dict[str, str]:
        raise OSError("master unreadable")


def _write_master(state_dir, markets: dict[str, dict[str, list[str]]]) -> None:
    path = kis_sector_master_cache_path(state_dir)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps({
            "version": 1,
            "fetched_at_utc": "2026-08-02T00:00:00+00:00",
            "asof": "20260802",
            "markets": markets,
        }, ensure_ascii=False),
        encoding="utf-8",
    )


def test_first_call_resolves_from_master_without_background_fetch(tmp_path):
    resolver = TickerNameResolver(
        tmp_path / "ticker_names.json", master=_Master({"005930": "삼성전자"})
    )

    assert resolver.name_map(["005930"]) == {"005930": "삼성전자"}


def test_unknown_code_falls_back_to_the_code_itself(tmp_path):
    resolver = TickerNameResolver(tmp_path / "ticker_names.json", master=_Master({}))

    assert resolver.name_map(["999999", "", "  "]) == {"999999": "999999"}


def test_resolved_names_persist_to_the_existing_cache_file(tmp_path):
    cache = tmp_path / "ticker_names.json"
    TickerNameResolver(cache, master=_Master({"005930": "삼성전자"})).name_map(["005930"])

    assert json.loads(cache.read_text(encoding="utf-8")) == {"005930": "삼성전자"}


def test_disk_cache_serves_codes_missing_from_the_master(tmp_path):
    """상폐 등으로 마스터에서 사라진 코드는 과거에 저장한 이름으로 계속 표시한다(계약 보존)."""
    cache = tmp_path / "ticker_names.json"
    cache.write_text(json.dumps({"111111": "옛종목"}, ensure_ascii=False), encoding="utf-8")

    resolver = TickerNameResolver(cache, master=_Master({"005930": "삼성전자"}))

    assert resolver.name_map(["111111", "005930"]) == {
        "111111": "옛종목", "005930": "삼성전자",
    }


def test_broken_or_absent_master_is_fail_soft(tmp_path):
    cache = tmp_path / "ticker_names.json"
    cache.write_text(json.dumps({"111111": "옛종목"}, ensure_ascii=False), encoding="utf-8")

    broken = TickerNameResolver(cache, master=_BrokenMaster())
    no_master = TickerNameResolver(cache)

    assert broken.name_map(["111111", "005930"]) == {"111111": "옛종목", "005930": "005930"}
    assert no_master.name_map(["005930"]) == {"005930": "005930"}


def test_master_is_reread_so_updates_are_picked_up(tmp_path):
    master = _Master({"005930": "삼성전자"})
    resolver = TickerNameResolver(tmp_path / "ticker_names.json", master=master)

    resolver.name_map(["005930"])
    resolver.name_map(["005930"])

    assert master.calls == 2


def test_resolver_and_universe_reader_share_one_master_source(tmp_path):
    """소스 통일 증명 — 실제 kis_sector_master.json 포맷으로 두 판독기가 같은 이름을 준다."""
    _write_master(tmp_path, {
        "KOSPI": {"005930": ["삼성전자", "ST", "0027", "0009", "0000"]},
        "KOSDAQ": {"000250": ["삼천당제약", "ST", "1009", "1024", "0000"]},
    })
    universe = UniverseReader(tmp_path)
    resolver = TickerNameResolver(tmp_path / "ticker_names.json", master=universe)

    assert resolver.name_map(["005930", "000250"]) == {
        "005930": "삼성전자", "000250": "삼천당제약",
    }
    assert universe.search("삼성")["results"][0]["name"] == "삼성전자"
