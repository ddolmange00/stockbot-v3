"""KrxBarProvider 단위 테스트 (A-1).

by_ticker_fn / history_fn / sleep_fn 주입으로 네트워크 0. 거래일 캘린더(레퍼런스 ticker
by_date) → 거래일에만 by_ticker, 오늘 partial 제외, RVOL 분모=이전20일, 부족이력 제외 검증.
"""
from __future__ import annotations

from datetime import datetime, timedelta

from common.market_data.daily_bar import DailyBar
from v3_discord.scanner.krx_bar_provider import KrxBarProvider
from v3_discord.scanner.krx_ohlcv import OhlcvSnapshotRow

TODAY = "20260202"
REF = "005930"


def _sessions(n: int) -> list[str]:
    """today 포함 ascending 날짜 n+1개(마지막=today=partial). 캘린더는 이걸 거래일로 신뢰."""
    base = datetime.strptime(TODAY, "%Y%m%d")
    completed = [(base - timedelta(days=(n - i))).strftime("%Y%m%d") for i in range(n)]
    return [*completed, TODAY]


def _row(t: str, px: float, vol: float, cap: float = 5e11) -> OhlcvSnapshotRow:
    return OhlcvSnapshotRow(ticker=t, open=px, high=px * 1.02, low=px * 0.98,
                            close=px, volume=vol, market_cap_krw=cap)


def _make_provider(*, universe_window=25, min_history_bars=21):
    """24 완료세션 + today. AAA=전세션 정상, NEW=최근 5세션만(부족), DEAD=오늘 0가(정지)."""
    all_dates = _sessions(24)  # 24 completed + today
    completed = all_dates[:-1]

    def history_fn(start, end, ticker):
        # 캘린더(레퍼런스) 또는 종목 일봉. 여기선 캘린더 용도(거래일 인덱스)만 검증.
        if ticker == REF:
            return tuple(DailyBar(d, 100, 101, 99, 100, 1000) for d in all_dates)
        # get_daily_history 용: 종목별 history(오늘 포함)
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
    ), completed


def test_unsupported_market_raises():
    import pytest
    with pytest.raises(ValueError, match="지원하지 않는 market"):
        KrxBarProvider("US", today_yyyymmdd=TODAY, sleep_fn=lambda s: None,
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
        "KR", today_yyyymmdd=TODAY, sleep_fn=lambda s: None,
        by_ticker_fn=lambda d, m: {},
        history_fn=lambda s, e, t: (),  # 빈 history
    )
    assert prov.get_daily_history("ZZZ", "2026-02-02") is None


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

    from v3_discord.scanner.krx_bar_provider import KrxProviderError
    all_dates = _sessions(24)

    def history_fn(start, end, ticker):
        return tuple(DailyBar(d, 100, 101, 99, 100, 1000) for d in all_dates)

    def by_ticker_fn(date, market):  # 종목 2개뿐(< floor 500)
        if market != "KOSPI":
            return {}
        return {"AAA": _row("AAA", 100, 1000), "BBB": _row("BBB", 50, 1000)}

    prov = KrxBarProvider("KR", today_yyyymmdd=TODAY, sleep_fn=lambda s: None,
                          by_ticker_fn=by_ticker_fn, history_fn=history_fn)  # floor=기본 500
    with pytest.raises(KrxProviderError, match="유효종목"):
        prov.get_universe_bars("KR", "2026-02-02")


def test_latest_session_missing_row_excludes_not_misstamps():
    """최신 세션에 결손/0가인 종목은 옛 봉을 최신일로 위장하지 않고 제외(MAJOR-1)."""
    all_dates = _sessions(24)
    completed = all_dates[:-1]

    def history_fn(start, end, ticker):
        return tuple(DailyBar(d, 100, 101, 99, 100, 1000) for d in all_dates)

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

    prov = KrxBarProvider("KR", today_yyyymmdd=TODAY, min_latest_session_tickers=1,
                          sleep_fn=lambda s: None, by_ticker_fn=by_ticker_fn, history_fn=history_fn)
    bars = prov.get_universe_bars("KR", "2026-02-02")
    assert "GOOD" in bars
    assert "GHOST" not in bars  # 최신 세션 결손 → 위장 금지 제외


def test_retry_then_succeeds_on_transient_by_ticker_error():
    """by_ticker가 첫 호출만 실패하면 재시도로 복구(전체 scan 안 터짐, MAJOR-4)."""
    all_dates = _sessions(24)
    completed = all_dates[:-1]
    state = {"failed": False}

    def history_fn(start, end, ticker):
        return tuple(DailyBar(d, 100, 101, 99, 100, 1000) for d in all_dates)

    def by_ticker_fn(date, market):
        if market != "KOSPI":
            return {}
        if not state["failed"]:
            state["failed"] = True
            raise ConnectionError("transient")
        return {"AAA": _row("AAA", 100, 1000)} if (date in completed) else {}

    prov = KrxBarProvider("KR", today_yyyymmdd=TODAY, min_latest_session_tickers=1,
                          sleep_fn=lambda s: None, by_ticker_fn=by_ticker_fn, history_fn=history_fn)
    bars = prov.get_universe_bars("KR", "2026-02-02")
    assert "AAA" in bars  # 첫 실패 후 재시도 복구


def test_daily_history_transient_failure_returns_none():
    """history fetch가 재시도 소진까지 실패하면 None(그 종목만 미평가, scan 보호, MAJOR-4)."""
    def history_fn(start, end, ticker):
        if ticker == REF:  # 캘린더는 성공
            return tuple(DailyBar(d, 100, 101, 99, 100, 1000) for d in _sessions(24))
        raise ConnectionError("persistent")

    prov = KrxBarProvider("KR", today_yyyymmdd=TODAY, max_retries=1, sleep_fn=lambda s: None,
                          by_ticker_fn=lambda d, m: {}, history_fn=history_fn)
    assert prov.get_daily_history("AAA", "2026-02-02") is None
