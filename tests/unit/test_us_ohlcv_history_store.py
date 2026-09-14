"""US per-date OHLCV 원장(write-through store) — 영속·멱등·PIT·정직 결측·판독 round-trip.

네트워크 0(스캔이 이미 받은 봉을 주입할 뿐이고, store 자체가 fetch 콜러블을 갖지 않는다).
"""
from __future__ import annotations

import json
from datetime import UTC, date, datetime

import pytest

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.us_ohlcv_history_store import (
    STORE_SOURCE,
    STORE_VERSION,
    UsMarketOhlcvStore,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import US_MARKET_OHLCV_CACHE_DIRNAME, us_market_ohlcv_cache_dir

_CAL = UsTradingCalendar()
_LATEST = date(2026, 7, 10)          # Friday — 완료 세션
_FETCHED = datetime(2026, 7, 10, 22, 0, tzinfo=UTC)


def _sessions(n: int, end: date = _LATEST) -> list[str]:
    days = _CAL.trading_days_between(date(2026, 5, 1), end)
    return [d.strftime("%Y%m%d") for d in days[-n:]]


def _bars(dates: list[str], *, base: float = 10.0) -> tuple[DailyBar, ...]:
    return tuple(
        DailyBar(
            date=d,
            open=base + i,
            high=base + i + 1,
            low=base + i - 0.5,
            close=base + i + 0.25,
            volume=1_000_000.0 + i,
        )
        for i, d in enumerate(dates)
    )


def _store(tmp_path) -> UsMarketOhlcvStore:
    return UsMarketOhlcvStore(us_market_ohlcv_cache_dir(tmp_path), calendar=_CAL)


class TestWriteThrough:
    def test_writes_one_file_per_completed_session_with_provenance(self, tmp_path):
        dates = _sessions(3)
        store = _store(tmp_path)
        result = store.write_through(
            {"AAA": _bars(dates), "BRK.A": _bars(dates, base=500.0)},
            latest_completed=_LATEST,
            fetched_at=_FETCHED,
            # 2/3 = 커버리지 floor(0.5) 통과. floor 자체의 잠금은 TestCoverageFloor 소관이다.
            requested_symbols=3,
        )

        assert result.dates_written == 3
        assert result.rows_written == 6
        cache = tmp_path / US_MARKET_OHLCV_CACHE_DIRNAME
        assert sorted(p.name for p in cache.glob("US_*.json")) == [
            f"US_{d}.json" for d in dates
        ]
        payload = json.loads((cache / f"US_{dates[-1]}.json").read_text(encoding="utf-8"))
        assert payload["version"] == STORE_VERSION
        assert payload["market"] == "US"
        assert payload["date"] == dates[-1]
        assert payload["source"] == STORE_SOURCE
        assert payload["fetched_at"] == _FETCHED.isoformat()
        assert payload["symbol_count"] == 2
        assert payload["requested_symbol_count"] == 3
        # KR ``market_ohlcv_history`` 동형: 심볼 → [o,h,l,c,v]
        assert payload["bars"]["AAA"] == [12.0, 13.0, 11.5, 12.25, 1_000_002.0]
        # 심볼 축 = canonical 상장 심볼(yfinance 의 ``BRK-A`` 가 아니다)
        assert "BRK.A" in payload["bars"]
        # 정렬 각인 — 같은 입력이면 유니버스 순회 순서와 무관하게 같은 바이트
        assert list(payload["bars"]) == sorted(payload["bars"])

    def test_second_pass_never_rewrites_an_existing_date(self, tmp_path):
        dates = _sessions(2)
        store = _store(tmp_path)
        store.write_through(
            {"AAA": _bars(dates)}, latest_completed=_LATEST, fetched_at=_FETCHED
        )
        path = tmp_path / US_MARKET_OHLCV_CACHE_DIRNAME / f"US_{dates[-1]}.json"
        before = path.read_bytes()

        # 같은 날짜를 다른 값·다른 취득시각으로 다시 흘려도 원장은 불변이어야 한다.
        again = store.write_through(
            {"AAA": _bars(dates, base=999.0), "BBB": _bars(dates)},
            latest_completed=_LATEST,
            fetched_at=datetime(2026, 7, 11, 3, 0, tzinfo=UTC),
        )
        assert again.dates_written == 0
        assert again.dates_existing == 2
        assert path.read_bytes() == before

    def test_incremental_next_session_appends_only_the_new_date(self, tmp_path):
        dates = _sessions(3)
        store = _store(tmp_path)
        store.write_through(
            {"AAA": _bars(dates[:-1])},
            latest_completed=date(2026, 7, 9),
            fetched_at=_FETCHED,
        )
        result = store.write_through(
            {"AAA": _bars(dates)}, latest_completed=_LATEST, fetched_at=_FETCHED
        )
        assert (result.dates_written, result.dates_existing) == (1, 2)
        assert store.load_cached_trading_days() == dates

    def test_forming_today_bar_is_never_persisted(self, tmp_path):
        dates = _sessions(2)
        forming = "20260713"  # 다음 월요일 — 아직 완료되지 않은 세션
        store = _store(tmp_path)
        result = store.write_through(
            {"AAA": _bars([*dates, forming])},
            latest_completed=_LATEST,
            fetched_at=_FETCHED,
        )
        assert result.symbols_with_forming_bar == 1
        assert store.load_cached_trading_days() == dates
        assert not (tmp_path / US_MARKET_OHLCV_CACHE_DIRNAME / f"US_{forming}.json").exists()

    def test_non_trading_day_bar_is_dropped(self, tmp_path):
        # 2026-07-03(금) = Independence Day 관측 휴장, 07-04(토) = 주말.
        assert not _CAL.is_trading_day(date(2026, 7, 3))
        store = _store(tmp_path)
        store.write_through(
            {"AAA": _bars(["20260702", "20260703", "20260706"])},
            latest_completed=date(2026, 7, 6),
            fetched_at=_FETCHED,
        )
        assert store.load_cached_trading_days() == ["20260702", "20260706"]

    def test_absent_symbol_is_missing_not_zero(self, tmp_path):
        dates = _sessions(3)
        store = _store(tmp_path)
        store.write_through(
            {"AAA": _bars(dates), "LATE": _bars(dates[-1:])},  # 신규 상장 = 과거 결측
            latest_completed=_LATEST,
            fetched_at=_FETCHED,
            requested_symbols=2,
        )
        cache = tmp_path / US_MARKET_OHLCV_CACHE_DIRNAME
        old = json.loads((cache / f"US_{dates[0]}.json").read_text(encoding="utf-8"))
        assert "LATE" not in old["bars"]          # 0 채움 금지 — 그냥 없다
        assert old["symbol_count"] == 1
        assert old["requested_symbol_count"] == 2  # 커버리지 분모는 정직하게 각인
        assert store.close_series(["LATE"])["LATE"] == ((dates[-1], 10.25),)

    def test_broken_bar_row_is_skipped_not_frozen(self, tmp_path):
        dates = _sessions(1)
        store = _store(tmp_path)
        store.write_through(
            {
                "OK": _bars(dates),
                "ZERO": (DailyBar(date=dates[0], open=0.0, high=1.0, low=1.0, close=1.0, volume=1.0),),
                "NAN": (
                    DailyBar(
                        date=dates[0], open=1.0, high=1.0, low=1.0,
                        close=float("nan"), volume=1.0,
                    ),
                ),
                "RANGE": (
                    DailyBar(
                        date=dates[0], open=10.0, high=10.5, low=9.0,
                        close=11.0, volume=1.0,
                    ),
                ),
            },
            latest_completed=_LATEST,
            fetched_at=_FETCHED,
        )
        payload = json.loads(
            (tmp_path / US_MARKET_OHLCV_CACHE_DIRNAME / f"US_{dates[0]}.json").read_text(
                encoding="utf-8"
            )
        )
        assert list(payload["bars"]) == ["OK"]

    def test_max_backfill_dates_keeps_the_newest_missing_sessions(self, tmp_path):
        dates = _sessions(5)
        store = _store(tmp_path)
        result = store.write_through(
            {"AAA": _bars(dates)},
            latest_completed=_LATEST,
            fetched_at=_FETCHED,
            max_backfill_dates=2,
        )
        assert (result.dates_written, result.dates_deferred) == (2, 3)
        assert store.load_cached_trading_days() == dates[-2:]

    def test_chunking_does_not_change_the_written_bytes(self, tmp_path):
        dates = _sessions(5)
        payload_by_chunk = {}
        for chunk in (1, 2, 100):
            root = tmp_path / f"chunk{chunk}"
            store = UsMarketOhlcvStore(us_market_ohlcv_cache_dir(root), calendar=_CAL)
            store.write_through(
                {"AAA": _bars(dates), "BBB": _bars(dates, base=3.0)},
                latest_completed=_LATEST,
                fetched_at=_FETCHED,
                chunk_dates=chunk,
            )
            payload_by_chunk[chunk] = [
                (p.name, p.read_bytes())
                for p in sorted((root / US_MARKET_OHLCV_CACHE_DIRNAME).glob("US_*.json"))
            ]
        assert payload_by_chunk[1] == payload_by_chunk[2] == payload_by_chunk[100]

    def test_empty_bulk_writes_nothing(self, tmp_path):
        store = _store(tmp_path)
        result = store.write_through({}, latest_completed=_LATEST, fetched_at=_FETCHED)
        assert result.as_counts()["dates_written"] == 0
        assert store.load_cached_trading_days() == []

    def test_date_without_any_row_is_not_frozen_as_an_empty_file(self, tmp_path):
        """거래일인데 벌크에 행이 0 = 데이터 공백이지 '확인된 무데이터'가 아니다 → 파일 없음."""
        dates = _sessions(3)
        store = _store(tmp_path)
        result = store.write_through(
            {"AAA": _bars([dates[0], dates[2]])},  # 가운데 세션 결측
            latest_completed=_LATEST,
            fetched_at=_FETCHED,
        )
        assert result.dates_empty == 1
        assert store.load_cached_trading_days() == [dates[0], dates[2]]

    def test_naive_fetched_at_is_rejected(self, tmp_path):
        store = _store(tmp_path)
        with pytest.raises(ValueError, match="timezone-aware"):
            store.write_through(
                {"AAA": _bars(_sessions(1))},
                latest_completed=_LATEST,
                fetched_at=datetime(2026, 7, 10, 22, 0),
            )

    def test_invalid_knobs_fail_loud(self, tmp_path):
        store = _store(tmp_path)
        with pytest.raises(ValueError):
            store.write_through(
                {}, latest_completed=_LATEST, fetched_at=_FETCHED, chunk_dates=0
            )
        with pytest.raises(ValueError):
            store.write_through(
                {}, latest_completed=_LATEST, fetched_at=_FETCHED, max_backfill_dates=-1
            )


class TestCoverageFloor:
    """A7ⓑ — 열화 패스가 희박한 날짜 파일로 그 세션을 **영구 고착**시키지 못하게 한다.

    원장은 불변이라 한 번 만들어진 날짜는 다음 패스가 건너뛴다. 그래서 "지금 쓰지 않는 것"이
    유일한 복구 경로다.
    """

    def test_degraded_pass_defers_the_date_instead_of_freezing_31_of_6174(self, tmp_path):
        dates = _sessions(2)
        store = _store(tmp_path)

        # 재현: floor 를 끄면(구 동작) 요청 10 중 1 종목짜리 단면이 그대로 원장이 된다.
        loose = store.write_through(
            {"ONLY": _bars(dates)},
            latest_completed=_LATEST, fetched_at=_FETCHED,
            requested_symbols=10, min_row_coverage=0.0,
        )
        assert loose.dates_written == 2
        assert store.load_cached_trading_days() == dates

        # 수리: 기본 floor 에서는 같은 입력이 날짜를 만들지 않는다(다음 패스가 복구 가능).
        clean = _store(tmp_path / "guarded")
        guarded = clean.write_through(
            {"ONLY": _bars(dates)},
            latest_completed=_LATEST, fetched_at=_FETCHED, requested_symbols=10,
        )
        assert guarded.dates_written == 0
        assert guarded.dates_deferred_low_coverage == 2
        assert guarded.rows_written == 0
        assert clean.load_cached_trading_days() == []

    def test_a_clean_pass_afterwards_fills_the_deferred_dates(self, tmp_path):
        dates = _sessions(2)
        store = _store(tmp_path)
        store.write_through(
            {"ONLY": _bars(dates)},
            latest_completed=_LATEST, fetched_at=_FETCHED, requested_symbols=10,
        )
        full = store.write_through(
            {f"S{i}": _bars(dates, base=10.0 + i) for i in range(10)},
            latest_completed=_LATEST, fetched_at=_FETCHED, requested_symbols=10,
        )
        assert full.dates_written == 2 and full.rows_written == 20
        assert store.load_cached_trading_days() == dates

    def test_floor_is_ceiling_based_and_inclusive(self, tmp_path):
        """정확히 절반이면 통과한다 — 경계에서 정상 패스를 막지 않는다."""
        dates = _sessions(1)
        store = _store(tmp_path)
        result = store.write_through(
            {"A": _bars(dates), "B": _bars(dates, base=20.0)},
            latest_completed=_LATEST, fetched_at=_FETCHED, requested_symbols=4,
        )
        assert result.dates_written == 1

    def test_unknown_denominator_never_blocks_a_write(self, tmp_path):
        """``requested_symbols`` 를 모르면 비율을 지어내지 않는다(분모 없는 floor 금지)."""
        dates = _sessions(1)
        store = _store(tmp_path)
        result = store.write_through(
            {"A": _bars(dates)}, latest_completed=_LATEST, fetched_at=_FETCHED,
        )
        assert result.dates_written == 1 and result.dates_deferred_low_coverage == 0

    def test_impossible_floor_fails_loud(self, tmp_path):
        store = _store(tmp_path)
        with pytest.raises(ValueError, match="min_row_coverage"):
            store.write_through(
                {}, latest_completed=_LATEST, fetched_at=_FETCHED, min_row_coverage=1.5,
            )


class TestReadBack:
    def _seed(self, tmp_path) -> tuple[UsMarketOhlcvStore, list[str]]:
        dates = _sessions(5)
        store = _store(tmp_path)
        store.write_through(
            {"AAA": _bars(dates), "BBB": _bars(dates, base=100.0)},
            latest_completed=_LATEST,
            fetched_at=_FETCHED,
        )
        return store, dates

    def test_close_series_round_trip(self, tmp_path):
        store, dates = self._seed(tmp_path)
        series = store.close_series(["AAA", "BBB", "GONE"])
        assert series["AAA"] == tuple((d, 10.25 + i) for i, d in enumerate(dates))
        assert series["BBB"][0] == (dates[0], 100.25)
        assert series["GONE"] == ()  # 관측 0 은 빈 series 로 보인다(날조 없음)

    def test_bar_series_returns_bulk_ohlcv_once_per_symbol(self, tmp_path):
        store, dates = self._seed(tmp_path)
        series = store.bar_series(["AAA", "BBB", "GONE"])
        assert [bar.date for bar in series["AAA"]] == dates
        assert series["AAA"][0] == DailyBar(
            date=dates[0], open=10.0, high=11.0, low=9.5,
            close=10.25, volume=1_000_000.0,
        )
        assert series["BBB"][-1].close == pytest.approx(104.25)
        assert series["GONE"] == ()

    def test_close_series_window_is_inclusive(self, tmp_path):
        store, dates = self._seed(tmp_path)
        series = store.close_series(["AAA"], start=dates[1], end=dates[3])
        assert [d for d, _ in series["AAA"]] == dates[1:4]
        assert [bar.date for bar in store.bar_series(
            ["AAA"], start=dates[1], end=dates[3]
        )["AAA"]] == dates[1:4]

    def test_history_fetch_matches_kr_signature_and_order(self, tmp_path):
        store, dates = self._seed(tmp_path)
        bars = store.history_fetch(dates[0], dates[-1], "AAA")
        assert [b.date for b in bars] == dates
        assert bars[0] == DailyBar(
            date=dates[0], open=10.0, high=11.0, low=9.5, close=10.25, volume=1_000_000.0
        )
        assert store.history_fetch(dates[0], dates[-1], "NOPE") == ()

    def test_load_cached_trading_days_filters(self, tmp_path):
        store, dates = self._seed(tmp_path)
        assert store.load_cached_trading_days() == dates
        assert store.load_cached_trading_days(limit=2) == dates[-2:]
        assert store.load_cached_trading_days(since=dates[2]) == dates[2:]
        assert store.load_cached_trading_days(end_date=dates[1]) == dates[:2]
        assert store.load_cached_trading_days(limit=0) == []
        # 보유량보다 큰 limit 은 있는 만큼만 — 뒤에서 자르는 식이면 앞이 잘려 사라진다.
        assert store.load_cached_trading_days(limit=99) == dates

    def test_missing_directory_reads_empty(self, tmp_path):
        store = _store(tmp_path)
        assert store.load_cached_trading_days() == []
        assert store.close_series(["AAA"]) == {"AAA": ()}
        assert store.history_fetch("20260101", "20261231", "AAA") == ()

    def test_corrupt_date_file_is_skipped_not_fabricated(self, tmp_path):
        store, dates = self._seed(tmp_path)
        (tmp_path / US_MARKET_OHLCV_CACHE_DIRNAME / f"US_{dates[2]}.json").write_text(
            "{not json", encoding="utf-8"
        )
        assert [d for d, _ in store.close_series(["AAA"])["AAA"]] == [
            *dates[:2], *dates[3:]
        ]

    def test_malformed_row_is_skipped(self, tmp_path):
        store, dates = self._seed(tmp_path)
        path = tmp_path / US_MARKET_OHLCV_CACHE_DIRNAME / f"US_{dates[0]}.json"
        payload = json.loads(path.read_text(encoding="utf-8"))
        payload["bars"]["AAA"] = [1.0, 2.0]          # 길이 불일치
        payload["bars"]["BBB"] = [1.0, 2.0, 3.0, 4.0, -5.0]  # 음수 거래량
        path.write_text(json.dumps(payload), encoding="utf-8")
        series = store.close_series(["AAA", "BBB"])
        assert dates[0] not in [d for d, _ in series["AAA"]]
        assert dates[0] not in [d for d, _ in series["BBB"]]


def test_us_cache_dir_requires_an_explicit_us_state_root(tmp_path):
    """KR 기본 루트로 폴백하면 미장 봉이 국장 트리에 섞인다 — 인자를 필수로 둔 이유."""
    assert us_market_ohlcv_cache_dir(tmp_path) == tmp_path / "us_market_ohlcv_history"
    with pytest.raises(TypeError):
        us_market_ohlcv_cache_dir()  # type: ignore[call-arg]
