"""스캔 펀넬 오케스트레이터 end-to-end 테스트 (Phase 1-B).

BarProvider seam을 fake로 주입 → 네트워크 0, 휴장에도 전 펀넬 통합 검증.
데이터소스 배선(라이브 KIS)은 월요일 probe 후 별도(같은 seam 구현).
"""
from __future__ import annotations

from datetime import UTC
from datetime import datetime as DateTime
from pathlib import Path

import pytest

from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.app.scan.scan_orchestrator import (
    BarProvider,
    DailyHistoryProvider,
    run_scan,
)
from stockbot.learning.measurement.factor_snapshot import FactorSnapshot
from stockbot.learning.measurement.reject_tracker.models import Gate, GateResult
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.scanner_models import BarData
from stockbot.shared.utils.atomic_json import read_json
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay
from stockbot.surface.surface_export import build_candidates_section

TDATE = "2026-06-01"
NOW_ISO = "2026-06-01T08:30:00+09:00"  # 장전 스캔 시각(forward window 기준점)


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
    capabilities = frozenset({"daily_bars", "daily_history"})  # SCAN-2 Protocol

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


def test_run_scan_stamps_shared_evidence_identity_for_downstream_consumers(tmp_path: Path):
    rep = run_scan(
        FakeProvider({"005930": _bar("005930")}),
        "KR",
        "PREMARKET",
        TDATE,
        tmp_path,
        run_id="scan-fixed-1",
        scan_profile="premarket_daily",
        now_iso="2026-07-30T00:00:00+00:00",
    )

    data = read_json(rep.path)
    scan = data["scan_run_evidence"]
    candidate = data["candidates"][0]["candidate_evidence"]

    assert scan["scan_run_id"] == rep.run_id == "scan-fixed-1"
    assert scan["providers"][0]["source"] == "fake"
    assert scan["providers"][0]["health"] == "LIVE"
    assert scan["candidate_count"] == rep.candidate_count == 1
    assert candidate["candidate_id"] == "scan-fixed-1:005930"
    assert candidate["scan_run_id"] == scan["scan_run_id"]
    assert candidate["selection_rank"] == data["candidates"][0]["rank"]


def test_scan_persists_exact_specialist_history_as_candidate_chart_identity(tmp_path: Path):
    history = (
        DailyBar("20260528", 9800, 10000, 9700, 9900, 800_000),
        DailyBar("20260529", 9900, 10100, 9800, 10000, 1_000_000),
    )

    class _History:
        def get_daily_history(self, symbol: str, trading_date: str):
            assert (symbol, trading_date) == ("005930", TDATE)
            return history

    chart_store = ChartSeriesStore(tmp_path / "observe")
    rep = run_scan(
        FakeProvider({"005930": _bar("005930")}),
        "KR", "PREMARKET", TDATE, tmp_path / "candidates",
        run_id="scan-chart-identity", scan_profile="premarket_daily",
        now_iso="2026-06-01T00:00:00+00:00",
        daily_history_provider=_History(),
        chart_series_store=chart_store,
    )

    candidate = read_json(rep.path)["candidates"][0]["candidate_evidence"]
    series = chart_store.load("KR", "005930", "1d")

    assert series is not None
    assert candidate["bar_revision"] == series.bar_set_id
    assert [bar.date for bar in series.bars] == ["2026-05-28", "2026-05-29"]


def test_scan_chart_write_deep_refetches_history_without_changing_funnel_input(tmp_path: Path):
    """DK-2: 차트 기록은 lookback override 로 깊게 재조회하되 funnel(신호) 입력은 기본 호출 그대로."""
    funnel_history = (
        DailyBar("20260528", 9800, 10000, 9700, 9900, 800_000),
        DailyBar("20260529", 9900, 10100, 9800, 10000, 1_000_000),
    )
    deep_history = (
        DailyBar("20260525", 9500, 9700, 9400, 9600, 700_000),
        DailyBar("20260526", 9600, 9800, 9500, 9700, 750_000),
        DailyBar("20260527", 9700, 9900, 9600, 9800, 760_000),
        *funnel_history,
    )

    class _DeepHistory:
        def __init__(self) -> None:
            self.lookbacks: list[int | None] = []

        def get_daily_history(self, symbol: str, trading_date: str, *, lookback_days=None):
            self.lookbacks.append(lookback_days)
            return deep_history if lookback_days is not None else funnel_history

    history_provider = _DeepHistory()
    chart_store = ChartSeriesStore(tmp_path / "observe")
    rep = run_scan(
        FakeProvider({"005930": _bar("005930")}),
        "KR", "PREMARKET", TDATE, tmp_path / "candidates",
        run_id="scan-chart-deep", scan_profile="premarket_daily",
        now_iso="2026-06-01T00:00:00+00:00",
        daily_history_provider=history_provider,
        chart_series_store=chart_store,
    )

    series = chart_store.load("KR", "005930", "1d")
    assert series is not None
    assert len(series.bars) == len(deep_history), "차트는 deep 재조회 시계열로 기록된다"
    # funnel 은 기본 lookback(None), 차트 기록만 1,100 override 로 호출됐다.
    assert None in history_provider.lookbacks
    assert 1_100 in history_provider.lookbacks
    # candidate identity 는 실제 기록된(깊은) 시리즈를 가리킨다.
    candidate = read_json(rep.path)["candidates"][0]["candidate_evidence"]
    assert candidate["bar_revision"] == series.bar_set_id


def test_scan_keeps_candidate_when_only_deep_display_chart_is_invalid(tmp_path: Path):
    funnel_history = (
        DailyBar("20260528", 9800, 10000, 9700, 9900, 800_000),
        DailyBar("20260529", 9900, 10100, 9800, 10000, 1_000_000),
    )
    invalid_deep = (
        DailyBar("20240718", 2000, 2020, 2000, 2025, 13_479),
        *funnel_history,
    )

    class _DeepHistory:
        def get_daily_history(self, symbol: str, trading_date: str, *, lookback_days=None):
            return invalid_deep if lookback_days is not None else funnel_history

    chart_store = ChartSeriesStore(tmp_path / "observe")
    rep = run_scan(
        FakeProvider({"005930": _bar("005930")}),
        "KR", "PREMARKET", TDATE, tmp_path / "candidates",
        run_id="scan-invalid-display-chart", scan_profile="premarket_daily",
        now_iso="2026-06-01T00:00:00+00:00",
        daily_history_provider=_DeepHistory(),
        chart_series_store=chart_store,
    )

    candidate = read_json(rep.path)["candidates"][0]["candidate_evidence"]
    assert rep.candidate_count == 1
    assert chart_store.load("KR", "005930", "1d") is None
    assert "chart_series" in candidate["missing_capabilities"]
    assert candidate["rejects"] == [{
        "stage": "CHART_SERIES",
        "reason_code": "CHART_OHLC_RANGE_IMPOSSIBLE",
        "count": 1,
    }]


def test_scan_keeps_candidate_when_display_chart_persistence_fails(tmp_path: Path):
    history = (
        DailyBar("20260528", 9800, 10000, 9700, 9900, 800_000),
        DailyBar("20260529", 9900, 10100, 9800, 10000, 1_000_000),
    )

    class _History:
        def get_daily_history(self, _symbol, _trading_date, *, lookback_days=None):
            return history

    class _BrokenChartStore:
        def save(self, _series):
            raise OSError("disk unavailable")

    rep = run_scan(
        FakeProvider({"005930": _bar("005930")}),
        "KR", "PREMARKET", TDATE, tmp_path / "candidates",
        run_id="scan-chart-store-failure", scan_profile="premarket_daily",
        now_iso="2026-06-01T00:00:00+00:00",
        daily_history_provider=_History(),
        chart_series_store=_BrokenChartStore(),
    )

    candidate = read_json(rep.path)["candidates"][0]["candidate_evidence"]
    assert rep.candidate_count == 1
    assert candidate["bar_revision"] == "fake:005930:2026-06-01"
    assert "chart_series" in candidate["missing_capabilities"]
    assert candidate["rejects"] == [{
        "stage": "CHART_SERIES",
        "reason_code": "CHART_SERIES_PERSIST_FAILED",
        "count": 1,
    }]


def test_automation_off_scan_to_surface_keeps_every_scenario_identity(tmp_path: Path):
    """스캔 → candidate 파일 → surface candidates 섹션까지 identity 무손실.

    2026-08-01 curses Desk 은퇴 전에는 이 단언이 `surface.desk.contracts` 투영을 거쳤다. 웹 데스크는
    surface 섹션을 그대로 읽으므로(=/api/surface) 그 섹션 자체를 소비자 계약으로 검사한다.
    """
    rep = run_scan(
        FakeProvider({"005930": _bar("005930")}),
        "KR",
        "INTRADAY",
        TDATE,
        tmp_path,
        run_id="scan-desk-closed-loop",
        scan_profile="intraday",
        now_iso="2026-07-30T00:00:00+00:00",
    )
    doc = read_json(rep.path)
    section = build_candidates_section(
        doc,
        rep.path.name,
        now=DateTime(2026, 7, 30, tzinfo=UTC),
    )

    assert section["scan_evidence_status"] == "VALID"
    assert section["scan_run_evidence"]["scan_run_id"] == "scan-desk-closed-loop"
    assert len(section["items"]) == 1
    candidate = section["items"][0]
    assert candidate["evidence_status"] == "VALID"
    assert candidate["candidate_id"] == "scan-desk-closed-loop:005930"
    assert candidate["scan_run_id"] == "scan-desk-closed-loop"
    assert candidate["scenario_match_status"] == "VALID"
    outcomes = candidate["scenario_match_set"]["outcomes"]
    assert len(outcomes) == len(doc["candidates"][0]["allowed_playbooks"])
    assert {item["scenario_id"] for item in outcomes} == {
        item["scenario_id"]
        for item in doc["candidates"][0]["scenario_match_set"]["outcomes"]
    }


def test_same_scan_replay_preserves_evidence_identity_and_reject_receipts(tmp_path: Path):
    kwargs = {
        "run_id": "scan-replay-1",
        "scan_profile": "premarket_daily",
        "now_iso": "2026-07-30T00:00:00+00:00",
        "top_n": 1,
    }
    bars = {"TOP": _bar("TOP", rvol=9.0), "LOW": _bar("LOW", rvol=0.1)}

    first = run_scan(FakeProvider(dict(bars)), "KR", "PREMARKET", TDATE, tmp_path / "a", **kwargs)
    second = run_scan(FakeProvider(dict(bars)), "KR", "PREMARKET", TDATE, tmp_path / "b", **kwargs)
    first_doc = read_json(first.path)
    second_doc = read_json(second.path)

    assert first_doc["scan_run_evidence"] == second_doc["scan_run_evidence"]
    assert [c["candidate_evidence"] for c in first_doc["candidates"]] == [
        c["candidate_evidence"] for c in second_doc["candidates"]
    ]
    assert first_doc["scan_run_evidence"]["rejects"]


def test_optional_provider_failure_is_receipted_without_erasing_candidates(tmp_path: Path):
    class _BrokenFundamentals:
        def get_fundamentals(self, symbol):
            raise RuntimeError(f"fundamentals unavailable for {symbol}")

    rep = run_scan(
        FakeProvider({"005930": _bar("005930"), "000660": _bar("000660")}),
        "KR",
        "PREMARKET",
        TDATE,
        tmp_path,
        run_id="scan-provider-failure",
        scan_profile="premarket_daily",
        now_iso="2026-07-30T00:00:00+00:00",
        fundamentals_provider=_BrokenFundamentals(),
    )

    doc = read_json(rep.path)

    assert {row["symbol"] for row in doc["candidates"]} == {"005930", "000660"}
    for row in doc["candidates"]:
        evidence = row["candidate_evidence"]
        assert "fundamentals" in evidence["missing_capabilities"]
        assert evidence["rejects"] == [{
            "stage": "ENRICHER:fundamentals",
            "reason_code": "RuntimeError",
            "count": 1,
        }]
    assert {
        (receipt["stage"], receipt["reason_code"], receipt["count"])
        for receipt in doc["scan_run_evidence"]["rejects"]
    } >= {("ENRICHER:fundamentals", "RuntimeError", 2)}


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


def test_universe_params_lowers_floor_for_measurement(tmp_path: Path):
    # M-INTAKE seam: 500억 소형주(거래대금 100억 ≥ 둘 다)는 생산 하한(시총 1000억)엔 탈락하나
    # 측정-전용 WATCH 하한(300억)을 universe_params로 주입하면 펀넬에 영입된다. universe_params=None
    # (기본)은 생산 동작 불변 — 거래 universe는 절대 안 낮춘다(설계 universe_reconciliation §3).
    from stockbot.markets.kr.sources.krx_universe import UniverseParams

    small = _bar("SMALL", market_cap_krw=50_000_000_000)   # 500억 (300억 < x < 1000억)
    prov = FakeProvider({"SMALL": small})
    assert run_scan(prov, "KR", "CLOSE", TDATE, tmp_path / "prod").filtered_count == 0  # 생산 탈락
    watch = run_scan(
        prov, "KR", "CLOSE", TDATE, tmp_path / "watch",
        universe_params=UniverseParams(min_market_cap=30_000_000_000.0, min_turnover=1_000_000_000.0),
    )
    assert watch.filtered_count == 1                        # 측정 universe 통과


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
    weak = _bar("WEAK", rvol=1.0, prior_high=11000.0, prior_low=9000.0, vwap=11000.0)  # 비구조(레벨 원거리)=rescue 없음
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


# === reject_tracker 배선 (short-circuit) ===

def _collect_sink():
    """reject_sink 콜백 + 캡처 리스트."""
    captured: list = []
    return captured, captured.append


def test_no_reject_capture_without_now_iso(tmp_path: Path):
    """now_iso 미주입 → reject 캡처 생략(기존 호출부 호환·hidden-clock 금지)."""
    small = _bar("SMALL", market_cap_krw=1_000_000_000)  # 시총 미달
    rep = run_scan(FakeProvider({"SMALL": small}), "KR", "INTRADAY", TDATE, tmp_path)
    assert rep.reject_count == 0


def test_reject_count_without_sink(tmp_path: Path):
    """sink 없어도 reject_count는 집계(캡처는 하되 영속만 생략)."""
    small = _bar("SMALL", market_cap_krw=1_000_000_000)
    rep = run_scan(FakeProvider({"SMALL": small}), "KR", "INTRADAY", TDATE, tmp_path,
                   now_iso=NOW_ISO)
    assert rep.reject_count == 1


def test_universe_filter_reject_captured(tmp_path: Path):
    """시총 미달 → UNIVERSE_FILTER blocked_gate, reject_time=now_iso, ref=close."""
    captured, sink = _collect_sink()
    big = _bar("BIG")
    small = _bar("SMALL", market_cap_krw=1_000_000_000)
    rep = run_scan(FakeProvider({"BIG": big, "SMALL": small}), "KR", "INTRADAY", TDATE,
                   tmp_path, now_iso=NOW_ISO, reject_sink=sink)
    assert rep.reject_count == 1
    rec = captured[0]
    assert rec.symbol == "SMALL"
    assert rec.blocked_gate is Gate.UNIVERSE_FILTER
    assert rec.reject_time == NOW_ISO
    assert rec.reference_price == small.close


def test_data_quality_reject_when_stale(tmp_path: Path):
    """stale 종목(close 유효) → DATA_QUALITY blocked, UNIVERSE_FILTER PASS 선행."""
    captured, sink = _collect_sink()
    stale = _bar("STALE", trading_date="2026-05-20")  # >1거래일 과거
    fresh = _bar("FRESH")
    run_scan(FakeProvider({"STALE": stale, "FRESH": fresh}), "KR", "INTRADAY", TDATE,
             tmp_path, now_iso=NOW_ISO, reject_sink=sink)
    dq = [r for r in captured if r.blocked_gate is Gate.DATA_QUALITY]
    assert len(dq) == 1
    assert dq[0].symbol == "STALE"
    assert Gate.UNIVERSE_FILTER in dq[0].passed_gates


def test_corrupt_valid_price_reject_captured(tmp_path: Path):
    """corrupt(high<low)이나 close>0 → DATA_QUALITY reject 기록(ref 유효)."""
    captured, sink = _collect_sink()
    good = _bar("GOOD")
    bad = _bar("BAD", high=100.0, low=9999.0)  # high<low corrupt, close=10000>0
    run_scan(FakeProvider({"GOOD": good, "BAD": bad}), "KR", "INTRADAY", TDATE,
             tmp_path, now_iso=NOW_ISO, reject_sink=sink)
    bad_recs = [r for r in captured if r.symbol == "BAD"]
    assert len(bad_recs) == 1
    assert bad_recs[0].blocked_gate is Gate.DATA_QUALITY
    assert bad_recs[0].reference_price == 10000.0


def test_corrupt_and_stale_collected_in_parallel(tmp_path: Path):
    """P11: corrupt·stale 동시 존재 → 둘 다 scout서 제외 + 둘 다 DATA_QUALITY reject.
    최종 판정(파일 status)은 종전과 동일하게 CORRUPT(우선순위 유지). 종전(early-return)이면
    STALE 종목이 가려져 scout로 새고 reject도 안 잡혔다."""
    captured, sink = _collect_sink()
    good = _bar("GOOD")
    bad = _bar("BAD", high=100.0, low=9999.0)          # high<low corrupt, close=10000>0
    stale = _bar("STALE", trading_date="2026-05-20")   # >1거래일 과거
    rep = run_scan(
        FakeProvider({"GOOD": good, "BAD": bad, "STALE": stale}), "KR", "INTRADAY", TDATE,
        tmp_path, now_iso=NOW_ISO, reject_sink=sink,
    )
    # 최종 판정 = CORRUPT(corrupt 우선) — 종전과 동일.
    assert rep.data_quality == "CORRUPT"
    # corrupt·stale 둘 다 scout서 제외 → GOOD만 clean(종전엔 STALE이 가려져 clean_count=2였을 것).
    assert rep.clean_count == 1
    # 파일 스탬프 stale_symbols = winning-status(corrupt) 목록 = ["BAD"] (legacy byte-identical).
    data = read_json(rep.path)
    assert data["data_quality"]["status"] == "CORRUPT"
    assert data["data_quality"]["stale_symbols"] == ["BAD"]
    # DATA_QUALITY reject = corrupt("BAD")·stale("STALE") 둘 다 사유별로 기록(병렬 수집).
    dq = [r for r in captured if r.blocked_gate is Gate.DATA_QUALITY]
    assert {r.symbol for r in dq} == {"BAD", "STALE"}


def test_invalid_price_symbol_skipped_from_rejects(tmp_path: Path):
    """close<=0 → reference_price 무효 → reject 생략(forward 측정 불가, 날조 금지)."""
    captured, sink = _collect_sink()
    good = _bar("GOOD")
    dead = _bar("DEAD", open=0.0, high=0.0, low=0.0, close=0.0)  # ref 무효
    rep = run_scan(FakeProvider({"GOOD": good, "DEAD": dead}), "KR", "INTRADAY", TDATE,
                   tmp_path, now_iso=NOW_ISO, reject_sink=sink)
    assert rep.candidate_count == 1  # GOOD만 후보
    assert all(r.symbol != "DEAD" for r in captured)  # DEAD는 ref 무효로 생략


def test_scout_reject_chain_marks_undivided_gates_not_evaluated(tmp_path: Path):
    """rvol 미달 → SCOUT_SCORE blocked. 상류 PASS, 미분리 LIQUIDITY/SPREAD는 NOT_EVALUATED."""
    captured, sink = _collect_sink()
    weak = _bar("WEAK", rvol=1.0, prior_high=11000.0, prior_low=9000.0, vwap=11000.0)  # 비구조(레벨 원거리)=rescue 없음  # filter 통과·scout 미달
    run_scan(FakeProvider({"WEAK": weak}), "KR", "INTRADAY", TDATE, tmp_path,
             now_iso=NOW_ISO, reject_sink=sink)
    assert len(captured) == 1
    rec = captured[0]
    assert rec.blocked_gate is Gate.SCOUT_SCORE
    assert Gate.UNIVERSE_FILTER in rec.passed_gates
    assert Gate.DATA_QUALITY in rec.passed_gates
    outcomes = {o.gate: o.result for o in rec.gate_outcomes}
    assert outcomes[Gate.LIQUIDITY_FILTER] is GateResult.NOT_EVALUATED
    assert outcomes[Gate.SPREAD_FILTER] is GateResult.NOT_EVALUATED


def test_rank_quota_reject_chain_full_pass(tmp_path: Path):
    """top_n 절단분 → RANK_QUOTA blocked, scout/classifier/specialist까지 PASS."""
    captured, sink = _collect_sink()
    bars = {f"S{i:02d}": _bar(f"S{i:02d}", rvol=8.0 + i * 0.1) for i in range(5)}
    rep = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path, top_n=2,
                   now_iso=NOW_ISO, reject_sink=sink)
    assert rep.candidate_count == 2
    quota = [r for r in captured if r.blocked_gate is Gate.RANK_QUOTA]
    assert len(quota) == 3  # 5 scouted - 2 accepted
    for g in (Gate.UNIVERSE_FILTER, Gate.DATA_QUALITY, Gate.SCOUT_SCORE,
              Gate.CLASSIFIER, Gate.SPECIALIST):
        assert g in quota[0].passed_gates
    # SCAN-9: quota-cut reject가 종가강도 수치를 snapshot에 싣는다(forward verdict 측정 재료).
    snap = quota[0].soft_score_snapshot
    assert "close_range_position" in snap and "range_expansion_atr" in snap
    assert snap["close_range_position"] == round((10000.0 - 9800.0) / 300.0, 4)


def test_accepted_count_uses_written_file_set(tmp_path: Path):
    # F 등록부 항목 '5' (§5b-C2): reject baseline accepted_count = 파일에 실제 기록된 후보 수(위치
    # ranked[top_n:] 추정 아님), RANK_QUOTA reject = written set 밖 후보. 정상(quarantine 없음)
    # 경로에선 accepted == candidate_count == top_n, quota == scouted - written.
    captured, sink = _collect_sink()
    bars = {f"S{i:02d}": _bar(f"S{i:02d}", rvol=8.0 + i * 0.1) for i in range(5)}
    rep = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path, top_n=2,
                   now_iso=NOW_ISO, reject_sink=sink)
    assert rep.candidate_count == 2
    quota = [r for r in captured if r.blocked_gate is Gate.RANK_QUOTA]
    assert len(quota) == 5 - rep.candidate_count          # written set 밖 = quota reject
    for rec in captured:
        assert rec.universe_baseline is not None
        assert rec.universe_baseline.accepted_count == rep.candidate_count  # = 실제 written 수


def test_baseline_attached_to_rejects(tmp_path: Path):
    """RejectRecord에 universe_baseline 부착(forward hit은 스캔 시점 None)."""
    captured, sink = _collect_sink()
    big = _bar("BIG")
    small = _bar("SMALL", market_cap_krw=1_000_000_000)
    run_scan(FakeProvider({"BIG": big, "SMALL": small}), "KR", "INTRADAY", TDATE,
             tmp_path, top_n=10, now_iso=NOW_ISO, reject_sink=sink)
    rec = captured[0]
    assert rec.universe_baseline is not None
    assert rec.universe_baseline.universe_size == 2
    assert rec.universe_baseline.accepted_count == 1   # BIG
    assert rec.universe_baseline.rejected_count == 1   # 2 - 1
    assert rec.universe_baseline.universe_hit_count is None  # forward 미경과


# === 수급/공매도 enrichment (engine_votes 태그, 랭킹 무영향) ===

class _FakeSupplyProvider:
    def __init__(self, flows):
        self._flows = flows
        self._seen = set()

    def get_investor_flows(self, symbol: str, trading_date: str):
        self._seen.add((symbol, trading_date))
        return self._flows

    def peek_investor_flows(self, symbol: str, trading_date: str):
        return (self._flows, "kis") if (symbol, trading_date) in self._seen else None


def _qualifying_flows():
    return [
        InvestorFlowDay(date="20260529", foreign_net=100.0, inst_net=100.0),
        InvestorFlowDay(date="20260530", foreign_net=100.0, inst_net=100.0),
        InvestorFlowDay(date="20260601", foreign_net=100.0, inst_net=100.0),
    ]


def test_supply_tag_appears_in_engine_votes(tmp_path: Path):
    """supply_provider 주입 → candidate engine_votes에 수급 태그 부착."""
    provider = FakeProvider({"BIG": _bar("BIG")})
    rep = run_scan(provider, "KR", "INTRADAY", TDATE, tmp_path,
                   supply_provider=_FakeSupplyProvider(_qualifying_flows()))
    data = read_json(rep.path)
    assert "SUPPLY_FOREIGN_INST_STREAK" in data["candidates"][0]["engine_votes"]
    pinned = data["candidates"][0]["candidate_evidence"]["supply_snapshot"]
    assert pinned["data_date"] == "2026-06-01"
    assert pinned["source_unit"] == "KIS_TR_PBMN"
    assert pinned["foreign_net_buy"] == 100.0


def test_supply_enrichment_does_not_change_rank_score(tmp_path: Path):
    """family_scores 비움 → context_score는 provider 유무와 무관."""
    bars = {"BIG": _bar("BIG")}
    rep0 = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path / "a")
    score0 = read_json(rep0.path)["candidates"][0]["context_score"]
    rep1 = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path / "b",
                    supply_provider=_FakeSupplyProvider(_qualifying_flows()))
    score1 = read_json(rep1.path)["candidates"][0]["context_score"]
    assert score1 == score0  # 태그는 랭킹 점수에 무영향


def test_supply_short_fetch_is_capped_to_top_scouts_and_can_fire_screener(tmp_path: Path):
    """실 provider seam -> enrich -> ranker screener를 관통하며 하위 scout KRX 호출은 막는다."""
    bars = {
        "TOP": _bar("TOP", rvol=9.0),
        "MID": _bar("MID", rvol=8.0),
        "LOW": _bar("LOW", rvol=7.0),
    }

    class _CountingSupply(_FakeSupplyProvider):
        def __init__(self):
            super().__init__([
                InvestorFlowDay(date="20260716", foreign_net=100.0, inst_net=100.0),
                InvestorFlowDay(date="20260717", foreign_net=200.0, inst_net=200.0),
                InvestorFlowDay(date="20260720", foreign_net=400.0, inst_net=400.0),
            ])
            self.symbols: list[str] = []

        def get_investor_flows(self, symbol: str, trading_date: str):
            self.symbols.append(symbol)
            return super().get_investor_flows(symbol, trading_date)

    supply = _CountingSupply()
    rep = run_scan(
        FakeProvider(bars), "KR", "PREMARKET", TDATE, tmp_path,
        top_n=2, intraday_top_n=2, supply_provider=supply,
    )
    payload = read_json(rep.path)

    assert supply.symbols == ["TOP", "MID"]
    assert all("SCREENER_SUPPLY_LEADER" in row["engine_votes"] for row in payload["candidates"])
    assert all(
        any(tag.startswith("SUPPLY_DATA_ASOF_") for tag in row["engine_votes"])
        for row in payload["candidates"]
    )


# === 신용잔고/거래원 외국계 enrichment (V2 포팅, engine_votes 태그, 랭킹 무영향) ===

class _FakeCreditProvider:
    def __init__(self, days):
        self._days = days

    def get_credit_balances(self, symbol: str, trading_date: str):
        return self._days


class _FakeBrokerProvider:
    name = "fake_broker"
    capabilities = frozenset({"broker_flow"})

    def __init__(self, snapshot):
        self._s = snapshot

    def get_broker_snapshot(self, symbol: str):
        return self._s


def test_credit_provider_threads_tag_to_candidate(tmp_path: Path):
    """credit_provider 주입 + 급감 시계열 → engine_votes에 CREDIT_BALANCE_DROP 태그."""
    from stockbot.strategies.signals.flow_signals.credit_balance import CreditBalanceDay

    days = [CreditBalanceDay("20260531", 100.0), CreditBalanceDay("20260601", 90.0)]
    rep = run_scan(FakeProvider({"BIG": _bar("BIG")}), "KR", "INTRADAY", TDATE, tmp_path,
                   credit_provider=_FakeCreditProvider(days))
    data = read_json(rep.path)
    assert "CREDIT_BALANCE_DROP" in data["candidates"][0]["engine_votes"]


def test_no_credit_provider_omits_credit_tag(tmp_path: Path):
    """credit_provider 미주입 → CREDIT_BALANCE_DROP 태그 없음(data-honest)."""
    rep = run_scan(FakeProvider({"BIG": _bar("BIG")}), "KR", "INTRADAY", TDATE, tmp_path)
    data = read_json(rep.path)
    assert "CREDIT_BALANCE_DROP" not in data["candidates"][0]["engine_votes"]


def test_broker_provider_threads_tag_to_candidate(tmp_path: Path):
    """broker_provider 주입 + 외국계 순매수 우위 → engine_votes에 FOREIGN_BROKER_NET_BUY 태그."""
    from stockbot.strategies.signals.flow_signals.broker_flow import (
        BrokerMember,
        BrokerMemberSnapshot,
    )

    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),
            BrokerMember(name="모간", buy_qty=2000.0, is_foreign=True),
        ),
        foreign_net_qty=5000.0,
    )
    rep = run_scan(FakeProvider({"BIG": _bar("BIG")}), "KR", "INTRADAY", TDATE, tmp_path,
                   broker_provider=_FakeBrokerProvider(snap))
    data = read_json(rep.path)
    assert "FOREIGN_BROKER_NET_BUY" in data["candidates"][0]["engine_votes"]


def test_no_broker_provider_omits_broker_tag(tmp_path: Path):
    """broker_provider 미주입 → FOREIGN_BROKER_NET_BUY 태그 없음(data-honest)."""
    rep = run_scan(FakeProvider({"BIG": _bar("BIG")}), "KR", "INTRADAY", TDATE, tmp_path)
    data = read_json(rep.path)
    assert "FOREIGN_BROKER_NET_BUY" not in data["candidates"][0]["engine_votes"]


def test_credit_broker_enrichment_does_not_change_rank_score(tmp_path: Path):
    """family_scores 비움 → context_score는 provider 유무와 무관."""
    from stockbot.strategies.signals.flow_signals.broker_flow import (
        BrokerMember,
        BrokerMemberSnapshot,
    )
    from stockbot.strategies.signals.flow_signals.credit_balance import CreditBalanceDay

    bars = {"BIG": _bar("BIG")}
    rep0 = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path / "a")
    score0 = read_json(rep0.path)["candidates"][0]["context_score"]
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),
            BrokerMember(name="모간", buy_qty=2000.0, is_foreign=True),
        ),
        foreign_net_qty=5000.0,
    )
    days = [CreditBalanceDay("20260531", 100.0), CreditBalanceDay("20260601", 90.0)]
    rep1 = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path / "b",
                    credit_provider=_FakeCreditProvider(days),
                    broker_provider=_FakeBrokerProvider(snap))
    score1 = read_json(rep1.path)["candidates"][0]["context_score"]
    assert score1 == score0  # 태그는 랭킹 점수에 무영향

# -- daily-structure specialist threading (A-0) ------------------------------

class FakeDailyHistoryProvider:
    """DailyHistoryProvider seam 구현(테스트용). symbol→완료 일봉 history."""

    def __init__(self, histories: dict[str, tuple[DailyBar, ...]]) -> None:
        self._h = histories

    def get_daily_history(self, symbol: str, trading_date: str) -> tuple[DailyBar, ...] | None:
        return self._h.get(symbol)


def _short_daily() -> tuple[DailyBar, ...]:
    """유효하나 너무 짧은 history(< min_bars) → detector None → UNUSABLE_DAILY_HISTORY."""
    return tuple(DailyBar(f"d{i}", 100.0, 101.0, 99.0, 100.0, 1000.0) for i in range(10))


def _seg_daily(bars, c0, c1, n, vol, rng=0.005):
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(DailyBar(f"d{len(bars)}", o, hi, lo, c, vol))
    return bars


def _clean_vcp_daily() -> tuple[DailyBar, ...]:
    """test_vcp_specialist._clean_vcp와 동일 형상의 실제 VCP 베이스(detect_vcp True)."""
    bars = [DailyBar("d0", 100, 101, 99, 100, 1000)]
    _seg_daily(bars, 100, 210, 245, 1000)
    _seg_daily(bars, 210, 185, 8, 1200)
    _seg_daily(bars, 185, 205, 8, 1000)
    _seg_daily(bars, 205, 189, 8, 800)
    _seg_daily(bars, 189, 200, 8, 400)
    return tuple(bars)


def test_daily_history_provider_satisfies_protocol():
    assert isinstance(FakeDailyHistoryProvider({}), DailyHistoryProvider)


def test_no_daily_provider_omits_daily_votes(tmp_path: Path):
    """공급자 미주입 → daily-structure 엔진 routed 안 됨 → VCP/OVERSOLD/GAPDOWN vote 없음."""
    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(provider, "KR", "INTRADAY", TDATE, tmp_path)
    data = read_json(rep.path)
    votes = data["candidates"][0]["engine_votes"]
    assert not any(v.startswith(("VCP_", "OVERSOLD_REVERSAL_", "GAPDOWN_RECLAIM_")) for v in votes)


def test_daily_provider_threads_history_to_engines(tmp_path: Path):
    """공급자 주입 → scout 통과분에 history 부착 → daily 엔진 평가(여기선 짧아 UNUSABLE)."""
    provider = FakeProvider({"005930": _bar("005930")})
    hist_provider = FakeDailyHistoryProvider({"005930": _short_daily()})
    rep = run_scan(provider, "KR", "INTRADAY", TDATE, tmp_path,
                   daily_history_provider=hist_provider)
    data = read_json(rep.path)
    votes = data["candidates"][0]["engine_votes"]
    assert "VCP_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY" in votes
    assert "OVERSOLD_REVERSAL_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY" in votes
    assert "GAPDOWN_RECLAIM_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY" in votes


def test_daily_provider_returning_none_records_no_daily_history(tmp_path: Path):
    """공급자 주입했으나 그 심볼 history None → 시도했으나 평가불가 → NO_DAILY_HISTORY 정직 기록
    (omission이 아니라 명시적 NOT_EVALUATED — calibration이 '미시도'와 구분)."""
    provider = FakeProvider({"005930": _bar("005930")})
    hist_provider = FakeDailyHistoryProvider({})  # 005930 미보유 → None
    rep = run_scan(provider, "KR", "INTRADAY", TDATE, tmp_path,
                   daily_history_provider=hist_provider)
    data = read_json(rep.path)
    votes = data["candidates"][0]["engine_votes"]
    assert "VCP_NOT_EVALUATED:NO_DAILY_HISTORY" in votes
    assert "OVERSOLD_REVERSAL_NOT_EVALUATED:NO_DAILY_HISTORY" in votes
    assert "GAPDOWN_RECLAIM_NOT_EVALUATED:NO_DAILY_HISTORY" in votes


def test_daily_detection_flows_to_candidate_file_and_parses(tmp_path: Path):
    """실제 VCP 베이스 → 전 펀넬 → 파일에 VCP_DETECTED + SWING_BREAKOUT playbook,
    그리고 written 파일이 candidate 스키마로 round-trip parse(화이트리스트 conformance 잠금)."""
    from stockbot.shared.contracts.candidate_schema import parse_candidate_file

    provider = FakeProvider({"005930": _bar("005930")})
    hist_provider = FakeDailyHistoryProvider({"005930": _clean_vcp_daily()})
    rep = run_scan(provider, "KR", "INTRADAY", TDATE, tmp_path,
                   daily_history_provider=hist_provider, now_iso=NOW_ISO)
    data = read_json(rep.path)
    votes = data["candidates"][0]["engine_votes"]
    assert "VCP_DETECTED" in votes
    assert "SWING_BREAKOUT" in data["candidates"][0]["allowed_playbooks"]
    # writer가 조용히 drop했다면 playbook이 사라졌을 것 — round-trip parse로 conformance 확정.
    parsed = parse_candidate_file(data)
    assert parsed.candidates[0].allowed_playbooks  # 비어있지 않음(SWING_BREAKOUT 생존)


# -- intraday provider threading (SCAN-6 슬라이스4) ---------------------------

class _FakeIntradayProvider:
    """IntradayBarsProvider seam 구현(테스트용). symbol→당일 분봉."""

    name = "fake_intraday"
    capabilities = frozenset({"minute_bars"})

    def __init__(self, bars_by_symbol) -> None:
        self._b = bars_by_symbol

    def get_intraday_bars(self, symbol: str):
        return self._b.get(symbol)


def _orb_minute_bars():
    """is_orb=True 분봉 형상(슬라이스3 검증과 동일)."""
    from datetime import datetime
    from zoneinfo import ZoneInfo

    from stockbot.markets.kr.feed.kis_minute_records import MinuteBar
    kst = ZoneInfo("Asia/Seoul")

    def mb(hh, mm, close, *, vol=2_000_000.0, high=None, low=None):
        hi = high if high is not None else close
        lo = low if low is not None else close
        return MinuteBar(timestamp=datetime(2026, 6, 4, hh, mm, tzinfo=kst),
                         open=close, high=hi, low=lo, close=close, volume=vol)
    # S01 Q0: 일봉 픽스처(~10000)와 동일 스케일 — 분봉 레벨(orb)이 이제 key_levels 로 흘러
    # confluence/시나리오에 합류하므로 스케일 혼합은 비현실 픽스처(음수 stop 후보 유발).
    bars = [mb(9, i, 10_000.0, high=10_100.0, low=9_900.0) for i in range(15)]
    bars += [mb(9, 15 + i, 10_050.0) for i in range(14)]
    bars.append(mb(9, 30, 10_200.0, high=10_200.0, vol=6_000_000.0))
    return bars


def test_intraday_provider_threads_tag_to_candidate(tmp_path: Path):
    """intraday_provider 주입 → scout 통과분에 ORB 태그 부착(engine_votes)."""
    provider = FakeProvider({"005930": _bar("005930")})
    intraday = _FakeIntradayProvider({"005930": _orb_minute_bars()})
    rep = run_scan(provider, "KR", "INTRADAY", TDATE, tmp_path,
                   intraday_provider=intraday, now_iso=NOW_ISO)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert "INTRADAY_ORB_BREAKOUT" in votes


# STR-3(2026-09-15): 이 관통 테스트들의 시나리오 생산자였던 단타 셋업(분봉 ORB·모멘텀 추격)이
# 삭제됐다 — 스캔 경로가 실제로 큐를 채우려면 **스윙 셋업**을 내는 일봉 히스토리가 필요하다.
# 아래 히스토리(40일 하락 후 반등봉)는 패턴 엔진이 SWING_BREAKOUT 을 emit 하는 최소 형상이다.
def _swing_history() -> tuple[DailyBar, ...]:
    bars: list[DailyBar] = []
    px = 12_000.0
    for i in range(40):
        px *= 0.99
        bars.append(DailyBar(
            f"202604{(i % 28) + 1:02d}", px * 1.005, px * 1.01, px * 0.99, px, 900_000,
        ))
    bars.append(DailyBar("20260529", 9900, 10100, 9800, 10000, 1_500_000))
    return tuple(bars)


class _SwingHistory:
    def get_daily_history(self, _symbol, _trading_date, *, lookback_days=None):
        return _swing_history()


def test_scan_path_stamps_scenario_plan_sizing(tmp_path: Path):
    """실제 scan funnel→writer→intake→queue 경로가 계획 수량/리스크를 스탬프한다."""
    from stockbot.scenario.scenario_queue import ScenarioQueueStore

    queue = ScenarioQueueStore(tmp_path / "state" / "scenario_queue.json")
    run_scan(
        FakeProvider({"005930": _bar("005930")}),
        "KR", "PREMARKET", TDATE, tmp_path / "candidates",
        now_iso=NOW_ISO, scan_profile="premarket_daily",
        scenario_queue=queue,
        daily_history_provider=_SwingHistory(),
        risk_budget_krw=100_000.0,
        account_equity=20_000_000.0,
    )

    records = queue.records_watching()
    assert {record.playbook for record in records} == {"SWING_BREAKOUT"}
    assert all(record.plan_qty_leg1 is not None and record.plan_qty_leg1 >= 1 for record in records)
    assert all(record.plan_qty_leg2 is not None and record.plan_qty_leg2 >= 1 for record in records)
    assert all(
        record.plan_risk_krw is not None and 0.0 < record.plan_risk_krw <= 100_000.0
        for record in records
    )


def test_scan_path_reports_risk_budget_infeasible(tmp_path: Path, caplog):
    """1주도 담지 못하는 budget은 실제 scan intake에서 honest-skip으로 집계된다."""
    from stockbot.scenario.scenario_queue import ScenarioQueueStore

    queue = ScenarioQueueStore(tmp_path / "state" / "scenario_queue.json")
    with caplog.at_level("INFO"):
        run_scan(
            FakeProvider({"005930": _bar("005930")}),
            "KR", "PREMARKET", TDATE, tmp_path / "candidates",
            now_iso=NOW_ISO, scan_profile="premarket_daily",
            scenario_queue=queue,
            daily_history_provider=_SwingHistory(),
            risk_budget_krw=1.0,
            account_equity=100.0,
        )

    summary = next(r for r in caplog.records if r.msg == "scenario_intake_summary")
    assert summary.scenario_attempts == 1
    assert summary.skipped_by_reason == {"risk_budget_infeasible": 1}
    assert queue.records_watching() == []


def test_plan_projection_does_not_change_entry_sizer_result(tmp_path: Path):
    """계획 필드는 entry 입력 CandidateItem으로 누출되지 않아 기존 RiskSizer 결과가 불변이다."""
    from stockbot.scenario.scenario_queue import ScenarioQueueStore
    from stockbot.shared.quant.risk_sizer import RiskSizer, SizingParams

    sizer = RiskSizer(SizingParams())
    queue = ScenarioQueueStore(tmp_path / "state" / "scenario_queue.json")
    run_scan(
        FakeProvider({"005930": _bar("005930")}),
        "KR", "PREMARKET", TDATE, tmp_path / "candidates",
        now_iso=NOW_ISO, scan_profile="premarket_daily",
        scenario_queue=queue,
        daily_history_provider=_SwingHistory(),
        risk_budget_krw=100_000.0,
        account_equity=20_000_000.0,
    )
    record = next(
        record for record in queue.records_watching() if record.playbook == "SWING_BREAKOUT"
    )
    entry_candidate = record.to_candidate_view()
    assert not hasattr(entry_candidate, "plan_qty_leg1")
    before = sizer.size_long(
        entry_price=record.entry1, atr=200.0, account_equity=20_000_000.0,
    )
    after = sizer.size_long(
        entry_price=entry_candidate.scenario_entry,
        atr=200.0,
        account_equity=20_000_000.0,
    )

    assert after == before


# -- order-book imbalance (OBI) provider threading ("OFI" gate, T4/AB-0002) -------

class _FakeOrderBookProvider:
    """OrderBookProvider seam 구현(테스트용). symbol→호가 잔량 스냅샷."""

    name = "fake_order_book"
    capabilities = frozenset({"order_book"})

    def __init__(self, snapshots_by_symbol) -> None:
        self._s = snapshots_by_symbol

    def get_order_book(self, symbol: str):
        return self._s.get(symbol)


def _bid_heavy_snapshot():
    from stockbot.strategies.signals.flow_signals.order_book_imbalance import OrderBookSnapshot
    return OrderBookSnapshot(bid_sizes=[100, 90, 80, 70, 60], ask_sizes=[10, 9, 8, 7, 6])


def test_order_book_provider_threads_obi_tag_to_candidate(tmp_path: Path):
    """order_book_provider 주입 → scout 통과분에 OBI_BID_HEAVY 태그 부착(engine_votes)."""
    provider = FakeProvider({"005930": _bar("005930")})
    ob = _FakeOrderBookProvider({"005930": _bid_heavy_snapshot()})
    rep = run_scan(provider, "KR", "INTRADAY", TDATE, tmp_path,
                   order_book_provider=ob)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert "OBI_BID_HEAVY" in votes


def test_no_order_book_provider_omits_obi_tags(tmp_path: Path):
    """provider 미주입 → OBI_ 태그 없음(data-honest omit, behavior 불변)."""
    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(provider, "KR", "INTRADAY", TDATE, tmp_path)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert not any(v.startswith("OBI_") for v in votes)


def test_order_book_enrichment_does_not_change_rank_score(tmp_path: Path):
    """OBI 태그는 family_scores 비움 → context_score(랭킹) 불변."""
    bars = {"005930": _bar("005930")}
    rep0 = run_scan(FakeProvider(dict(bars)), "KR", "INTRADAY", TDATE, tmp_path / "a")
    ob = _FakeOrderBookProvider({"005930": _bid_heavy_snapshot()})
    rep1 = run_scan(FakeProvider(dict(bars)), "KR", "INTRADAY", TDATE, tmp_path / "b",
                    order_book_provider=ob)
    c0 = read_json(rep0.path)["candidates"][0]
    c1 = read_json(rep1.path)["candidates"][0]
    assert c0["context_score"] == c1["context_score"]
    assert "OBI_BID_HEAVY" in c1["engine_votes"]  # tag attached, ranking unchanged


class _FakeFundamentalsProvider:
    """FundamentalsProvider seam 구현(테스트용). symbol→KIS 재무 묶음."""

    name = "fake_fundamentals"
    capabilities = frozenset({"fundamentals"})

    def __init__(self, by_label_by_symbol):
        self._m = by_label_by_symbol

    def get_fundamentals(self, symbol):
        return self._m.get(symbol)


def _strong_fundamentals():
    f = lambda **kw: {"stac_yymm": kw.pop("p"), **{k: str(v) for k, v in kw.items()}}  # noqa: E731
    return {
        "income-statement": {"202512": f(p="202512", thtr_ntin=100, op_prfi=130, sale_account=5000),
                             "202412": f(p="202412", thtr_ntin=80, op_prfi=90, sale_account=4000)},
        "balance-sheet": {"202512": f(p="202512", total_aset=10000, cpfn=1000),
                          "202412": f(p="202412", total_aset=9000, cpfn=1000)},
        "profit-ratio": {"202512": f(p="202512", cptl_ntin_rate=8.0, sale_totl_rate=30.0),
                         "202412": f(p="202412", cptl_ntin_rate=6.0, sale_totl_rate=28.0)},
        "financial-ratio": {"202512": f(p="202512", lblt_rate=40.0, eps=5000),
                            "202412": f(p="202412", lblt_rate=50.0, eps=2000),
                            "202312": f(p="202312", lblt_rate=55.0, eps=1900),
                            "202212": f(p="202212", lblt_rate=60.0, eps=1750)},
        "stability-ratio": {"202512": f(p="202512", crnt_rate=180.0, lblt_rate=40.0),
                           "202412": f(p="202412", crnt_rate=150.0, lblt_rate=50.0)},
    }


def test_fundamentals_provider_threads_tag_to_candidate(tmp_path: Path):
    """fundamentals_provider 주입 → scout 통과분에 Piotroski/SUE 태그 부착(production 배선 검증)."""
    provider = FakeProvider({"005930": _bar("005930")})
    funda = _FakeFundamentalsProvider({"005930": _strong_fundamentals()})
    rep = run_scan(provider, "KR", "PREMARKET", TDATE, tmp_path,
                   fundamentals_provider=funda)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert "FUND_QUALITY_STRONG" in votes
    assert "SUE_EARNINGS_PREMIUM" in votes


def test_no_fundamentals_provider_omits_fundamental_votes(tmp_path: Path):
    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(provider, "KR", "PREMARKET", TDATE, tmp_path)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert not any(v.startswith(("FUND_QUALITY", "SUE_")) for v in votes)


class _FakeDisclosureProvider:
    """DisclosureProvider seam 구현(테스트용). symbol→DisclosureAssessment."""

    def __init__(self, by_symbol):
        self._m = by_symbol

    def get_disclosure_risk(self, symbol):
        return self._m.get(symbol)


def test_disclosure_provider_threads_tag_to_candidate(tmp_path: Path):
    """disclosure_provider 주입 → scout 통과분에 DART 부정공시 risk 태그 부착(production 배선 검증)."""
    from stockbot.markets.kr.signals.dart_disclosure import (
        DisclosureRecord,
        assess_recent_disclosures,
    )
    provider = FakeProvider({"005930": _bar("005930")})
    a = assess_recent_disclosures(
        [DisclosureRecord("상장폐지 사유 발생", rcept_dt="20260101")], as_of="20260101"
    )
    disc = _FakeDisclosureProvider({"005930": a})
    rep = run_scan(provider, "KR", "PREMARKET", TDATE, tmp_path, disclosure_provider=disc)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert "DISCLOSURE_BLOCK_RISK" in votes


def test_no_disclosure_provider_omits_disclosure_votes(tmp_path: Path):
    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(provider, "KR", "PREMARKET", TDATE, tmp_path)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert not any(v.startswith("DISCLOSURE_") for v in votes)


class _FakeRsRatingProvider:
    """RsRatingProvider seam 구현(테스트용). symbol→RsRatingSignal."""

    def __init__(self, by_symbol):
        self._m = by_symbol

    def get_rs_rating(self, symbol):
        return self._m.get(symbol)


def test_rs_rating_provider_threads_tag_to_candidate(tmp_path: Path):
    """rs_rating_provider 주입 → scout 통과분에 IBD RS Rating 태그 부착(production 배선 검증)."""
    from stockbot.strategies.signals.factors.rs_rating import RsRatingSignal
    provider = FakeProvider({"005930": _bar("005930")})
    leader = RsRatingSignal(
        symbol="005930", rating=95, weighted_score=0.5, is_leader=True, is_laggard=False
    )
    rs = _FakeRsRatingProvider({"005930": leader})
    rep = run_scan(provider, "KR", "PREMARKET", TDATE, tmp_path, rs_rating_provider=rs)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert "RS_LEADER" in votes


def test_no_rs_rating_provider_omits_rs_votes(tmp_path: Path):
    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(provider, "KR", "PREMARKET", TDATE, tmp_path)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert not any(v.startswith("RS_") for v in votes)


# === residual/dynamic factor momentum + market breadth enrichment (V2 port, 측정후가중) ===


class _FakeFactorMomentumProvider:
    """ResidualMomentumProvider + DynamicMomentumProvider seam (테스트용)."""

    def __init__(self, residual=None, dynamic=None):
        self._r = residual or {}
        self._d = dynamic or {}

    def get_residual_momentum(self, symbol):
        return self._r.get(symbol)

    def get_dynamic_momentum(self, symbol):
        return self._d.get(symbol)


def test_factor_momentum_provider_threads_tags(tmp_path: Path):
    """residual/dynamic 모멘텀 provider 주입 → scout 통과분에 factor 태그 부착(production 배선 검증)."""
    from stockbot.strategies.signals.factors.factor_momentum import (
        DynamicMomentumSignal,
        ResidualMomentumSignal,
    )
    provider = FakeProvider({"005930": _bar("005930")})
    res = ResidualMomentumSignal(
        symbol="005930", residual_mom=0.1, avg_beta=1.0, n_days=200, rating=95,
        is_leader=True, is_laggard=False,
    )
    dyn = DynamicMomentumSignal(
        symbol="005930", raw_mom=0.2, realized_vol=0.3, vol_scale=0.4, dynamic_mom=0.08,
        rating=5, is_leader=False, is_laggard=True,
    )
    fp = _FakeFactorMomentumProvider(residual={"005930": res}, dynamic={"005930": dyn})
    rep = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        residual_momentum_provider=fp, dynamic_momentum_provider=fp,
    )
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert "RESIDUAL_MOMENTUM_LEADER" in votes
    assert "DYNAMIC_MOMENTUM_LAGGARD" in votes


def test_no_factor_momentum_provider_omits_tags(tmp_path: Path):
    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(provider, "KR", "PREMARKET", TDATE, tmp_path)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert not any(v.startswith(("RESIDUAL_MOMENTUM", "DYNAMIC_MOMENTUM")) for v in votes)


def test_market_breadth_is_scan_level_not_a_candidate_tag(tmp_path: Path):
    """breadth provider 주입 → scan-level context로만 소비(Codex MAJOR): 시장-전체 regime은 모든
    candidate에 동일하므로 per-candidate engine_vote로 찍지 않는다(tag_verdict per-tag promotion 회피).
    candidate engine_votes에는 BREADTH_* 가 절대 없어야 한다(provider를 줘도)."""
    from stockbot.market_data.market_context.market_breadth import MarketBreadthSnapshot
    provider = FakeProvider({"005930": _bar("005930")})
    snap = MarketBreadthSnapshot(
        advance_count=30, decline_count=10, unchanged_count=0, advance_decline_ratio=3.0,
        top_n_concentration_pct=20.0, member_count=40, health="STRONG",
        is_bullish=True, is_bearish=False,
    )
    consumed = {"n": 0}

    class _CountingBreadth:
        def get_market_breadth(self):
            consumed["n"] += 1
            return snap

    rep = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        market_breadth_provider=_CountingBreadth(),
    )
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert not any(v.startswith("BREADTH_") for v in votes)   # NOT a per-candidate tag
    assert consumed["n"] == 1   # consumed ONCE per scan (scan-level), not per candidate


def test_market_context_in_provenance_byte_identical_candidates(tmp_path: Path):
    """flow/03 byte-identity: breadth → provenance.market_context (scan-level superset).

    후보 body(순서·key_levels·engine_votes)는 breadth 유무와 무관하게 byte 동일 — market_context 는
    provenance 에만 추가되고, RG-M1 market_regime(str) 은 병행 유지(breadth_cohort 소비 보존).
    """
    from stockbot.market_data.market_context.market_breadth import MarketBreadthSnapshot
    provider = FakeProvider({"005930": _bar("005930")})
    snap = MarketBreadthSnapshot(
        advance_count=30, decline_count=10, unchanged_count=0, advance_decline_ratio=3.0,
        top_n_concentration_pct=20.0, member_count=40, health="STRONG",
        is_bullish=True, is_bearish=False,
    )

    class _Breadth:
        def get_market_breadth(self):
            return snap

    evidence_args = {
        "run_id": "market-context-byte-identity",
        "now_iso": "2026-06-01T00:00:00+00:00",
    }
    rep_no = run_scan(provider, "KR", "PREMARKET", TDATE, tmp_path, **evidence_args)
    data_no = read_json(rep_no.path)
    rep_yes = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        market_breadth_provider=_Breadth(),
        **evidence_args,
    )
    data_yes = read_json(rep_yes.path)

    # ★ 후보 body 는 breadth 유무와 무관하게 동일(market_context 는 candidate body 무관)
    assert data_yes["candidates"] == data_no["candidates"]
    # provenance: 미주입 시 부재, 주입 시 market_context 추가 + market_regime(str) 병행 유지
    assert "market_context" not in data_no["provenance"]
    mc = data_yes["provenance"]["market_context"]
    assert mc["kospi"]["breadth_state"] == "broad_strength"
    assert mc["kospi"] == mc["kosdaq"]  # 1차: board 동일 stamp
    assert data_yes["provenance"]["market_regime"] == "STRONG"


def test_breadth_provider_evidence_lands_in_scan_run_evidence(tmp_path: Path):
    """DK-18 S8-e 잔여①: breadth provider 가 ``source_evidence()`` 를 노출하면 후보 파일
    ``scan_run_evidence.providers`` 에 ``market_breadth`` 계보가 실린다(옵트인 seam —
    미노출 provider 는 종전과 byte 동일). 휴장·부분결손으로 breadth 가 omit 된 스캔도
    "왜 없는지"가 후보 파일에 남아야 한다."""
    from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence

    class _EvidenceBreadth(_Breadth):
        def source_evidence(self):
            return SourceEvidence(
                source="market_breadth",
                revision="breadth:unbuilt@20260601",
                as_of="2026-06-01T00:00:00+09:00",
                health=EvidenceHealth.BROKEN,
                coverage=0.0,
                blank_reason="NON_TRADING_DAY:XKRX_HOLIDAY",
                error_code="NON_TRADING_DAY",
            )

    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        market_breadth_provider=_EvidenceBreadth(None),
        run_id="breadth-evidence", now_iso="2026-06-01T00:00:00+00:00",
    )
    sources = {p["source"]: p for p in read_json(rep.path)["scan_run_evidence"]["providers"]}
    assert "market_breadth" in sources
    assert sources["market_breadth"]["health"] == "BROKEN"
    assert sources["market_breadth"]["blank_reason"] == "NON_TRADING_DAY:XKRX_HOLIDAY"

    # 미노출 breadth(get_market_breadth 만) → 종전과 동일하게 계보 없음
    rep_plain = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        market_breadth_provider=_Breadth(None),
        run_id="breadth-evidence-plain", now_iso="2026-06-01T00:00:00+00:00",
    )
    plain = {p["source"] for p in read_json(rep_plain.path)["scan_run_evidence"]["providers"]}
    assert "market_breadth" not in plain


def test_sector_rs_provider_evidence_lands_in_scan_run_evidence(tmp_path: Path):
    """DK-18 S9-a 잔여: 섹터 RS provider 가 ``source_evidence()`` 를 노출하면 후보 파일
    ``scan_run_evidence.providers`` 에 ``sector_rs`` 계보(v1 캐시 basis unknown → STALE 사유)가
    실린다. 태그 부착과 계보는 별개 채널 — 이 테스트는 계보 채널만 잠근다."""
    from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence

    class _SectorRs:
        def get_sector_rs(self, symbol: str):
            return None

        def source_evidence(self):
            return SourceEvidence(
                source="sector_rs",
                revision="anchor:20260903:base:20260804:h21:2265/2472:sectors24",
                as_of="2026-09-03T00:00:00+09:00",
                health=EvidenceHealth.STALE,
                coverage=0.9163,
                blank_reason="price_basis=unknown on 21/22 window dates (v1 cache)",
                error_code="SECTOR_RS_PRICE_BASIS_UNKNOWN",
            )

    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        sector_rs_provider=_SectorRs(),
        run_id="sector-rs-evidence", now_iso="2026-06-01T00:00:00+00:00",
    )
    sources = {p["source"]: p for p in read_json(rep.path)["scan_run_evidence"]["providers"]}
    assert "sector_rs" in sources
    assert sources["sector_rs"]["health"] == "STALE"
    assert sources["sector_rs"]["error_code"] == "SECTOR_RS_PRICE_BASIS_UNKNOWN"


def _rising_index_bars(n: int = 300) -> list[DailyBar]:
    """꾸준한 상승추세 완료 지수봉 n개 → compute_trend_state bull(≥264봉)."""
    import datetime as _dt
    bars, p = [], 2000.0
    for i in range(n):
        o, c = p, p + 2.0
        d = (_dt.date(2024, 1, 1) + _dt.timedelta(days=i)).strftime("%Y%m%d")
        bars.append(DailyBar(date=d, open=o, high=max(o, c) * 1.008, low=min(o, c) * 0.992,
                             close=c, volume=1_000_000.0))
        p = c
    return bars


def _accum_flow_days(n: int = 20) -> list[InvestorFlowDay]:
    """외인 최신일 스파이크 → compute_kr_flow_state foreign_accum(z20 > 1)."""
    import datetime as _dt
    out = []
    for i in range(n):
        f = 1000.0 if i == n - 1 else 0.0
        d = (_dt.date(2024, 1, 1) + _dt.timedelta(days=i)).strftime("%Y%m%d")
        out.append(InvestorFlowDay(date=d, foreign_net=f, inst_net=0.0))
    return out


def _strong_snap():
    from stockbot.market_data.market_context.market_breadth import MarketBreadthSnapshot
    return MarketBreadthSnapshot(
        advance_count=30, decline_count=10, unchanged_count=0, advance_decline_ratio=3.0,
        top_n_concentration_pct=20.0, member_count=40, health="STRONG",
        is_bullish=True, is_bearish=False,
    )


class _Breadth:
    def __init__(self, snap):
        self._snap = snap

    def get_market_breadth(self):
        return self._snap


def test_board_context_fills_market_context_substates(tmp_path: Path):
    """flow/03 F7-A: board_context_provider 주입 → provenance.market_context 의 board sub-state
    (trend/volatility/kr_flow)가 실입력으로 채워지고 confidence 상승. candidate body 는 무접촉(trade-inert)."""
    provider = FakeProvider({"005930": _bar("005930")})
    bars = _rising_index_bars()
    flow = _accum_flow_days()

    class _Board:
        @property
        def provenance(self):
            # RD-8.9: 수급 소스는 KIS 단일 — board 별 provenance 는 "어느 board 가 실제로 채워졌나"만 남는다.
            return {"KOSPI": "kis", "KOSDAQ": "kis"}

        def get_index_bars(self, board):
            return bars

        def get_investor_flow(self, board):
            return flow

    rep = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        market_breadth_provider=_Breadth(_strong_snap()),
        board_context_provider=_Board(),
        run_id="board-context-byte-identity",
        now_iso="2026-06-01T00:00:00+00:00",
    )
    mc = read_json(rep.path)["provenance"]["market_context"]
    assert mc["kospi"]["trend_state"] == "bull"
    assert mc["kospi"]["volatility_state"] is not None
    assert mc["kospi"]["composite_regime"].startswith("bull_")
    assert mc["kospi"]["kr_flow_state"] == "foreign_accum"
    assert mc["kospi"]["flow_asof_session"] == "2024-01-20"
    assert mc["kospi"]["flow_source"] == "kis"
    assert mc["kosdaq"]["flow_source"] == "kis"
    assert mc["kospi"]["confidence"] > 1.0 / 7  # breadth 1 + trend + vol + flow
    assert mc["data_sources"].get("index_regime") == "kis_index_cache(SH-8.11) / krx 폴백"
    assert mc["data_sources"].get("investor_flow") == "kis_market_investor(FHPTJ04040000)"

    # candidate body 는 board_context 유무와 무관하게 byte-identical (market_context = provenance-only).
    # ⚠️ 검수 MAJOR-1(2026-07-06): 파일명이 결정적이라 두 번째 run 이 rep.path 를 덮어쓴다 —
    # 반드시 덮어쓰기 **전에** board-포함 body 를 캡처해야 비교가 실질이다(tautology 방지).
    body_with_board = read_json(rep.path)["candidates"]
    rep_no = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        market_breadth_provider=_Breadth(_strong_snap()),
        run_id="board-context-byte-identity",
        now_iso="2026-06-01T00:00:00+00:00",
    )
    assert body_with_board == read_json(rep_no.path)["candidates"]


def test_board_context_none_market_context_byte_identical(tmp_path: Path):
    """board_context_provider 미주입 → market_context 는 breadth-only 단계와 byte-identical(랭킹-inert)."""
    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        market_breadth_provider=_Breadth(_strong_snap()),
    )
    mc = read_json(rep.path)["provenance"]["market_context"]
    assert mc["kospi"]["trend_state"] is None
    assert mc["kospi"]["kr_flow_state"] is None
    assert "index_regime" not in mc["data_sources"]
    assert "investor_flow" not in mc["data_sources"]


def test_board_context_fetch_failure_keeps_breadth(tmp_path: Path):
    """board provider 가 fail-soft(None) 이면 breadth cohort 는 그대로 살아있다(스캔 무중단)."""
    provider = FakeProvider({"005930": _bar("005930")})

    class _DeadBoard:
        def get_index_bars(self, board):
            return None

        def get_investor_flow(self, board):
            return None

    rep = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        market_breadth_provider=_Breadth(_strong_snap()),
        board_context_provider=_DeadBoard(),
    )
    mc = read_json(rep.path)["provenance"]["market_context"]
    assert mc["kospi"]["breadth_state"] == "broad_strength"  # breadth intact
    assert mc["kospi"]["trend_state"] is None                 # board sub-states honest-None


def test_no_breadth_provider_no_breadth_tag(tmp_path: Path):
    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(provider, "KR", "PREMARKET", TDATE, tmp_path)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert not any(v.startswith("BREADTH_") for v in votes)


class _BoomDisclosureProvider:
    """비-KIS 예외(wiring/parse 버그)를 던지는 enricher provider."""

    def get_disclosure_risk(self, symbol):
        raise RuntimeError("simulated wiring bug")


def test_soft_enrichment_exception_does_not_abort_scan(tmp_path: Path):
    """한 enricher provider가 비-KIS 예외를 던져도 스캔은 candidate를 계속 생산(Codex 종합감사 MAJOR).

    soft 태그(family_scores={})는 optional — 한 종목 provider 예외가 전체 스캔을 중단시키고 모든
    candidate 출력을 떨어뜨리면 안 된다(fail-soft 격리는 call-site에서)."""
    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        disclosure_provider=_BoomDisclosureProvider(),
    )
    data = read_json(rep.path)
    assert data["candidates"]                                   # candidate still produced (no crash)
    votes = data["candidates"][0]["engine_votes"]
    assert not any(v.startswith("DISCLOSURE_") for v in votes)  # failed enricher's tag omitted


def test_no_intraday_provider_omits_intraday_votes(tmp_path: Path):
    """공급자 미주입 → intraday 태그 없음(behavior 불변)."""
    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(provider, "KR", "INTRADAY", TDATE, tmp_path)
    votes = read_json(rep.path)["candidates"][0]["engine_votes"]
    assert not any(v.startswith("INTRADAY_") for v in votes)


def test_intraday_enrichment_does_not_change_rank_score(tmp_path: Path):
    """family_scores 비움 → context_score는 intraday provider 유무와 무관(V3 ⑤)."""
    bars = {"005930": _bar("005930")}
    rep0 = run_scan(
        FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path / "a", now_iso=NOW_ISO
    )
    score0 = read_json(rep0.path)["candidates"][0]["context_score"]
    rep1 = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path / "b",
                    intraday_provider=_FakeIntradayProvider({"005930": _orb_minute_bars()}),
                    now_iso=NOW_ISO)
    score1 = read_json(rep1.path)["candidates"][0]["context_score"]
    assert score1 == score0


class _CountingIntradayProvider:
    """get_intraday_bars 호출 종목을 기록 — rate-limit cap이 어느 종목에 fetch했는지 검증."""

    name = "counting_intraday"
    capabilities = frozenset({"minute_bars"})

    def __init__(self, bars_by_symbol):
        self._b = bars_by_symbol
        self.fetched: list[str] = []

    def get_intraday_bars(self, symbol):
        self.fetched.append(symbol)
        return self._b.get(symbol)


def test_intraday_top_n_caps_fetch_to_top_scout_score(tmp_path: Path):
    """intraday_top_n=2 → scout_score 상위 2종목만 분봉 fetch(나머지 비싼 페이지네이션 skip)."""
    # rvol을 차등화해 scout_score 순서를 강제(높은 rvol=높은 scout_score).
    bars = {
        "AAA": _bar("AAA", rvol=12.0),
        "BBB": _bar("BBB", rvol=10.0),
        "CCC": _bar("CCC", rvol=8.0),
        "DDD": _bar("DDD", rvol=6.0),
    }
    prov = _CountingIntradayProvider({s: _orb_minute_bars() for s in bars})
    run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path,
             intraday_provider=prov, intraday_top_n=2, now_iso=NOW_ISO)
    # 상위 2개(AAA, BBB)만 fetch, CCC/DDD는 skip
    assert set(prov.fetched) == {"AAA", "BBB"}


def test_intraday_top_n_covers_written_candidates(tmp_path: Path):
    """intraday_top_n=top_n → written candidate 전부 ORB 태그 보유(scout_score 정렬=랭킹)."""
    bars = {s: _bar(s, rvol=12.0 - i) for i, s in enumerate(["AAA", "BBB", "CCC"])}
    prov = _CountingIntradayProvider({s: _orb_minute_bars() for s in bars})
    rep = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path,
                   top_n=2, intraday_provider=prov, intraday_top_n=2, now_iso=NOW_ISO)
    cands = read_json(rep.path)["candidates"]
    assert len(cands) == 2
    for c in cands:  # 두 written 후보 모두 intraday 태그 보유
        assert "INTRADAY_ORB_BREAKOUT" in c["engine_votes"]


def test_intraday_no_cap_enriches_all_when_top_n_none(tmp_path: Path):
    """intraday_top_n=None → 전체 scout enrich(기존 호출부 호환)."""
    bars = {"AAA": _bar("AAA", rvol=12.0), "BBB": _bar("BBB", rvol=10.0)}
    prov = _CountingIntradayProvider({s: _orb_minute_bars() for s in bars})
    run_scan(
        FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path,
        intraday_provider=prov, now_iso=NOW_ISO,
    )
    assert set(prov.fetched) == {"AAA", "BBB"}


def test_intraday_top_n_margin_gives_backfill_headroom(tmp_path: Path):
    """intraday_top_n=top_n+margin → writer top_n보다 깊게 fetch(quarantine backfill 대비).

    writer가 상위 후보를 quarantine하면 written 후보가 rank>top_n에 올 수 있다. cap을 top_n보다
    margin 크게 잡으면 그 backfill 후보도 미리 enrich되어 태그를 갖는다. 여기선 top_n=2,
    intraday_top_n=4(=2+2 margin)로 상위 4종목이 fetch되는지 확인(rank3/4 backfill 대비)."""
    bars = {s: _bar(s, rvol=12.0 - i) for i, s in enumerate(["AAA", "BBB", "CCC", "DDD", "EEE"])}
    prov = _CountingIntradayProvider({s: _orb_minute_bars() for s in bars})
    run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path,
             top_n=2, intraday_provider=prov, intraday_top_n=4, now_iso=NOW_ISO)
    # 상위 4(AAA..DDD) fetch, EEE만 skip — rank3/4가 backfill되어도 이미 enrich됨
    assert set(prov.fetched) == {"AAA", "BBB", "CCC", "DDD"}


def test_intraday_cap_selection_matches_ranker_at_rounding_tie(tmp_path: Path):
    """cap 선택 키가 ranker와 동일(-round(scout_score,2),symbol) → written 후보가 항상 enrich.

    scout_score가 2자리 반올림에서 동률이 되도록 구성: cap이 raw 정렬이면 written 후보를
    놓칠 수 있는 경계. 모든 written 후보가 ORB 태그를 갖는지로 불변식 잠금."""
    # close=10000, vwap=9990 등은 _bar 기본. rvol을 미세 차등→scout_score가 round(2)서 동률 유발.
    bars = {
        "AAA": _bar("AAA", rvol=8.001),
        "BBB": _bar("BBB", rvol=8.004),
        "CCC": _bar("CCC", rvol=8.0),
    }
    prov = _CountingIntradayProvider({s: _orb_minute_bars() for s in bars})
    rep = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path,
                   top_n=2, intraday_provider=prov, intraday_top_n=2, now_iso=NOW_ISO)
    cands = read_json(rep.path)["candidates"]
    # written 후보(top_n=2) 전부 intraday 태그 보유 — cap 선택이 ranker top_n을 정확히 커버.
    fetched_set = set(prov.fetched)
    for c in cands:
        assert c["symbol"] in fetched_set
        assert "INTRADAY_ORB_BREAKOUT" in c["engine_votes"]


# -- reject 오염 격리 스탬프 (#5 후속, Codex) --------------------------------

def test_reject_context_stamps_isolation_keys(tmp_path: Path):
    """모든 reject에 selection_policy+git_sha+scan_mode 각인 → Track2가 오염/구버전/모드혼합
    격리 가능(빈 reject_context로 회귀 방지)."""
    small = _bar("SMALL", market_cap_krw=1_000_000_000)  # 시총 미달 → UNIVERSE reject
    captured, sink = _collect_sink()
    run_scan(FakeProvider({"SMALL": small}), "KR", "PREMARKET", TDATE, tmp_path,
             now_iso=NOW_ISO, reject_sink=sink)
    assert len(captured) == 1
    ctx = captured[0].reject_context
    assert ctx["selection_policy"] == "quality_scout_reliability_v2"
    assert ctx["scan_mode"] == "PREMARKET"
    assert ctx["git_sha"]  # 비어있지 않음(코드버전 각인)


# === R1 stock_status HARD 필터 ===

def _fake_status_provider(blocked: set[str]):
    from stockbot.markets.kr.gates.stock_status import StockStatus

    def _mk(tradeable: bool, reasons: list[str]) -> StockStatus:
        return StockStatus(
            status_code="00" if tradeable else "58",
            status_key="normal" if tradeable else "trading_halt",
            status_label="정상" if tradeable else "거래정지",
            mrkt_warn_code="00", mrkt_warn_key="normal", mrkt_warn_label="정상",
            sltr_yn="N", temp_stop_yn="N" if tradeable else "Y", mang_issu_yn="N",
            tradeable=tradeable, block_reasons=list(reasons),
        )

    class _P:
        def get_status(self, symbol: str):
            return _mk(False, ["거래정지(temp_stop_yn=Y)"]) if symbol in blocked else _mk(True, [])

    return _P()


def test_status_provider_hard_filters_non_tradeable(tmp_path: Path):
    """거래정지 종목(tradeable=False)은 후보서 제외 + STOCK_STATUS reject 기록(R1)."""
    captured, sink = _collect_sink()
    bars = {"GOOD": _bar("GOOD"), "HALT": _bar("HALT")}
    rep = run_scan(
        FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path,
        now_iso=NOW_ISO, reject_sink=sink, status_provider=_fake_status_provider({"HALT"}),
    )
    syms = {c["symbol"] for c in read_json(rep.path)["candidates"]}
    assert "GOOD" in syms and "HALT" not in syms
    ss = [r for r in captured if r.blocked_gate is Gate.STOCK_STATUS]
    assert len(ss) == 1 and ss[0].symbol == "HALT"


def test_status_provider_absent_is_legacy_behavior(tmp_path: Path):
    """status_provider 미주입 → 기존 동작(거래정지 필터 없음, 전 scout 통과분 후보)."""
    rep = run_scan(FakeProvider({"A": _bar("A"), "B": _bar("B")}), "KR", "INTRADAY",
                   TDATE, tmp_path, now_iso=NOW_ISO)
    assert {"A", "B"} <= {c["symbol"] for c in read_json(rep.path)["candidates"]}


def test_status_unknown_none_does_not_block(tmp_path: Path):
    """get_status None(상태불명: KIS 실패/envelope 부재) → 차단 안 함(고recall, 책임경계 A)."""
    class _NoneP:
        def get_status(self, symbol: str):
            return None

    rep = run_scan(FakeProvider({"A": _bar("A")}), "KR", "INTRADAY", TDATE, tmp_path,
                   now_iso=NOW_ISO, status_provider=_NoneP())
    assert "A" in {c["symbol"] for c in read_json(rep.path)["candidates"]}


# ── flow/04 S0: factor snapshot (day/swing 스코어링 측정 substrate) ──────────


def test_factor_snapshot_captures_full_ranked(tmp_path: Path):
    """factor_snapshot_sink 주입 → ranked 전체(top_n 절단 전)를 종목당 1개 캡처."""
    bars = {f"S{i:02d}": _bar(f"S{i:02d}") for i in range(8)}
    captured: list[FactorSnapshot] = []
    rep = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path,
                   top_n=3, now_iso=NOW_ISO, factor_snapshot_sink=captured.append)
    assert len(captured) >= rep.candidate_count            # accepted ⊆ full ranked
    assert len(captured) == len({s.symbol for s in captured})  # 종목당 1
    assert sorted(s.rank for s in captured) == list(range(1, len(captured) + 1))  # 1..N 연속
    for s in captured:
        assert s.run_id == rep.run_id
        assert s.selection_policy == "quality_scout_reliability_v2"
        assert 0.0 <= s.scout_score <= 100.0
        assert s.asof == NOW_ISO  # forward window 기준점 = now_iso(hidden-clock 금지)


def test_first5m_volume_sink_captures_intraday_vol(tmp_path: Path):
    """S01-Q3: first5m_volume_sink + intraday_provider 주입 → intraday-eligible 심볼당 첫5분 거래량 1줄.

    _orb_minute_bars = 09:00~09:04 5봉 x 2e6 = 1e7. auction_in_first_bar=True(probe 실측)·run_id 각인."""
    from stockbot.learning.measurement.first5m_volume import (
        KR_AUCTION_IN_FIRST_BAR,
        First5mVolumeRow,
    )

    provider = FakeProvider({"005930": _bar("005930")})
    intraday = _FakeIntradayProvider({"005930": _orb_minute_bars()})
    captured: list[First5mVolumeRow] = []
    rep = run_scan(provider, "KR", "INTRADAY", TDATE, tmp_path,
                   intraday_provider=intraday, first5m_volume_sink=captured.append,
                   now_iso=NOW_ISO)
    assert len(captured) == 1
    row = captured[0]
    assert row.symbol == "005930"
    assert row.vol_5m == 5 * 2_000_000.0
    # 2026-07-06 장중 probe 실측(J 계열 Σ분봉≈acml_vol·첫봉 4~8x 스파이크) → KR 생산 경로는 True 각인
    assert row.auction_in_first_bar is True
    assert KR_AUCTION_IN_FIRST_BAR is True
    assert row.run_id == rep.run_id
    assert row.to_dict()["auction_in_first_bar"] is True  # 필드 존재 + 실값(측정 계약)


def test_first5m_volume_row_to_dict_omits_none_run_id():
    """S01-Q3: run_id None(미배선) → to_dict 에서 omit(날조 금지). vol_5m/auction 필드는 항상 존재."""
    from stockbot.learning.measurement.first5m_volume import First5mVolumeRow

    d = First5mVolumeRow(symbol="005930", vol_5m=100.0).to_dict()
    assert d == {"symbol": "005930", "vol_5m": 100.0, "auction_in_first_bar": None}
    assert "run_id" not in d


def test_first5m_volume_omitted_without_intraday_provider(tmp_path: Path):
    """S01-Q3: intraday_provider 미주입 → vol_5m raw 부재 → first5m 원장 0줄(honest·날조 금지)."""
    from stockbot.learning.measurement.first5m_volume import First5mVolumeRow

    captured: list[First5mVolumeRow] = []
    run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "INTRADAY", TDATE, tmp_path,
             first5m_volume_sink=captured.append)
    assert captured == []


def test_factor_snapshot_omitted_without_sink(tmp_path: Path):
    """sink 미주입 → snapshot 생성 안 함(reject_sink 동형 게이트)·후보는 정상 생성."""
    bars = {f"S{i:02d}": _bar(f"S{i:02d}") for i in range(4)}
    rep = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path, top_n=2)
    assert rep.candidate_count >= 1


def test_factor_snapshot_requires_now_iso(tmp_path: Path):
    """now_iso 미주입 → snapshot skip(reject_tracker 동형·hidden-clock 금지·Codex MAJOR-2)·후보 정상."""
    bars = {f"S{i:02d}": _bar(f"S{i:02d}") for i in range(4)}
    captured: list[FactorSnapshot] = []
    rep = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path,
                   top_n=2, factor_snapshot_sink=captured.append)  # now_iso 없음
    assert captured == []            # 게이트로 skip(wall-clock asof 오염 차단)
    assert rep.candidate_count >= 1  # 후보는 정상 생성


def test_factor_snapshot_sink_failure_is_fail_soft(tmp_path: Path):
    """sink 예외가 candidate production을 막지 않음(trade-inert·Codex MAJOR-1)."""
    bars = {f"S{i:02d}": _bar(f"S{i:02d}") for i in range(4)}

    def _boom(_s: FactorSnapshot) -> None:
        raise RuntimeError("sink down")

    rep = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path,
                   top_n=2, now_iso=NOW_ISO, factor_snapshot_sink=_boom)
    assert rep.candidate_count >= 1            # 후보 정상 생산(sink 실패 무관·fail-soft)
    assert read_json(rep.path)["candidates"]   # candidate 파일 정상 기록


def test_factor_snapshot_byte_identical_to_no_sink(tmp_path: Path):
    """sink 주입이 candidate 생성·reject에 무영향(byte-identity: candidate 점수·reject record 동등)."""
    bars = {f"S{i:02d}": _bar(f"S{i:02d}") for i in range(8)}
    rej_a: list = []
    rep_a = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path / "a",
                     top_n=3, run_id="fixed", now_iso=NOW_ISO, reject_sink=rej_a.append)
    rej_b: list = []
    captured: list[FactorSnapshot] = []
    rep_b = run_scan(FakeProvider(bars), "KR", "INTRADAY", TDATE, tmp_path / "b",
                     top_n=3, run_id="fixed", now_iso=NOW_ISO, reject_sink=rej_b.append,
                     factor_snapshot_sink=captured.append)
    assert rep_a.candidate_count == rep_b.candidate_count
    assert rep_a.reject_count == rep_b.reject_count
    assert rep_a.scout_count == rep_b.scout_count
    body_a = read_json(rep_a.path)
    body_b = read_json(rep_b.path)

    def _cands(b: dict) -> list:
        return [(c["symbol"], c["rank"], c["context_score"],
                 c["intraday_potential_score"], c["swing_context_score"]) for c in b["candidates"]]

    assert _cands(body_a) == _cands(body_b)   # candidate 배열(점수 포함) 동등
    assert rej_a == rej_b                      # reject record 동등(dataclass eq·now_iso 고정)
    assert len(captured) > 0                   # sink 주입 시에만 생성


def test_factor_snapshot_to_dict_omits_none_signals():
    """to_dict: None(신호 부재)·scan_profile None은 omit(날조 금지)."""
    base = {
        "symbol": "X", "rank": 1, "run_id": "r", "asof": NOW_ISO,
        "selection_policy": "scout_score_v0", "scout_score": 50.0,
        "rvol_score": 40.0, "level_proximity_score": 60.0,
    }
    d = FactorSnapshot(**base).to_dict()
    assert "close_range_position" not in d
    assert "range_expansion_atr" not in d
    assert "scan_profile" not in d
    assert "raw_factors" not in d  # S1: 빈 raw_factors omit
    d2 = FactorSnapshot(**base, scan_profile="NXT_CLOSE",
                        close_range_position=0.8, range_expansion_atr=1.6,
                        raw_factors={"vwap_dev_pct": -2.5, "buy_strength_pct": 72.0}).to_dict()
    assert d2["scan_profile"] == "NXT_CLOSE"
    assert d2["close_range_position"] == 0.8
    assert d2["range_expansion_atr"] == 1.6
    assert d2["raw_factors"] == {"vwap_dev_pct": -2.5, "buy_strength_pct": 72.0}  # S1 raw 보존


# --------------------------------------------------------------------------
# S2 (D2): 워치리스트 큐레이션 훅 배선 (production-only·opt-in·fail-soft·trade-inert)
# --------------------------------------------------------------------------

from stockbot.markets.kr.sources.krx_universe import UniverseParams  # noqa: E402
from stockbot.scenario.watchlist import (  # noqa: E402
    REALTIME_RANK_OBSERVED_TAG,
    REALTIME_SEED_TAG,
    WATCHLIST_SEED_TAG,
    WatchlistCurationStore,
    WatchlistPolicy,
    add_registration,
)
from stockbot.shared.paths import watchlist_path  # noqa: E402


def _seed_store(tmp_path: Path, *symbols: str, source: str = "manual") -> WatchlistCurationStore:
    """지정 심볼들을 active 로 등록한 워치리스트 스토어(seed 테스트 fixture)."""
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    records: dict = {}
    for s in symbols:
        records = add_registration(records, s, source, "test-seed", on_date=TDATE)
    store.save(records)
    return store


def test_watchlist_hook_runs_on_production_scan(tmp_path: Path):
    """watchlist_store 주입 → 큐레이션 파일 기록(훅 실행·store-injection 게이트)."""
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "CLOSE", TDATE, tmp_path,
             watchlist_store=store)
    assert store.path.exists()          # 훅이 store.save 도달(0 등록이어도 파일 생성)


def test_watchlist_gate_is_store_injection_not_universe_params(tmp_path: Path):
    """S2-c 판별 교정: 게이트 = store-injection(universe_params 아님). 생산 러너는 P3-4 env 튜닝으로
    universe_params 를 non-None 으로 넘기므로, universe_params-None 게이트였다면 생산에서 dormant 였다.
    store 가 주입되면 universe_params 유무와 무관하게 훅이 실행된다(측정 스캔은 store 를 아예 주입하지
    않아 STRUCTURAL 스킵 — run_measurement_scan_once 에 watchlist_store 파라미터 자체가 없음)."""
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "CLOSE", TDATE, tmp_path,
             watchlist_store=store,
             universe_params=UniverseParams(min_market_cap=30_000_000_000.0,
                                            min_turnover=1_000_000_000.0))
    assert store.path.exists()          # store 주입 → universe_params 있어도 큐레이션 실행


def test_watchlist_hook_writes_eod_watch_marks(tmp_path: Path):
    """감시 품질 슬라이스(2026-07-19): 큐레이션 훅이 universe bulk 에서 active 워치 심볼의
    EOD 종가 마크를 영속(추가 API 콜 0) — surface_export current_price 폴백 소스.
    bulk 에 없는 심볼(정지·상폐 등)은 정직 생략(날조 0)."""
    from stockbot.shared.paths import watch_marks_path
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    records: dict = {}
    records = add_registration(records, "005930", "manual", "owner-pick", on_date=TDATE)
    records = add_registration(records, "999999", "manual", "absent-from-universe", on_date=TDATE)
    store.save(records)
    run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "CLOSE", TDATE, tmp_path,
             watchlist_store=store)
    payload = read_json(watch_marks_path(tmp_path.parent))  # observe_dir = output_dir.parent
    marks = payload["marks"]
    assert marks["005930"]["close"] == 10000.0          # universe bulk 종가 조인
    assert marks["005930"]["trading_date"] == TDATE
    assert "999999" not in marks                        # bulk 부재 = 정직 생략
    assert payload["trading_date"] == TDATE


def test_watchlist_registration_stamps_scan_strategy(tmp_path: Path):
    """자동 등록이 후보의 scan_strategy·capture_price 를 레코드에 스탬프(감시 품질 슬라이스 —
    0/83 빈칸 갭 봉합). score_cut=-inf 정책으로 등록을 강제해 비공허(등록 1건 하드 어서트)."""
    store = WatchlistCurationStore(watchlist_path(tmp_path))
    run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "CLOSE", TDATE, tmp_path,
             watchlist_store=store,
             watchlist_policy=WatchlistPolicy(score_cut=-1e9))  # 모든 후보 등록 자격
    recs = store.load()
    active = [r for r in recs.values() if r.active]
    assert len(active) == 1                       # 등록 실발생(공허 방지)
    rec = active[0]
    # capture_price: 후보 스탬프 또는 universe bulk 종가 폴백 — 어느 경로든 10000.0 이어야 한다.
    assert rec.capture_price == 10000.0
    # scan_strategy: 방금 쓴 candidate 파일의 라벨과 동일 값 스탬프(라벨 None 이면 None — 날조 0).
    cand_files = sorted(tmp_path.glob("KR_CLOSE_*.json"))
    payload = read_json(cand_files[-1])
    cand = next(c for c in payload["candidates"] if c["symbol"] == "005930")
    assert rec.scan_strategy == cand.get("scan_strategy")


def test_watchlist_store_none_is_inert(tmp_path: Path):
    """watchlist_store 미주입(기본 None) → 큐레이션 부작용 0, 후보는 정상 생산."""
    rep = run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "CLOSE", TDATE, tmp_path)
    assert rep.candidate_count >= 1
    assert not watchlist_path(tmp_path).exists()


def test_watchlist_hook_fail_soft_does_not_abort_scan(tmp_path: Path):
    """큐레이션 스토어가 터져도 후보 산출은 절대 중단되지 않는다(fail-soft)."""
    class _BrokenStore:
        path = tmp_path / "never.json"
        def load(self):
            raise OSError("boom")

    rep = run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "CLOSE", TDATE, tmp_path,
                   watchlist_store=_BrokenStore())
    assert rep.candidate_count >= 1     # 후보 파일 정상 생산
    assert rep.path is not None and rep.path.exists()


# --------------------------------------------------------------------------
# S2-c: universe SEED (필터 탈락 워치리스트 심볼 강제 합류 · 측정 무결)
# --------------------------------------------------------------------------


def test_seed_symbol_joins_funnel_with_provenance_tag(tmp_path: Path):
    """필터 탈락(소형주) 워치리스트 심볼이 seed 로 후보 파일에 합류 + WATCHLIST_SEED 태그(통점 b)."""
    store = _seed_store(tmp_path, "SEED")
    provider = FakeProvider({
        "BIG": _bar("BIG"),
        "SEED": _bar("SEED", market_cap_krw=1_000_000_000),  # 10억 < 1000억 → universe 탈락
    })
    rep = run_scan(provider, "KR", "CLOSE", TDATE, tmp_path, watchlist_store=store)
    by_sym = {c["symbol"]: c for c in read_json(rep.path)["candidates"]}
    assert "BIG" in by_sym                                       # universe 후보(불변)
    assert "SEED" in by_sym                                      # seed 합류
    assert WATCHLIST_SEED_TAG in by_sym["SEED"]["engine_votes"]  # provenance 태그 부착
    assert WATCHLIST_SEED_TAG not in by_sym["BIG"]["engine_votes"]  # universe 엔 미부착


def test_seed_bypasses_scout_threshold(tmp_path: Path):
    """seed 는 오늘 hotness 무관 감시 — scout 임계 미달(저 RVOL)이어도 합류."""
    store = _seed_store(tmp_path, "QUIET")
    provider = FakeProvider({
        "BIG": _bar("BIG"),
        # 소형주(필터 탈락) + rvol 0.5(<1.5 → 정상 scout 라면 탈락)
        "QUIET": _bar("QUIET", market_cap_krw=1_000_000_000, rvol=0.5),
    })
    rep = run_scan(provider, "KR", "CLOSE", TDATE, tmp_path, watchlist_store=store)
    syms = {c["symbol"] for c in read_json(rep.path)["candidates"]}
    assert "QUIET" in syms   # 저 RVOL seed 도 감시 위해 합류


def test_realtime_seed_rescues_universe_symbol_that_failed_scout(tmp_path: Path):
    """완료봉 universe 통과 후 scout 탈락한 장중 hot symbol도 실시간 seed로 재합류한다."""
    provider = FakeProvider({
        "BIG": _bar("BIG"),
        # 유동성 universe는 통과하지만 RVOL/구조 scout는 탈락한다.
        "HOT": _bar(
            "HOT", rvol=0.5, prior_high=None, prior_low=None, vwap=None,
            open=10000.0, high=10100.0, low=9900.0, close=10000.0,
        ),
    })
    snapshots: list[FactorSnapshot] = []
    rep = run_scan(
        provider,
        "KR",
        "INTRADAY",
        TDATE,
        tmp_path,
        realtime_seed_symbols=frozenset({"HOT"}),
        now_iso=NOW_ISO,
        factor_snapshot_sink=snapshots.append,
    )
    rows = read_json(rep.path)["candidates"]
    hot = [row for row in rows if row["symbol"] == "HOT"]
    assert len(hot) == 1
    assert REALTIME_SEED_TAG in hot[0]["engine_votes"]
    # seed 구제 후보는 universe-origin 랭킹/팩터 모집단을 오염시키지 않는다.
    assert {snap.symbol for snap in snapshots} == {"BIG"}


def test_normal_scout_realtime_rank_adds_observed_provenance_without_seed_semantics(
    tmp_path: Path,
):
    rep = run_scan(
        FakeProvider({"BIG": _bar("BIG")}),
        "KR",
        "INTRADAY",
        TDATE,
        tmp_path,
        realtime_seed_symbols=frozenset({"BIG"}),
    )
    rows = [row for row in read_json(rep.path)["candidates"] if row["symbol"] == "BIG"]
    assert len(rows) == 1
    assert REALTIME_RANK_OBSERVED_TAG in rows[0]["engine_votes"]
    assert REALTIME_SEED_TAG not in rows[0]["engine_votes"]
    assert rows[0]["candidate_evidence"]["origin"] == "UNIVERSE_SCAN"


def test_seed_absent_from_raw_is_honest_skipped(tmp_path: Path):
    """워치리스트 심볼이 raw 스냅샷에 없으면 honest-skip(크래시 없음·파일 미포함·워치 잔존)."""
    store = _seed_store(tmp_path, "GHOST")           # raw 에 없음
    rep = run_scan(FakeProvider({"BIG": _bar("BIG")}), "KR", "CLOSE", TDATE, tmp_path,
                   watchlist_store=store)
    syms = {c["symbol"] for c in read_json(rep.path)["candidates"]}
    assert "GHOST" not in syms
    assert "BIG" in syms


def test_seed_symbol_already_in_universe_not_double_processed(tmp_path: Path):
    """워치리스트 심볼이 universe 도 통과하면 seed 로 재처리 안 함(중복·태그 없음)."""
    store = _seed_store(tmp_path, "BIG")             # universe 통과 종목이 워치리스트에도 있음
    rep = run_scan(FakeProvider({"BIG": _bar("BIG")}), "KR", "CLOSE", TDATE, tmp_path,
                   watchlist_store=store)
    cands = read_json(rep.path)["candidates"]
    big = [c for c in cands if c["symbol"] == "BIG"]
    assert len(big) == 1                              # 중복 후보 아님
    assert WATCHLIST_SEED_TAG not in big[0]["engine_votes"]  # universe 경로라 seed 태그 없음


def test_seed_does_not_contaminate_measurement(tmp_path: Path):
    """seed 합류해도 factor_snapshot·reject 모집단은 universe-only(코호트 오염 0)."""
    store = _seed_store(tmp_path, "SEED")
    provider = FakeProvider({
        "BIG": _bar("BIG"),
        "SEED": _bar("SEED", market_cap_krw=1_000_000_000),
    })
    snaps: list = []
    rejects: list = []
    run_scan(provider, "KR", "CLOSE", TDATE, tmp_path, watchlist_store=store,
             now_iso=NOW_ISO, factor_snapshot_sink=snaps.append, reject_sink=rejects.append)
    # factor snapshot = universe(BIG)만 — SEED 미유입
    snap_syms = {s.symbol for s in snaps}
    assert snap_syms == {"BIG"}
    # SEED 는 여전히 UNIVERSE_FILTER reject(측정 모집단 정의 불변)
    seed_rej = [r for r in rejects if r.symbol == "SEED"]
    assert len(seed_rej) == 1
    assert seed_rej[0].blocked_gate is Gate.UNIVERSE_FILTER
    # baseline accepted = universe-only written(BIG) — SEED 는 accepted 에 미포함
    assert seed_rej[0].universe_baseline.accepted_count == 1


def test_seed_leaves_universe_measurement_byte_identical(tmp_path: Path):
    """seed 여부가 universe 측정(factor_snapshot·reject)을 바꾸지 않는다(byte-identical)."""
    bars = {"BIG": _bar("BIG"), "SEED": _bar("SEED", market_cap_krw=1_000_000_000)}

    def run(store: WatchlistCurationStore, out: Path):
        snaps: list = []
        rej: list = []
        run_scan(FakeProvider(bars), "KR", "CLOSE", TDATE, out, watchlist_store=store,
                 now_iso=NOW_ISO, run_id="fixed",
                 factor_snapshot_sink=snaps.append, reject_sink=rej.append)
        return [s.to_dict() for s in snaps], [r.to_dict() for r in rej]

    # (a) SEED 를 워치리스트에 등록 → seed 로 합류
    a = tmp_path / "a"
    a.mkdir()
    seeded_snaps, seeded_rej = run(_seed_store(a, "SEED"), a)
    # (b) SEED 미등록(빈 스토어) → SEED 는 그냥 필터 탈락
    b = tmp_path / "b"
    b.mkdir()
    notseed_snaps, notseed_rej = run(WatchlistCurationStore(watchlist_path(b)), b)
    # universe 측정 전량 동일(seed 는 측정에 스며들지 않음)
    assert seeded_snaps == notseed_snaps
    assert seeded_rej == notseed_rej


# === A1: 뉴스 테마 클러스터 → THEME_* cohort 태그 (cross-symbol·측정축·trade-inert) ===

from datetime import datetime  # noqa: E402

from stockbot.strategies.signals.event.news_velocity import NewsArticleRow  # noqa: E402

_NEWS_NOW = datetime.fromisoformat(NOW_ISO)


class _FakeNewsProvider:
    """NewsVelocityProvider seam(테스트용) — 티커 → 표제 목록."""

    def __init__(self, titles_by_symbol: dict[str, list[str]]) -> None:
        self._titles = titles_by_symbol

    def get_articles(self, symbol: str):
        return [
            NewsArticleRow(pub_date=_NEWS_NOW.replace(hour=8, minute=0), title=t)
            for t in self._titles.get(symbol, [])
        ]


def _cand_by_symbol(data: dict) -> dict[str, dict]:
    return {c["symbol"]: c for c in data["candidates"]}


def test_theme_leader_cohort_tagged_end_to_end(tmp_path: Path):
    # A,B,C 세 종목이 "방산" 테마 공유(size 3 클러스터). A·B 는 거래대금 상위(리더), C 는 하위(멤버만).
    bars = {
        "A": _bar("A", volume=2_000_000),   # turnover 200억 (leader)
        "B": _bar("B", volume=2_000_000),   # turnover 200억 (leader)
        "C": _bar("C", volume=1_000_000),   # turnover 100억 (member only)
    }
    news = _FakeNewsProvider({
        "A": ["에이 방산 급등"],
        "B": ["비 방산 호조"],
        "C": ["씨 방산 부문"],
    })
    rep = run_scan(FakeProvider(bars), "KR", "CLOSE", TDATE, tmp_path,
                   news_provider=news, news_now=_NEWS_NOW)
    cands = _cand_by_symbol(read_json(rep.path))
    # 세 종목 모두 클러스터 멤버.
    for sym in ("A", "B", "C"):
        assert "THEME_CLUSTER_MEMBER" in cands[sym]["engine_votes"]
    # A·B = 리더 → THEME_LEADER_CANDIDATE + SCREENER_THEME_LEADER(turnover 200억 ≥ 50억 floor).
    for sym in ("A", "B"):
        assert "THEME_LEADER_CANDIDATE" in cands[sym]["engine_votes"]
        assert "SCREENER_THEME_LEADER" in cands[sym]["engine_votes"]
    # C = 멤버지만 리더 아님 → 리더/검색식 태그 없음.
    assert "THEME_LEADER_CANDIDATE" not in cands["C"]["engine_votes"]
    assert "SCREENER_THEME_LEADER" not in cands["C"]["engine_votes"]


def test_no_theme_tags_without_news_provider(tmp_path: Path):
    # 뉴스 provider 미주입 = 테마 substrate off → THEME_* 태그 0(byte-identical 경로).
    bars = {"A": _bar("A"), "B": _bar("B"), "C": _bar("C")}
    rep = run_scan(FakeProvider(bars), "KR", "CLOSE", TDATE, tmp_path)
    for c in read_json(rep.path)["candidates"]:
        assert "THEME_CLUSTER_MEMBER" not in c["engine_votes"]
        assert "SCREENER_THEME_LEADER" not in c["engine_votes"]


def test_theme_below_min_cluster_size_no_tag(tmp_path: Path):
    # 2종목만 공유(size 2 < THEME_MIN_CLUSTER_SIZE 3) → 클러스터 미형성 → 태그 0.
    bars = {"A": _bar("A"), "B": _bar("B"), "C": _bar("C")}
    news = _FakeNewsProvider({
        "A": ["에이 방산 급등"], "B": ["비 방산 호조"], "C": ["씨 반도체 실적"],
    })
    rep = run_scan(FakeProvider(bars), "KR", "CLOSE", TDATE, tmp_path,
                   news_provider=news, news_now=_NEWS_NOW)
    for c in read_json(rep.path)["candidates"]:
        assert "THEME_CLUSTER_MEMBER" not in c["engine_votes"]


class _CountingNewsProvider:
    """get_articles 호출 횟수를 심볼별로 센다(no-double-fetch 회귀 방지)."""

    def __init__(self, titles_by_symbol: dict[str, list[str]]) -> None:
        self._titles = titles_by_symbol
        self.calls: dict[str, int] = {}

    def get_articles(self, symbol: str):
        self.calls[symbol] = self.calls.get(symbol, 0) + 1
        return [
            NewsArticleRow(pub_date=_NEWS_NOW.replace(hour=8, minute=0), title=t)
            for t in self._titles.get(symbol, [])
        ]


def test_news_fetched_once_per_symbol(tmp_path: Path):
    # 테마 키워드 수집 + velocity enrich 가 같은 심볼 뉴스를 읽어도 scan-scoped 캐시로 fetch 1회(이중 호출 0).
    bars = {"A": _bar("A"), "B": _bar("B")}
    news = _CountingNewsProvider({"A": ["에이 방산 급등"], "B": ["비 방산 호조"]})
    run_scan(FakeProvider(bars), "KR", "CLOSE", TDATE, tmp_path,
             news_provider=news, news_now=_NEWS_NOW)
    assert news.calls == {"A": 1, "B": 1}  # 각 심볼 정확히 1회(테마+velocity 공유)


class _BrokenNewsProvider:
    def get_articles(self, symbol: str):
        raise RuntimeError("news backend down")


def test_broken_news_provider_fail_soft(tmp_path: Path):
    # 뉴스 fetch 예외가 후보 산출을 절대 막지 않는다(fail-soft·high-recall 보호).
    bars = {"A": _bar("A"), "B": _bar("B")}
    rep = run_scan(FakeProvider(bars), "KR", "CLOSE", TDATE, tmp_path,
                   news_provider=_BrokenNewsProvider(), news_now=_NEWS_NOW)
    assert rep.candidate_count == 2  # 스캔 정상 완료
    for c in read_json(rep.path)["candidates"]:
        assert "THEME_CLUSTER_MEMBER" not in c["engine_votes"]


def test_theme_tags_do_not_change_rank_score(tmp_path: Path):
    # THEME_* cohort 는 family={} → context_score(정렬 키)는 뉴스 provider 유무와 무관(trade-inert).
    bars = {"A": _bar("A", volume=2_000_000), "B": _bar("B", volume=2_000_000),
            "C": _bar("C", volume=1_000_000)}
    news = _FakeNewsProvider({"A": ["에이 방산 급등"], "B": ["비 방산 호조"], "C": ["씨 방산 부문"]})
    rep0 = run_scan(FakeProvider(bars), "KR", "CLOSE", TDATE, tmp_path / "a")
    rep1 = run_scan(FakeProvider(bars), "KR", "CLOSE", TDATE, tmp_path / "b",
                    news_provider=news, news_now=_NEWS_NOW)
    score0 = {c["symbol"]: c["context_score"] for c in read_json(rep0.path)["candidates"]}
    score1 = {c["symbol"]: c["context_score"] for c in read_json(rep1.path)["candidates"]}
    assert score0 == score1  # 테마 태그는 랭킹 점수/정렬에 무영향


# ---------------------------------------------------------------------------
# W3-4 접근 성격 fact 커버리지 카운터 (관측 채널 1줄)
# ---------------------------------------------------------------------------

def test_approach_facts_coverage_counter():
    from stockbot.app.scan.scan_orchestrator import _approach_facts_coverage
    from stockbot.shared.contracts.candidate_schema import (
        ApproachFacts,
        CandidateItem,
        EngineFamilyScores,
        KeyLevels,
    )

    def _item(af: ApproachFacts) -> CandidateItem:
        return CandidateItem(
            symbol="X", rank=1, context_score=50.0, intraday_potential_score=50.0,
            swing_context_score=50.0, candidate_types=("SWING_BREAKOUT",),
            engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
            key_levels=KeyLevels(), activation_required=(), risk_flags=(),
            engine_votes=(), approach_facts=af,
        )

    items = [
        _item(ApproachFacts(rvol=2.0, buy_strength_pct=60.0, nearest_level_dist_atr=1.0)),
        _item(ApproachFacts(rvol=1.5)),  # buy_strength·nearest 부재(게이팅)
        _item(ApproachFacts()),          # 재료 전무
        _item(ApproachFacts(rvol=3.0, nearest_level_dist_atr=0.5)),
    ]
    cov = _approach_facts_coverage(items)
    assert cov["n"] == 4
    assert cov["rvol"] == 0.75              # 3/4
    assert cov["buy_strength_pct"] == 0.25  # 1/4
    assert cov["nearest_level_dist_atr"] == 0.5  # 2/4


def test_approach_facts_coverage_empty():
    from stockbot.app.scan.scan_orchestrator import _approach_facts_coverage

    cov = _approach_facts_coverage([])
    assert cov == {"n": 0, "rvol": 0.0, "buy_strength_pct": 0.0, "nearest_level_dist_atr": 0.0}


def _basis_item(basis):
    from stockbot.shared.contracts.candidate_schema import (
        CandidateItem,
        EngineFamilyScores,
        KeyLevels,
    )
    return CandidateItem(
        symbol="X", rank=1, context_score=50.0, intraday_potential_score=50.0,
        swing_context_score=50.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(),
        engine_votes=(), scenario_basis=basis,
    )


def test_scenario_basis_distribution_counter():
    """A-2 계측: 상위 N 후보의 basis 점유율(generic vs setup vs none)."""
    from stockbot.app.scan.scan_orchestrator import _scenario_basis_distribution

    items = [
        _basis_item("structure_generic"),
        _basis_item("structure_generic"),
        _basis_item("breakout_level"),
        _basis_item(None),
    ]
    dist = _scenario_basis_distribution(items)
    assert dist["n"] == 4
    assert dist["generic"] == 0.5           # 2/4
    assert dist["generic_count"] == 2
    assert dist["setup"] == 0.25            # 1/4 (breakout_level ∈ 3 archetype)
    assert dist["none"] == 0.25             # 1/4


def test_scenario_basis_distribution_empty():
    from stockbot.app.scan.scan_orchestrator import _scenario_basis_distribution

    assert _scenario_basis_distribution([]) == {
        "n": 0, "generic": 0.0, "setup": 0.0, "none": 0.0, "generic_count": 0,
    }


# ════════════ W2: build_news_digest — 실참조 기사만·추가 콜 0 ════════════


def test_build_news_digest_cached_only_and_tag_filtered():
    from dataclasses import dataclass, field
    from datetime import UTC, datetime

    from stockbot.app.scan.scan_orchestrator import _ScanNewsCache, build_news_digest
    from stockbot.strategies.signals.event.news_velocity import NewsArticleRow

    calls: list[str] = []

    class _Prov:
        def get_articles(self, symbol):
            calls.append(symbol)
            return [NewsArticleRow(pub_date=datetime(2026, 7, 18, 1, 0, tzinfo=UTC), title=f"old {symbol}"),
                    NewsArticleRow(pub_date=datetime(2026, 7, 18, 2, 0, tzinfo=UTC), title=f"latest {symbol}")]

    cache = _ScanNewsCache(_Prov())
    cache.get_articles("005930")  # 스캔이 참조한 심볼(캐시 적재)

    @dataclass
    class _C:
        symbol: str
        rank: int
        engine_votes: tuple = field(default_factory=tuple)

    ranked = [
        _C("005930", 1, ("CATALYST_ORDER_WIN", "SECTOR_LEADING")),
        _C("000660", 2, ("NEWS_VELOCITY_SURGE",)),   # 태그 있으나 캐시 미적재(참조 안 함) → 제외
        _C("035420", 3, ("SECTOR_LEADING",)),        # 뉴스 태그 없음 → 제외
    ]
    digest = build_news_digest(cache, ranked)
    assert digest is not None and len(digest) == 1
    assert digest[0]["symbol"] == "005930" and digest[0]["title"] == "latest 005930"
    assert digest[0]["tags"] == ["CATALYST_ORDER_WIN"]  # 뉴스/촉매/테마 prefix 만
    assert calls == ["005930"], "digest 조립이 추가 API 콜을 만들면 red line 위반"


def test_build_news_digest_none_when_unwired():
    from stockbot.app.scan.scan_orchestrator import build_news_digest

    assert build_news_digest(None, []) is None


# ── W6-e: 시장 내부지표 3축이 스캔 경로의 후보 파일까지 간다 ──────────────────────────────

def _internals_snapshot(*, above_ratio: float = 0.75, sessions: int = 210):
    """결정론 커널 산출 — 4 종목 중 3 종목이 이평 위(75%)인 세션 축."""
    from stockbot.market_data.breadth_internals import (
        BreadthInternalsParams,
        compute_breadth_internals,
    )

    axis: list[str] = []
    year, month, day = 2025, 1, 1
    while len(axis) < sessions:
        axis.append(f"{year:04d}{month:02d}{day:02d}")
        day += 1
        if day > 28:
            day, month = 1, month + 1
        if month > 12:
            month, year = 1, year + 1
    panel = {}
    for index in range(4):
        rising = index < round(4 * above_ratio)
        step = 1.01 if rising else 0.99
        panel[f"S{index}"] = tuple(
            DailyBar(
                date=session, open=10.0 * step**i, high=10.5 * step**i,
                low=9.5 * step**i, close=10.0 * step**i, volume=1_000.0,
            )
            for i, session in enumerate(axis)
        )
    return compute_breadth_internals(
        panel, axis,
        params=BreadthInternalsParams(
            ma_windows=(20, 50, 200), high_low_window=200, min_members=2,
        ),
    )


def _cached_build(anchor: str = "20260601"):
    from stockbot.markets.kr.sources.krx_breadth_provider import (
        BreadthSourceProvenance,
        CachedBreadthBuild,
    )

    snapshot = _internals_snapshot()
    return CachedBreadthBuild(
        requested_anchor=anchor,
        effective_anchor=anchor,
        window_sessions=210,
        snapshot=None,
        internals={"KOSPI": snapshot, "KOSDAQ": snapshot},
        concentration_hhi={"KOSPI": 0.1295, "KOSDAQ": 0.0056},
        provenance=BreadthSourceProvenance(
            sources=("LOCAL_CACHE",), asof=anchor, stale=False,
        ),
        symbols_scanned=4,
        symbols_with_anchor_bar=4,
    )


def test_breadth_internals_fill_the_three_null_axes_in_the_scan_file(tmp_path: Path):
    """§3-O 소비자 배선 — 데스크가 읽는 3축을 **스캔 경로가 실제로 생산**한다.

    구 상태: 폴백 데몬만 이 3축을 채우고 스캔 후보 파일은 탄생 이래 계속 null 이었다.
    """
    provider = FakeProvider({"005930": _bar("005930")})
    build = _cached_build()

    rep = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        market_breadth_provider=_Breadth(_strong_snap()),
        board_context_provider=None,
        breadth_build=build,
        run_id="breadth-internals-wiring",
        now_iso="2026-06-01T00:00:00+00:00",
    )
    mc = read_json(rep.path)["provenance"]["market_context"]
    assert mc["kospi"]["above_ma200_pct"] == 75.0
    assert mc["kospi"]["concentration_hhi"] == 0.1295
    assert mc["kosdaq"]["concentration_hhi"] == 0.0056
    # 지수 봉이 없으면 "지수 상승 vs 종목 하락" 판정은 불가 = None(False 로 접지 않는다).
    assert mc["kospi"]["index_up_breadth_down"] is None
    # 형제 키(BoardContext 계약에 자리가 없는 축)도 같은 파일에 실린다.
    internals = mc["breadth_internals"]
    assert internals["effective_anchor"] == "20260601"
    assert internals["boards"]["KOSPI"]["above_ma20_pct"] is not None
    assert internals["boards"]["KOSPI"]["concentration_hhi"] == 0.1295
    assert internals["measurement_contract"]["min_observations"] > 0


def test_scan_file_is_byte_identical_without_a_breadth_build(tmp_path: Path):
    """뮤테이션 락 — build 를 빼면 3축이 정확히 None 으로 돌아가고 후보 본문은 무변경."""
    provider = FakeProvider({"005930": _bar("005930")})
    kwargs = {
        "market_breadth_provider": _Breadth(_strong_snap()),
        "run_id": "breadth-internals-wiring",
        "now_iso": "2026-06-01T00:00:00+00:00",
    }
    wired = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        breadth_build=_cached_build(), **kwargs,
    )
    wired_doc = read_json(wired.path)
    plain = run_scan(provider, "KR", "PREMARKET", TDATE, tmp_path, **kwargs)
    plain_doc = read_json(plain.path)

    assert wired_doc["candidates"] == plain_doc["candidates"]        # 랭킹 무영향(가중 0)
    plain_mc = plain_doc["provenance"]["market_context"]
    assert plain_mc["kospi"]["above_ma200_pct"] is None
    assert plain_mc["kospi"]["concentration_hhi"] is None
    assert "breadth_internals" not in plain_mc
    # 그리고 배선본은 실제로 값이 달랐다(tautology 방지).
    assert wired_doc["provenance"]["market_context"]["kospi"]["above_ma200_pct"] == 75.0


def test_warm_build_is_reused_and_never_reassembled_in_the_scan(tmp_path: Path, monkeypatch):
    """조립 비용(실측 4.6~6.0s·213MB)은 스캔이 물지 않는다 — 폴백 데몬 memo 재사용뿐."""
    from stockbot.app.scan import scan_orchestrator as subject
    from stockbot.markets.kr.market_context import market_context_builder as mcb

    build = _cached_build()
    monkeypatch.setitem(mcb._BREADTH_BUILD_CACHE, "warm-key", ("20260601", build))
    # 스캔이 캐시 조립 함수를 부르면 즉시 실패한다(호출 0 을 락).
    monkeypatch.setattr(
        mcb, "_cached_breadth_build",
        lambda *_a, **_k: pytest.fail("scan must not assemble the breadth cache"),
    )
    assert subject._warm_breadth_build("20260601") is build

    provider = FakeProvider({"005930": _bar("005930")})
    rep = run_scan(
        provider, "KR", "PREMARKET", TDATE, tmp_path,
        market_breadth_provider=_Breadth(_strong_snap()),
        run_id="breadth-warm-reuse",
        now_iso="2026-06-01T00:00:00+00:00",
    )
    assert read_json(rep.path)["provenance"]["market_context"]["kospi"][
        "above_ma200_pct"
    ] == 75.0


def test_warm_build_never_uses_a_session_after_the_scan_anchor():
    """look-ahead 금지 — 앵커보다 뒤의 캐시는 집지 않는다(빈 memo 는 None)."""
    from stockbot.app.scan import scan_orchestrator as subject
    from stockbot.markets.kr.market_context import market_context_builder as mcb

    saved = dict(mcb._BREADTH_BUILD_CACHE)
    mcb._BREADTH_BUILD_CACHE.clear()
    try:
        assert subject._warm_breadth_build("20260601") is None
        mcb._BREADTH_BUILD_CACHE["future"] = ("20260701", _cached_build("20260701"))
        assert subject._warm_breadth_build("20260601") is None
        mcb._BREADTH_BUILD_CACHE["past"] = ("20260528", _cached_build("20260528"))
        picked = subject._warm_breadth_build("20260601")
        assert picked is not None and picked.effective_anchor == "20260528"
    finally:
        mcb._BREADTH_BUILD_CACHE.clear()
        mcb._BREADTH_BUILD_CACHE.update(saved)
