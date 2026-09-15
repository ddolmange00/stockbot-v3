"""us_scan (U3b full-universe) + us_candidate_writer — stub end-to-end: universe→gates→scout→file.

Providers are injected (load_universe / fetch_bars) so this runs fully offline — no yfinance, no
NASDAQ files, no network. The written file is re-validated with the REAL ``parse_candidate_file``
(the same round-trip the writer runs before disk): the e2e asserts the actual consumer contract,
not a mock's opinion of it.
"""
from __future__ import annotations

import json
from dataclasses import replace
from datetime import UTC, date, datetime

import pytest

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.nasdaq_universe import NasdaqUniverse, UsSymbol
from stockbot.markets.us.sources.us_breadth_provider import UsBreadthDailyLedger
from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore
from stockbot.markets.us.sources.us_sector_provider import UsSectorMap, UsSectorRow
from stockbot.markets.us.sources.yf_bar_provider import BulkBarsResult
from stockbot.shared.contracts.candidate_schema import DataQuality, parse_candidate_file
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.instrument_evidence import ScanRunEvidence
from stockbot.shared.paths import us_market_ohlcv_cache_dir
from stockbot.strategies.us_candidate_writer import (
    UsCandidateWriterError,
    read_observed_trading_date,
    us_expires_at,
    us_target_session_date,
    write_us_candidate_file,
)
from stockbot.strategies.us_intraday import UsIntradayEvidence
from stockbot.strategies.us_scan import UsScanConfig, run_us_scan
from stockbot.strategies.us_scout import UsScoutThresholds

# Friday 2026-07-10 18:00 ET (22:00 UTC) — AFTER phase, latest completed session = same day.
_NOW = datetime(2026, 7, 10, 22, 0, tzinfo=UTC)
_CAL = UsTradingCalendar()
_LATEST = date(2026, 7, 10)
_INTRADAY_NOW = datetime(2026, 7, 10, 15, 0, tzinfo=UTC)  # 11:00 ET REGULAR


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


def _confirmed_swing_breakout() -> dict[str, float]:
    dates = _trading_dates(300)
    closes = [
        *[20.0 + index * (30.0 / 229) for index in range(230)],
        *[50.0 - index * (15.0 / 19) for index in range(1, 21)],
        *[35.0 + index * (20.0 / 19) for index in range(1, 21)],
        *[55.0 + index * (15.0 / 29) for index in range(1, 31)],
    ]
    return dict(zip(dates, closes, strict=True))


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


def _benchmark(n: int = 300):
    """결정론 SPY 대용 시계열 seam — 실 디스크 캐시(``data/state/us_spy_index_history.json``)를
    읽지 않게 해 이 모듈을 hermetic 하게 유지한다(S11-g 잔차 모멘텀 축 배선)."""
    closes = {d: 400.0 * (1.0005 ** i) for i, d in enumerate(_trading_dates(n))}
    return lambda: ("SPY", closes)


def _run(universe, bulk, config=None, output_dir=None, load_sectors=None):
    return run_us_scan(
        config or _config(),
        now=_NOW,
        output_dir=output_dir,
        load_universe=lambda: universe,
        fetch_bars=lambda _syms: bulk,
        load_sectors=load_sectors,
        calendar=_CAL,
        load_benchmark=_benchmark(),
    )


def _evidence(run_id: str, *, candidate_count: int) -> ScanRunEvidence:
    stamp = _NOW.isoformat()
    return ScanRunEvidence(
        scan_run_id=run_id,
        market="US",
        scan_profile="us_scan_v1",
        pit_cutoff=stamp,
        started_at=stamp,
        completed_at=stamp,
        generator_revision="git:test",
        universe_count=10,
        filtered_count=5,
        scout_count=2,
        candidate_count=candidate_count,
    )


def _sector_map(rows):
    """rows = (symbol, sector, market_cap_usd)."""
    return UsSectorMap(rows={
        s: UsSectorRow(symbol=s, sector=sec, market_cap_usd=cap, industry="ind")
        for s, sec, cap in rows
    })


class TestRunUsScanE2E:
    def test_regular_pass_enriches_bounded_shortlist_with_actual_intraday_types(self, tmp_path):
        universe = _universe(("LIVE", "NASDAQ", False), ("OTHER", "NYSE", False))
        bulk = _bulk({"LIVE": _flat(level=100.0), "OTHER": _flat(level=50.0)})
        seen = []

        def load_intraday(requests):
            seen.extend(requests)
            return {"LIVE": UsIntradayEvidence(
                symbol="LIVE",
                as_of="2026-07-10T10:59:00-04:00",
                open=103.0,
                last=106.0,
                session_high=106.5,
                session_low=102.5,
                volume=1_000_000.0,
                vwap=104.5,
                orb_high=103.5,
                orb_low=102.5,
                orb_high_15m=104.0,
                orb_low_15m=102.5,
                gap_pct=3.0,
                return_from_open_pct=2.912621,
                projected_rvol=2.5,
                near_session_high_pct=0.469484,
                completed_bars=90,
                bar_revision="us-intraday-kis-test",
            )}

        summary = run_us_scan(
            UsScanConfig(
                top_n=5,
                intraday_probe_top_n=1,
                intraday_top_n=5,
                min_adv_usd=1.0,
                min_price_usd=1.0,
            ),
            now=_INTRADAY_NOW,
            output_dir=tmp_path,
            load_universe=lambda: universe,
            fetch_bars=lambda _symbols: bulk,
            load_intraday=load_intraday,
            calendar=_CAL,
            load_benchmark=_benchmark(),
        )

        assert len(seen) == 1 and seen[0].symbol == "LIVE"
        assert summary.scan_mode == "INTRADAY"
        assert summary.intraday_requested == 1
        assert summary.intraday_loaded == 1
        assert summary.intraday_typed == 1
        assert summary.written == 1
        candidate = parse_candidate_file(json.loads(
            (tmp_path / "US_INTRADAY_2026-07-10.json").read_text(encoding="utf-8")
        )).candidates[0]
        # STR-3(2026-09-15): ``INTRADAY_MOMENTUM`` 유형은 단타 폐기와 함께 삭제됐다 —
        # 장중 코호트 유형은 갭 지속 하나다.
        assert candidate.candidate_types == ("GAP_FOLLOW",)
        assert candidate.capture_price == 106.0
        assert candidate.key_levels.vwap == 104.5
        assert candidate.key_levels.orb_high == 103.5
        assert candidate.key_levels.prior_close == 100.0
        assert candidate.candidate_evidence is not None
        assert candidate.candidate_evidence.origin == "US_INTRADAY_SCAN"
        assert candidate.candidate_evidence.missing_capabilities == ("premarket_bars",)
        assert any(
            source.source == "kis_overseas_minute" and source.health.value == "LIVE"
            for source in summary.scan_run_evidence.providers
        )

    def test_regular_intraday_provider_failure_keeps_daily_candidates(self, tmp_path):
        summary = run_us_scan(
            _config(),
            now=_INTRADAY_NOW,
            output_dir=tmp_path,
            load_universe=lambda: _universe(("MOMO", "NASDAQ", False)),
            fetch_bars=lambda _symbols: _bulk({"MOMO": _uptrend()}),
            load_intraday=lambda _requests: (_ for _ in ()).throw(RuntimeError("offline")),
            calendar=_CAL,
            load_benchmark=_benchmark(),
        )
        assert summary.written == 1
        assert summary.drop_reasons["intraday_provider_unavailable"] == 1
        assert summary.intraday_loaded == 0
        candidate = parse_candidate_file(json.loads(
            (tmp_path / "US_INTRADAY_2026-07-10.json").read_text(encoding="utf-8")
        )).candidates[0]
        assert "SWING_BREAKOUT" in candidate.candidate_types
        assert candidate.candidate_evidence.origin == "US_EOD_SCAN"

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
        # 완료봉 점프는 당일 gap/intraday 타입을 만들지 못한다. intraday_potential_score 는
        # U-A 이후 **완료봉 일중 잠재력 prior** 이며 여기서는 1-member 횡단면이라 중립 50.0 이다
        # (percentile_ranks 의 단일 멤버 규약) — 타입 부여와는 무관한 축이다.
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
            load_benchmark=_benchmark(),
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

    def test_completed_bar_atr_and_confirmed_swing_reach_the_candidate_contract(self, tmp_path):
        summary = _run(
            _universe(("SWING", "NASDAQ", False)),
            _bulk({"SWING": _confirmed_swing_breakout()}),
            output_dir=tmp_path,
        )
        assert summary.written == 1
        candidate = parse_candidate_file(
            json.loads(
                (tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")
            )
        ).candidates[0]
        assert candidate.atr_at_scan is not None and candidate.atr_at_scan > 0
        assert candidate.key_levels.support is not None
        assert 0 < candidate.key_levels.support < candidate.capture_price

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

    def test_sector_label_is_stamped_verbatim_and_blank_stays_absent(self, tmp_path):
        """DK-18 S4 후속: 계획 계층의 섹터 집중도 캡이 읽는 유일한 생산자 경로.

        공란 셀은 "UNKNOWN" 같은 합성 라벨이 아니라 부재로 남긴다 — 모르는 섹터를 한 버킷으로
        묶으면 무관한 종목들이 서로의 캡 슬롯을 먹는다.
        """
        universe, bulk, _ = self._nine()
        smap = _sector_map([
            *[(f"S{i}", "Energy", 1e9) for i in range(3)],
            *[(f"S{i}", "Finance", 1e9) for i in range(3, 6)],
            *[(f"S{i}", "  ", 1e9) for i in range(6, 9)],      # 공란 셀
        ])
        _run(universe, bulk, output_dir=tmp_path, load_sectors=lambda: smap)
        cf = parse_candidate_file(json.loads(
            (tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")
        ))
        by_symbol = {c.symbol: c.sector for c in cf.candidates}
        assert by_symbol, "expected typed candidates"
        for symbol, sector in by_symbol.items():
            expected = {0: "Energy", 1: "Finance", 2: None}[int(symbol[1:]) // 3]
            assert sector == expected, (symbol, sector)

    def test_no_sector_provider_leaves_the_label_absent(self, tmp_path):
        universe, bulk, _ = self._nine()
        _run(universe, bulk, output_dir=tmp_path)          # load_sectors 미주입
        cf = parse_candidate_file(json.loads(
            (tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")
        ))
        assert cf.candidates and all(c.sector is None for c in cf.candidates)
        raw = json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8"))
        # 부재 시 키 자체가 없다(구파일 byte 동일성 규약).
        assert all("sector" not in c for c in raw["candidates"])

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


class TestScanRunEvidence:
    """DK-4 2b: the US funnel is stamped into the candidate file with the SHARED KR contract."""

    def test_funnel_counts_are_stamped_and_monotonic(self, tmp_path):
        # MOMO types, FLAT does not, HALT is stale → every stage loses something.
        stale = dict.fromkeys(_trading_dates(250, end=date(2026, 6, 1)), 15.0)
        universe = _universe(
            ("MOMO", "NASDAQ", False), ("FLAT", "NYSE", False), ("HALT", "NASDAQ", False),
        )
        bulk = _bulk({"MOMO": _uptrend(), "FLAT": _flat(), "HALT": stale}, empty=("GONE",))
        summary = _run(universe, bulk, output_dir=tmp_path)

        cf = parse_candidate_file(json.loads(
            (tmp_path / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")
        ))
        ev = cf.scan_run_evidence
        assert ev is not None
        assert ev.market == "US" and ev.scan_profile == "us_scan_v1"
        assert ev.scan_run_id == cf.provenance.run_id == summary.run_id
        assert ev.universe_count == summary.universe_size == 3
        assert ev.filtered_count == summary.liquidity_passed == 2
        assert ev.scout_count == summary.typed == 1
        assert ev.candidate_count == summary.written == len(cf.candidates) == 1
        assert ev.universe_count >= ev.filtered_count >= ev.scout_count
        assert ev.pit_cutoff == _NOW.isoformat()
        assert summary.scan_run_evidence == ev

    def test_stage_drops_become_reject_receipts(self, tmp_path):
        stale = dict.fromkeys(_trading_dates(250, end=date(2026, 6, 1)), 15.0)
        universe = _universe(
            ("MOMO", "NASDAQ", False), ("FLAT", "NYSE", False),
            ("HALT", "NASDAQ", False), ("PENNY", "NYSE", False),
        )
        bulk = _bulk(
            {"MOMO": _uptrend(), "FLAT": _flat(), "HALT": stale, "PENNY": _flat(level=0.4)},
            empty=("GONE",), failed_batches=1,
        )
        summary = _run(universe, bulk, output_dir=tmp_path)
        ev = summary.scan_run_evidence
        receipts = {(r.stage, r.reason_code): r.count for r in ev.rejects}

        assert receipts[("DATA_QUALITY", "STALE")] == 1              # HALT
        assert receipts[("DATA_QUALITY", "MISSING_BARS")] == 1       # GONE (yfinance dropped it)
        assert receipts[("LIQUIDITY", "PRICE_BELOW_MIN")] == 1       # PENNY
        assert receipts[("SCOUT_SCORE", "NOT_PASSED")] == 1          # FLAT typed nothing
        # batch-level counters must never masquerade as symbol drops (unit mixing)
        assert summary.drop_reasons["yf_failed_batches"] == 1
        assert all("BATCH" not in code for _stage, code in receipts)
        assert all(r.count > 0 for r in ev.rejects)

    def test_top_n_cut_is_a_ranking_receipt(self, tmp_path):
        rows = [(f"S{i}", "NASDAQ", False) for i in range(3)]
        bars = {f"S{i}": _uptrend(start=10.0 + i, step=1.03) for i in range(3)}
        config = UsScanConfig(
            thresholds=UsScoutThresholds(trend_pctile=0.0),
            top_n=2, min_adv_usd=1.0, min_price_usd=1.0,
        )
        summary = _run(_universe(*rows), _bulk(bars), config=config, output_dir=tmp_path)
        ev = summary.scan_run_evidence
        assert ev.scout_count == 3 and ev.candidate_count == 2
        assert ("RANKING", "TOP_N_CUT", 1) in [
            (r.stage, r.reason_code, r.count) for r in ev.rejects
        ]

    def test_stale_provider_is_projected_as_degraded_health_with_coverage(self, tmp_path):
        stale = dict.fromkeys(_trading_dates(250, end=date(2026, 6, 1)), 15.0)
        universe = _universe(("MOMO", "NASDAQ", False), ("HALT", "NASDAQ", False))
        summary = _run(universe, _bulk({"MOMO": _uptrend(), "HALT": stale}), output_dir=tmp_path)
        yf = summary.scan_run_evidence.providers[0]
        assert yf.source == "yfinance"
        assert yf.health.value == "STALE"                 # WARN 파일은 LIVE 라고 말하지 않는다
        assert yf.coverage == 0.5                         # 2개 중 1개만 신선한 완료봉
        assert "stale=1" in yf.blank_reason
        assert yf.revision == "bars:yfinance:2026-07-10"

    def test_healthy_provider_is_live_with_full_coverage(self, tmp_path):
        summary = _run(
            _universe(("MOMO", "NASDAQ", False)), _bulk({"MOMO": _uptrend()}), output_dir=tmp_path
        )
        yf = summary.scan_run_evidence.providers[0]
        assert yf.health.value == "LIVE" and yf.coverage == 1.0 and yf.blank_reason is None
        # sector 미주입 = 미주장. 역행 강도 축(S11-g)은 **항상** 영수증을 남긴다 — 축이 죽어도
        # "오늘 리더가 없었다"와 "못 쟀다"가 구분돼야 하기 때문이다(여기선 이력 부족 = EMPTY).
        sources = [p.source for p in summary.scan_run_evidence.providers]
        # 시장 내부지표(W4-P0c)도 **항상** 영수증을 남긴다 — 같은 이유다(여기선 표본 1종목 =
        # EMPTY). 순서는 조립 순서 그대로: yfinance → (sector) → factor → breadth → (intraday).
        assert sources == ["yfinance", "us_factor_momentum", "us_market_breadth"]

    def test_sector_provider_health_is_live_or_broken_not_silent(self, tmp_path):
        rows = [(f"S{i}", "NASDAQ", False) for i in range(9)]
        universe = _universe(*rows)
        bulk = _bulk({f"S{i}": _uptrend() for i in range(9)})
        smap = _sector_map([(f"S{i}", ["X", "Y", "Z"][i // 3], 1e9 * (i + 1)) for i in range(9)])

        ok = _run(universe, bulk, output_dir=tmp_path, load_sectors=lambda: smap)
        sector = ok.scan_run_evidence.providers[1]
        assert sector.source == "nasdaq_screener" and sector.health.value == "LIVE"
        assert sector.coverage == 1.0

        def boom():
            raise OSError("cloudflare 403")

        broken_dir = tmp_path / "broken"
        failed = _run(universe, bulk, output_dir=broken_dir, load_sectors=boom)
        sector = failed.scan_run_evidence.providers[1]
        assert sector.health.value == "BROKEN"
        assert sector.error_code == "US_SECTOR_PROVIDER_UNAVAILABLE"

    def test_reruns_of_the_same_pass_produce_identical_evidence_except_run_id(self, tmp_path):
        universe = _universe(("MOMO", "NASDAQ", False), ("FLAT", "NYSE", False))
        bulk = _bulk({"MOMO": _uptrend(), "FLAT": _flat()})
        first = _run(universe, bulk, output_dir=tmp_path).scan_run_evidence.to_dict()
        second = _run(universe, bulk, output_dir=tmp_path / "again").scan_run_evidence.to_dict()
        first.pop("scan_run_id")
        second.pop("scan_run_id")
        assert first == second

    def test_desk_reader_serves_the_funnel_the_scan_produced(self, tmp_path):
        """생산자→소비자 결선: 스캔이 각인한 수치를 데스크 리더가 그대로 낸다(키 계약 실검증)."""
        from stockbot.surface.dashboard.us_observe_reader import UsObserveReader

        universe = _universe(("MOMO", "NASDAQ", False), ("FLAT", "NYSE", False))
        summary = _run(universe, _bulk({"MOMO": _uptrend(), "FLAT": _flat()}), output_dir=tmp_path)
        state = UsObserveReader(tmp_path).state(now=_NOW)

        assert state["scan_evidence_status"] == "VALID"
        assert state["scan_run_evidence"] == summary.scan_run_evidence.to_dict()
        assert state["scan_run_evidence"]["candidate_count"] == state["count"]

    def test_aborted_scan_stamps_no_evidence(self, tmp_path):
        summary = _run(NasdaqUniverse(symbols=(), counts={}), _bulk({}), output_dir=tmp_path)
        assert summary.scan_run_evidence is None  # 파일 자체가 없으므로 근거도 없다


class TestUsWriterEvidenceDiscipline:
    def test_writer_rejects_a_foreign_run_id(self, tmp_path):
        evidence = _evidence("someone-elses-run", candidate_count=0)
        with pytest.raises(UsCandidateWriterError, match="scan_run_id"):
            write_us_candidate_file(
                [], output_dir=tmp_path, trading_date="2026-07-10", scan_mode="CLOSE",
                data_quality=DataQuality(status="OK", provider="yfinance", stale_symbols=()),
                run_id="this-run", scan_run_evidence=evidence,
            )

    def test_written_row_count_overrides_a_stale_candidate_count(self, tmp_path):
        evidence = _evidence("this-run", candidate_count=7)  # caller estimate, 0 rows written
        dest, _ = write_us_candidate_file(
            [], output_dir=tmp_path, trading_date="2026-07-10", scan_mode="CLOSE",
            data_quality=DataQuality(status="OK", provider="yfinance", stale_symbols=()),
            run_id="this-run", scan_run_evidence=evidence,
        )
        cf = parse_candidate_file(json.loads(dest.read_text(encoding="utf-8")))
        assert cf.scan_run_evidence.candidate_count == 0

    def test_omitted_evidence_keeps_the_old_file_shape(self, tmp_path):
        dest, _ = write_us_candidate_file(
            [], output_dir=tmp_path, trading_date="2026-07-10", scan_mode="CLOSE",
            data_quality=DataQuality(status="OK", provider="yfinance", stale_symbols=()),
        )
        doc = json.loads(dest.read_text(encoding="utf-8"))
        assert "scan_run_evidence" not in doc              # 구 파일과 동일 형태
        assert parse_candidate_file(doc).scan_run_evidence is None


class TestHistoryWriteThrough:
    """스캔이 이미 받은 벌크의 per-date 영속(신규 네트워크 0) — 없으면 횡단면이 프로세스와 함께 증발."""

    def _store(self, tmp_path):
        return UsMarketOhlcvStore(us_market_ohlcv_cache_dir(tmp_path / "state"), calendar=_CAL)

    def test_bulk_is_persisted_per_completed_session(self, tmp_path):
        store = self._store(tmp_path)
        summary = run_us_scan(
            _config(), now=_NOW, output_dir=tmp_path / "candidates",
            load_universe=lambda: _universe(("MOMO", "NASDAQ", False), ("FLAT", "NYSE", False)),
            fetch_bars=lambda _syms: _bulk({"MOMO": _uptrend(), "FLAT": _flat()}),
            calendar=_CAL, history_store=store,
            load_benchmark=_benchmark(),
        )
        assert summary.written == 1                    # 후보 산출은 그대로
        assert summary.history_counts["dates_written"] == 300
        assert summary.history_counts["rows_written"] == 600
        # 게이트에서 탈락한 종목(FLAT: 셋업 없음)도 원장에는 남는다 — 원장은 후보가 아니라
        # 그날의 횡단면 전체이고, 그게 forward 측정의 표본이다.
        series = store.close_series(["MOMO", "FLAT"])
        assert len(series["FLAT"]) == 300
        assert store.load_cached_trading_days(limit=1) == [_LATEST.strftime("%Y%m%d")]

    def test_second_scan_same_session_adds_no_new_date(self, tmp_path):
        store = self._store(tmp_path)
        run_kwargs = {
            "now": _NOW,
            "output_dir": tmp_path / "candidates",
            "load_universe": lambda: _universe(("MOMO", "NASDAQ", False)),
            "fetch_bars": lambda _syms: _bulk({"MOMO": _uptrend()}),
            "calendar": _CAL,
            "history_store": store,
            "load_benchmark": _benchmark(),
        }
        run_us_scan(_config(), **run_kwargs)
        again = run_us_scan(_config(), **run_kwargs)
        assert again.history_counts["dates_written"] == 0
        assert again.history_counts["dates_existing"] == 300

    def test_symbols_are_keyed_by_the_canonical_listing_symbol(self, tmp_path):
        store = self._store(tmp_path)
        universe = NasdaqUniverse(
            symbols=(
                UsSymbol(
                    symbol="BRK.A", yf_symbol="BRK-A", exchange="NYSE",
                    is_etf=False, security_name="Berkshire",
                ),
            ),
            counts={"raw": 1, "kept": 1},
        )
        run_us_scan(
            _config(), now=_NOW, output_dir=tmp_path / "candidates",
            load_universe=lambda: universe,
            fetch_bars=lambda _syms: _bulk({"BRK-A": _uptrend()}),
            calendar=_CAL, history_store=store,
            load_benchmark=_benchmark(),
        )
        assert len(store.close_series(["BRK.A"])["BRK.A"]) == 300
        assert store.close_series(["BRK-A"])["BRK-A"] == ()

    def test_store_failure_is_fail_soft_and_never_eats_the_candidate_file(self, tmp_path):
        class _Broken:
            def write_through(self, *_args, **_kwargs):
                raise OSError("disk full")

        summary = run_us_scan(
            _config(), now=_NOW, output_dir=tmp_path,
            load_universe=lambda: _universe(("MOMO", "NASDAQ", False)),
            fetch_bars=lambda _syms: _bulk({"MOMO": _uptrend()}),
            calendar=_CAL, history_store=_Broken(),
            load_benchmark=_benchmark(),
        )
        assert summary.written == 1
        assert (tmp_path / "US_CLOSE_2026-07-10.json").exists()
        assert summary.drop_reasons["history_store_unavailable"] == 1
        assert summary.history_counts == {}
        # 심볼 드롭이 아니므로 퍼널 receipt 에는 절대 들어가지 않는다(단위 혼합 금지).
        stages = {r.reason_code for r in summary.scan_run_evidence.rejects}
        assert "HISTORY_STORE_UNAVAILABLE" not in stages

    def test_stale_degraded_pass_aborts_before_history_or_candidate_publish(
        self, tmp_path
    ):
        """A7ⓐ — 열화 판정이 ``failed_batches`` 하나뿐이면 stale 붕괴 패스를 못 잡는다.

        실측(2026-08-18): batch 실패 0 인데 stale 6,143/6,174 — yfinance 가 **성공적으로** 낡은
        봉을 돌려주는 모드다. 그 패스가 2y 를 깊게 백필하면 원장은 불변이라 그 구간이 소수 심볼로
        영구 고착된다.
        """
        stale = dict.fromkeys(_trading_dates(300, end=date(2026, 6, 1)), 15.0)
        # 유니버스 5종 중 1종만 신선 = quality 통과율 0.2 < 0.5(열화), 배치 실패는 0.
        universe = _universe(
            ("MOMO", "NASDAQ", False), ("S1", "NASDAQ", False), ("S2", "NASDAQ", False),
            ("S3", "NASDAQ", False), ("S4", "NASDAQ", False),
        )
        bulk = _bulk({
            "MOMO": _uptrend(), "S1": stale, "S2": stale, "S3": stale, "S4": stale,
        })
        store = self._store(tmp_path)
        summary = run_us_scan(
            _config(), now=_NOW, output_dir=tmp_path / "candidates",
            load_universe=lambda: universe,
            fetch_bars=lambda _syms: bulk,
            calendar=_CAL, history_store=store,
            load_benchmark=_benchmark(),
        )

        assert summary.drop_reasons.get("yf_failed_batches", 0) == 0   # 구 트리거는 침묵
        assert summary.quality_passed == 1 and summary.universe_size == 5
        # 절반 미만 품질 커버리지는 정상 스캔이 아니라 소스 사고다. 원장·후보 모두 미발행해
        # 다음 정상 패스의 복구 기회와 기존 스냅샷을 보존한다.
        assert summary.drop_reasons["low_quality_coverage_abort"] == 1
        assert summary.history_counts == {}
        assert store.load_cached_trading_days() == []
        assert summary.written == 0
        assert summary.output_path is None

    def test_clean_pass_still_backfills_the_full_history(self, tmp_path):
        """열화 트리거가 정상 패스를 잡아채지 않는다(백필 회귀 방지)."""
        universe = _universe(("MOMO", "NASDAQ", False), ("FLAT", "NYSE", False))
        store = self._store(tmp_path)
        summary = run_us_scan(
            _config(), now=_NOW, output_dir=tmp_path / "candidates",
            load_universe=lambda: universe,
            fetch_bars=lambda _syms: _bulk({"MOMO": _uptrend(), "FLAT": _flat()}),
            calendar=_CAL, history_store=store,
            load_benchmark=_benchmark(),
        )
        assert summary.history_counts["dates_written"] == 300
        assert summary.history_counts["dates_deferred"] == 0

    def test_outage_pass_persists_nothing_at_all(self, tmp_path):
        """quality 0 = 데이터 사고 — 후보도 원장도 만들지 않는다(구 순서는 원장을 먼저 썼다)."""
        stale = dict.fromkeys(_trading_dates(300, end=date(2026, 6, 1)), 15.0)
        store = self._store(tmp_path)
        summary = run_us_scan(
            _config(), now=_NOW, output_dir=tmp_path / "candidates",
            load_universe=lambda: _universe(("S1", "NASDAQ", False)),
            fetch_bars=lambda _syms: _bulk({"S1": stale}),
            calendar=_CAL, history_store=store,
            load_benchmark=_benchmark(),
        )
        assert summary.drop_reasons["no_quality_bars_abort"] == 1
        assert summary.history_counts == {}
        assert store.load_cached_trading_days() == []

    def test_no_store_keeps_the_scan_byte_identical(self, tmp_path):
        summary = _run(
            _universe(("MOMO", "NASDAQ", False)), _bulk({"MOMO": _uptrend()}),
            output_dir=tmp_path,
        )
        assert summary.history_counts == {}
        assert summary.written == 1
        # 원장 파일(US_YYYYMMDD.json)은 하나도 만들어지지 않는다 — 주입 없으면 부작용 0.
        assert list(tmp_path.glob("US_2*.json")) == []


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


class TestUsTargetSessionStamp:
    """W1-fix: CLOSE 관측은 **다음 세션용**이다 — 파일명=관측일 · payload trading_date=대상 세션.

    수리 전: writer 가 관측일을 ``trading_date`` 로 찍어 러너 등록 게이트
    (``cf.trading_date == today``)가 관측 당일 AFTER 에만 열렸고, 그 pending 은 ET 자정
    reap 으로 사라져 다음 정규장 pending 이 구조적으로 0 이었다(2026-09-05 실측).
    """

    def test_target_session_is_the_next_trading_day_only_for_close(self):
        # 2026-09-04 = Friday, 2026-09-07 = Labor Day (first Monday of September).
        assert us_target_session_date("2026-09-04", scan_mode="CLOSE") == "2026-09-08"
        assert us_target_session_date("2026-07-10", scan_mode="CLOSE") == "2026-07-13"
        assert us_target_session_date("2026-09-04", scan_mode="PREMARKET") == "2026-09-04"
        assert us_target_session_date("2026-09-04", scan_mode="INTRADAY") == "2026-09-04"

    def test_expiry_and_stamp_share_one_source(self):
        """만료일과 대상 세션이 갈라지면 "유효한데 등록될 수 없는" 사각이 다시 생긴다."""
        for mode in ("PREMARKET", "INTRADAY", "CLOSE"):
            expires = us_expires_at("2026-09-04", scan_mode=mode)
            assert expires.startswith(us_target_session_date("2026-09-04", scan_mode=mode))

    def test_close_file_is_named_by_observation_and_stamped_for_the_next_session(
        self, tmp_path,
    ):
        dest, _ = write_us_candidate_file(
            [], output_dir=tmp_path, trading_date="2026-09-04", scan_mode="CLOSE",
            data_quality=DataQuality(status="OK", provider="yfinance", stale_symbols=()),
        )
        assert dest.name == "US_CLOSE_2026-09-04.json"   # 파일명 = 관측일(소비자 관례 불변)
        doc = json.loads(dest.read_text(encoding="utf-8"))
        assert doc["trading_date"] == "2026-09-08"       # 러너·모듈 게이트가 읽는 대상 세션
        assert doc["observed_trading_date"] == "2026-09-04"
        assert doc["expires_at"] == "2026-09-08T20:00:00-04:00"
        assert read_observed_trading_date(doc) == "2026-09-04"
        # 계약 파서는 미지 루트 키를 무시한다 — 구 소비자 무영향.
        assert parse_candidate_file(doc).trading_date == "2026-09-08"

    @pytest.mark.parametrize("mode", ["PREMARKET", "INTRADAY"])
    def test_same_day_modes_are_unchanged(self, mode, tmp_path):
        dest, _ = write_us_candidate_file(
            [], output_dir=tmp_path, trading_date="2026-09-04", scan_mode=mode,
            data_quality=DataQuality(status="OK", provider="yfinance", stale_symbols=()),
        )
        doc = json.loads(dest.read_text(encoding="utf-8"))
        assert dest.name == f"US_{mode}_2026-09-04.json"
        assert doc["trading_date"] == "2026-09-04"
        assert doc["observed_trading_date"] == "2026-09-04"

    def test_old_files_without_the_key_fall_back_to_trading_date(self):
        """구 산출(2026-09-05 이전)은 ``trading_date`` 가 곧 관측일이다."""
        assert read_observed_trading_date({"trading_date": "2026-08-01"}) == "2026-08-01"
        assert read_observed_trading_date({}) is None


# ── DK-18 S4: 스캔 폭 knob 의 env 승격(기본값 불변) ─────────────────────────────


class TestScanWidthEnvKnobs:
    """폭 상한 4종이 env 로 열려 있고 기본값은 그대로임을 고정한다(값 변경은 owner 판단).

    실측(2026-09-02 US_PREMARKET): 후보 25 = 스윙 슬리브 20 + 이벤트 슬리브 5 라 **top_n 이 아니라
    swing 상한이 바인딩**했다. top_n 만 올리면 폭이 30 에서 포화하므로 슬리브 상한도 env 다.
    """

    def _build(self, env):
        from stockbot.app.us_scan_runner import build_config
        from stockbot.shared.utils.env_loader import Settings

        return build_config(Settings(env, "<test>"))

    def test_defaults_are_unchanged_by_the_env_promotion(self):
        config = self._build({})
        assert (config.top_n, config.swing_top_n, config.event_top_n) == (25, 20, 5)
        assert (config.intraday_probe_top_n, config.intraday_top_n) == (10, 5)

    def test_each_width_knob_is_env_overridable(self):
        config = self._build({
            "US_SCAN_TOP_N": "60",
            "US_SCAN_SWING_TOP_N": "50",
            "US_SCAN_EVENT_TOP_N": "8",
            "US_SCAN_INTRADAY_TOP_N": "9",
            "US_SCAN_INTRADAY_PROBE_TOP_N": "12",
        })
        assert (config.top_n, config.swing_top_n, config.event_top_n) == (60, 50, 8)
        assert (config.intraday_probe_top_n, config.intraday_top_n) == (12, 9)

    def test_a_nonsense_width_fails_loud_instead_of_emptying_the_scan(self):
        with pytest.raises(ValueError, match="swing_top_n"):
            self._build({"US_SCAN_SWING_TOP_N": "0"})
        with pytest.raises(SystemExit, match="US_SCAN_TOP_N"):
            self._build({"US_SCAN_TOP_N": "wide"})

    def test_sleeve_caps_bind_before_top_n(self):
        """슬리브 상한이 top_n 보다 먼저 자른다 — knob 간 우선순위 고정."""
        from stockbot.strategies.us_scan import _select_strategy_top_k

        class _R:
            def __init__(self, symbol, types, score):
                self.symbol = symbol
                self.candidate_types = types
                self.context_score = score
                self.swing_score = score
                self.event_score = score
                self.intraday_score = score

        results = [_R(f"S{i}", ("SWING_TREND",), 100 - i) for i in range(30)]
        config = UsScanConfig(top_n=25, swing_top_n=20)
        bound_by_sleeve = _select_strategy_top_k(results, config)
        assert len(bound_by_sleeve.selected) == 20   # top_n 25 가 아니라 20
        # 어느 상한이 잘랐는지 카운터로 분리된다(quant 감사 U-7 — 구 코드는 둘 다 top_n_cut).
        assert bound_by_sleeve.sleeve_cap_cut == 10 and bound_by_sleeve.top_n_cut == 0
        assert bound_by_sleeve.no_sleeve_type == 0
        bound_by_top_n = _select_strategy_top_k(results, UsScanConfig(
            top_n=25, swing_top_n=30,
        ))
        assert len(bound_by_top_n.selected) == 25    # 슬리브를 열면 top_n 이 바인딩
        assert bound_by_top_n.sleeve_cap_cut == 0 and bound_by_top_n.top_n_cut == 5

        # 어느 슬리브 타입에도 없는 결과는 "상한에 잘린 것"이 아니라 선별 대상 밖이다.
        mixed = [*results[:5], _R("X", ("UNKNOWN_TYPE",), 99)]
        no_sleeve = _select_strategy_top_k(mixed, UsScanConfig(top_n=25, swing_top_n=30))
        assert no_sleeve.no_sleeve_type == 1 and no_sleeve.sleeve_cap_cut == 0


# ── U-A: 분봉 예산은 "저변동 상위"가 아니라 "일중 잠재력 상위"에게 간다 ────────────────


def _narrow_uptrend_bars() -> tuple[DailyBar, ...]:
    """모멘텀·52주 근접이 최상위인 **저변동** 종목 — 구 정렬키(context_score)의 승자."""
    return _bars(_uptrend())


def _wide_range_bars(level: float = 50.0, range_pct: float = 0.12) -> tuple[DailyBar, ...]:
    """일중 레인지(ATR%)와 마지막 세션 RVOL 이 최상위인 종목 — 새 정렬키의 승자.

    종가는 잔잔히 진동시켜 모멘텀·52주 근접(=context_score)을 일부러 낮게 둔다: 구 정렬키라면
    절대 분봉을 못 받는 종목이 새 정렬키로는 1순위여야 한다.
    """
    dates = _trading_dates(300)
    rows = []
    for index, day in enumerate(dates):
        close = level * (1.0 + 0.002 * (index % 3 - 1))
        rows.append(DailyBar(
            date=day,
            open=close,
            high=close * (1.0 + range_pct / 2),
            low=close * (1.0 - range_pct / 2),
            close=close,
            # REGULAR 패스의 품질 게이트는 **직전 완료세션**까지 자른다(오늘 봉은 미완료). 그래서
            # 거래량 급증은 마지막 두 봉에 둬야 잘린 뒤에도 RVOL 로 남는다.
            volume=1_000_000.0 if index < len(dates) - 2 else 5_000_000.0,
        ))
    return tuple(rows)


def _low_only_bars(base: tuple[DailyBar, ...], *, low_factor: float) -> tuple[DailyBar, ...]:
    """저가만 낮춘 사본 — 종가·고가·거래량이 같아 랭킹 계열(모멘텀·52주·저변동·ADV)은 불변이고
    ATR14 만 커진다. 일중 prior 가 랭킹을 못 건드린다는 뮤테이션 락의 입력."""
    return tuple(replace(bar, low=bar.close * low_factor) for bar in base)


class TestIntradayShortlistSelection:
    def _regular_scan(
        self, universe, bulk, *, probe_top_n, output_dir, load_intraday, trend_pctile=70.0,
    ):
        return run_us_scan(
            UsScanConfig(
                thresholds=UsScoutThresholds(trend_pctile=trend_pctile),
                top_n=25,
                intraday_probe_top_n=probe_top_n,
                intraday_top_n=5,
                min_adv_usd=1.0,
                min_price_usd=1.0,
            ),
            now=_INTRADAY_NOW,
            output_dir=output_dir,
            load_universe=lambda: universe,
            fetch_bars=lambda _symbols: bulk,
            load_intraday=load_intraday,
            calendar=_CAL,
            load_benchmark=_benchmark(),
        )

    def test_minute_budget_goes_to_the_range_leader_not_the_low_vol_leader(self, tmp_path):
        """근본 수리 지점: 구 코드는 context_score 순이라 CALM(저변동)이 유일한 분봉 대상이었다."""
        universe = _universe(("CALM", "NASDAQ", False), ("RANGY", "NASDAQ", False))
        bulk = BulkBarsResult(
            bars={"CALM": _narrow_uptrend_bars(), "RANGY": _wide_range_bars()},
            requested=2, returned=2, empty_symbols=(), failed_batches=0,
        )
        seen = []

        def load_intraday(requests):
            seen.extend(requests)
            return {}

        summary = self._regular_scan(
            universe, bulk, probe_top_n=1, output_dir=tmp_path,
            load_intraday=load_intraday,
        )
        assert [request.symbol for request in seen] == ["RANGY"]
        # 구 정렬키였다면 CALM 이 갔다 — context_score 우열은 그대로 CALM 이 위다(랭킹 무변경).
        [shortlisted] = summary.intraday_shortlist
        assert shortlisted["symbol"] == "RANGY"
        assert shortlisted["rank"] == 1
        assert shortlisted["intraday_prior"] > 50.0
        assert shortlisted["low_vol_pctile"] is not None

    def test_budget_cut_and_shortlist_receipt_are_durable(self, tmp_path):
        universe = _universe(("CALM", "NASDAQ", False), ("RANGY", "NASDAQ", False))
        bulk = BulkBarsResult(
            bars={"CALM": _narrow_uptrend_bars(), "RANGY": _wide_range_bars()},
            requested=2, returned=2, empty_symbols=(), failed_batches=0,
        )
        summary = self._regular_scan(
            universe, bulk, probe_top_n=1, output_dir=tmp_path,
            load_intraday=lambda _requests: {}, trend_pctile=0.0,
        )
        # 예산에 잘려 분봉을 못 받은 종목 수가 영수증으로 남는다(예산 knob 판단의 근거).
        assert summary.drop_reasons["intraday_not_shortlisted"] == 1
        receipts = {
            (r.stage, r.reason_code): r.count for r in summary.scan_run_evidence.rejects
        }
        assert receipts[("INTRADAY_SHORTLIST", "MINUTE_BUDGET_CUT")] == 1
        # 선택 근거는 후보 파일까지 durable — 요약은 프로세스와 함께 사라진다.
        candidates = parse_candidate_file(json.loads(
            (tmp_path / "US_INTRADAY_2026-07-10.json").read_text(encoding="utf-8")
        )).candidates
        rangy = next(c for c in candidates if c.symbol == "RANGY")
        [vote] = [v for v in rangy.engine_votes if v["engine"] == "US_INTRADAY_SHORTLIST"]
        assert vote["shortlist_rank"] == 1 and vote["family"] == "intraday"
        # vote pctile 은 기존 vote 들과 같은 소수 2자리 규약, 후보 필드는 4자리 clamp.
        assert vote["pctile"] == pytest.approx(rangy.intraday_potential_score, abs=0.01)
        calm = next(c for c in candidates if c.symbol == "CALM")
        assert all(v["engine"] != "US_INTRADAY_SHORTLIST" for v in calm.engine_votes)

    def test_shortlisted_non_candidate_leaves_only_the_aggregate_receipt(self, tmp_path):
        """알려진 경계: 후보 파일은 **선별된 후보만** 담는다는 계약이라, 분봉을 받았지만 어떤
        셋업 타입도 못 얻은 종목의 per-symbol 선택 근거는 파일에 남지 않는다. 집계 영수증
        (MINUTE_BUDGET_CUT / SOURCE_UNAVAILABLE / BELOW_THRESHOLDS)만 남으며, per-symbol 기록의
        소유자는 U-D 의 ``us_intraday_evidence-<date>.jsonl`` 관측 원장이다. 이 락은 그 경계를
        숨기지 않고 고정한다."""
        universe = _universe(("CALM", "NASDAQ", False), ("RANGY", "NASDAQ", False))
        bulk = BulkBarsResult(
            bars={"CALM": _narrow_uptrend_bars(), "RANGY": _wide_range_bars()},
            requested=2, returned=2, empty_symbols=(), failed_batches=0,
        )
        summary = self._regular_scan(
            universe, bulk, probe_top_n=1, output_dir=tmp_path,
            load_intraday=lambda _requests: {},
        )
        assert [row["symbol"] for row in summary.intraday_shortlist] == ["RANGY"]
        candidates = parse_candidate_file(json.loads(
            (tmp_path / "US_INTRADAY_2026-07-10.json").read_text(encoding="utf-8")
        )).candidates
        assert [c.symbol for c in candidates] == ["CALM"]  # RANGY 는 untyped → 파일 밖
        receipts = {
            (r.stage, r.reason_code): r.count for r in summary.scan_run_evidence.rejects
        }
        assert receipts[("INTRADAY_ENRICHMENT", "SOURCE_UNAVAILABLE")] == 1

    def test_minute_bars_that_miss_the_thresholds_are_counted_not_silent(self, tmp_path):
        """"분봉은 받았는데 임계에 몇 개가 걸렸나"가 사후 확인 가능해야 한다(U-A 관측 구멍)."""
        universe = _universe(("RANGY", "NASDAQ", False))
        bulk = BulkBarsResult(
            bars={"RANGY": _wide_range_bars()}, requested=1, returned=1,
            empty_symbols=(), failed_batches=0,
        )
        quiet = UsIntradayEvidence(
            symbol="RANGY", as_of="2026-07-10T10:59:00-04:00",
            open=50.0, last=50.1, session_high=50.4, session_low=49.8, volume=100_000.0,
            vwap=50.0, orb_high=50.2, orb_low=49.9, orb_high_15m=50.3, orb_low_15m=49.8,
            gap_pct=0.1, return_from_open_pct=0.2, projected_rvol=0.4,
            near_session_high_pct=0.6, completed_bars=90, bar_revision="us-intraday-quiet",
        )
        summary = self._regular_scan(
            universe, bulk, probe_top_n=1, output_dir=tmp_path,
            load_intraday=lambda _requests: {"RANGY": quiet},
        )
        assert summary.intraday_loaded == 1 and summary.intraday_typed == 0
        receipts = {
            (r.stage, r.reason_code): r.count for r in summary.scan_run_evidence.rejects
        }
        assert receipts[("INTRADAY_ENRICHMENT", "BELOW_THRESHOLDS")] == 1
        assert ("INTRADAY_ENRICHMENT", "SOURCE_UNAVAILABLE") not in receipts

    def test_provider_gap_and_threshold_miss_are_separate_receipts(self, tmp_path):
        universe = _universe(("CALM", "NASDAQ", False), ("RANGY", "NASDAQ", False))
        bulk = BulkBarsResult(
            bars={"CALM": _narrow_uptrend_bars(), "RANGY": _wide_range_bars()},
            requested=2, returned=2, empty_symbols=(), failed_batches=0,
        )
        summary = self._regular_scan(
            universe, bulk, probe_top_n=2, output_dir=tmp_path,
            load_intraday=lambda _requests: {},
        )
        receipts = {
            (r.stage, r.reason_code): r.count for r in summary.scan_run_evidence.rejects
        }
        assert receipts[("INTRADAY_ENRICHMENT", "SOURCE_UNAVAILABLE")] == 2
        assert ("INTRADAY_ENRICHMENT", "BELOW_THRESHOLDS") not in receipts
        assert ("INTRADAY_SHORTLIST", "MINUTE_BUDGET_CUT") not in receipts


class TestIntradayPriorDoesNotMoveTheRanking:
    """뮤테이션 락: ATR14 만 바꿔도 최종 후보·순위·랭킹 점수는 byte-identical 이다."""

    def _run_close(self, low_factor, output_dir):
        base_a = _bars(_uptrend())
        base_b = _bars(_confirmed_swing_breakout())
        base_c = _eod_event_bars()
        universe = _universe(
            ("AAA", "NASDAQ", False), ("BBB", "NASDAQ", False), ("CCC", "NYSE", False),
        )
        bulk = BulkBarsResult(
            bars={
                "AAA": _low_only_bars(base_a, low_factor=low_factor),
                "BBB": _low_only_bars(base_b, low_factor=low_factor),
                "CCC": base_c,
            },
            requested=3, returned=3, empty_symbols=(), failed_batches=0,
        )
        summary = _run(universe, bulk, output_dir=output_dir)
        rows = parse_candidate_file(json.loads(
            (output_dir / "US_CLOSE_2026-07-10.json").read_text(encoding="utf-8")
        )).candidates
        return summary, rows

    def test_ranking_is_byte_identical_while_the_prior_moves(self, tmp_path):
        _tight, tight_rows = self._run_close(0.995, tmp_path / "tight")
        _wide, wide_rows = self._run_close(0.80, tmp_path / "wide")

        def ranking_view(rows):
            return [
                (
                    r.symbol, r.rank, r.context_score, r.swing_context_score,
                    r.candidate_types,
                    r.engine_family_scores.trend, r.engine_family_scores.risk,
                    r.engine_family_scores.volume, r.engine_family_scores.level,
                    r.engine_family_scores.event, r.engine_family_scores.liquidity,
                )
                for r in rows
            ]

        assert ranking_view(tight_rows) == ranking_view(wide_rows)
        # 그런데 prior 는 실제로 움직였다 — 락이 "아무 것도 안 바뀌어서" 통과한 게 아니다.
        tight_prior = {r.symbol: r.intraday_potential_score for r in tight_rows}
        wide_prior = {r.symbol: r.intraday_potential_score for r in wide_rows}
        assert tight_prior != wide_prior


class TestSelectedSectorMix:
    """U-E: 선별 코호트의 섹터 편중은 **관측**한다 — 선별을 바꾸지 않는다."""

    def test_sector_mix_is_counted_and_selection_is_unchanged(self, tmp_path):
        universe = _universe(
            ("SW1", "NASDAQ", False), ("SW2", "NASDAQ", False), ("EV1", "NYSE", False),
        )
        bulk = BulkBarsResult(
            bars={
                "SW1": _bars(_uptrend()),
                "SW2": _bars(_confirmed_swing_breakout()),
                "EV1": _eod_event_bars(),
            },
            requested=3, returned=3, empty_symbols=(), failed_batches=0,
        )
        smap = _sector_map([
            ("SW1", "Energy", 1e10), ("SW2", "Energy", 2e10), ("EV1", "", 3e10),
        ])
        config = UsScanConfig(
            thresholds=UsScoutThresholds(trend_pctile=0.0),
            top_n=25, min_adv_usd=1.0, min_price_usd=1.0,
        )
        without = _run(universe, bulk, config=config, output_dir=tmp_path / "a")
        with_sectors = _run(
            universe, bulk, config=config, output_dir=tmp_path / "b",
            load_sectors=lambda: smap,
        )
        assert with_sectors.selected_sector_counts["top_sector"] == "Energy"
        assert with_sectors.selected_sector_counts["top_sector_count"] == 2
        assert with_sectors.selected_sector_counts["distinct_sectors"] == 1
        assert with_sectors.selected_sector_counts["unlabeled"] == 1
        assert with_sectors.selected_sector_counts["by_sector"] == {"Energy": 2}
        # 카운터는 선별을 바꾸지 않는다(차단 아님).
        assert without.written == with_sectors.written
        assert without.selected_sector_counts["labeled"] == 0
        assert without.selected_sector_counts["unlabeled"] == without.written


# --------------------------------------------------------------------------- #
# S11-g: 역행 강도(잔차 모멘텀) 배선 + US 후보 등급
# --------------------------------------------------------------------------- #
_FACTOR_SESSIONS = 450   # 잔차 창 need = 252+21+126+2 = 401 세션 + 여유


def _factor_dates(n: int = _FACTOR_SESSIONS) -> list[str]:
    """잔차 창(401 세션)을 덮는 달력 — 모듈 기본 창(381 세션)으로는 축이 구조적으로 무랭크다."""
    days = _CAL.trading_days_between(date(2024, 1, 2), _LATEST)
    return [d.strftime("%Y%m%d") for d in days[-n:]]


def _factor_market(dates: list[str]) -> dict[str, float]:
    """상승·하락일이 번갈아 오는 시장 시계열 — 하락일 파티션 표본이 실제로 쌓인다."""
    closes, level = {}, 400.0
    for index, day in enumerate(dates):
        level *= 1.004 if index % 2 == 0 else 0.9965
        closes[day] = level
    return closes


def _factor_panel(dates: list[str], count: int = 22) -> dict[str, tuple[DailyBar, ...]]:
    """시장을 따라가되 종목마다 다른 idio drift — 횡단면에 분산이 생겨 리더/래거드가 갈린다."""
    panel: dict[str, tuple[DailyBar, ...]] = {}
    for k in range(count):
        rows, level = [], 20.0 + k
        for index, day in enumerate(dates):
            level *= (1.004 if index % 2 == 0 else 0.9965) * (
                1.0 + (k - count // 2) * 0.0002
                + (0.0005 if (index + k) % 5 == 0 else -0.0004)
            )
            rows.append(DailyBar(
                date=day, open=level * 0.99, high=level * 1.01, low=level * 0.98,
                close=level, volume=1_000_000.0,
            ))
        panel[f"F{k:02d}"] = tuple(rows)
    return panel


def _factor_scan(tmp_path, *, benchmark=None, count=22, top_n=30):
    dates = _factor_dates()
    panel = _factor_panel(dates, count)
    universe = _universe(*[(sym, "NASDAQ", False) for sym in panel])
    bulk = BulkBarsResult(
        bars=panel, requested=len(panel), returned=len(panel),
        empty_symbols=(), failed_batches=0,
    )
    config = UsScanConfig(
        thresholds=UsScoutThresholds(trend_pctile=0.0),
        top_n=top_n, swing_top_n=top_n, event_top_n=top_n,
        min_adv_usd=1.0, min_price_usd=1.0,
    )
    summary = run_us_scan(
        config,
        now=_NOW,
        output_dir=tmp_path,
        load_universe=lambda: universe,
        fetch_bars=lambda _syms: bulk,
        calendar=_CAL,
        load_benchmark=(
            benchmark if benchmark is not None else (lambda: ("SPY", _factor_market(dates)))
        ),
    )
    written = parse_candidate_file(json.loads(
        (tmp_path / f"US_CLOSE_{summary.trading_date}.json").read_text(encoding="utf-8")
    ))
    return summary, written


def _string_tags(candidate) -> list[str]:
    return [v for v in candidate.engine_votes if isinstance(v, str)]


class TestResidualMomentumWiring:
    """역행 강도 축이 후보 파일까지 관통하되 **랭킹은 손대지 않는다**(가중 0)."""

    def test_tags_and_provenance_land_in_engine_votes(self, tmp_path):
        summary, written = _factor_scan(tmp_path)
        assert summary.factor_counts["rated"] == 22
        assert summary.factor_counts["down_rated"] == 22
        assert summary.factor_counts["COUNTER_TREND_LEADER"] > 0
        tagged = [c for c in written.candidates if "COUNTER_TREND_LEADER" in _string_tags(c)]
        assert tagged, "역행 리더 태그가 후보 파일에 하나도 실리지 않았다"
        row = next(
            v for v in tagged[0].engine_votes
            if isinstance(v, dict) and v.get("engine") == "US_RESIDUAL_MOMENTUM"
        )
        # provenance 는 "리더가 아님"과 "표본이 없어 못 쟀음"을 구분할 값을 함께 싣는다.
        assert row["family"] == "residual_momentum"      # FAMILY_WEIGHTS 에 없는 키 = 가중 0
        assert row["down_days_n"] > 0 and row["down_pctile"] is not None

    def test_factor_source_evidence_is_stamped_into_the_funnel_receipt(self, tmp_path):
        _summary, written = _factor_scan(tmp_path)
        evidence = {p.source: p for p in written.scan_run_evidence.providers}
        factor = evidence["us_factor_momentum"]
        assert factor.health.value == "LIVE" and factor.coverage == 1.0
        assert "residual22:down22" in factor.revision
        assert "contractrank_ic_spearman/21/NEXT_OPEN_TO_CLOSE" in factor.revision

    def test_a_dead_benchmark_is_broken_evidence_not_a_silent_absence(self, tmp_path):
        summary, written = _factor_scan(tmp_path, benchmark=lambda: (None, None))
        factor = {
            p.source: p for p in written.scan_run_evidence.providers
        }["us_factor_momentum"]
        assert factor.health.value == "BROKEN"
        assert factor.error_code == "US_FACTOR_BENCHMARK_UNAVAILABLE"
        assert summary.factor_counts["rated"] == 0     # 카운터는 남는다(관측 자체가 사실)
        assert not any(_string_tags(c) for c in written.candidates)

    def test_tag_attachment_does_not_move_ranking_or_plan_coordinates(self, tmp_path):
        """뮤테이션 락: 축이 살아 있든(태그 부착) 죽어 있든 선별·순위·좌표는 byte-identical."""
        def _spine(document):
            return [
                {
                    "symbol": c.symbol, "rank": c.rank,
                    "context_score": c.context_score,
                    "intraday_potential_score": c.intraday_potential_score,
                    "swing_context_score": c.swing_context_score,
                    "candidate_types": c.candidate_types,
                    "engine_family_scores": c.engine_family_scores.to_dict(),
                    "key_levels": c.key_levels.to_dict(),
                    "risk_flags": c.risk_flags,
                    "atr_at_scan": c.atr_at_scan,
                    "capture_price": c.capture_price,
                }
                for c in document.candidates
            ]

        _live, with_axis = _factor_scan(tmp_path / "live")
        _dead, without_axis = _factor_scan(tmp_path / "dead", benchmark=lambda: (None, None))
        assert _spine(with_axis) == _spine(without_axis)
        # 그런데 태그는 실제로 달라야 한다(대조군이 공허하지 않다는 증명).
        assert any(_string_tags(c) for c in with_axis.candidates)
        assert not any(_string_tags(c) for c in without_axis.candidates)


class TestUsCandidateGrade:
    """US 후보 등급 — 못 잰 축은 ``axes_missing`` 이고 0 점이 아니다(원칙 D)."""

    def test_grade_is_stamped_with_honest_axis_coverage(self, tmp_path):
        _summary, written = _factor_scan(tmp_path)
        grades = [c.candidate_grade for c in written.candidates]
        assert all(g is not None for g in grades)
        for grade in grades:
            # 검색식 층·지지 confluence cohort 는 미장에 생산자가 없다 → 결측(0 점 아님).
            assert set(grade.axes_missing) >= {"SCREENER_HIT", "SUPPORT_CONFLUENCE"}
            assert "SCREENER_HIT" not in grade.axes_hit
            assert grade.basis == "UNMEASURED_PRIOR"
            assert grade.measurement_contract.horizon_days == 21
            assert grade.measurement_contract.basis == "NEXT_OPEN_TO_CLOSE"
        # 잔차 rating 이 있으면 리더십 축은 **결측이 아니다**(적중 또는 미적중).
        assert all("LEADERSHIP" not in g.axes_missing for g in grades)
        leaders = [
            c for c in written.candidates
            if {"RESIDUAL_MOMENTUM_LEADER", "COUNTER_TREND_LEADER"} & set(_string_tags(c))
        ]
        assert leaders and all(
            "LEADERSHIP" in c.candidate_grade.axes_hit for c in leaders
        )

    def test_a_dead_factor_axis_leaves_leadership_missing_not_failed(self, tmp_path):
        _summary, written = _factor_scan(tmp_path, benchmark=lambda: (None, None))
        for candidate in written.candidates:
            assert "LEADERSHIP" in candidate.candidate_grade.axes_missing
            assert "LEADERSHIP" not in candidate.candidate_grade.axes_hit


class TestIntradayShortlistReceiptSink:
    """분봉 예산 영수증이 fetch **전에** 호출자에게 넘어간다(원장 행 각인용)."""

    def test_receipt_is_available_to_the_minute_fetch_closure(self, tmp_path):
        universe = _universe(("LIVE", "NASDAQ", False), ("OTHER", "NYSE", False))
        bulk = _bulk({"LIVE": _flat(level=100.0), "OTHER": _flat(level=50.0)})
        sink: dict[str, dict] = {}
        seen_at_fetch: list[dict] = []

        def load_intraday(requests):
            seen_at_fetch.append({s: dict(row) for s, row in sink.items()})
            return {}

        run_us_scan(
            UsScanConfig(
                top_n=5, intraday_probe_top_n=1, intraday_top_n=5,
                min_adv_usd=1.0, min_price_usd=1.0,
            ),
            now=_INTRADAY_NOW,
            output_dir=tmp_path,
            load_universe=lambda: universe,
            fetch_bars=lambda _symbols: bulk,
            load_intraday=load_intraday,
            calendar=_CAL,
            load_benchmark=_benchmark(),
            shortlist_receipt_out=sink,
        )
        assert len(seen_at_fetch) == 1
        row = next(iter(seen_at_fetch[0].values()))
        assert row["rank"] == 1
        assert "intraday_prior" in row and "low_vol_pctile" in row


class TestMarketBreadthWiring:
    """시장 내부지표(W4-P0c) 배선 — 생산자가 만든 값이 **후보 파일과 일 원장까지** 실제로 간다.

    §3-O: 생산자만 만들고 끝내지 않는다. 여기서 잠그는 계약은 세 가지다.
      ① 소비자가 읽는 키(``provenance.market_context.breadth``)를 이 패스가 실제로 생산하는가
      ② 그 값이 랭킹·후보 행에 **한 바이트도** 영향을 주지 않는가(가중 0)
      ③ 축이 죽어도 스캔은 살아남고 사유가 남는가
    """

    _SESSIONS = 300

    def _panel_universe(self, n_up: int = 13, n_down: int = 12):
        rows = [(f"U{i}", "NASDAQ", False) for i in range(n_up)]
        rows += [(f"D{i}", "NYSE", False) for i in range(n_down)]
        return _universe(*rows)

    def _panel_bulk(self, n_up: int = 13, n_down: int = 12):
        bars = {
            f"U{i}": _uptrend(self._SESSIONS, start=10.0 + i, step=1.01)
            for i in range(n_up)
        }
        bars.update({
            f"D{i}": _uptrend(self._SESSIONS, start=500.0 + i, step=0.995)
            for i in range(n_down)
        })
        return _bulk(bars)

    def _run_panel(self, tmp_path, *, ledger=None, store=None):
        return run_us_scan(
            _config(), now=_NOW, output_dir=tmp_path / "candidates",
            load_universe=lambda: self._panel_universe(),
            fetch_bars=lambda _syms: self._panel_bulk(),
            calendar=_CAL,
            history_store=store,
            breadth_ledger=ledger,
            load_benchmark=_benchmark(),
        )

    def test_market_context_is_produced_into_the_candidate_file(self, tmp_path):
        store = UsMarketOhlcvStore(
            us_market_ohlcv_cache_dir(tmp_path / "state"), calendar=_CAL
        )
        summary = self._run_panel(tmp_path, store=store)

        payload = json.loads(
            (tmp_path / "candidates" / "US_CLOSE_2026-07-10.json").read_text("utf-8")
        )
        mc = payload["provenance"]["market_context"]
        assert mc["market"] == "US"
        assert mc["asof_session"] == "2026-07-10"
        assert mc["blank_reason"] is None
        breadth = mc["breadth"]
        # 계산된 사실: 13 종목 상승 · 12 종목 하락(직전 종가 대비)이고 분모가 함께 실린다.
        assert breadth["session"] == "20260710"
        assert (breadth["advances"], breadth["declines"]) == (13, 12)
        assert breadth["member_count"] == 25
        assert breadth["above_ma200_pct"] is not None
        assert breadth["above_ma200_counted"] == 25
        assert breadth["high_low_window"] == 252
        # 판정 계약은 **결과를 보기 전에** 동결된 그 계약이다(정산기가 나중에 고르지 못한다).
        assert mc["measurement_contract"]["min_observations"] == 250
        # 계보 = 실제로 값을 먹인 재료(원장 재판독이 아니라 이 패스의 벌크).
        assert mc["data_sources"]["breadth_internals"] == "scan_bulk"
        assert summary.breadth_counts["members"] == 25

    def test_the_evidence_receipt_carries_the_axis_health(self, tmp_path):
        summary = self._run_panel(tmp_path)
        breadth = next(
            p for p in summary.scan_run_evidence.providers
            if p.source == "us_market_breadth"
        )
        assert breadth.health.value == "LIVE"
        assert breadth.blank_reason is None
        assert "contract" in breadth.revision

    def test_daily_ledger_row_is_appended_once_and_never_overwritten(self, tmp_path):
        ledger = UsBreadthDailyLedger(tmp_path / "state" / "us_breadth_daily.json")
        self._run_panel(tmp_path, ledger=ledger)
        rows = ledger.load()
        assert list(rows) == ["20260710"]
        assert rows["20260710"]["advances"] == 13
        assert rows["20260710"]["panel_source"] == "scan_bulk"
        first = ledger.path.read_text("utf-8")

        self._run_panel(tmp_path, ledger=ledger)   # 같은 세션 재실행
        assert ledger.path.read_text("utf-8") == first   # 불변(첫 기록만 유효)

    def test_ranking_and_rows_are_byte_identical_with_and_without_the_axis(self, tmp_path):
        """가중 0 락 — breadth 를 끄고 켠 두 파일의 **후보 행**이 바이트 동일해야 한다."""
        wired = self._run_panel(tmp_path / "wired")
        plain = json.loads(
            (tmp_path / "wired" / "candidates" / "US_CLOSE_2026-07-10.json")
            .read_text("utf-8")
        )
        assert plain["provenance"]["market_context"] is not None
        assert wired.written > 0

        # market_context 만 걷어낸 파일과 후보 배열이 동일한지(랭킹·점수·등급 전부).
        no_axis_dir = tmp_path / "no_axis"
        no_axis_dir.mkdir(parents=True)
        dest, _run_id = write_us_candidate_file(
            [],
            output_dir=no_axis_dir,
            trading_date="2026-07-10",
            scan_mode="CLOSE",
            data_quality=DataQuality(status="OK", provider="yfinance"),
            run_id=plain["provenance"]["run_id"],
            pit_cutoff=_NOW.isoformat(),
        )
        # 미주입 = 키 자체가 없다(None 을 실어 구 파일과 달라지지 않는다).
        assert "market_context" not in json.loads(dest.read_text("utf-8"))["provenance"]
        # 시장 전체 값이 후보별 축(regime family score)으로 새지 않는다.
        assert {c["engine_family_scores"]["regime"] for c in plain["candidates"]} == {0.0}

    def test_a_dead_axis_leaves_a_reason_and_never_eats_the_candidate_file(self, tmp_path):
        """seam 을 갖추지 않은 store 주입 = 관측 축 사고. 후보 파일은 그대로 나온다."""
        class _NoPanelSeam:
            def write_through(self, *_args, **_kwargs):
                raise OSError("disk full")

        summary = self._run_panel(tmp_path, store=_NoPanelSeam())
        assert summary.written > 0
        assert (tmp_path / "candidates" / "US_CLOSE_2026-07-10.json").exists()
        assert summary.drop_reasons["breadth_unavailable"] == 1
        # 심볼 드롭이 아니므로 퍼널 receipt 에는 들어가지 않는다(단위 혼합 금지).
        assert "BREADTH_UNAVAILABLE" not in {
            r.reason_code for r in summary.scan_run_evidence.rejects
        }
        payload = json.loads(
            (tmp_path / "candidates" / "US_CLOSE_2026-07-10.json").read_text("utf-8")
        )
        assert "market_context" not in payload["provenance"]

    def test_sub_min_members_is_empty_not_a_fabricated_zero(self, tmp_path):
        """표본 미달은 '시장 폭 0' 이 아니라 EMPTY + 사유다."""
        summary = _run(
            _universe(("MOMO", "NASDAQ", False)), _bulk({"MOMO": _uptrend()}),
            output_dir=tmp_path,
        )
        breadth = next(
            p for p in summary.scan_run_evidence.providers
            if p.source == "us_market_breadth"
        )
        assert breadth.health.value == "EMPTY"
        assert "SUB_MIN_MEMBERS" in breadth.blank_reason
        payload = json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text("utf-8"))
        assert payload["provenance"]["market_context"]["breadth"] is None
        assert summary.breadth_counts == {"sessions": 253, "members": 0}


class TestSec8kEventAxis:
    """W11-A 8-K 사건유형 축 — 생산자(EDGAR FTS 색인) → 스캔 seam → 후보 파일 provenance.

    잠그는 계약 4개:
      ① 읽는 키를 생산자가 실제로 쓴다(색인 파일을 provider 로 만들어 end-to-end 로 통과)
      ② look-ahead 락 — 아직 관측 불가한 제출(보수 상한 basis 미도래)은 스캔에 보이지 않는다
      ③ 가중 0 — 축을 끄고 켠 두 파일의 **후보 행이 바이트 동일**하다(rank/score 무접촉)
      ④ 사건 0건도 빈 배열이 아니라 **사유 문자열**로 말한다
    """

    _SESSIONS = 300

    def _universe_rows(self):
        return _universe(("U0", "NASDAQ", False), ("U1", "NASDAQ", False),
                         ("D0", "NYSE", False), ("D1", "NYSE", False))

    def _bulk_rows(self):
        bars = {
            "U0": _uptrend(self._SESSIONS, start=10.0, step=1.01),
            "U1": _uptrend(self._SESSIONS, start=11.0, step=1.01),
            "D0": _uptrend(self._SESSIONS, start=500.0, step=0.995),
            "D1": _uptrend(self._SESSIONS, start=501.0, step=0.995),
        }
        return _bulk(bars)

    @staticmethod
    def _page(rows):
        """efts 응답 형상(실 fixture 와 같은 키) — 페이지 1장."""
        return {
            "hits": {
                "total": {"value": len(rows), "relation": "eq"},
                "hits": [
                    {"_source": {
                        "adsh": row["adsh"],
                        "ciks": [row["cik"]],
                        "file_date": row["file_date"],
                        "form": "8-K",
                        "root_forms": ["8-K"],
                        "display_names": [f"{row['name']} ({row['ticker']}) (CIK {row['cik']})"],
                        "items": row["items"],
                    }}
                    for row in rows
                ],
            }
        }

    def _build_index(self, state_dir, rows):
        """provider 로 durable 색인을 실제로 만든다(네트워크 0 · fetch_json 주입)."""
        from stockbot.markets.us.sources.us_edgar_fts import (
            EdgarFtsConfig,
            load_us_8k_event_index,
            refresh_us_8k_event_index,
        )

        by_date: dict[str, list] = {}
        for row in rows:
            by_date.setdefault(row["file_date"], []).append(row)

        def fetch(url: str):
            date_token = url.split("startdt=")[1].split("&")[0]
            return self._page(by_date.get(date_token, []))

        result = refresh_us_8k_event_index(
            state_dir, now=_NOW, lookback_days=2,
            config=EdgarFtsConfig(fetch_json=fetch),
        )
        assert result["status"] in {"OK", "PARTIAL"}
        return load_us_8k_event_index(state_dir)

    def _run(self, tmp_path, *, event_index=None, out="candidates"):
        return run_us_scan(
            _config(), now=_NOW, output_dir=tmp_path / out,
            load_universe=self._universe_rows,
            fetch_bars=lambda _syms: self._bulk_rows(),
            calendar=_CAL,
            load_benchmark=_benchmark(),
            event_index=event_index,
        )

    @staticmethod
    def _payload(tmp_path, out="candidates"):
        return json.loads(
            (tmp_path / out / "candidates" / "US_CLOSE_2026-07-10.json").read_text("utf-8")
            if (tmp_path / out / "candidates").exists()
            else (tmp_path / out / "US_CLOSE_2026-07-10.json").read_text("utf-8")
        )

    def test_axis_lands_on_file_level_provenance_end_to_end(self, tmp_path):
        index = self._build_index(tmp_path / "state", [{
            "adsh": "0000000123-26-000001", "cik": 123, "file_date": "2026-07-09",
            "ticker": "U0", "name": "Acme Corp", "items": ["2.02"],
        }])
        self._run(tmp_path, event_index=index)

        axis = self._payload(tmp_path)["provenance"]["sec_8k_event"]
        row = next(r for r in axis["rows"] if r["symbol"] == "U0")
        assert row["event_types"] == ["2.02"]
        assert row["event_labels"] and row["risk_levels"]
        # basis = 보수 상한(제출일 22:00 ET) — 경과시간이 실제보다 짧게 보인다는 사실을 함께 싣는다.
        assert row["filed_at_basis"] == "FILE_DATE_DISSEMINATION_CLOSE_BOUND"
        assert row["filed_at_utc"] == "2026-07-10T02:00:00Z"
        assert axis["decision_weight"] == 0.0 and axis["analysis_unit"] == "SYMBOL_EVENT"
        assert axis["blank_reason"] is None
        assert axis["candidates_checked"] > 0

    def test_a_filing_that_is_not_observable_yet_never_reaches_the_scan(self, tmp_path):
        """오늘(ET) 제출은 보수 상한(오늘 22:00 ET)이 아직 안 지났다 = 관측 불가."""
        index = self._build_index(tmp_path / "state", [{
            "adsh": "0000000123-26-000002", "cik": 123, "file_date": "2026-07-10",
            "ticker": "U0", "name": "Acme Corp", "items": ["1.01"],
        }])
        self._run(tmp_path, event_index=index)

        axis = self._payload(tmp_path)["provenance"]["sec_8k_event"]
        assert axis["rows"] == []
        assert "관측가능한 8-K 제출이 없다" in axis["blank_reason"]

    def test_candidate_rows_are_byte_identical_with_and_without_the_axis(self, tmp_path):
        """가중 0 락 — 축이 rank·score·등급·사이징 입력을 한 바이트도 바꾸지 않는다."""
        index = self._build_index(tmp_path / "state", [{
            "adsh": "0000000123-26-000001", "cik": 123, "file_date": "2026-07-09",
            "ticker": "U0", "name": "Acme Corp", "items": ["2.02"],
        }])
        wired = self._run(tmp_path, event_index=index, out="wired")
        plain = self._run(tmp_path, event_index=None, out="plain")
        assert wired.written == plain.written > 0

        wired_doc = self._payload(tmp_path, "wired")
        plain_doc = self._payload(tmp_path, "plain")
        # run_id 는 패스마다 새로 나는 신원값이라 정규화하고 나머지 전량을 바이트 비교한다.
        def _rows(doc):
            text = json.dumps(doc["candidates"], ensure_ascii=False, sort_keys=True)
            return text.replace(doc["provenance"]["run_id"], "RUN")

        assert _rows(wired_doc) == _rows(plain_doc)
        # 미주입 = 키 자체가 없다(None 을 실어 구 파일과 달라지지 않는다).
        assert "sec_8k_event" not in plain_doc["provenance"]
        assert wired_doc["provenance"]["sec_8k_event"]["rows"]

    def test_a_broken_index_leaves_a_reason_and_never_eats_the_candidate_file(self, tmp_path):
        # 색인 행이 계약 형상을 벗어난 경우(판독기가 int 로 읽는 CIK 가 문자열) — 관측 축의
        # 사고가 후보 생산을 죽이지 않는다는 fail-soft red line.
        summary = self._run(tmp_path, event_index={"days": {"2026-07-09": {"rows": [{
            "symbols": ["U0"], "pit_observable_at_utc": "2026-07-09T00:00:00Z",
            "cik": "not-an-int", "accession": "x", "event_types": ["2.02"],
        }]}}})

        payload = self._payload(tmp_path)
        assert summary.written > 0 and payload["candidates"]
        axis = payload["provenance"]["sec_8k_event"]
        assert axis["rows"] == [] and "실패" in axis["blank_reason"]
        assert summary.drop_reasons["sec_8k_event_unavailable"] == 1
