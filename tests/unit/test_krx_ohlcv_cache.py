"""MarketOhlcvCache — per-date 전시장 OHLCV 캐시(RS/factor history 백엔드) 무네트워크 TDD.

by_ticker_fetch 주입으로 pykrx 우회 — 증분 refresh·비거래일 skip-cache·submarket 병합·
캐시-백드 history_fetch·max_fetch 상한·부분실패 미캐시를 검증.
"""
from __future__ import annotations

import pytest
from trade.observe.providers.krx_ohlcv import OhlcvSnapshotRow
from trade.observe.providers.krx_ohlcv_cache import (
    MarketOhlcvCache,
    _row_to_ohlcv,
    calendar_dates,
)


def _row(ticker: str, close: float, *, o=None, h=None, low=None, v=1000.0) -> OhlcvSnapshotRow:
    return OhlcvSnapshotRow(
        ticker=ticker,
        open=o if o is not None else close,
        high=h if h is not None else close,
        low=low if low is not None else close,
        close=close,
        volume=v,
        market_cap_krw=close * 1e6,
    )


class _FakeFetch:
    """(date, submarket) -> {ticker: OhlcvSnapshotRow}. 호출 기록 + 스크립트된 응답/예외."""

    def __init__(self, data: dict[tuple[str, str], dict[str, OhlcvSnapshotRow]], *, boom=frozenset()):
        self._data = data
        self._boom = set(boom)  # {(date, submarket)} raise
        self.calls: list[tuple[str, str]] = []

    def __call__(self, date: str, submarket: str) -> dict[str, OhlcvSnapshotRow]:
        self.calls.append((date, submarket))
        if (date, submarket) in self._boom:
            raise RuntimeError(f"krx boom {date}/{submarket}")
        return self._data.get((date, submarket), {})


def test_warm_fetches_stores_and_history_assembles(tmp_path):
    data = {
        ("20260101", "KOSPI"): {"005930": _row("005930", 100.0)},
        ("20260102", "KOSPI"): {"005930": _row("005930", 110.0)},
        ("20260103", "KOSPI"): {"005930": _row("005930", 120.0)},
    }
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)
    dates = ["20260101", "20260102", "20260103"]
    assert cache.warm(dates) == 3
    bars = cache.history_fetch("20260101", "20260103", "005930")
    assert [b.close for b in bars] == [100.0, 110.0, 120.0]
    assert [b.date for b in bars] == dates  # oldest-first


def test_cache_hit_no_refetch_on_second_warm(tmp_path):
    data = {("20260101", "KOSPI"): {"005930": _row("005930", 100.0)}}
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)
    cache.warm(["20260101"])
    n_after_first = len(fetch.calls)
    # fresh instance (= restart) reading the same dir must hit disk, not the network
    cache2 = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)
    assert cache2.warm(["20260101"]) == 0
    assert len(fetch.calls) == n_after_first  # no new fetch
    assert cache2.history_fetch("20260101", "20260101", "005930")[0].close == 100.0


@pytest.mark.parametrize(
    "payload",
    (
        "{not-json",
        '{"version": 999, "bars": {}}',
        '{"version": 1, "bars": {"005930": [100, 99, 98, 100, 1]}}',
    ),
)
def test_corrupt_cache_is_refetched_instead_of_trusted(tmp_path, payload):
    path = tmp_path / "KR_20260101.json"
    path.write_text(payload, encoding="utf-8")
    fetch = _FakeFetch({("20260101", "KOSPI"): {"005930": _row("005930", 100.0)}})
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)

    assert cache._load_file("20260101") is None
    assert cache.warm(["20260101"]) == 1
    assert fetch.calls == [("20260101", "KOSPI")]
    assert cache.history_fetch("20260101", "20260101", "005930")[0].close == 100.0


def test_max_fetch_limits_to_newest_missing(tmp_path):
    data = {
        ("20260101", "KOSPI"): {"A": _row("A", 1.0)},
        ("20260102", "KOSPI"): {"A": _row("A", 2.0)},
        ("20260103", "KOSPI"): {"A": _row("A", 3.0)},
    }
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)
    # only the newest missing date is fetched this call
    assert cache.warm(["20260101", "20260102", "20260103"], max_fetch=1) == 1
    assert fetch.calls == [("20260103", "KOSPI")]


def test_nontrading_day_cached_empty_not_refetched(tmp_path):
    data = {("20260101", "KOSPI"): {}}  # empty = 비거래일
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)
    cache.warm(["20260101"])
    assert cache._date_file("20260101").exists()  # cached as empty
    cache2 = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)
    n = len(fetch.calls)
    cache2.warm(["20260101"])
    assert len(fetch.calls) == n  # empty day not re-fetched
    assert cache2.history_fetch("20260101", "20260101", "A") == ()


def test_submarket_failure_leaves_date_uncached_retryable(tmp_path):
    data = {("20260101", "KOSDAQ"): {"B": _row("B", 5.0)}}
    fetch = _FakeFetch(data, boom={("20260101", "KOSPI")})
    cache = MarketOhlcvCache(tmp_path, ["KOSPI", "KOSDAQ"], by_ticker_fetch=fetch)
    assert cache.warm(["20260101"]) == 0  # KOSPI raised -> date not cached (no partial)
    assert not cache._date_file("20260101").exists()
    assert cache.history_fetch("20260101", "20260101", "B") == ()  # nothing served


def test_submarkets_merged(tmp_path):
    data = {
        ("20260101", "KOSPI"): {"005930": _row("005930", 100.0)},
        ("20260101", "KOSDAQ"): {"035720": _row("035720", 50.0)},
    }
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI", "KOSDAQ"], by_ticker_fetch=fetch)
    cache.warm(["20260101"])
    assert cache.history_fetch("20260101", "20260101", "005930")[0].close == 100.0
    assert cache.history_fetch("20260101", "20260101", "035720")[0].close == 50.0


def test_history_fetch_window_filter_and_missing_ticker(tmp_path):
    data = {
        ("20260101", "KOSPI"): {"A": _row("A", 100.0)},
        ("20260102", "KOSPI"): {"A": _row("A", 101.0)},
        ("20260103", "KOSPI"): {"A": _row("A", 102.0)},
    }
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)
    cache.warm(["20260101", "20260102", "20260103"])
    # window closes at 20260102 -> 20260103 excluded (look-ahead gate honored by caller's end)
    assert [b.date for b in cache.history_fetch("20260101", "20260102", "A")] == ["20260101", "20260102"]
    assert cache.history_fetch("20260101", "20260103", "ZZZ") == ()  # unknown ticker


def test_corporate_action_gap_omits_series(tmp_path):
    # F-A: 미수정 series 에 >30%(KR 일일제한) 갭 = split/유상 아티팩트 → honest omit(랭킹 오염 방지).
    data = {
        ("20260101", "KOSPI"): {"SPLIT": _row("SPLIT", 100.0)},
        ("20260102", "KOSPI"): {"SPLIT": _row("SPLIT", 50.0)},   # 2:1 분할 = -50% (제한폭 초과)
        ("20260103", "KOSPI"): {"SPLIT": _row("SPLIT", 52.0)},
    }
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)
    cache.warm(["20260101", "20260102", "20260103"])
    assert cache.history_fetch("20260101", "20260103", "SPLIT") == ()  # omitted, not mis-ranked


def test_normal_limit_moves_not_omitted(tmp_path):
    # 연속 상한가(각 +30% 이내)는 정상 → omit 하면 안 됨(false-omit 방지).
    data = {
        ("20260101", "KOSPI"): {"A": _row("A", 100.0)},
        ("20260102", "KOSPI"): {"A": _row("A", 129.0)},  # +29% (제한폭 이내)
        ("20260103", "KOSPI"): {"A": _row("A", 166.0)},  # +28.7%
    }
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)
    cache.warm(["20260101", "20260102", "20260103"])
    assert len(cache.history_fetch("20260101", "20260103", "A")) == 3  # kept


def test_partial_universe_not_cached_retryable(tmp_path):
    # F-C: 한 submarket 만 빈 응답(raise 아님) = 부분 유니버스 → 캐시 금지(다음 warm 재시도).
    data = {
        ("20260101", "KOSPI"): {},  # 빈 응답(non-raise)
        ("20260101", "KOSDAQ"): {"035720": _row("035720", 50.0)},
    }
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI", "KOSDAQ"], by_ticker_fetch=fetch)
    assert cache.warm(["20260101"]) == 0
    assert not cache._date_file("20260101").exists()  # partial not frozen


def test_all_submarkets_empty_cached_as_nontrading(tmp_path):
    # 전 submarket 빔 = 확인된 비거래일 → 빈 캐시(재fetch 방지). 부분유니버스와 구분.
    data = {("20260101", "KOSPI"): {}, ("20260101", "KOSDAQ"): {}}
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI", "KOSDAQ"], by_ticker_fetch=fetch)
    cache.warm(["20260101"])
    assert cache._date_file("20260101").exists()  # non-trading day cached empty
    n = len(fetch.calls)
    MarketOhlcvCache(tmp_path, ["KOSPI", "KOSDAQ"], by_ticker_fetch=fetch).warm(["20260101"])
    assert len(fetch.calls) == n  # not re-fetched


def test_row_to_ohlcv_rejects_bad_values():
    assert _row_to_ohlcv(_row("A", 100.0)) == [100.0, 100.0, 100.0, 100.0, 1000.0]
    assert _row_to_ohlcv(_row("A", float("nan"))) is None
    assert _row_to_ohlcv(_row("A", 0.0)) is None  # non-positive close
    assert _row_to_ohlcv(_row("A", 100.0, v=-1.0)) is None  # negative volume
    assert _row_to_ohlcv(_row("A", 100.0, h=99.0)) is None  # close above high


def test_calendar_dates_oldest_first_inclusive():
    ds = calendar_dates("20260103", 2)
    assert ds == ["20260101", "20260102", "20260103"]


def test_empty_submarkets_rejected(tmp_path):
    with pytest.raises(ValueError):
        MarketOhlcvCache(tmp_path, [])


# ── SC-2 오프라인 판독(load_cached_trading_days) ────────────────────────────────
# 장외 배치(core 스크린·forward 측정)가 KRX 로그인 없이 같은 캐시를 소비하는 진입점.


def test_load_cached_trading_days_reads_disk_without_any_fetch(tmp_path):
    data = {
        ("20260101", "KOSPI"): {"A": _row("A", 10.0)},
        ("20260102", "KOSPI"): {"A": _row("A", 11.0)},
    }
    fetch = _FakeFetch(data)
    MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch).warm(["20260101", "20260102"])

    offline_fetch = _FakeFetch({})
    offline = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=offline_fetch)
    calendar = offline.load_cached_trading_days()

    assert calendar == ["20260101", "20260102"]      # 오름차순
    assert offline_fetch.calls == []                  # fetch 0 — 네트워크 무접촉
    assert [b.close for b in offline.history_fetch("20260101", "20260102", "A")] == [10.0, 11.0]


def test_load_cached_trading_days_skips_non_trading_days_and_honours_limit(tmp_path):
    data = {
        ("20260101", "KOSPI"): {"A": _row("A", 10.0)},
        ("20260102", "KOSPI"): {},                     # 확인된 비거래일(빈 캐시)
        ("20260103", "KOSPI"): {"A": _row("A", 12.0)},
        ("20260104", "KOSPI"): {"A": _row("A", 13.0)},
    }
    fetch = _FakeFetch(data)
    dates = ["20260101", "20260102", "20260103", "20260104"]
    MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch).warm(dates)

    offline = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch({}))
    assert offline.load_cached_trading_days() == ["20260101", "20260103", "20260104"]

    limited = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch({}))
    assert limited.load_cached_trading_days(limit=2) == ["20260103", "20260104"]  # 최신 우선


def test_load_cached_trading_days_respects_end_date(tmp_path):
    data = {
        ("20260101", "KOSPI"): {"A": _row("A", 10.0)},
        ("20260103", "KOSPI"): {"A": _row("A", 12.0)},
    }
    fetch = _FakeFetch(data)
    MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch).warm(["20260101", "20260103"])

    offline = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch({}))
    assert offline.load_cached_trading_days(end_date="20260102") == ["20260101"]


def test_load_cached_trading_days_on_empty_dir_is_empty_not_error(tmp_path):
    cache = MarketOhlcvCache(tmp_path / "absent", ["KOSPI"], by_ticker_fetch=_FakeFetch({}))
    assert cache.load_cached_trading_days() == []


# ── CA 가드 대칭(2026-08-04 수리) — 합법 하한가는 corporate action 이 아니다 ──────
# 구 하한 임계 1/1.31(-23.7%)은 **합법 -30% 하한가**를 분할로 오판해 그 종목의 12개월 이력을
# 통째로 지웠다. 지워지는 대상이 "크게 떨어진 종목"뿐이라 표본에 패자 소멸 편향이 생겼다.


def test_legal_limit_down_is_not_treated_as_a_corporate_action(tmp_path):
    data = {
        ("20260101", "KOSPI"): {"A": _row("A", 100.0)},
        ("20260102", "KOSPI"): {"A": _row("A", 70.0)},   # -30% 하한가(합법)
        ("20260103", "KOSPI"): {"A": _row("A", 72.0)},
    }
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)
    cache.warm(["20260101", "20260102", "20260103"])
    bars = cache.history_fetch("20260101", "20260103", "A")
    assert len(bars) == 3, "합법 하한가 종목이 지워지면 패자만 사라지는 표본 편향이 생긴다"


def test_drop_beyond_the_limit_is_still_flagged_as_a_corporate_action(tmp_path):
    data = {
        ("20260101", "KOSPI"): {"A": _row("A", 100.0)},
        ("20260102", "KOSPI"): {"A": _row("A", 50.0)},   # -50% = 제한폭 밖 → 액면분할 등
        ("20260103", "KOSPI"): {"A": _row("A", 51.0)},
    }
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)
    cache.warm(["20260101", "20260102", "20260103"])
    assert cache.history_fetch("20260101", "20260103", "A") == ()


def test_up_and_down_thresholds_are_symmetric(tmp_path):
    """상·하한이 같은 제한폭(±31%)을 표현한다 — 한쪽만 조이면 그 방향 종목만 표본에서 빠진다."""
    from trade.observe.providers.krx_ohlcv_cache import (
        _KR_DAILY_LIMIT_DOWN_RATIO,
        _KR_DAILY_LIMIT_UP_RATIO,
    )

    assert pytest.approx(1.31) == _KR_DAILY_LIMIT_UP_RATIO
    assert pytest.approx(0.69) == _KR_DAILY_LIMIT_DOWN_RATIO
    assert pytest.approx(1.0 - _KR_DAILY_LIMIT_DOWN_RATIO) == _KR_DAILY_LIMIT_UP_RATIO - 1.0


# --------------------------------------------------------------------------- #
# 기본 소스 체인 통합 (DK-18 S8-b) — 로그인 없이 Open API·아카이브만
# --------------------------------------------------------------------------- #

def test_source_stale_day_is_not_frozen_as_an_empty_trading_day(tmp_path, monkeypatch):
    """발행 전 하루는 캐시되지 않아야 한다 — 빈 파일로 굳으면 그날이 영구히 사라진다."""
    from trade.observe.providers import krx_ohlcv

    monkeypatch.setattr(krx_ohlcv, "_config", krx_ohlcv.DailySourceConfig(
        openapi_key="SECRET", get_json=lambda url, params, headers: {"OutBlock_1": []}
    ))
    monkeypatch.setattr(krx_ohlcv, "_archive", None)
    monkeypatch.setattr(
        krx_ohlcv, "_archive_source",
        lambda: (_ for _ in ()).throw(RuntimeError("archive absent in this test")),
    )
    cache = MarketOhlcvCache(tmp_path, ("KOSPI", "KOSDAQ"))

    fetched = cache.warm(["20260902"])  # 수요일 = 개장일

    assert fetched == 0
    assert not (tmp_path / "KR_20260902.json").exists()


def test_confirmed_non_trading_day_is_cached_empty_without_network(tmp_path, monkeypatch):
    """주말은 캘린더가 확정하는 사실이라 소스를 부르지 않고 빈 캐시로 굳힌다(재fetch 방지)."""
    from trade.observe.providers import krx_ohlcv

    def explode(*args, **kwargs):
        raise AssertionError("network touched on a confirmed non-trading day")

    monkeypatch.setattr(krx_ohlcv, "_config", krx_ohlcv.DailySourceConfig(
        openapi_key="SECRET", get_json=explode
    ))
    monkeypatch.setattr(krx_ohlcv, "_archive_source", explode)
    cache = MarketOhlcvCache(tmp_path, ("KOSPI", "KOSDAQ"))

    fetched = cache.warm(["20260905"])  # 토요일

    assert fetched == 1
    assert (tmp_path / "KR_20260905.json").exists()
    assert cache.history_fetch("20260101", "20261231", "005930") == ()
