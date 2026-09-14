"""W6-f — US 일봉 다년 백필(계획·spool·재시작·조정기준 대조·병합) 회귀 락.

네트워크 0: fetch 콜러블을 주입한다. 원장 쓰기는 tmp_path 아래에서만 일어난다.
"""
from __future__ import annotations

import json
from datetime import UTC, date, datetime

import pytest

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.us_ohlcv_backfill import (
    BACKFILL_REVISION,
    BASIS_AGREED,
    BASIS_SEAM,
    BASIS_UNVERIFIED,
    BackfillSymbol,
    FetchProgress,
    OverlapReference,
    UsOhlcvBackfillError,
    drift_band_label,
    load_progress,
    ordered_batches,
    plan_backfill,
    read_month_panel,
    run_fetch_phase,
    run_merge_phase,
    shard_path,
    spool_batch,
    spool_months,
    universe_digest,
)
from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore
from stockbot.markets.us.sources.yf_bar_provider import BulkBarsResult
from stockbot.shared.contracts.daily_bar import DailyBar

_CAL = UsTradingCalendar()
_NOW = datetime(2026, 7, 11, 2, 0, tzinfo=UTC)
_LATEST = date(2026, 7, 10)  # 금요일 — 완료 세션


def _sessions(start: date, end: date) -> list[str]:
    return [d.strftime("%Y%m%d") for d in _CAL.trading_days_between(start, end)]


def _bars(dates: list[str], *, base: float = 10.0) -> tuple[DailyBar, ...]:
    return tuple(
        DailyBar(
            date=d,
            open=base + i,
            high=base + i + 1.0,
            low=base + i - 0.5,
            close=base + i + 0.25,
            volume=1_000.0 + i,
        )
        for i, d in enumerate(dates)
    )


def _store(tmp_path, name: str = "ledger") -> UsMarketOhlcvStore:
    return UsMarketOhlcvStore(tmp_path / name, calendar=_CAL)


def _symbols(n: int) -> list[BackfillSymbol]:
    out = []
    for i in range(n):
        symbol = f"S{i:03d}"
        out.append(BackfillSymbol(symbol=symbol, yf_symbol=symbol.replace("S", "Y")))
    return out


def _fetcher(bars_by_yf: dict[str, tuple[DailyBar, ...]], *, calls: list | None = None):
    def _fetch(batch: list[str]) -> BulkBarsResult:
        if calls is not None:
            calls.append(list(batch))
        got = {s: bars_by_yf[s] for s in batch if s in bars_by_yf}
        return BulkBarsResult(
            bars=got,
            requested=len(batch),
            returned=len(got),
            empty_symbols=tuple(s for s in batch if s not in got),
            failed_batches=0,
        )

    return _fetch


class TestPlan:
    def test_missing_dates_and_months_are_the_calendar_minus_disk(self, tmp_path):
        store = _store(tmp_path)
        dates = _sessions(date(2026, 6, 1), _LATEST)
        # 원장에 뒤쪽 3세션만 있다.
        store.write_through(
            {"AAA": _bars(dates[-3:]), "BBB": _bars(dates[-3:], base=50.0)},
            latest_completed=_LATEST,
            fetched_at=_NOW,
            requested_symbols=2,
        )
        plan = plan_backfill(
            store,
            _symbols(4),
            calendar=_CAL,
            start=date(2026, 6, 1),
            latest_completed=_LATEST,
            batch_size=2,
        )
        assert plan.sessions == tuple(dates)
        assert plan.existing == tuple(dates[-3:])
        assert plan.missing == tuple(dates[:-3])
        assert plan.months == ("202606", "202607")
        assert plan.batch_count == 2
        # yfinance 는 티커당 요청 1회다 — 배치 수가 아니라 심볼 수가 콜 예산이다.
        assert plan.http_requests_per_pass == 4
        assert plan.basis_probed == 3
        assert plan.basis_conflicts == ()

    def test_v1_envelope_without_price_basis_is_reported_as_a_conflict(self, tmp_path):
        """v1 파일(``price_basis`` 부재)은 ``unknown`` 이라 이 백필의 기준과 섞으면 안 된다."""
        store = _store(tmp_path)
        dates = _sessions(date(2026, 7, 1), _LATEST)
        store.write_through(
            {"AAA": _bars(dates)}, latest_completed=_LATEST, fetched_at=_NOW, requested_symbols=1
        )
        target = store.cache_dir / f"US_{dates[-1]}.json"
        payload = json.loads(target.read_text(encoding="utf-8"))
        payload.pop("price_basis")
        target.write_text(json.dumps(payload), encoding="utf-8")

        plan = plan_backfill(
            store,
            _symbols(2),
            calendar=_CAL,
            start=date(2026, 7, 1),
            latest_completed=_LATEST,
        )
        assert plan.basis_conflicts == (dates[-1],)


class TestSpool:
    def test_round_trip_keeps_only_the_requested_window(self, tmp_path):
        spool = tmp_path / "spool"
        dates = _sessions(date(2026, 6, 1), _LATEST)
        counts = spool_batch(
            spool, 0, {"AAA": _bars(dates)}, start=dates[3], end=dates[-2]
        )
        assert counts["rows"] == len(dates) - 4
        assert counts["dropped_out_of_range"] == 4
        assert set(spool_months(spool)) == {"202606", "202607"}
        panel = read_month_panel(spool, "202606")
        kept = [b.date for b in panel["AAA"]]
        assert kept == sorted(kept)
        assert all(dates[3] <= d <= dates[-2] for d in kept)

    def test_two_batches_of_the_same_month_merge_into_one_panel(self, tmp_path):
        spool = tmp_path / "spool"
        dates = _sessions(date(2026, 7, 1), _LATEST)
        spool_batch(spool, 0, {"AAA": _bars(dates)}, start=dates[0], end=dates[-1])
        spool_batch(spool, 1, {"BBB": _bars(dates, base=99.0)}, start=dates[0], end=dates[-1])
        panel = read_month_panel(spool, "202607")
        assert set(panel) == {"AAA", "BBB"}
        assert len(panel["BBB"]) == len(dates)

    def test_corrupt_shard_stops_the_merge_instead_of_thinning_it(self, tmp_path):
        spool = tmp_path / "spool"
        dates = _sessions(date(2026, 7, 1), _LATEST)
        spool_batch(spool, 0, {"AAA": _bars(dates)}, start=dates[0], end=dates[-1])
        shard_path(spool, "202607", 0).write_text("{not json", encoding="utf-8")
        with pytest.raises(UsOhlcvBackfillError):
            read_month_panel(spool, "202607")

    def test_foreign_revision_shard_is_refused(self, tmp_path):
        spool = tmp_path / "spool"
        path = shard_path(spool, "202607", 0)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(
            json.dumps({"revision": "someone_else.r9", "month": "202607", "symbols": {}}),
            encoding="utf-8",
        )
        with pytest.raises(UsOhlcvBackfillError):
            read_month_panel(spool, "202607")


class TestOverlapReference:
    def test_agreed_seam_and_unverified(self):
        ref = OverlapReference({"20260710": {"AAA": 100.0, "BBB": 100.0}}, tolerance_log=0.02)
        agreed = ref.classify("AAA", (DailyBar("20260710", 1, 1, 1, 100.5, 1),))
        assert agreed[0] == BASIS_AGREED
        seam = ref.classify("BBB", (DailyBar("20260710", 1, 1, 1, 50.0, 1),))
        assert seam[0] == BASIS_SEAM and seam[1] > 0.6 and seam[2] == "20260710"
        # 접점 없음(그 심볼이 기존 원장에 없음) → 지어내지 않고 미확인
        assert ref.classify("CCC", (DailyBar("20260710", 1, 1, 1, 10.0, 1),))[0] == BASIS_UNVERIFIED
        # 같은 심볼이라도 그 날짜 봉이 없으면 대조 불가
        assert ref.classify("AAA", (DailyBar("20260709", 1, 1, 1, 10.0, 1),))[0] == BASIS_UNVERIFIED

    def test_from_store_reads_oldest_and_newest_dates(self, tmp_path):
        store = _store(tmp_path)
        dates = _sessions(date(2026, 6, 1), _LATEST)
        store.write_through(
            {"AAA": _bars(dates)},
            latest_completed=_LATEST,
            fetched_at=_NOW,
            requested_symbols=1,
        )
        ref = OverlapReference.from_store(store, ["AAA"], earliest=2, latest=1)
        assert ref.dates == tuple(sorted({*dates[:2], dates[-1]}))

    def test_band_labels_are_monotone(self):
        assert drift_band_label(0.0005) == "<0.001"
        assert drift_band_label(0.003) == "<0.005"
        assert drift_band_label(0.5) == ">=0.02"


class TestFetchPhase:
    def test_seam_symbols_never_reach_the_spool(self, tmp_path):
        spool = tmp_path / "spool"
        dates = _sessions(date(2026, 7, 1), _LATEST)
        bars = {"Y000": _bars(dates), "Y001": _bars(dates, base=200.0)}
        # 기존 원장은 Y001(=S001) 을 절반 값으로 들고 있다 → 2:1 분할 봉합면.
        stored_close = bars["Y001"][-1].close / 2.0
        overlap = OverlapReference({dates[-1]: {"S001": stored_close, "S000": bars["Y000"][-1].close}})
        progress = run_fetch_phase(
            _symbols(2),
            spool_dir=spool,
            start=dates[0],
            end=dates[-1],
            fetch=_fetcher(bars),
            overlap=overlap,
            batch_size=2,
            batch_sleep=0.0,
            now=_NOW,
        )
        assert [row["symbol"] for row in progress.basis_seam] == ["S001"]
        assert progress.basis_agreed == 1
        panel = read_month_panel(spool, "202607")
        assert set(panel) == {"S000"}
        assert progress.returned == 1

    def test_missing_symbols_are_listed_not_zero_filled(self, tmp_path):
        spool = tmp_path / "spool"
        dates = _sessions(date(2026, 7, 1), _LATEST)
        progress = run_fetch_phase(
            _symbols(3),
            spool_dir=spool,
            start=dates[0],
            end=dates[-1],
            fetch=_fetcher({"Y000": _bars(dates)}),
            batch_size=3,
            batch_sleep=0.0,
            now=_NOW,
        )
        assert progress.empty_symbols == ["S001", "S002"]
        assert progress.returned == 1
        assert read_month_panel(spool, "202607").keys() == {"S000"}

    def test_resume_skips_finished_batches(self, tmp_path):
        spool = tmp_path / "spool"
        dates = _sessions(date(2026, 7, 1), _LATEST)
        bars = {f"Y{i:03d}": _bars(dates, base=10.0 + i) for i in range(4)}
        calls: list[list[str]] = []
        symbols = _symbols(4)

        boom = {"n": 0}

        def flaky(batch: list[str]) -> BulkBarsResult:
            boom["n"] += 1
            if boom["n"] == 2:
                raise RuntimeError("network died mid-run")
            return _fetcher(bars, calls=calls)(batch)

        with pytest.raises(RuntimeError):
            run_fetch_phase(
                symbols, spool_dir=spool, start=dates[0], end=dates[-1],
                fetch=flaky, batch_size=2, batch_sleep=0.0, now=_NOW,
            )
        first = load_progress(spool)
        assert first is not None and first.batches_done == [0] and not first.complete

        calls.clear()
        progress = run_fetch_phase(
            symbols, spool_dir=spool, start=dates[0], end=dates[-1],
            fetch=_fetcher(bars, calls=calls), batch_size=2, batch_sleep=0.0, now=_NOW,
        )
        assert calls == [["Y002", "Y003"]]  # 이미 받은 배치는 다시 받지 않는다
        assert progress.complete and progress.requested == 4 and progress.returned == 4

    def test_resume_refuses_a_different_universe(self, tmp_path):
        spool = tmp_path / "spool"
        dates = _sessions(date(2026, 7, 1), _LATEST)
        bars = {f"Y{i:03d}": _bars(dates) for i in range(2)}
        run_fetch_phase(
            _symbols(2), spool_dir=spool, start=dates[0], end=dates[-1],
            fetch=_fetcher(bars), batch_size=2, batch_sleep=0.0, now=_NOW,
        )
        with pytest.raises(UsOhlcvBackfillError, match="different backfill"):
            run_fetch_phase(
                _symbols(3), spool_dir=spool, start=dates[0], end=dates[-1],
                fetch=_fetcher(bars), batch_size=2, batch_sleep=0.0, now=_NOW,
            )

    def test_universe_digest_is_order_independent(self):
        a = _symbols(3)
        assert universe_digest(a) == universe_digest(list(reversed(a)))
        assert universe_digest(a) != universe_digest(_symbols(4))

    def test_batches_are_deterministic_and_cover_everything(self):
        batches = ordered_batches(_symbols(5), batch_size=2)
        assert [len(b) for b in batches] == [2, 2, 1]
        assert [m.symbol for b in batches for m in b] == [f"S{i:03d}" for i in range(5)]


def _complete_spool(tmp_path, *, symbols=6, start=date(2026, 6, 1), end=_LATEST):
    spool = tmp_path / "spool"
    dates = _sessions(start, end)
    bars = {f"Y{i:03d}": _bars(dates, base=10.0 + i) for i in range(symbols)}
    progress = run_fetch_phase(
        _symbols(symbols), spool_dir=spool, start=dates[0], end=dates[-1],
        fetch=_fetcher(bars), batch_size=symbols, batch_sleep=0.0, now=_NOW,
    )
    return spool, dates, progress


class TestMergePhase:
    def test_apply_writes_one_file_per_session_with_the_fetch_basis(self, tmp_path):
        store = _store(tmp_path)
        spool, dates, _ = _complete_spool(tmp_path)
        report = run_merge_phase(
            store, spool_dir=spool, calendar=_CAL, latest_completed=_LATEST,
            universe_size=6, apply=True, min_rows_per_date=1,
        )
        assert report.applied is True
        assert store.load_cached_trading_days() == dates
        payload = json.loads((store.cache_dir / f"US_{dates[0]}.json").read_text(encoding="utf-8"))
        assert payload["price_basis"] == "adjusted"
        assert payload["fetched_at"] == _NOW.isoformat()
        assert payload["requested_symbol_count"] == 6
        assert set(payload["bars"]) == {f"S{i:03d}" for i in range(6)}  # canonical 축
        assert report.write_counts["dates_written"] == len(dates)

    def test_dry_run_counts_without_writing(self, tmp_path):
        store = _store(tmp_path)
        spool, dates, _ = _complete_spool(tmp_path)
        report = run_merge_phase(
            store, spool_dir=spool, calendar=_CAL, latest_completed=_LATEST,
            universe_size=6, apply=False, min_rows_per_date=1,
        )
        assert report.applied is False
        assert report.write_counts == {}
        assert store.load_cached_trading_days() == []
        assert sum(len(m.dates_new) for m in report.months) == len(dates)

    def test_reapply_is_idempotent_byte_for_byte(self, tmp_path):
        store = _store(tmp_path)
        spool, dates, _ = _complete_spool(tmp_path)
        kwargs = {
            "spool_dir": spool, "calendar": _CAL, "latest_completed": _LATEST,
            "universe_size": 6, "apply": True, "min_rows_per_date": 1,
        }
        run_merge_phase(store, **kwargs)
        target = store.cache_dir / f"US_{dates[0]}.json"
        before = target.read_bytes()
        second = run_merge_phase(store, **kwargs)
        assert target.read_bytes() == before
        assert second.write_counts["dates_written"] == 0
        assert second.write_counts["dates_existing"] == len(dates)

    def test_incomplete_fetch_is_refused(self, tmp_path):
        store = _store(tmp_path)
        spool, _dates, progress = _complete_spool(tmp_path)
        progress.batch_count += 1  # 아직 안 받은 배치가 하나 있다
        from stockbot.markets.us.sources.us_ohlcv_backfill import save_progress

        save_progress(spool, progress)
        with pytest.raises(UsOhlcvBackfillError, match="fetch incomplete"):
            run_merge_phase(
                store, spool_dir=spool, calendar=_CAL, latest_completed=_LATEST,
                universe_size=6, apply=True, min_rows_per_date=1,
            )
        assert store.load_cached_trading_days() == []

    def test_degraded_coverage_is_refused(self, tmp_path):
        store = _store(tmp_path)
        spool, _dates, _ = _complete_spool(tmp_path)
        with pytest.raises(UsOhlcvBackfillError, match="symbol coverage"):
            run_merge_phase(
                store, spool_dir=spool, calendar=_CAL, latest_completed=_LATEST,
                universe_size=100, apply=True, min_rows_per_date=1,
                min_symbol_coverage=1.01,
            )
        assert store.load_cached_trading_days() == []

    def test_thin_cross_sections_are_not_frozen(self, tmp_path):
        store = _store(tmp_path)
        spool, dates, _ = _complete_spool(tmp_path, symbols=6)
        report = run_merge_phase(
            store, spool_dir=spool, calendar=_CAL, latest_completed=_LATEST,
            universe_size=10, apply=True, min_rows_per_date=7,  # 날짜별 행 6 < 7
        )
        assert store.load_cached_trading_days() == []
        assert sum(len(m.dates_thin) for m in report.months) == len(dates)

    def test_only_the_thin_date_is_skipped_the_rest_of_the_month_is_written(self, tmp_path):
        store = _store(tmp_path)
        spool = tmp_path / "spool"
        dates = _sessions(date(2026, 7, 1), _LATEST)
        thin_date = dates[2]
        # 한 날짜만 심볼 1개 — 다른 날짜는 4개.
        bars = {
            f"Y{i:03d}": tuple(b for b in _bars(dates, base=10.0 + i)
                               if i == 0 or b.date != thin_date)
            for i in range(4)
        }
        run_fetch_phase(
            _symbols(4), spool_dir=spool, start=dates[0], end=dates[-1],
            fetch=_fetcher(bars), batch_size=4, batch_sleep=0.0, now=_NOW,
        )
        report = run_merge_phase(
            store, spool_dir=spool, calendar=_CAL, latest_completed=_LATEST,
            universe_size=4, apply=True, min_rows_per_date=2,
        )
        assert store.load_cached_trading_days() == [d for d in dates if d != thin_date]
        assert [d for m in report.months for d in m.dates_thin] == [thin_date]

    def test_bars_after_latest_completed_are_not_written(self, tmp_path):
        """PIT — 미완료 세션 봉이 spool 에 있어도 원장에 얼지 않는다."""
        store = _store(tmp_path)
        spool = tmp_path / "spool"
        dates = _sessions(date(2026, 7, 1), date(2026, 7, 17))
        cut = dates.index("20260710")
        bars = {f"Y{i:03d}": _bars(dates, base=10.0 + i) for i in range(4)}
        run_fetch_phase(
            _symbols(4), spool_dir=spool, start=dates[0], end=dates[-1],
            fetch=_fetcher(bars), batch_size=4, batch_sleep=0.0, now=_NOW,
        )
        run_merge_phase(
            store, spool_dir=spool, calendar=_CAL, latest_completed=_LATEST,
            universe_size=4, apply=True, min_rows_per_date=1,
        )
        assert store.load_cached_trading_days() == dates[: cut + 1]

    def test_off_calendar_dates_are_surfaced_not_written(self, tmp_path):
        """캘린더가 휴장으로 아는 날짜에 데이터가 오면 조용히 쓰지 않고 표에 올린다."""
        store = _store(tmp_path)
        spool = tmp_path / "spool"
        holiday = "20260703"  # Independence Day 관측일(2026-07-04 = 토) → 휴장
        assert not _CAL.is_trading_day(date(2026, 7, 3))
        spool_batch(
            spool, 0,
            {f"S{i:03d}": (DailyBar(holiday, 1.0, 1.5, 0.9, 1.2, 10.0),) for i in range(4)},
            start="20260701", end="20260710",
        )
        from stockbot.markets.us.sources.us_ohlcv_backfill import save_progress

        save_progress(
            spool,
            FetchProgress(
                revision=BACKFILL_REVISION, period="10y", start="20260701", end="20260710",
                universe_digest=universe_digest(_symbols(4)), batch_size=4, batch_count=1,
                fetched_at=_NOW.isoformat(), batches_done=[0], requested=4, returned=4,
            ),
        )
        report = run_merge_phase(
            store, spool_dir=spool, calendar=_CAL, latest_completed=_LATEST,
            universe_size=4, apply=True, min_rows_per_date=1,
        )
        assert store.load_cached_trading_days() == []
        assert [d for m in report.months for d in m.dates_off_calendar] == [holiday]
