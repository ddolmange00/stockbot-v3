"""MarketOhlcvCache — per-date 전시장 OHLCV 캐시(RS/factor history 백엔드) 무네트워크 TDD.

by_ticker_fetch 주입으로 pykrx 우회 — 증분 refresh·비거래일 skip-cache·submarket 병합·
캐시-백드 history_fetch·max_fetch 상한·부분실패 미캐시를 검증.
"""
from __future__ import annotations

import json

import pytest

from stockbot.markets.kr.sources.krx_ohlcv import OhlcvSnapshotRow
from stockbot.markets.kr.sources.krx_ohlcv_cache import (
    MarketOhlcvCache,
    _row_to_ohlcv,
    calendar_dates,
)


def _row(
    ticker: str, close: float, *, o=None, h=None, low=None, v=1000.0, turnover=None
) -> OhlcvSnapshotRow:
    return OhlcvSnapshotRow(
        ticker=ticker,
        open=o if o is not None else close,
        high=h if h is not None else close,
        low=low if low is not None else close,
        close=close,
        volume=v,
        market_cap_krw=close * 1e6,
        turnover_krw=float("nan") if turnover is None else turnover,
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
    from stockbot.markets.kr.sources.krx_ohlcv_cache import (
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
    from stockbot.markets.kr.sources import krx_ohlcv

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
    from stockbot.markets.kr.sources import krx_ohlcv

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


# --------------------------------------------------------------------------- #
# DK-18 S8-e(quant-reviewer accepted): envelope v2 계보 · 봉인 근거 · 공식값 보존
# --------------------------------------------------------------------------- #

def test_v1_file_is_read_with_unknown_provenance_not_guessed(tmp_path):
    """구 v1 파일은 계속 읽되 계보는 **모른다**고 각인한다(raw 라고 추정하지 않는다)."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import PRICE_BASIS_UNKNOWN, SOURCE_UNKNOWN

    (tmp_path / "KR_20260102.json").write_text(
        '{"version": 1, "bars": {"005930": [100, 101, 99, 100, 5]}}', encoding="utf-8"
    )
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch({}))

    env = cache.envelope("20260102")
    assert env is not None
    assert (env.version, env.source, env.price_basis) == (1, SOURCE_UNKNOWN, PRICE_BASIS_UNKNOWN)
    assert cache.history_fetch("20260101", "20260103", "005930") == ()  # 아직 warm 전
    cache.load_cached_trading_days()
    assert [b.close for b in cache.history_fetch("20260101", "20260103", "005930")] == [100.0]


def test_v2_envelope_records_source_basis_and_official_values(tmp_path):
    from stockbot.markets.kr.sources.krx_ohlcv_cache import PRICE_BASIS_UNKNOWN

    data = {("20260102", "KOSPI"): {"005930": _row("005930", 100.0, v=7.0, turnover=712.0)}}
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch(data))
    cache.warm(["20260102"])

    env = cache.envelope("20260102")
    assert env is not None
    assert env.version == 2
    assert env.source == "INJECTED"
    assert env.price_basis == PRICE_BASIS_UNKNOWN  # 주입 소스는 계보를 모른다
    assert env.turnover_source == "krx_official_acc_trdval"
    assert env.symbol_count == 1
    # 공식 거래대금이 보존된다(구 5필드 포맷은 폐기했다 — universe 가 close x volume 으로 재계산).
    turnover, cap = cache.official_values("20260102", "005930")
    assert turnover == 712.0
    assert cap == 100.0 * 1e6
    import math

    assert all(math.isnan(v) for v in cache.official_values("20260102", "ZZZ"))  # 없으면 NaN


def test_empty_session_day_file_is_refetchable_not_sealed_forever(tmp_path):
    """근거 없는 빈 파일(v1 잔존)은 재fetch 대상이다 — 실측 20260603·20260717 이 이 사고였다."""
    (tmp_path / "KR_20260603.json").write_text(
        '{"version": 1, "bars": {}}', encoding="utf-8"
    )  # XKRX 세션일인데 빈 채로 굳어 있던 파일
    data = {("20260603", "KOSPI"): {"005930": _row("005930", 100.0)}}
    fetch = _FakeFetch(data)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)

    assert cache.warm(["20260603"]) == 1
    assert fetch.calls == [("20260603", "KOSPI")]
    assert [b.close for b in cache.history_fetch("20260603", "20260603", "005930")] == [100.0]


def test_holiday_v1_empty_file_is_resealed_with_a_reason_and_then_hit(tmp_path):
    """캘린더 근거가 있는 휴장일은 네트워크 0 으로 v2 봉인되고 그 뒤로는 재fetch 되지 않는다."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import NON_TRADING_XKRX_HOLIDAY

    (tmp_path / "KR_20260101.json").write_text(
        '{"version": 1, "bars": {}}', encoding="utf-8"
    )
    fetch = _FakeFetch({})
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)

    cache.warm(["20260101"])
    env = cache.envelope("20260101")
    assert env is not None and env.non_trading_reason == NON_TRADING_XKRX_HOLIDAY

    calls = len(fetch.calls)
    MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch).warm(["20260101"])
    assert len(fetch.calls) == calls  # 봉인된 날짜는 다시 부르지 않는다


def test_unconfirmed_empty_snapshot_is_not_frozen_as_a_file(tmp_path):
    """캘린더가 확인해 주지 않는 빈 응답은 파일로 굳히지 않는다(그 세션이 영구 소실되지 않게)."""
    fetch = _FakeFetch({("20260102", "KOSPI"): {}})  # 평일 · 근거 없음
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=fetch)

    assert cache.warm(["20260102"]) == 0
    assert not cache._date_file("20260102").exists()


def test_series_with_two_known_bases_is_omitted(tmp_path):
    """raw 와 adjusted 가 섞인 시계열은 랭킹 채널에 넣지 않는다(조용한 혼합 금지)."""
    for date, basis in (("20260102", "raw"), ("20260105", "adjusted")):
        (tmp_path / f"KR_{date}.json").write_text(
            json.dumps({
                "version": 2, "source": "KRX_OPENAPI", "price_basis": basis,
                "symbol_count": 1, "bars": {"005930": [100, 101, 99, 100, 5]},
            }),
            encoding="utf-8",
        )
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch({}))
    cache.load_cached_trading_days()

    assert cache.history_fetch("20260101", "20260106", "005930") == ()
    # 같은 기준만 담긴 구간은 그대로 살아 있다(과잉 omit 금지).
    assert len(cache.history_fetch("20260101", "20260103", "005930")) == 1
    assert cache.price_basis_counts(["20260102", "20260105"]) == {"raw": 1, "adjusted": 1}


# --------------------------------------------------------------------------- #
# W3-T1: 계보 자기잠금 해소 — unknown(미상) → 확정 기준 **대조 승격** · 거부 사유 각인 ·
# 재계보화 CLI · 빈 파일 수리. 실측 근거 = 9/4 러너 로그 basis_conflict 784건/98날짜.
# --------------------------------------------------------------------------- #

def _v1_file(path, bars: dict[str, list[float]]) -> None:
    """계보 없는 구 v1 파일(실제 잔존 포맷 그대로)."""
    path.write_text(json.dumps({"version": 1, "bars": bars}), encoding="utf-8")


def _wide_bars(count: int, *, base: float = 100.0) -> dict[str, list[float]]:
    """대조 표본 하한(_BASIS_UPGRADE_MIN_OVERLAP)을 넘는 심볼 맵."""
    return {
        f"{index:06d}": [base + index, base + index + 1, base + index - 1, base + index, 1000.0]
        for index in range(count)
    }


def _rows_from_bars(bars: dict[str, list[float]], *, turnover=None) -> dict:
    return {
        ticker: OhlcvSnapshotRow(
            ticker=ticker,
            open=values[0], high=values[1], low=values[2], close=values[3], volume=values[4],
            market_cap_krw=values[3] * 1e6,
            turnover_krw=float("nan") if turnover is None else turnover,
        )
        for ticker, values in bars.items()
    }


def test_unknown_basis_is_promoted_when_overlapping_bars_agree(tmp_path):
    """미상(v1) 파일 + 확정 기준 write-through = **대조 후 승격**(계보 자기잠금 해소).

    구 구현은 unknown 을 '다른 기준'으로 봐서 거부했고, 그 결과 계보를 채울 유일한 경로가 계보
    없음을 이유로 영구 차단됐다(실측 784건/98날짜 · 실데이터 v2 1건).
    """
    from stockbot.markets.kr.sources.krx_ohlcv_cache import (
        PRICE_BASIS_RAW,
        SOURCE_KRX_OPENAPI,
    )

    existing = _wide_bars(25)
    _v1_file(tmp_path / "KR_20260410.json", existing)
    incoming = dict(existing)
    incoming["900001"] = [7.0, 7.0, 7.0, 7.0, 3.0]  # 기존에 없던 결손 심볼
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch({}))

    assert cache.store_snapshots(
        "20260410",
        _rows_from_bars(incoming, turnover=555.0),
        source=SOURCE_KRX_OPENAPI,
        price_basis=PRICE_BASIS_RAW,
    )

    env = cache.envelope("20260410")
    assert env is not None
    assert env.price_basis == PRICE_BASIS_RAW             # 계보 확정
    assert env.source == f"UNKNOWN+{SOURCE_KRX_OPENAPI}"  # 기여자 둘 다 남는다
    assert env.basis_upgrade_refusal is None
    assert env.supplemented_symbols == 1
    payload = json.loads((tmp_path / "KR_20260410.json").read_text(encoding="utf-8"))
    assert payload["bars"]["000000"] == existing["000000"]         # 기존 봉은 덮지 않는다
    assert payload["bars"]["900001"] == [7.0, 7.0, 7.0, 7.0, 3.0]  # 결손만 보충
    # v1 은 official 자체가 없었다 — 승격과 함께 그 날짜 공식값이 처음 들어온다.
    assert cache.official_values("20260410", "000000")[0] == 555.0


def test_basis_upgrade_is_refused_and_stamped_when_bars_disagree(tmp_path):
    """겹치는 봉이 어긋나면 승격하지 않고 **사유를 파일에 각인**한다(조용한 승격 금지).

    실측 20260410: 구 KIS 스윕이 수정주가를 원주가 계약 파일에 써서 아카이브 원주가와 259종목이
    분할 배수(0.1·50·80)만큼 어긋난다 — 라벨만 붙였으면 그 오염이 raw 로 세탁됐다.
    """
    from stockbot.markets.kr.sources.krx_ohlcv_cache import (
        PRICE_BASIS_RAW,
        PRICE_BASIS_UNKNOWN,
        SOURCE_KIS_SWEEP,
    )

    existing = _wide_bars(25)
    existing["000003"] = [10.0, 10.0, 10.0, 10.0, 1000.0]  # 다른 기준(1/10)으로 쓰인 종목
    _v1_file(tmp_path / "KR_20260410.json", existing)
    incoming = _wide_bars(25)
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch({}))

    assert not cache.store_snapshots(
        "20260410",
        _rows_from_bars(incoming),
        source=SOURCE_KIS_SWEEP,
        price_basis=PRICE_BASIS_RAW,
    )

    env = cache.envelope("20260410")
    assert env is not None
    assert env.price_basis == PRICE_BASIS_UNKNOWN            # 미상 그대로(단정 금지)
    assert env.basis_upgrade_refusal == "BASIS_UPGRADE_MISMATCH:1"
    payload = json.loads((tmp_path / "KR_20260410.json").read_text(encoding="utf-8"))
    assert payload["bars"]["000003"] == [10.0, 10.0, 10.0, 10.0, 1000.0]  # 봉 무변경
    assert payload["source"] == "UNKNOWN"                    # 계보도 날조하지 않는다


def test_basis_upgrade_is_refused_on_a_thin_comparison_sample(tmp_path):
    """겹치는 심볼이 적으면 일치해도 승격하지 않는다(소표본으로 파일 전체 기준을 단정 금지)."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import (
        PRICE_BASIS_RAW,
        PRICE_BASIS_UNKNOWN,
        SOURCE_KIS_SWEEP,
    )

    existing = _wide_bars(25)
    _v1_file(tmp_path / "KR_20260410.json", existing)
    incoming = {"000001": existing["000001"], "000002": existing["000002"]}
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch({}))

    assert not cache.store_snapshots(
        "20260410",
        _rows_from_bars(incoming),
        source=SOURCE_KIS_SWEEP,
        price_basis=PRICE_BASIS_RAW,
    )

    env = cache.envelope("20260410")
    assert env is not None
    assert env.price_basis == PRICE_BASIS_UNKNOWN
    assert env.basis_upgrade_refusal == "BASIS_UPGRADE_INSUFFICIENT_OVERLAP:2"


def test_two_confirmed_bases_still_refuse_each_other(tmp_path):
    """확정↔확정 불일치는 승격 경로와 무관하게 계속 거부다(불변식 — 한 파일 두 기준 금지)."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import (
        PRICE_BASIS_ADJUSTED,
        PRICE_BASIS_RAW,
        SOURCE_KIS_SWEEP,
    )

    bars = _wide_bars(25)
    (tmp_path / "KR_20260410.json").write_text(
        json.dumps({
            "version": 2, "source": "KRX_OPENAPI", "price_basis": PRICE_BASIS_ADJUSTED,
            "symbol_count": len(bars), "bars": bars,
        }),
        encoding="utf-8",
    )
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch({}))

    assert not cache.store_snapshots(
        "20260410",
        _rows_from_bars(dict(bars, **{"900001": [7.0, 7.0, 7.0, 7.0, 3.0]})),
        source=SOURCE_KIS_SWEEP,
        price_basis=PRICE_BASIS_RAW,
    )

    env = cache.envelope("20260410")
    assert env is not None
    assert env.price_basis == PRICE_BASIS_ADJUSTED
    assert env.basis_upgrade_refusal is None  # 승격 판정 자체를 하지 않았다
    payload = json.loads((tmp_path / "KR_20260410.json").read_text(encoding="utf-8"))
    assert "900001" not in payload["bars"]  # 보충도 없다


def test_confirmed_basis_is_never_downgraded_by_an_unknown_writer(tmp_path):
    """확정 기준 파일에 계보 미상 writer(주입 소스 등)가 오면 거부한다 — 강등 금지."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import (
        PRICE_BASIS_RAW,
        PRICE_BASIS_UNKNOWN,
        SOURCE_INJECTED,
    )

    bars = _wide_bars(25)
    (tmp_path / "KR_20260410.json").write_text(
        json.dumps({
            "version": 2, "source": "KRX_OPENAPI", "price_basis": PRICE_BASIS_RAW,
            "symbol_count": len(bars), "bars": bars,
        }),
        encoding="utf-8",
    )
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch({}))

    assert not cache.store_snapshots(
        "20260410",
        _rows_from_bars(dict(bars, **{"900001": [7.0, 7.0, 7.0, 7.0, 3.0]})),
        source=SOURCE_INJECTED,
        price_basis=PRICE_BASIS_UNKNOWN,
    )

    env = cache.envelope("20260410")
    assert env is not None and env.price_basis == PRICE_BASIS_RAW


def test_same_basis_supplement_is_unchanged_by_the_upgrade_path(tmp_path):
    """같은 확정 기준끼리는 기존대로 결손 심볼만 보충한다(승격 분기 무간섭)."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import PRICE_BASIS_RAW, SOURCE_KIS_SWEEP

    bars = _wide_bars(25)
    (tmp_path / "KR_20260410.json").write_text(
        json.dumps({
            "version": 2, "source": "KRX_OPENAPI", "price_basis": PRICE_BASIS_RAW,
            "symbol_count": len(bars), "bars": bars,
        }),
        encoding="utf-8",
    )
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"], by_ticker_fetch=_FakeFetch({}))

    assert cache.store_snapshots(
        "20260410",
        _rows_from_bars({"900001": [7.0, 7.0, 7.0, 7.0, 3.0]}),
        source=SOURCE_KIS_SWEEP,
        price_basis=PRICE_BASIS_RAW,
    )

    payload = json.loads((tmp_path / "KR_20260410.json").read_text(encoding="utf-8"))
    assert payload["source"] == "KRX_OPENAPI+KIS_SWEEP"
    assert payload["supplemented_symbols"] == 1
    assert len(payload["bars"]) == 26


# --------------------------------------------------------------------------- #
# 재계보화(relineage) — dry-run 리포트 · 집행 · 창 밖 날짜 · 예산
# --------------------------------------------------------------------------- #

def _patch_confirmed_source(monkeypatch, snapshots: dict, *, source="KRX_OPENAPI"):
    """확정 계보 소스를 무네트워크로 흉내낸다(캘린더 단락 포함 — 실 함수와 같은 계약)."""
    from stockbot.markets.kr.sources import krx_ohlcv, krx_ohlcv_cache
    from stockbot.markets.kr.sources.krx_ohlcv import DailySnapshot

    calls: list[tuple[str, str]] = []

    def fake(date: str, market: str = "KOSPI", fetch_fn=None):
        calls.append((date, market))
        if krx_ohlcv.is_confirmed_non_trading_day(date):
            return DailySnapshot({}, "NON_TRADING_DAY")
        rows = snapshots.get(date)
        if rows is None:
            raise RuntimeError(f"SOURCE_STALE: no snapshot for {date}")
        return DailySnapshot(rows, source)

    monkeypatch.setattr(krx_ohlcv_cache, "fetch_ohlcv_by_ticker_with_source", fake)
    return calls


def test_relineage_dry_run_reports_without_writing(tmp_path, monkeypatch):
    """dry-run 은 판정만 낸다 — 디스크 바이트가 변하지 않는다(실 데이터 리허설의 전제)."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import (
        RELINEAGE_PROMOTABLE,
        RELINEAGE_REFUSED,
        RELINEAGE_SEALABLE,
    )

    agree = _wide_bars(25)
    disagree = dict(agree, **{"000003": [10.0, 10.0, 10.0, 10.0, 1000.0]})
    _v1_file(tmp_path / "KR_20260408.json", agree)
    _v1_file(tmp_path / "KR_20260410.json", disagree)
    _v1_file(tmp_path / "KR_20260411.json", {})  # 토요일 · 근거 있는 빈 파일
    before = {p.name: p.read_bytes() for p in tmp_path.glob("KR_*.json")}
    _patch_confirmed_source(
        monkeypatch,
        {"20260408": _rows_from_bars(agree), "20260410": _rows_from_bars(agree)},
    )
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"])

    verdicts = {o.date: o for o in cache.relineage()}

    assert verdicts["20260408"].verdict == RELINEAGE_PROMOTABLE
    assert verdicts["20260410"].verdict == RELINEAGE_REFUSED
    assert verdicts["20260410"].reason == "BASIS_UPGRADE_MISMATCH:1"
    assert verdicts["20260411"].verdict == RELINEAGE_SEALABLE
    assert {p.name: p.read_bytes() for p in tmp_path.glob("KR_*.json")} == before


def test_relineage_apply_promotes_seals_and_leaves_unconfirmed_refetchable(
    tmp_path, monkeypatch
):
    """집행은 승격·봉인만 하고, 근거 없는 빈 파일은 봉인하지 않는다(모름을 휴장으로 승격 금지)."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import (
        NON_TRADING_WEEKEND,
        PRICE_BASIS_RAW,
        PRICE_BASIS_UNKNOWN,
        RELINEAGE_EMPTY_UNCONFIRMED,
        RELINEAGE_PROMOTED,
        RELINEAGE_REFUSED,
        RELINEAGE_SEALED,
    )

    agree = _wide_bars(25)
    disagree = dict(agree, **{"000003": [10.0, 10.0, 10.0, 10.0, 1000.0]})
    _v1_file(tmp_path / "KR_20260408.json", agree)
    _v1_file(tmp_path / "KR_20260410.json", disagree)
    _v1_file(tmp_path / "KR_20260411.json", {})   # 토요일 = 캘린더 근거 있음
    # 평일 · 캘린더 근거 없음(실측 잔존 사고 클래스). 20260603/20260717 은 KR_AD_HOC_CLOSURES 로
    # 봉인 대상이 됐으므로 여기서는 근거 없는 다른 평일을 쓴다.
    _v1_file(tmp_path / "KR_20260409.json", {})
    _patch_confirmed_source(
        monkeypatch,
        {"20260408": _rows_from_bars(agree), "20260410": _rows_from_bars(agree)},
    )
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"])

    verdicts = {o.date: o for o in cache.relineage(apply=True)}

    assert verdicts["20260408"].verdict == RELINEAGE_PROMOTED
    assert verdicts["20260410"].verdict == RELINEAGE_REFUSED
    assert verdicts["20260411"].verdict == RELINEAGE_SEALED
    assert verdicts["20260409"].verdict == RELINEAGE_EMPTY_UNCONFIRMED
    fresh = MarketOhlcvCache(tmp_path, ["KOSPI"])
    assert fresh.envelope("20260408").price_basis == PRICE_BASIS_RAW
    assert fresh.envelope("20260410").price_basis == PRICE_BASIS_UNKNOWN
    assert fresh.envelope("20260410").basis_upgrade_refusal == "BASIS_UPGRADE_MISMATCH:1"
    assert fresh.envelope("20260411").non_trading_reason == NON_TRADING_WEEKEND
    assert fresh._needs_fetch("20260411") is False   # 봉인된 휴일은 재fetch 대상이 아니다
    assert fresh._needs_fetch("20260409") is True    # 근거 없는 빈 파일은 계속 재fetch 대상


def test_relineage_rebuild_replaces_a_proven_mismatched_date(tmp_path, monkeypatch):
    """rebuild_mismatched 는 '다른 기준'이 증명된 날짜만 확정 소스로 갈아끼운다."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import PRICE_BASIS_RAW, RELINEAGE_REBUILT

    agree = _wide_bars(25)
    disagree = dict(agree, **{"000003": [10.0, 10.0, 10.0, 10.0, 1000.0]})
    _v1_file(tmp_path / "KR_20260410.json", disagree)
    _patch_confirmed_source(monkeypatch, {"20260410": _rows_from_bars(agree)})
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"])

    outcomes = cache.relineage(apply=True, rebuild_mismatched=True)

    assert [o.verdict for o in outcomes] == [RELINEAGE_REBUILT]
    fresh = MarketOhlcvCache(tmp_path, ["KOSPI"])
    env = fresh.envelope("20260410")
    assert env is not None and env.price_basis == PRICE_BASIS_RAW
    payload = json.loads((tmp_path / "KR_20260410.json").read_text(encoding="utf-8"))
    assert payload["bars"]["000003"] == agree["000003"]  # 오염 봉이 확정 소스 값으로 교체


def test_relineage_covers_dates_outside_the_warm_window(tmp_path, monkeypatch):
    """재계보화 대상은 캘린더 창이 아니라 **디스크의 전 날짜**다.

    실측: 2024-12 주말 5건이 620일 창 밖이라 warm 이 영원히 보지 않아 v1 빈 파일로 남아 있었다.
    """
    from stockbot.markets.kr.sources.krx_ohlcv_cache import NON_TRADING_WEEKEND

    for date in ("20241207", "20241208", "20241214", "20241215", "20241221"):
        _v1_file(tmp_path / f"KR_{date}.json", {})
    _patch_confirmed_source(monkeypatch, {})
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"])

    outcomes = cache.relineage(apply=True)

    assert len(outcomes) == 5
    fresh = MarketOhlcvCache(tmp_path, ["KOSPI"])
    for outcome in outcomes:
        env = fresh.envelope(outcome.date)
        assert env is not None and env.non_trading_reason == NON_TRADING_WEEKEND
        assert fresh._needs_fetch(outcome.date) is False


def test_confirmed_holiday_sealing_does_not_consume_the_fetch_budget(tmp_path, monkeypatch):
    """캘린더 확정 휴장일 봉인(네트워크 0)이 max_fetch 예산을 먹지 않는다.

    구 구현에서는 그런 날짜가 예산을 차지해 실제로 받아야 할 거래일이 밀렸다(9/4 실측: 영구
    실패하는 2날짜가 매 스캔 5칸 중 2칸을 소모).
    """
    rows = _rows_from_bars({"005930": [100.0, 101.0, 99.0, 100.0, 5.0]})
    calls = _patch_confirmed_source(monkeypatch, {"20260106": rows, "20260107": rows})
    cache = MarketOhlcvCache(tmp_path, ["KOSPI"])

    # 20260101 = 신정(휴장 확정) · 20260103 = 토요일 · 나머지는 개장일
    fetched = cache.warm(["20260101", "20260103", "20260106", "20260107"], max_fetch=1)

    assert fetched == 3  # 휴장 2건 봉인 + 최신 개장일 1건
    assert ("20260106", "KOSPI") not in calls          # 예산은 최신 결측 1건에만 쓴다
    assert ("20260107", "KOSPI") in calls
    assert cache.envelope("20260101").sealed_non_trading
    assert cache.envelope("20260103").sealed_non_trading


def test_relineage_cli_dry_run_reports_and_writes_nothing(tmp_path, monkeypatch, capsys):
    """CLI(--relineage) 진입점이 같은 판정을 내고 dry-run 에서는 아무것도 쓰지 않는다."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import main

    agree = _wide_bars(25)
    cache_dir = tmp_path / "market_ohlcv_history"
    cache_dir.mkdir()
    _v1_file(cache_dir / "KR_20260408.json", agree)
    before = (cache_dir / "KR_20260408.json").read_bytes()
    env_file = tmp_path / "probe.env"
    env_file.write_text(f"DATA_STATE_DIR={tmp_path}\n", encoding="utf-8")
    _patch_confirmed_source(monkeypatch, {"20260408": _rows_from_bars(agree)})

    code = main([
        "--env-file", str(env_file), "--cache-dir", str(cache_dir),
        "--relineage", "--throttle-ms", "0",
    ])

    assert code == 0
    assert "PROMOTABLE" in capsys.readouterr().out
    assert (cache_dir / "KR_20260408.json").read_bytes() == before


def test_relineage_cli_rejects_destructive_flags_without_apply(tmp_path):
    """--rebuild-mismatched 는 --apply 없이 동작하지 않는다(파괴적 쓰기 오발 방지)."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import main

    env_file = tmp_path / "probe.env"
    env_file.write_text(f"DATA_STATE_DIR={tmp_path}\n", encoding="utf-8")

    assert main([
        "--env-file", str(env_file), "--relineage", "--rebuild-mismatched",
    ]) == 2
    assert main(["--env-file", str(env_file), "--apply"]) == 2
