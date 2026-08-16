"""us_scan (U3b full-universe) + us_candidate_writer — stub end-to-end: universe→gates→scout→file.

Providers are injected (load_universe / fetch_bars) so this runs fully offline — no yfinance, no
NASDAQ files, no network. The written file is re-validated with the REAL ``parse_candidate_file``
(the same round-trip the writer runs before disk): the e2e asserts the actual consumer contract,
not a mock's opinion of it.
"""
from __future__ import annotations

import json
from datetime import UTC, date, datetime

from trade.shared.contracts.candidate_schema import parse_candidate_file
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.us_calendar import UsTradingCalendar

from us_trade.observe.providers.nasdaq_universe import NasdaqUniverse, UsSymbol
from us_trade.observe.providers.us_sector_provider import UsSectorMap, UsSectorRow
from us_trade.observe.providers.yf_bar_provider import BulkBarsResult
from us_trade.observe.us_candidate_writer import us_expires_at
from us_trade.observe.us_scan import UsScanConfig, run_us_scan
from us_trade.observe.us_scout import UsScoutThresholds

# Friday 2026-07-10 18:00 ET (22:00 UTC) — AFTER phase, latest completed session = same day.
_NOW = datetime(2026, 7, 10, 22, 0, tzinfo=UTC)
_CAL = UsTradingCalendar()
_LATEST = date(2026, 7, 10)


def _config(top_n=25):
    return UsScanConfig(
        thresholds=UsScoutThresholds(),
        top_n=top_n,
        min_adv_usd=1.0,
        min_price_usd=1.0,
    )


def _trading_dates(n: int, end: date = _LATEST) -> list[str]:
    days = _CAL.trading_days_between(date(2025, 1, 2), end)
    return [d.strftime("%Y%m%d") for d in days[-n:]]


def _bars(closes_by_date: dict[str, float]) -> tuple[DailyBar, ...]:
    return tuple(
        DailyBar(date=d, open=c * 0.99, high=c * 1.01, low=c * 0.98, close=c, volume=1_500_000.0)
        for d, c in sorted(closes_by_date.items())
    )


def _uptrend(n=300, start=10.0, step=1.01) -> dict[str, float]:
    return {d: start * (step ** i) for i, d in enumerate(_trading_dates(n))}


def _flat(n=300, level=20.0) -> dict[str, float]:
    return dict.fromkeys(_trading_dates(n), float(level))


def _eod_event_bars(level: float = 20.0) -> tuple[DailyBar, ...]:
    dates = _trading_dates(30)
    rows = [
        DailyBar(
            date=d, open=level, high=level * 1.01, low=level * 0.99,
            close=level, volume=1_000_000.0,
        )
        for d in dates[:-1]
    ]
    close = level * 1.03
    rows.append(DailyBar(
        date=dates[-1], open=level * 1.01, high=close * 1.01, low=level,
        close=close, volume=3_000_000.0,
    ))
    return tuple(rows)


def _universe(*rows) -> NasdaqUniverse:
    """rows = (symbol, exchange, is_etf)."""
    syms = tuple(
        UsSymbol(symbol=s, yf_symbol=s, exchange=x, is_etf=e, security_name=s)
        for s, x, e in rows
    )
    return NasdaqUniverse(symbols=syms, counts={"raw": len(syms), "kept": len(syms)})


def _bulk(bars_by_symbol: dict, *, empty=(), failed_batches=0, requested=None) -> BulkBarsResult:
    bars = {s: _bars(c) for s, c in bars_by_symbol.items()}
    req = requested if requested is not None else len(bars) + len(empty)
    return BulkBarsResult(
        bars=bars, requested=req, returned=len(bars),
        empty_symbols=tuple(empty), failed_batches=failed_batches,
    )


def _run(universe, bulk, config=None, output_dir=None, load_sectors=None):
    return run_us_scan(
        config or _config(),
        now=_NOW,
        output_dir=output_dir,
        load_universe=lambda: universe,
        fetch_bars=lambda _syms: bulk,
        load_sectors=load_sectors,
        calendar=_CAL,
    )


def _sector_map(rows):
    """rows = (symbol, sector, market_cap_usd)."""
    return UsSectorMap(rows={
        s: UsSectorRow(symbol=s, sector=sec, market_cap_usd=cap, industry="ind")
        for s, sec, cap in rows
    })


class TestRunUsScanE2E:
    def test_completed_session_jump_is_eod_event_not_gap_or_intraday(self, tmp_path):
        universe = _universe(("EV", "NASDAQ", False))
        bulk = BulkBarsResult(
            bars={"EV": _eod_event_bars()}, requested=1, returned=1,
            empty_symbols=(), failed_batches=0,
        )
        summary = _run(universe, bulk, output_dir=tmp_path)
        assert summary.written == 1
        cf = parse_candidate_file(json.loads(
            (tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")
        ))
        item = cf.candidates[0]
        assert item.candidate_types == ("EVENT_DRIVEN",)
        assert "GAP_FOLLOW" not in item.candidate_types
        assert "INTRADAY_MOMENTUM" not in item.candidate_types
        assert item.intraday_potential_score == 50.0

    def test_strategy_specific_top_k_keeps_one_swing_and_one_eod_event(self, tmp_path):
        universe = _universe(
            ("SW1", "NASDAQ", False), ("SW2", "NASDAQ", False),
            ("EV1", "NYSE", False), ("EV2", "NYSE", False),
        )
        bulk = BulkBarsResult(
            bars={
                "SW1": _bars(_uptrend(start=10.0)),
                "SW2": _bars(_uptrend(start=11.0)),
                "EV1": _eod_event_bars(20.0),
                "EV2": _eod_event_bars(30.0),
            },
            requested=4,
            returned=4,
            empty_symbols=(),
            failed_batches=0,
        )
        config = UsScanConfig(
            thresholds=UsScoutThresholds(trend_pctile=0.0),
            top_n=2,
            swing_top_n=1,
            event_top_n=1,
            min_adv_usd=1.0,
            min_price_usd=1.0,
        )
        summary = _run(universe, bulk, config=config, output_dir=tmp_path)
        assert summary.written == 2
        cf = parse_candidate_file(json.loads(
            (tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")
        ))
        type_sets = [set(item.candidate_types) for item in cf.candidates]
        assert sum("EVENT_DRIVEN" in types for types in type_sets) == 1
        assert sum(bool({"SWING_TREND", "SWING_BREAKOUT"} & types) for types in type_sets) == 1

    def test_closed_nontrading_day_uses_latest_completed_session_date(self, tmp_path):
        """토요일 catch-up이 토요일 날짜 후보를 쓰면 완료봉과 파일 날짜가 갈라진다."""
        saturday = datetime(2026, 7, 11, 14, 0, tzinfo=UTC)
        summary = run_us_scan(
            _config(), now=saturday, output_dir=tmp_path,
            load_universe=lambda: _universe(("MOMO", "NASDAQ", False)),
            fetch_bars=lambda _symbols: _bulk({"MOMO": _uptrend()}),
            calendar=_CAL,
        )
        assert summary.trading_date == "2026-07-10"
        assert (tmp_path / "US_CLOSE_2026-07-10.json").exists()
        assert not (tmp_path / "US_CLOSE_2026-07-11.json").exists()

    def test_full_funnel_writes_valid_candidate_file(self, tmp_path):
        universe = _universe(("MOMO", "NASDAQ", False), ("FLAT", "NYSE", False))
        bulk = _bulk({"MOMO": _uptrend(), "FLAT": _flat()})
        summary = _run(universe, bulk, output_dir=tmp_path)

        assert summary.trading_date == "2026-07-10"
        assert summary.scan_mode == "CLOSE"  # AFTER phase maps to CLOSE
        assert summary.universe_size == 2
        assert summary.quality_passed == 2 and summary.liquidity_passed == 2
        # MOMO: near-52w-high + positive momentum → SWING_BREAKOUT. FLAT: no setup → untyped.
        assert summary.typed == 1 and summary.written == 1
        assert summary.drop_reasons["untyped_no_setup"] == 1

        dest = tmp_path / "US_CLOSE_2026-07-10.json"
        assert str(dest) == summary.output_path and dest.exists()
        cf = parse_candidate_file(json.loads(dest.read_text(encoding="utf-8")))
        assert cf.market == "US" and cf.scan_mode == "CLOSE"
        assert cf.data_quality.provider == "yfinance"
        assert cf.provenance is not None and cf.provenance.run_id == summary.run_id
        item = cf.candidates[0]
        assert item.symbol == "MOMO" and item.rank == 1
        assert item.candidate_types  # a setup story exists
        assert "GAP_FOLLOW" not in item.candidate_types
        assert "INTRADAY_MOMENTUM" not in item.candidate_types
        assert item.allowed_playbooks == ()          # U4 seeds own the playbook claim
        assert item.market_cap_krw is None           # USD는 KRW 필드에 절대 미주입
        assert item.key_levels.prior_high is not None
        assert item.key_levels.resistance is not None  # 252-bar history present
        assert item.capture_price is not None
        assert item.candidate_evidence is not None
        assert item.candidate_evidence.origin == "US_EOD_SCAN"
        assert "opening_price" in item.candidate_evidence.missing_capabilities

    def test_stale_symbol_dropped_and_flagged(self, tmp_path):
        stale = dict.fromkeys(_trading_dates(250, end=date(2026, 6, 1)), 15.0)
        universe = _universe(("MOMO", "NASDAQ", False), ("HALT", "NASDAQ", False))
        bulk = _bulk({"MOMO": _uptrend(), "HALT": stale})
        summary = _run(universe, bulk, output_dir=tmp_path)

        assert summary.drop_reasons["quality:stale_tail"] == 1
        cf = parse_candidate_file(json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")))
        assert cf.data_quality.status == "WARN"
        assert cf.data_quality.stale_symbols == ("HALT",)

    def test_top_n_cut_is_counted_not_silent(self, tmp_path):
        # 세 종목 모두 EOD swing 자격을 강제하고 top_n=2 → 1개 cut을 명시 계수한다.
        rows = [(f"S{i}", "NASDAQ", False) for i in range(3)]
        bars = {f"S{i}": _uptrend(start=10.0 + i, step=1.03) for i in range(3)}
        config = UsScanConfig(
            thresholds=UsScoutThresholds(trend_pctile=0.0),
            top_n=2,
            min_adv_usd=1.0,
            min_price_usd=1.0,
        )
        summary = _run(_universe(*rows), _bulk(bars), config=config, output_dir=tmp_path)
        assert summary.typed == 3 and summary.written == 2
        assert summary.drop_reasons["top_n_cut"] == 1

    def test_missing_bars_surfaced_and_symbol_skipped(self, tmp_path):
        # yfinance silently dropped HALT (no frame) — surfaced, not treated as a stale bar
        universe = _universe(("MOMO", "NASDAQ", False), ("GONE", "NASDAQ", False))
        bulk = _bulk({"MOMO": _uptrend()}, empty=("GONE",))
        summary = _run(universe, bulk, output_dir=tmp_path)
        assert summary.bars_empty == 1
        assert summary.drop_reasons["bars_missing"] == 1
        assert summary.written == 1  # MOMO still written

    def test_zero_typed_writes_honest_empty_file(self, tmp_path):
        # non-empty universe but nothing types → an honest 0-candidate file (not a no-op)
        universe = _universe(("FLAT", "NYSE", False))
        bulk = _bulk({"FLAT": _flat()})
        summary = _run(universe, bulk, output_dir=tmp_path)
        assert summary.universe_size == 1 and summary.written == 0
        cf = parse_candidate_file(json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")))
        assert cf.candidates == ()

    def test_zero_quality_bars_aborts_without_overwriting(self, tmp_path):
        # F2/F3 pin: non-empty universe but every symbol is stale (yfinance outage / EOD not
        # posted) → 0 quality bars → abort WITHOUT writing, preserving a prior good same-date file
        prior = tmp_path / "US_CLOSE_2026-07-10.json"
        prior.write_text('{"good": "prior scan"}', encoding="utf-8")
        stale = dict.fromkeys(_trading_dates(60, end=date(2026, 6, 1)), 15.0)
        universe = _universe(("HALT1", "NASDAQ", False), ("HALT2", "NYSE", False))
        bulk = _bulk({"HALT1": stale, "HALT2": stale})
        summary = _run(universe, bulk, output_dir=tmp_path)
        assert summary.quality_passed == 0 and summary.written == 0
        assert summary.output_path is None
        assert summary.drop_reasons["no_quality_bars_abort"] == 1
        assert prior.read_text(encoding="utf-8") == '{"good": "prior scan"}'  # prior file untouched

    def test_class_share_keying_yf_symbol_differs_from_listing_symbol(self, tmp_path):
        # keying pin: bars are fetched by yf_symbol (BRK-A) but the candidate carries the
        # canonical listing symbol (BRK.A) — attribution must not cross
        universe = NasdaqUniverse(
            symbols=(UsSymbol(symbol="BRK.A", yf_symbol="BRK-A", exchange="NYSE",
                              is_etf=False, security_name="Berkshire A"),),
            counts={"raw": 1, "kept": 1},
        )
        bulk = _bulk({"BRK-A": _uptrend(step=1.03)})  # bars keyed by yf_symbol
        summary = _run(universe, bulk, output_dir=tmp_path)
        assert summary.written == 1
        cf = parse_candidate_file(json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")))
        assert cf.candidates[0].symbol == "BRK.A"  # listing form, not yf form

    def test_empty_universe_aborts_without_writing(self, tmp_path):
        # empty universe = listing files unavailable (infra failure) → abort, preserve last file
        summary = _run(NasdaqUniverse(symbols=(), counts={}), _bulk({}), output_dir=tmp_path)
        assert summary.universe_size == 0 and summary.written == 0
        assert summary.output_path is None
        assert summary.drop_reasons["empty_universe"] == 1
        assert not (tmp_path / "US_CLOSE_2026-07-10.json").exists()

    def test_failed_batches_mark_data_quality_warn(self, tmp_path):
        universe = _universe(("MOMO", "NASDAQ", False))
        bulk = _bulk({"MOMO": _uptrend()}, failed_batches=1)
        summary = _run(universe, bulk, output_dir=tmp_path)
        assert summary.drop_reasons["yf_failed_batches"] == 1
        cf = parse_candidate_file(json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")))
        assert cf.data_quality.status == "WARN"


class TestSectorRsWiring:
    """U3c: the injected sector provider feeds the sector-RS family + market_cap_usd stamp,
    fail-soft (a provider error never aborts the scan)."""

    def _nine(self):
        # 3 sectors x 3 members, all uptrend → all type as SWING candidates.
        rows = [(f"S{i}", "NASDAQ", False) for i in range(9)]
        universe = _universe(*rows)
        bulk = _bulk({f"S{i}": _uptrend() for i in range(9)})
        sectors = ["X", "Y", "Z"]
        smap = _sector_map([
            (f"S{i}", sectors[i // 3], 1e9 * (i + 1)) for i in range(9)
        ])
        return universe, bulk, smap

    def test_sector_rs_stamps_cap_counts_and_vote(self, tmp_path):
        universe, bulk, smap = self._nine()
        summary = _run(universe, bulk, output_dir=tmp_path, load_sectors=lambda: smap)
        assert summary.sector_counts.get("rs_sectors_ranked") == 3
        assert summary.sector_counts.get("rs_members") == 9
        cf = parse_candidate_file(json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")))
        assert cf.candidates, "expected typed candidates"
        # every written candidate carries its USD market cap (currency-explicit) …
        assert all(c.market_cap_usd is not None for c in cf.candidates)
        assert all(c.market_cap_krw is None for c in cf.candidates)  # never the KRW field
        # … and a sector-RS provenance vote (folded into ranking + surfaced)
        assert any(
            any(v.get("engine") == "US_SECTOR_RS" for v in c.engine_votes)
            for c in cf.candidates
        )

    def test_below_rankability_floor_omits_sector_rs(self, tmp_path):
        # only 2 qualifying sectors (< min_sectors_for_rank=3) → a degenerate 0/100 split. The
        # engine calls that cross-section unrankable, so NO sector_rs pctile is fed to ranking
        # (neutral omission), even though the members exist. §3-J floor alignment.
        rows = [(f"S{i}", "NASDAQ", False) for i in range(6)]
        universe = _universe(*rows)
        bulk = _bulk({f"S{i}": _uptrend() for i in range(6)})
        smap = _sector_map([(f"S{i}", ["X", "Y"][i // 3], 1e9) for i in range(6)])
        summary = _run(universe, bulk, output_dir=tmp_path, load_sectors=lambda: smap)
        assert summary.sector_counts.get("rs_members") == 6
        cf = parse_candidate_file(json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")))
        assert cf.candidates
        assert all(
            all(v.get("engine") != "US_SECTOR_RS" for v in c.engine_votes)
            for c in cf.candidates
        )
        # market cap is still stamped (independent of sector rankability)
        assert all(c.market_cap_usd is not None for c in cf.candidates)

    def test_fail_soft_provider_error_still_writes(self, tmp_path):
        universe, bulk, _ = self._nine()

        def boom():
            raise OSError("cloudflare 403")

        summary = _run(universe, bulk, output_dir=tmp_path, load_sectors=boom)
        assert summary.drop_reasons["sector_rs_unavailable"] == 1
        assert summary.written > 0  # scan completed regardless
        cf = parse_candidate_file(json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")))
        assert all(c.market_cap_usd is None for c in cf.candidates)  # no provider → no cap

    def test_no_provider_leaves_cap_absent(self, tmp_path):
        universe = _universe(("MOMO", "NASDAQ", False))
        summary = _run(universe, _bulk({"MOMO": _uptrend()}), output_dir=tmp_path)
        assert summary.sector_counts == {}
        cf = parse_candidate_file(json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")))
        assert cf.candidates[0].market_cap_usd is None


class TestUsExpiresAt:
    def test_dst_summer_offset(self):
        assert us_expires_at("2026-07-10").endswith("-04:00")
        assert "20:00:00" in us_expires_at("2026-07-10")

    def test_winter_offset(self):
        assert us_expires_at("2026-01-15").endswith("-05:00")

    def test_close_scan_survives_until_the_next_trading_day_after_hours_close(self):
        # Friday close candidates are observations for Monday, not candidates that expire before
        # they can reach the next regular session.
        assert us_expires_at("2026-07-10", scan_mode="CLOSE") == (
            "2026-07-13T20:00:00-04:00"
        )

    def test_close_scan_skips_the_observed_independence_day_holiday(self):
        # 2026-07-03 is the observed closure for Saturday July 4.
        assert us_expires_at("2026-07-02", scan_mode="CLOSE") == (
            "2026-07-06T20:00:00-04:00"
        )
