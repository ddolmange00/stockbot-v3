from __future__ import annotations

import json
from pathlib import Path
from types import SimpleNamespace

from stockbot.markets.kr.sources.kis_krx_fallback import KisDailyBarBackend
from stockbot.markets.kr.sources.krx_ohlcv_cache import MarketOhlcvCache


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


def _membership(
    cache_dir: Path, *, codes: tuple[str, ...] = ("005930", "000660"), asof: str = "20260720"
) -> Path:
    """멤버십 SSOT = KIS 밸류 마스터(DK-18 S8-a). 구 fixture 는 일봉 캐시 최신 파일을 멤버십으로
    썼는데 그 자기참조가 8/28 동결 사고의 근본원인이었다 — 그래서 fixture 도 소스를 바꾼다."""
    cache_dir.mkdir(parents=True, exist_ok=True)
    path = cache_dir.parent / "kis_value_master.json"
    path.write_text(
        json.dumps({
            "version": 1,
            "fetched_at_utc": "2026-07-20T00:00:00+00:00",
            "asof": asof,
            "rows": {
                code: ["종목" + code, "KOSPI", 2500, "20260630", 6,
                       None, None, None, None, None, None, []]
                for code in codes
            },
        }, ensure_ascii=False),
        encoding="utf-8",
    )
    return path


def test_by_ticker_sweeps_membership_once_and_serves_all_dates(tmp_path: Path) -> None:
    cache_dir = tmp_path / "market"
    _membership(cache_dir)
    client = _FakeClient()
    backend = KisDailyBarBackend(
        client,
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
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
    backend = KisDailyBarBackend(
        _FakeClient(),
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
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
    backend = KisDailyBarBackend(
        client,
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )
    backend.by_ticker("20260716", "KR")

    bars = backend.history("20260714", "20260720", "005930")

    assert [bar.date for bar in bars] == ["20260714", "20260715", "20260716", "20260717"]
    symbol_calls = [
        params for tr, params in client.calls
        if tr == "FHKST03010100" and params["FID_INPUT_ISCD"] == "005930"
    ]
    # 스윕 1콜(원주가) + history 페이징 2콜(수정주가). history 는 스윕이 받아 둔 **원주가** 봉을
    # 재사용하지 않는다 — 두 축을 섞으면 그것이 S1 결함이다.
    assert [(c["FID_INPUT_DATE_2"], c["FID_ORG_ADJ_PRC"]) for c in symbol_calls] == [
        ("20260720", "1"), ("20260720", "0"), ("20260715", "0"),
    ]


def test_sweep_uses_raw_prices_and_history_uses_adjusted(tmp_path: Path) -> None:
    """조정기준 분리 락(DK-18 S8-e·quant S1) — 캐시 계약=원주가, history 계약=수정주가.

    FHKST03010100 의 FID_ORG_ADJ_PRC 는 "0:수정주가 1:원주가"(SSOT = kis_daily_records:129).
    구 구현은 스윕까지 "0"(수정주가)으로 받아 **미수정 계약** per-date 캐시에 계보 없이 썼다.
    """
    cache_dir = tmp_path / "market"
    _membership(cache_dir)
    client = _FakeClient()
    backend = KisDailyBarBackend(
        client,
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )

    backend.by_ticker("20260717", "KR")
    sweep_flags = {c[1]["FID_ORG_ADJ_PRC"] for c in client.calls if c[0] == "FHKST03010100"}
    assert sweep_flags == {"1"}  # 전 스윕 호출이 원주가

    before = len(client.calls)
    backend.history("20260716", "20260720", "005930")
    history_flags = {
        c[1]["FID_ORG_ADJ_PRC"] for c in client.calls[before:] if c[0] == "FHKST03010100"
    }
    assert history_flags == {"0"}  # history 는 수정주가

    written = json.loads((cache_dir / "KR_20260717.json").read_text(encoding="utf-8"))
    assert written["price_basis"] == "raw"
    assert written["source"] == "KIS_SWEEP"


def test_history_does_not_sweep_or_write_through(tmp_path: Path) -> None:
    """history 는 스윕을 유발하지도, per-date 캐시를 쓰지도 않는다(S2 — 호출당 2.2s 의 근본).

    구 구현은 호출마다 ``_ensure_sweep`` + date-map 재구축 + 전 날짜 write-through 를 했다
    (실측 2.23s/호출 · 종목 300 = 669s · 파일락 수만 회).
    """
    cache_dir = tmp_path / "market"
    _membership(cache_dir, codes=("005930", "000660"))
    client = _FakeClient()
    backend = KisDailyBarBackend(
        client,
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )

    bars = backend.history("20260716", "20260720", "005930")

    assert [bar.date for bar in bars] == ["20260716", "20260717"]
    queried = {c[1]["FID_INPUT_ISCD"] for c in client.calls if c[0] == "FHKST03010100"}
    assert queried == {"005930"}                       # 멤버십 전종목 스윕 없음
    assert list(cache_dir.glob("KR_*.json")) == []     # per-date write-through 없음


def test_sweep_write_through_is_market_cache_compatible(tmp_path: Path) -> None:
    cache_dir = tmp_path / "market"
    _membership(cache_dir)
    backend = KisDailyBarBackend(
        _FakeClient(),
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )
    backend.by_ticker("20260717", "KR")

    payload = json.loads((cache_dir / "KR_20260717.json").read_text(encoding="utf-8"))
    assert payload == {
        "version": 2,
        "source": "KIS_SWEEP",
        "price_basis": "raw",
        "symbol_count": 2,
        "coverage": 1.0,
        "membership_as_of": "20260720",
        "failed_symbol_count": 0,
        "failed_symbols": [],
        "non_trading_reason": None,
        # 스윕은 공식 체결대금을 주지 않는다(hts_avls = 시총뿐) → 소비자가 재계산하고 그 사실이
        # 파일에 남는다.
        "turnover_source": "unavailable",
        "supplemented_symbols": 0,
        # 계보 승격이 거부된 적이 없으면 None(W3-T1 — 거부 사유는 로그가 아니라 파일에 남는다).
        "basis_upgrade_refusal": None,
        "official": {"000660": [None, 250000000000.0], "005930": [None, 250000000000.0]},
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
    backend = KisDailyBarBackend(
        client,
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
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
    backend = KisDailyBarBackend(
        client,
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
        systemic_min_attempts=2,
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

    backend = KisDailyBarBackend(
        _MissingCapClient(),
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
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
    backend = KisDailyBarBackend(
        client,
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
        systemic_min_attempts=2,
    )

    import pytest

    with pytest.raises(RuntimeError, match="systemic failure"):
        backend.by_ticker("20260717", "KR")
    assert len(client.calls) == 2
    assert not (cache_dir / "KR_20260717.json").exists()


# --------------------------------------------------------------------------- #
# DK-18 S8-a: 멤버십 SSOT 교체 + 부분 허용 write-through
#
# 실사고: write-through 가 ``failed == 0`` 일 때만 쓰도록 되어 있어 2,716종목 스윕의 매일 나오는
# 실패 2건이 캐시 갱신을 **영구 차단**했고, 멤버십을 그 캐시에서 읽던 구조 때문에 유니버스가
# 20260828 에 동결됐다(신규상장 누락·폐지 잔존이 coverage 1.0·OK 로 위장).
# --------------------------------------------------------------------------- #

def test_membership_comes_from_value_master_not_from_the_bar_cache(tmp_path: Path) -> None:
    """멤버십은 밸류 마스터에서만 온다 — 낡은 일봉 캐시 파일이 있어도 그 티커를 쓰지 않는다."""
    cache_dir = tmp_path / "market"
    _membership(cache_dir, codes=("005930", "000660"), asof="20260720")
    # 구 소스(일봉 캐시 최신 파일)에 마스터에 없는 티커를 심어 둔다 — 채택되면 안 된다.
    cache_dir.mkdir(parents=True, exist_ok=True)
    (cache_dir / "KR_20260716.json").write_text(
        json.dumps({"version": 1, "bars": {"999999": [1, 2, 1, 2, 10]}}), encoding="utf-8"
    )

    backend = KisDailyBarBackend(
        _FakeClient(),
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )

    assert backend.membership_as_of == "20260720"
    assert backend.membership_size == 2
    assert set(backend.by_ticker("20260717", "KR")) == {"005930", "000660"}


def test_missing_value_master_fails_loud_instead_of_empty_universe(tmp_path: Path) -> None:
    import pytest

    cache_dir = tmp_path / "market"
    cache_dir.mkdir(parents=True)
    with pytest.raises(RuntimeError, match="value-master membership"):
        KisDailyBarBackend(
            _FakeClient(),
            cache_dir=cache_dir,
            membership_path=cache_dir.parent / "kis_value_master.json",
            index_cache_path=tmp_path / "kospi.json",
            today_yyyymmdd="20260720",
        )


def test_partial_sweep_still_writes_through_and_records_failures(tmp_path: Path) -> None:
    """실패 종목이 있어도 커버리지 하한 위면 성공분을 쓴다(구 all-or-nothing 이 동결의 원인)."""
    codes = tuple(f"{i:06d}" for i in range(1, 41))  # 40종목 → 실패 1건 = coverage 0.975
    cache_dir = tmp_path / "market"
    _membership(cache_dir, codes=codes)

    class _OneBrokenClient(_FakeClient):
        def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
            if tr_id == "FHKST03010100" and params["FID_INPUT_ISCD"] == "000007":
                raise RuntimeError("one symbol unavailable")
            return super().query(tr_id=tr_id, path=path, params=params)

    backend = KisDailyBarBackend(
        _OneBrokenClient(),
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )

    rows = backend.by_ticker("20260717", "KR")
    assert len(rows) == 39                       # 성공분만
    assert "000007" not in rows

    written = json.loads((cache_dir / "KR_20260717.json").read_text(encoding="utf-8"))
    assert len(written["bars"]) == 39            # 구 구현은 이 파일을 아예 안 썼다

    evidence = backend.sweep_evidence()
    assert evidence["membership_source"] == "kis_value_master"
    assert evidence["membership_as_of"] == "20260720"
    assert evidence["sweep_complete"] is False
    assert evidence["failed_tickers"] == 1
    assert evidence["failed_sample"] == ["000007"]
    assert 0.97 < float(evidence["sweep_coverage"]) < 0.98
    # 스윕 응답의 완료 세션 2개(20260716·20260717) — today(20260720)는 계속 제외된다.
    assert evidence["write_through_dates"] == 2
    assert (cache_dir / "KR_20260720.json").exists() is False


def test_sweep_below_coverage_floor_refuses_to_persist_degenerate_snapshot(tmp_path: Path) -> None:
    """커버리지 하한 미달(스윕 붕괴)은 쓰지 않는다 — 날짜 파일은 한 번 쓰이면 안 고쳐진다."""
    codes = tuple(f"{i:06d}" for i in range(1, 41))
    cache_dir = tmp_path / "market"
    _membership(cache_dir, codes=codes)

    class _HalfBrokenClient(_FakeClient):
        def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
            if tr_id == "FHKST03010100" and int(params["FID_INPUT_ISCD"]) % 2 == 0:
                return {"output1": {"hts_avls": "2500"}, "output2": []}
            return super().query(tr_id=tr_id, path=path, params=params)

    backend = KisDailyBarBackend(
        _HalfBrokenClient(),
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
        systemic_failure_ratio=1.0,  # 절반 실패로는 중단하지 않는다(커버리지 하한 판정만 본다)
    )

    backend.by_ticker("20260717", "KR")
    assert not (cache_dir / "KR_20260717.json").exists()
    assert backend.sweep_evidence()["write_through_dates"] == 0


# --------------------------------------------------------------------------- #
# DK-18 S8-e(quant-reviewer accepted): 스윕 증폭 억제 · 비율 기반 breaker · 선점 우선순위
# --------------------------------------------------------------------------- #

def test_adjacent_symbol_failures_do_not_trip_the_systemic_breaker(tmp_path: Path) -> None:
    """정렬 순서로 **인접한** 소수 종목 실패는 전면 장애가 아니다(구 연속-N 판정의 오판 클래스).

    멤버십은 코드 오름차순이라 신규상장 직후·정리매매 종목이 나란히 붙는다. 구 breaker(연속 5건)는
    그 다섯이 붙어 있다는 이유만으로 2,716종목 스윕 전체를 죽였고, 러너 재시도마다 같은 자리에서
    또 죽어 콜만 배로 들었다.
    """
    codes = tuple(f"{i:06d}" for i in range(1, 41))
    cache_dir = tmp_path / "market"
    _membership(cache_dir, codes=codes)
    broken = {"000010", "000011", "000012", "000013", "000014"}  # 연속 5건

    class _AdjacentBrokenClient(_FakeClient):
        def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
            if tr_id == "FHKST03010100" and params["FID_INPUT_ISCD"] in broken:
                self.calls.append((tr_id, dict(params)))
                raise RuntimeError("symbol unavailable")
            return super().query(tr_id=tr_id, path=path, params=params)

    backend = KisDailyBarBackend(
        _AdjacentBrokenClient(),
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )

    rows = backend.by_ticker("20260717", "KR")

    assert len(rows) == 35                       # 스윕은 끝까지 돈다
    assert backend.sweep_evidence()["failed_tickers"] == 5
    assert backend.sweep_evidence()["sweep_error"] is None


def test_failed_sweep_is_not_retried_in_the_same_process(tmp_path: Path) -> None:
    """스윕이 한 번 무너지면 같은 프로세스에서 다시 돌지 않는다(최대 9회 증폭 차단)."""
    import pytest

    cache_dir = tmp_path / "market"
    _membership(cache_dir, codes=tuple(f"{i:06d}" for i in range(1, 41)))

    class _BrokenClient(_FakeClient):
        def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
            self.calls.append((tr_id, dict(params)))
            raise RuntimeError("KIS unavailable")

    client = _BrokenClient()
    backend = KisDailyBarBackend(
        client,
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )

    with pytest.raises(RuntimeError, match="systemic failure"):
        backend.by_ticker("20260717", "KR")
    calls_after_first = len(client.calls)
    assert calls_after_first == 20  # systemic_min_attempts 기본값에서 중단

    for _ in range(3):  # _with_retry(3) x 러너 재시도 자리
        with pytest.raises(RuntimeError, match="retry suppressed"):
            backend.by_ticker("20260717", "KR")
    assert len(client.calls) == calls_after_first  # 추가 콜 0
    assert backend.sweep_evidence()["sweep_error"] is not None


def test_write_through_supplements_instead_of_overwriting_a_wider_source(tmp_path: Path) -> None:
    """이미 있는 날짜(Open API)를 스윕이 덮지 않고 **결손 심볼만 보충**한다.

    스윕 멤버십은 6자리 숫자 코드뿐이라 Open API 에만 있는 REIT·비숫자 코드가 스윕 산출에 없다.
    덮으면 그 종목들이 그 날짜에서 소멸한다(모집단 비대칭 — quant S2).
    """
    cache_dir = tmp_path / "market"
    _membership(cache_dir, codes=("005930", "000660"))
    cache_dir.mkdir(parents=True, exist_ok=True)
    (cache_dir / "KR_20260717.json").write_text(
        json.dumps({
            "version": 2,
            "source": "KRX_OPENAPI",
            "price_basis": "raw",
            "symbol_count": 2,
            "coverage": None,
            "membership_as_of": None,
            "failed_symbol_count": 0,
            "failed_symbols": [],
            "non_trading_reason": None,
            "turnover_source": "krx_official_acc_trdval",
            "supplemented_symbols": 0,
            "bars": {
                "005930": [1.0, 1.0, 1.0, 1.0, 5.0],
                "35320K": [2.0, 2.0, 2.0, 2.0, 7.0],   # 비숫자 코드 — 스윕 멤버십 밖
            },
            "official": {"005930": [123.0, 456.0], "35320K": [7.0, 8.0]},
        }),
        encoding="utf-8",
    )

    backend = KisDailyBarBackend(
        _FakeClient(),
        cache_dir=cache_dir,
        membership_path=cache_dir.parent / "kis_value_master.json",
        index_cache_path=tmp_path / "kospi.json",
        today_yyyymmdd="20260720",
    )
    backend.by_ticker("20260717", "KR")

    payload = json.loads((cache_dir / "KR_20260717.json").read_text(encoding="utf-8"))
    assert payload["bars"]["35320K"] == [2.0, 2.0, 2.0, 2.0, 7.0]     # 소멸하지 않음
    assert payload["bars"]["005930"] == [1.0, 1.0, 1.0, 1.0, 5.0]     # 상위 소스 행 보존
    assert payload["bars"]["000660"] == [101.0, 106.0, 99.0, 103.0, 1000000.0]  # 결손만 보충
    assert payload["source"] == "KRX_OPENAPI+KIS_SWEEP"
    assert payload["supplemented_symbols"] == 1
    assert payload["official"]["005930"] == [123.0, 456.0]            # 공식값 보존
