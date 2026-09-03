"""us_scan (U3b full-universe) + us_candidate_writer — stub end-to-end: universe→gates→scout→file.

Providers are injected (load_universe / fetch_bars) so this runs fully offline — no yfinance, no
NASDAQ files, no network. The written file is re-validated with the REAL ``parse_candidate_file``
(the same round-trip the writer runs before disk): the e2e asserts the actual consumer contract,
not a mock's opinion of it.
"""
from __future__ import annotations

import json
from datetime import UTC, date, datetime

import pytest
from trade.shared.contracts.candidate_schema import DataQuality, parse_candidate_file
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.contracts.instrument_evidence import ScanRunEvidence
from trade.shared.paths import us_market_ohlcv_cache_dir
from trade.shared.us_calendar import UsTradingCalendar

from us_trade.observe.providers.nasdaq_universe import NasdaqUniverse, UsSymbol
from us_trade.observe.providers.us_ohlcv_history_store import UsMarketOhlcvStore
from us_trade.observe.providers.us_sector_provider import UsSectorMap, UsSectorRow
from us_trade.observe.providers.yf_bar_provider import BulkBarsResult
from us_trade.observe.us_candidate_writer import (
    UsCandidateWriterError,
    us_expires_at,
    write_us_candidate_file,
)
from us_trade.observe.us_intraday import UsIntradayEvidence
from us_trade.observe.us_scan import UsScanConfig, run_us_scan
from us_trade.observe.us_scout import UsScoutThresholds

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
        assert candidate.candidate_types == ("GAP_FOLLOW", "INTRADAY_MOMENTUM")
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
        assert len(summary.scan_run_evidence.providers) == 1  # sector 미주입 = 미주장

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
        from dashboard.us_observe_reader import UsObserveReader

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


# ── DK-18 S4: 스캔 폭 knob 의 env 승격(기본값 불변) ─────────────────────────────


class TestScanWidthEnvKnobs:
    """폭 상한 4종이 env 로 열려 있고 기본값은 그대로임을 고정한다(값 변경은 owner 판단).

    실측(2026-09-02 US_PREMARKET): 후보 25 = 스윙 슬리브 20 + 이벤트 슬리브 5 라 **top_n 이 아니라
    swing 상한이 바인딩**했다. top_n 만 올리면 폭이 30 에서 포화하므로 슬리브 상한도 env 다.
    """

    def _build(self, env):
        from trade.shared.utils.env_loader import Settings

        from us_trade.infra.us_scan_runner import build_config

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
        from us_trade.observe.us_scan import _select_strategy_top_k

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
