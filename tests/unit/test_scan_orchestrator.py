"""스캔 펀넬 오케스트레이터 end-to-end 테스트 (Phase 1-B).

BarProvider seam을 fake로 주입 → 네트워크 0, 휴장에도 전 펀넬 통합 검증.
데이터소스 배선(라이브 KIS)은 월요일 probe 후 별도(같은 seam 구현).
"""
from __future__ import annotations

from pathlib import Path

from common.utils.atomic_json import read_json
from v3_discord.scanner.models import BarData
from v3_discord.scanner.scan_orchestrator import BarProvider, run_scan

TDATE = "2026-06-01"


def _bar(symbol: str, **over) -> BarData:
    """필터·품질·scout 전부 통과하는 기본 bar(rvol=8 → scout_score≥40 보장)."""
    d = {
        "symbol": symbol,
        "trading_date": TDATE,
        "open": 9900.0,
        "high": 10100.0,
        "low": 9800.0,
        "close": 10000.0,
        "volume": 1_000_000,           # turnover 100억 ≥ 50억
        "market_cap_krw": 200_000_000_000,  # 2000억 ≥ 1000억
        "avg_volume_20": 125_000.0,
        "atr_14": 200.0,
        "rvol": 8.0,
        "prior_high": 10050.0,
        "prior_low": 9700.0,
        "vwap": 9990.0,
    }
    d.update(over)
    return BarData(**d)


class FakeProvider:
    """BarProvider seam 구현(테스트용)."""

    name = "fake"

    def __init__(self, bars: dict[str, BarData]) -> None:
        self._bars = bars

    def get_universe_bars(self, market: str, trading_date: str) -> dict[str, BarData]:
        return self._bars


def _assert_is_provider(p: object) -> None:
    assert isinstance(p, BarProvider)  # runtime Protocol 확인


def test_happy_path_produces_candidate_file(tmp_path: Path):
    provider = FakeProvider({"005930": _bar("005930"), "000660": _bar("000660")})
    rep = run_scan(provider, "KR", "INTRADAY", TDATE, tmp_path, top_n=10)

    assert rep.path is not None and rep.path.exists()
    assert rep.data_quality == "OK"
    assert rep.universe_count == 2
    assert rep.filtered_count == 2
    assert rep.scout_count == 2
    assert rep.candidate_count == 2

    data = read_json(rep.path)
    assert data["market"] == "KR"
    assert data["scan_mode"] == "INTRADAY"
    assert data["data_quality"]["status"] == "OK"
    assert len(data["candidates"]) == 2
    assert data["provenance"]["run_id"] == rep.run_id


def test_filename_follows_convention(tmp_path: Path):
    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(provider, "KR", "CLOSE", TDATE, tmp_path)
    assert rep.path.name == f"KR_CLOSE_{TDATE}.json"


def test_empty_universe_writes_stamped_empty_file(tmp_path: Path):
    """빈 universe → 빈 candidate 파일(스캔은 돌았으나 통과 0, 정직)."""
    rep = run_scan(FakeProvider({}), "KR", "INTRADAY", TDATE, tmp_path)
    assert rep.path.exists()
    assert rep.candidate_count == 0
    assert rep.data_quality == "STALE"  # 빈 bars → check_quality STALE
    data = read_json(rep.path)
    assert data["candidates"] == []


def test_filter_drops_small_market_cap(tmp_path: Path):
    big = _bar("BIG")
    small = _bar("SMALL", market_cap_krw=1_000_000_000)  # 10억 < 1000억
    rep = run_scan(FakeProvider({"BIG": big, "SMALL": small}), "KR", "INTRADAY", TDATE, tmp_path)
    assert rep.universe_count == 2
    assert rep.filtered_count == 1  # SMALL 제외
    assert rep.candidate_count == 1
    data = read_json(rep.path)
    assert {c["symbol"] for c in data["candidates"]} == {"BIG"}


def test_corrupt_symbol_excluded_from_scout_but_quality_stamped(tmp_path: Path):
    """corrupt 심볼은 scout서 제외하되, 파일 품질 status는 CORRUPT로 정직 스탬프."""
    good = _bar("GOOD")
    bad = _bar("BAD", high=100.0, low=9999.0)  # high < low → corrupt
    rep = run_scan(FakeProvider({"GOOD": good, "BAD": bad}), "KR", "INTRADAY", TDATE, tmp_path)
    assert rep.data_quality == "CORRUPT"
    assert rep.clean_count == 1     # BAD 제외
    assert rep.candidate_count == 1
    data = read_json(rep.path)
    assert {c["symbol"] for c in data["candidates"]} == {"GOOD"}
    assert "BAD" in data["data_quality"]["stale_symbols"]


def test_low_rvol_not_scouted(tmp_path: Path):
    """rvol<1.5는 필터는 통과해도 scout 미통과 → 후보 0."""
    weak = _bar("WEAK", rvol=1.0)
    rep = run_scan(FakeProvider({"WEAK": weak}), "KR", "INTRADAY", TDATE, tmp_path)
    assert rep.filtered_count == 1
    assert rep.scout_count == 0
    assert rep.candidate_count == 0


def test_top_n_truncates_written_candidates(tmp_path: Path):
    bars = {f"S{i:03d}": _bar(f"S{i:03d}", rvol=8.0 + i * 0.1) for i in range(15)}
    rep = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path, top_n=5)
    assert rep.scout_count == 15
    assert rep.candidate_count == 5
    data = read_json(rep.path)
    assert len(data["candidates"]) == 5
    # rank 1..5 연속
    assert [c["rank"] for c in data["candidates"]] == [1, 2, 3, 4, 5]


def test_run_id_threaded_when_provided(tmp_path: Path):
    rep = run_scan(FakeProvider({"X": _bar("X")}), "KR", "INTRADAY", TDATE, tmp_path,
                   run_id="paper:scan-test-001")
    assert rep.run_id == "paper:scan-test-001"
    data = read_json(rep.path)
    assert data["provenance"]["run_id"] == "paper:scan-test-001"


def test_provider_satisfies_protocol(tmp_path: Path):
    _assert_is_provider(FakeProvider({}))
