"""KrxBarProvider 단위 테스트 (A-1).

by_ticker_fn / history_fn / sleep_fn 주입으로 네트워크 0. 거래일 캘린더(레퍼런스 ticker
by_date) → 거래일에만 by_ticker, 오늘 partial 제외, RVOL 분모=이전20일, 부족이력 제외 검증.
"""
from __future__ import annotations

from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

from stockbot.markets.kr.sources.krx_bar_provider import KrxBarProvider
from stockbot.markets.kr.sources.krx_ohlcv import OhlcvSnapshotRow
from stockbot.shared.contracts.bar_integrity import (
    CODE_SESSION_BARS_MISSING,
    PRICE_BASIS_RAW,
    BarIntegrityVerdict,
)
from stockbot.shared.contracts.daily_bar import DailyBar

TODAY = "20260202"
_KST = ZoneInfo("Asia/Seoul")


def _now_intraday() -> datetime:
    """TODAY 12:00 KST (before the 15:30 close) -> today's session NOT complete -> today excluded
    (the pre-SCAN-3 'drop today partial' behavior these tests assert)."""
    return datetime(2026, 2, 2, 12, 0, tzinfo=_KST)


def _now_postclose() -> datetime:
    """TODAY 16:00 KST (after 15:30 close) -> today's session complete -> today INCLUDED (SCAN-3)."""
    return datetime(2026, 2, 2, 16, 0, tzinfo=_KST)


def _sessions(n: int) -> list[str]:
    """today 포함 ascending 날짜 n+1개(마지막=today=partial). 캘린더는 이걸 거래일로 신뢰."""
    base = datetime.strptime(TODAY, "%Y%m%d")
    completed = [(base - timedelta(days=(n - i))).strftime("%Y%m%d") for i in range(n)]
    return [*completed, TODAY]


def _row(t: str, px: float, vol: float, cap: float = 5e11) -> OhlcvSnapshotRow:
    return OhlcvSnapshotRow(ticker=t, open=px, high=px * 1.02, low=px * 0.98,
                            close=px, volume=vol, market_cap_krw=cap)


def _make_provider(*, universe_window=25, min_history_bars=21, now_fn=_now_intraday):
    """24 완료세션 + today. AAA=전세션 정상, NEW=최근 5세션만(부족), DEAD=오늘 0가(정지)."""
    all_dates = _sessions(24)  # 24 completed + today
    completed = all_dates[:-1]

    def calendar_fn(start, end):
        # 지수 캘린더(거래일, today 포함 ascending).
        return list(all_dates)

    def history_fn(start, end, ticker):
        # get_daily_history 용: 종목별 history(오늘 포함).
        return tuple(DailyBar(d, 100, 101, 99, 100, 1000) for d in all_dates)

    def by_ticker_fn(date, market):
        # KOSPI 서브마켓에만 AAA/NEW/DEAD 배치(KOSDAQ 빈 dict).
        if market != "KOSPI":
            return {}
        out: dict[str, OhlcvSnapshotRow] = {}
        # AAA: 모든 완료세션 + today. volume 1000 고정, 단 최신 완료세션은 3000(rvol≈3)
        if date in completed or date == TODAY:
            idx = completed.index(date) if date in completed else len(completed)
            vol = 3000.0 if date == completed[-1] else 1000.0
            out["AAA"] = _row("AAA", 100.0 + idx, vol)
        # NEW: 최근 5 완료세션만(부족 → 제외)
        if date in completed[-5:]:
            out["NEW"] = _row("NEW", 50.0, 1000.0)
        # DEAD: today에 0가(정지) → 최신세션 존재하나 비유한/0 → series서 제외 → 부족 제외
        if date == completed[-1]:
            out["DEAD"] = _row("DEAD", 0.0, 0.0)  # 0가 = 제외 대상
        return out

    return KrxBarProvider(
        "KR", today_yyyymmdd=TODAY, universe_window=universe_window,
        min_history_bars=min_history_bars, min_latest_session_tickers=1,  # 테스트 universe 작음
        sleep_fn=lambda s: None, by_ticker_fn=by_ticker_fn, history_fn=history_fn,
        calendar_fn=calendar_fn, now_fn=now_fn,
    ), completed


def test_unsupported_market_raises():
    import pytest
    with pytest.raises(ValueError, match="지원하지 않는 market"):
        KrxBarProvider("US", today_yyyymmdd=TODAY, now_fn=_now_intraday, sleep_fn=lambda s: None,
                       by_ticker_fn=lambda d, m: {}, history_fn=lambda s, e, t: ())


def test_latest_completed_date_drops_today():
    prov, completed = _make_provider()
    assert prov.latest_completed_date == (
        f"{completed[-1][:4]}-{completed[-1][4:6]}-{completed[-1][6:8]}"
    )
    # today는 절대 latest가 아님
    assert prov.latest_completed_date != "2026-02-02"


def test_universe_builds_bar_with_indicators_and_rvol():
    prov, completed = _make_provider()
    bars = prov.get_universe_bars("KR", "2026-02-02")
    assert "AAA" in bars
    bar = bars["AAA"]
    assert bar.trading_date == f"{completed[-1][:4]}-{completed[-1][4:6]}-{completed[-1][6:8]}"
    # 최신 완료세션 volume=3000, 이전 20일 평균=1000 → rvol≈3
    assert 2.5 < bar.rvol < 3.5
    assert bar.atr_14 > 0
    assert bar.avg_volume_20 > 0
    assert bar.vwap is None and bar.premarket_high is None  # KRX 일봉엔 없음
    assert bar.prior_high > 0 and bar.prior_low > 0


def test_universe_stamps_board_from_fetch_submarket():
    """안 B: 페치 서브마켓(KOSPI/KOSDAQ)이 곧 종목 보드 → BarData.board 사실값 스탬프."""
    all_dates = _sessions(24)
    completed = all_dates[:-1]

    def by_ticker_fn(date, market):
        out: dict[str, OhlcvSnapshotRow] = {}
        # KOS: KOSPI 소속 · KDQ: KOSDAQ 소속 — 둘 다 전 세션 정상.
        ticker = "KOS" if market == "KOSPI" else "KDQ" if market == "KOSDAQ" else None
        if ticker is None:
            return out
        if date in completed or date == TODAY:
            out[ticker] = _row(ticker, 100.0, 1000.0)
        return out

    prov = KrxBarProvider(
        "KR", today_yyyymmdd=TODAY, universe_window=25, min_history_bars=21,
        min_latest_session_tickers=1, sleep_fn=lambda s: None, by_ticker_fn=by_ticker_fn,
        history_fn=lambda s, e, t: tuple(DailyBar(d, 100, 101, 99, 100, 1000) for d in all_dates),
        calendar_fn=lambda s, e: list(all_dates), now_fn=_now_intraday,
    )
    bars = prov.get_universe_bars("KR", "2026-02-02")
    assert bars["KOS"].board == "KOSPI"
    assert bars["KDQ"].board == "KOSDAQ"


def test_merged_kr_fallback_keeps_board_unknown_and_custom_provider_name():
    all_dates = _sessions(24)
    completed = all_dates[:-1]

    def by_ticker_fn(date, market):
        assert market == "KR"
        return {"AAA": _row("AAA", 100.0, 1000.0)} if date in completed else {}

    provider = KrxBarProvider(
        "KR",
        today_yyyymmdd=TODAY,
        min_latest_session_tickers=1,
        submarkets=("KR",),
        source_name="krx_kis_fallback",
        sleep_fn=lambda _s: None,
        by_ticker_fn=by_ticker_fn,
        history_fn=lambda _s, _e, _t: (),
        calendar_fn=lambda _s, _e: all_dates,
        now_fn=_now_intraday,
    )

    bars = provider.get_universe_bars("KR", "2026-02-02")

    assert provider.name == "krx_kis_fallback"
    assert bars["AAA"].board is None


def test_latest_snapshot_probe_reuses_rows_in_full_universe_build():
    all_dates = _sessions(24)
    completed = all_dates[:-1]
    calls = []

    def by_ticker_fn(date, market):
        calls.append((date, market))
        return {"AAA": _row("AAA", 100.0, 1000.0)} if market == "KOSPI" else {}

    provider = KrxBarProvider(
        "KR",
        today_yyyymmdd=TODAY,
        min_latest_session_tickers=0,
        sleep_fn=lambda _s: None,
        by_ticker_fn=by_ticker_fn,
        history_fn=lambda _s, _e, _t: (),
        calendar_fn=lambda _s, _e: all_dates,
        now_fn=_now_intraday,
    )

    provider.probe_latest_snapshot()
    provider.get_universe_bars("KR", "2026-02-02")

    assert calls.count((completed[-1], "KOSPI")) == 1
    assert calls.count((completed[-1], "KOSDAQ")) == 1


def test_insufficient_history_ticker_excluded():
    prov, _ = _make_provider()
    bars = prov.get_universe_bars("KR", "2026-02-02")
    assert "NEW" not in bars  # 5세션만 < min_history_bars → 정직 제외(NaN/0 날조 아님)


def test_zero_price_ticker_excluded():
    prov, _ = _make_provider()
    bars = prov.get_universe_bars("KR", "2026-02-02")
    assert "DEAD" not in bars  # 최신세션 0가 → series서 제외 → 부족 제외


def test_get_daily_history_drops_today_partial():
    prov, completed = _make_provider()
    hist = prov.get_daily_history("AAA", "2026-02-02")
    assert hist is not None
    assert all(b.date < TODAY for b in hist)  # 오늘 partial 제외
    assert hist[-1].date == completed[-1]


def test_get_daily_history_empty_returns_none():
    prov = KrxBarProvider(
        "KR", today_yyyymmdd=TODAY, now_fn=_now_intraday, sleep_fn=lambda s: None,
        by_ticker_fn=lambda d, m: {},
        history_fn=lambda s, e, t: (),  # 빈 history
        calendar_fn=lambda s, e: ["20260130", TODAY],  # 거래일 주입(history도 cutoff 의존, SCAN-3)
    )
    assert prov.get_daily_history("ZZZ", "2026-02-02") is None


def test_get_daily_history_lookback_override_widens_start_only_when_asked():
    """DK-2: 차트용 deep 재조회(lookback_days)는 시작일만 넓히고, 기본(funnel) 호출은 불변."""
    starts: list[str] = []

    def capture_history(start, end, ticker):
        starts.append(start)
        return tuple(DailyBar(d, 100, 101, 99, 100, 1000) for d in _sessions(24))

    prov = KrxBarProvider(
        "KR", today_yyyymmdd=TODAY, min_latest_session_tickers=1,
        sleep_fn=lambda s: None, by_ticker_fn=lambda d, m: {},
        history_fn=capture_history, calendar_fn=lambda s, e: _sessions(24),
        now_fn=_now_intraday,
    )

    assert prov.get_daily_history("AAA", "2026-02-02") is not None
    assert prov.get_daily_history("AAA", "2026-02-02", lookback_days=1_100) is not None

    default_start, deep_start = starts
    base = datetime.strptime(TODAY, "%Y%m%d")
    assert default_start == (base - timedelta(days=420)).strftime("%Y%m%d")
    assert deep_start == (base - timedelta(days=1_100)).strftime("%Y%m%d")


# -- SCAN-3: post-close includes today's final bar --------------------------- #

def test_post_close_universe_includes_today():
    """15:30 KST 이후(now_postclose) + 오늘 거래일 → 오늘 완료봉이 최신 세션(SCAN-3)."""
    prov, _ = _make_provider(now_fn=_now_postclose)
    # cutoff가 오늘(TODAY)이므로 latest_completed_date == 오늘
    assert prov.latest_completed_date == "2026-02-02"


def test_post_close_history_includes_today():
    """15:30 후 history는 오늘봉까지 포함(intraday는 어제까지). 같은 cutoff 기준."""
    prov, _ = _make_provider(now_fn=_now_postclose)
    hist = prov.get_daily_history("AAA", "2026-02-02")
    assert hist is not None
    assert hist[-1].date == TODAY  # 오늘봉 포함


def test_intraday_vs_postclose_cutoff_differs():
    """동일 데이터, now만 다름: 장중=어제까지 / 마감후=오늘까지 (SCAN-3 핵심 대조)."""
    intraday, completed = _make_provider(now_fn=_now_intraday)
    postclose, _ = _make_provider(now_fn=_now_postclose)
    assert intraday.latest_completed_date == _dash(completed[-1])
    assert postclose.latest_completed_date == "2026-02-02"


def _dash(yyyymmdd: str) -> str:
    return f"{yyyymmdd[:4]}-{yyyymmdd[4:6]}-{yyyymmdd[6:8]}"


def test_only_trading_dates_queried_not_calendar_days():
    """by_ticker는 캘린더(레퍼런스)가 준 거래일에만 호출 — 주말 0봉 함정 회피."""
    prov, completed = _make_provider()
    queried: list[str] = []

    orig = prov._by_ticker

    def spy(date, market):
        queried.append(date)
        return orig(date, market)

    prov._by_ticker = spy
    prov.get_universe_bars("KR", "2026-02-02")
    # today는 query 안 함(완료세션만), 모든 query 날짜는 완료세션 집합 내
    assert TODAY not in queried
    assert set(queried) <= set(completed)


# -- Codex 검수 후 강화 (MAJOR-1/2/4) ---------------------------------------- #

def test_floor_guard_fails_loud_on_degenerate_universe():
    """최신 세션 유효종목이 floor 미만 → KrxProviderError(잘못된 거래일/대량실패 표면화)."""
    import pytest

    from stockbot.markets.kr.sources.krx_bar_provider import KrxProviderError
    all_dates = _sessions(24)

    def by_ticker_fn(date, market):  # 종목 2개뿐(< floor 500)
        if market != "KOSPI":
            return {}
        return {"AAA": _row("AAA", 100, 1000), "BBB": _row("BBB", 50, 1000)}

    prov = KrxBarProvider("KR", today_yyyymmdd=TODAY, now_fn=_now_intraday, sleep_fn=lambda s: None,
                          by_ticker_fn=by_ticker_fn,
                          calendar_fn=lambda s, e: list(all_dates))  # floor=기본 500
    with pytest.raises(KrxProviderError, match="유효종목"):
        prov.get_universe_bars("KR", "2026-02-02")


def test_per_submarket_floor_catches_submarket_outage():
    """F 등록부 항목 '4': 한 서브마켓(KOSDAQ) 전면 outage → 다른 서브마켓(KOSPI) 단독으로 총합
    floor를 넘겨도 fail-loud(KOSPI-only universe가 KR-wide로 둔갑 방지). 구 병합-후 총합 floor 누락 보완."""
    import pytest

    from stockbot.markets.kr.sources.krx_bar_provider import KrxProviderError
    all_dates = _sessions(24)
    completed = all_dates[:-1]

    def by_ticker_fn(date, market):
        if market != "KOSPI":
            return {}  # KOSDAQ 전면 outage
        # KOSPI: 5종목 전 완료세션+today (총합 5 >= 총 floor 4 — 구 병합 floor는 통과했을 상황)
        if date in completed or date == TODAY:
            return {f"K{i:02d}": _row(f"K{i:02d}", 100.0 + i, 1000.0) for i in range(5)}
        return {}

    prov = KrxBarProvider(
        "KR", today_yyyymmdd=TODAY, universe_window=25, min_history_bars=3,
        min_latest_session_tickers=4,  # per-submarket floor = 4 // 2 = 2
        sleep_fn=lambda s: None, by_ticker_fn=by_ticker_fn, history_fn=lambda s, e, t: (),
        calendar_fn=lambda s, e: list(all_dates), now_fn=_now_intraday,
    )
    with pytest.raises(KrxProviderError, match="서브마켓 KOSDAQ"):
        prov.get_universe_bars("KR", "2026-02-02")


def test_latest_session_missing_row_excludes_not_misstamps():
    """최신 세션에 결손/0가인 종목은 옛 봉을 최신일로 위장하지 않고 제외(MAJOR-1)."""
    all_dates = _sessions(24)
    completed = all_dates[:-1]

    def by_ticker_fn(date, market):
        if market != "KOSPI":
            return {}
        out = {}
        # GOOD: 전 완료세션 정상
        if date in completed:
            out["GOOD"] = _row("GOOD", 100, 1000)
        # GHOST: 최신 세션 빼고 전부 존재(최신 결손) → 옛 봉 위장 금지 → 제외
        if date in completed[:-1]:
            out["GHOST"] = _row("GHOST", 200, 1000)
        return out

    prov = KrxBarProvider("KR", today_yyyymmdd=TODAY, now_fn=_now_intraday, min_latest_session_tickers=1,
                          sleep_fn=lambda s: None, by_ticker_fn=by_ticker_fn,
                          calendar_fn=lambda s, e: list(all_dates))
    bars = prov.get_universe_bars("KR", "2026-02-02")
    assert "GOOD" in bars
    assert "GHOST" not in bars  # 최신 세션 결손 → 위장 금지 제외


def test_retry_then_succeeds_on_transient_by_ticker_error():
    """by_ticker가 첫 호출만 실패하면 재시도로 복구(전체 scan 안 터짐, MAJOR-4)."""
    all_dates = _sessions(24)
    completed = all_dates[:-1]
    state = {"failed": False}

    def by_ticker_fn(date, market):
        if market != "KOSPI":
            return {}
        if not state["failed"]:
            state["failed"] = True
            raise ConnectionError("transient")
        return {"AAA": _row("AAA", 100, 1000)} if (date in completed) else {}

    prov = KrxBarProvider("KR", today_yyyymmdd=TODAY, now_fn=_now_intraday, min_latest_session_tickers=1,
                          sleep_fn=lambda s: None, by_ticker_fn=by_ticker_fn,
                          calendar_fn=lambda s, e: list(all_dates))
    bars = prov.get_universe_bars("KR", "2026-02-02")
    assert "AAA" in bars  # 첫 실패 후 재시도 복구


def test_daily_history_transient_failure_returns_none():
    """history fetch가 재시도 소진까지 실패하면 None(그 종목만 미평가, scan 보호, MAJOR-4)."""
    def history_fn(start, end, ticker):
        raise ConnectionError("persistent")  # 종목 history 영구 실패

    prov = KrxBarProvider("KR", today_yyyymmdd=TODAY, now_fn=_now_intraday, max_retries=1, sleep_fn=lambda s: None,
                          by_ticker_fn=lambda d, m: {}, history_fn=history_fn,
                          calendar_fn=lambda s, e: list(_sessions(24)))
    assert prov.get_daily_history("AAA", "2026-02-02") is None


# ── W3-T2: 결번 압축 계량(관측 전용) ──────────────────────────────────────────────────────────
def _provider_with_a_hole(missing_offset: int = -3):
    """AAA 가 완료세션 하나에서 결손인 provider. 나머지는 정상."""
    all_dates = _sessions(24)
    completed = all_dates[:-1]
    hole = completed[missing_offset]

    def calendar_fn(start, end):
        return list(all_dates)

    def by_ticker_fn(date, market):
        if market != "KOSPI" or date == hole:
            return {}
        idx = completed.index(date) if date in completed else len(completed)
        return {"AAA": _row("AAA", 100.0 + idx, 1000.0)}

    provider = KrxBarProvider(
        "KR", today_yyyymmdd=TODAY, universe_window=25, min_history_bars=21,
        min_latest_session_tickers=1, sleep_fn=lambda s: None,
        by_ticker_fn=by_ticker_fn, history_fn=lambda s, e, t: (),
        calendar_fn=calendar_fn, now_fn=_now_intraday,
    )
    return provider, hole


def test_universe_bar_carries_a_complete_integrity_when_no_session_is_missing():
    prov, _completed = _make_provider()
    bar = prov.get_universe_bars("KR", "2026-02-02")["AAA"]
    assert bar.bar_integrity is not None
    assert bar.bar_integrity.verdict is BarIntegrityVerdict.COMPLETE
    assert bar.bar_integrity.gap_count == 0
    # 윈도우 bulk 는 원주가 스냅샷이다(모듈 docstring) — 조정기준을 지어내지 않는다.
    assert bar.bar_integrity.price_basis == PRICE_BASIS_RAW


def test_a_compressed_session_hole_is_counted_without_changing_the_indicators():
    """결번을 압축해도 ATR/RVOL 은 그대로 나오되, **압축했다는 사실**이 남는다."""
    prov, _hole = _provider_with_a_hole()
    bar = prov.get_universe_bars("KR", "2026-02-02")["AAA"]
    integrity = bar.bar_integrity
    assert integrity is not None
    assert integrity.verdict is BarIntegrityVerdict.GAPPED
    assert integrity.codes == (CODE_SESSION_BARS_MISSING,)
    assert integrity.gap_count == 1 and integrity.max_gap_bars == 1
    assert integrity.expected_bars == integrity.observed_bars + 1
    assert integrity.coverage is not None and integrity.coverage < 1.0
    # 값 경로 무변경: 지표는 여전히 산출되고 종목은 universe 에 남는다(차단 아님).
    assert bar.atr_14 > 0 and bar.rvol > 0
