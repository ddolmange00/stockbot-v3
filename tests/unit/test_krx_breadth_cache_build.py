"""W6-e — 캐시-백드 KR breadth 어댑터(``build_breadth_from_cache``) 무네트워크 TDD.

검증 축: ①스캔 없이도(네트워크 0) breadth 스냅샷 + 보드별 내부지표가 나온다 ②보드 소속은 밸류
마스터에서 오고 없으면 **추측하지 않는다** ③요청 anchor 가 캐시에 없으면 캐시 최신 세션을 쓰되
``stale`` 로 각인한다 ④창이 짧으면 이력 축은 0 이 아니라 결측 사유 ⑤계산 SSOT 는 공용 커널이라
이 어댑터가 산식을 다시 만들지 않는다(같은 입력 → 커널 직접 호출과 같은 값) ⑥KR 조정기준 임계는
``krx_ohlcv_cache`` 소유값을 그대로 쓴다.
"""
from __future__ import annotations

import pytest

from stockbot.market_data.breadth_internals import BreadthInternalsParams
from stockbot.markets.kr.sources import krx_breadth_provider as mod
from stockbot.markets.kr.sources.krx_breadth_provider import (
    BREADTH_CACHE_EMPTY_WINDOW,
    BREADTH_CACHE_MEMBERSHIP_UNAVAILABLE,
    KR_BREADTH_MEASUREMENT_CONTRACT,
    above_ma_pct,
    build_breadth_from_cache,
    kr_corporate_action_jump,
)
from stockbot.shared.contracts.daily_bar import DailyBar

SESSIONS = [f"2026{m:02d}{d:02d}" for m in (6, 7) for d in range(1, 16)]  # 30 세션


class _Row:
    def __init__(self, market: str, cap_100m: int) -> None:
        self.market = market
        self.market_cap_100m = cap_100m


class _Master:
    def __init__(self, rows: dict[str, _Row]) -> None:
        self.rows = rows


class _Cache:
    """``MarketOhlcvCache`` 의 판독 3개 메서드만 흉내내는 스텁(디스크·네트워크 0)."""

    def __init__(self, panel: dict[str, list[DailyBar]], caps: dict[str, float]) -> None:
        self._panel = panel
        self._caps = caps

    def load_cached_trading_days(self, *, limit=None, end_date=None, since=None):
        days = [d for d in SESSIONS if end_date is None or d <= end_date]
        return days[-limit:] if limit is not None else days

    def history_fetch(self, start: str, end: str, ticker: str):
        return tuple(b for b in self._panel.get(ticker, ()) if start <= b.date <= end)

    def official_values(self, date: str, ticker: str):
        return (float("nan"), self._caps.get(ticker, float("nan")))


def _bars(
    closes: list[float], *, rising: bool = True, sessions: list[str] | None = None
) -> list[DailyBar]:
    """장중 방향(open 대비 close)과 세션간 방향(전일 종가 대비)을 **둘 다** 실제로 만든다.

    ``compute_market_breadth`` 는 시가 대비 종가를 보고(장중 축), 커널 내부지표는 직전 종가를
    본다(세션간 축) — 두 축이 서로 다른 사실이라 픽스처도 둘을 따로 만들어야 한다.
    """
    axis = sessions or SESSIONS
    return [
        DailyBar(
            date=d,
            open=c - 0.2 if rising else c + 0.2,
            high=c * 1.01 + 0.3,
            low=c * 0.99 - 0.3,
            close=c,
            volume=1000.0,
        )
        for d, c in zip(axis[-len(closes):], closes, strict=True)
    ]


def _panel(n_up: int, n_down: int, board: str = "KOSPI"):
    panel: dict[str, list[DailyBar]] = {}
    rows: dict[str, _Row] = {}
    caps: dict[str, float] = {}
    for i in range(n_up + n_down):
        code = f"{i:06d}"
        rising = i < n_up
        closes = [100.0 + (j if rising else -j) * 0.5 for j in range(len(SESSIONS))]
        panel[code] = _bars(closes, rising=rising)
        rows[code] = _Row(board, 1000 + i)
        caps[code] = 1e11 + i
    return panel, rows, caps


@pytest.fixture
def small_params() -> BreadthInternalsParams:
    # 창을 30 세션 패널에 맞춘다(산식은 커널 SSOT — 여기서는 창만 줄인다).
    return BreadthInternalsParams(
        ma_windows=(5, 10), high_low_window=10, ad_smoothing_sessions=3, min_members=5
    )


def _install(monkeypatch, rows: dict[str, _Row]) -> None:
    import stockbot.markets.kr.sources.kis_sector_master as master_mod

    monkeypatch.setattr(master_mod, "load_value_master_cache", lambda _p: _Master(rows))


def test_builds_snapshot_and_internals_without_network(monkeypatch, small_params):
    panel, rows, caps = _panel(20, 6)
    _install(monkeypatch, rows)
    build = build_breadth_from_cache(
        SESSIONS[-1],
        cache=_Cache(panel, caps),
        internals_params=small_params,
        boards=("KOSPI",),
    )
    assert build.effective_anchor == SESSIONS[-1]
    assert build.provenance.stale is False
    assert build.snapshot is not None and build.snapshot.member_count == 26
    internals = build.internals["KOSPI"]
    assert internals.session == SESSIONS[-1]
    # 20 상승 / 6 하락 → 상승 종목만 이평 위. 0 강등이 아니라 실비율.
    assert above_ma_pct(internals, 5) == pytest.approx(20 / 26 * 100, abs=0.6)
    assert build.concentration_hhi["KOSPI"] is not None


def test_short_window_leaves_history_axis_blank_not_zero(monkeypatch):
    """창(30 세션)이 200일 이평을 못 채우면 값은 0.0 이 아니라 결측 + 사유여야 한다."""
    panel, rows, caps = _panel(20, 6)
    _install(monkeypatch, rows)
    build = build_breadth_from_cache(
        SESSIONS[-1],
        cache=_Cache(panel, caps),
        internals_params=BreadthInternalsParams(min_members=5),
        boards=("KOSPI",),
    )
    internals = build.internals["KOSPI"]
    assert above_ma_pct(internals, 200) is None
    ma200 = next(ma for ma in internals.moving_average if ma.window == 200)
    assert ma200.pct is None and ma200.counted == 0 and ma200.blank_reason


def test_membership_absent_is_honest_blank(monkeypatch):
    panel, _rows, caps = _panel(20, 6)
    _install(monkeypatch, {})
    build = build_breadth_from_cache(SESSIONS[-1], cache=_Cache(panel, caps))
    assert build.snapshot is None
    assert build.internals == {}
    assert build.provenance.blank_reason == BREADTH_CACHE_MEMBERSHIP_UNAVAILABLE


def test_empty_cache_window_is_honest_blank(monkeypatch):
    _install(monkeypatch, {})

    class _Empty(_Cache):
        def load_cached_trading_days(self, *, limit=None, end_date=None, since=None):
            return []

    build = build_breadth_from_cache(SESSIONS[-1], cache=_Empty({}, {}))
    assert build.snapshot is None
    assert build.provenance.blank_reason.startswith(BREADTH_CACHE_EMPTY_WINDOW)


def test_anchor_ahead_of_cache_is_marked_stale(monkeypatch, small_params):
    panel, rows, caps = _panel(20, 6)
    _install(monkeypatch, rows)
    build = build_breadth_from_cache(
        "20260731", cache=_Cache(panel, caps), internals_params=small_params,
        boards=("KOSPI",),
    )
    assert build.requested_anchor == "20260731"
    assert build.effective_anchor == SESSIONS[-1]
    assert build.provenance.stale is True


def test_board_split_uses_membership_not_guesswork(monkeypatch, small_params):
    panel_a, rows_a, caps_a = _panel(12, 2, board="KOSPI")
    panel_b, rows_b, caps_b = _panel(2, 12, board="KOSDAQ")
    panel_b = {f"9{k[1:]}": v for k, v in panel_b.items()}
    rows_b = {f"9{k[1:]}": v for k, v in rows_b.items()}
    caps_b = {f"9{k[1:]}": v for k, v in caps_b.items()}
    _install(monkeypatch, {**rows_a, **rows_b})
    build = build_breadth_from_cache(
        SESSIONS[-1],
        cache=_Cache({**panel_a, **panel_b}, {**caps_a, **caps_b}),
        internals_params=small_params,
    )
    kospi = build.internals["KOSPI"]
    kosdaq = build.internals["KOSDAQ"]
    assert kospi.advance_decline.advances == 12
    assert kosdaq.advance_decline.advances == 2
    assert above_ma_pct(kospi, 5) > above_ma_pct(kosdaq, 5)


def test_corporate_action_jump_uses_cache_module_thresholds():
    """임계 사본 금지 — ``krx_ohlcv_cache`` 의 대칭 ±31% 비율을 그대로 쓴다."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import (
        _KR_DAILY_LIMIT_DOWN_RATIO,
        _KR_DAILY_LIMIT_UP_RATIO,
    )

    up = _KR_DAILY_LIMIT_UP_RATIO
    down = _KR_DAILY_LIMIT_DOWN_RATIO
    assert kr_corporate_action_jump([("20260601", 100.0), ("20260602", 100.0 * up * 1.01)])
    assert kr_corporate_action_jump([("20260601", 100.0), ("20260602", 100.0 * down * 0.99)])
    # 합법 하한가(-30%)는 corporate action 이 아니다(패자 소멸 편향 방지 — 2026-08-04 수리 규율).
    assert not kr_corporate_action_jump([("20260601", 100.0), ("20260602", 70.0)])
    assert not kr_corporate_action_jump([("20260601", 100.0), ("20260602", 130.0)])


def test_measurement_contract_matches_us_twin():
    """KR/US 두 시장의 DAY_LEVEL 판정 계약은 값이 같아야 한다(계약 드리프트 락)."""
    from stockbot.markets.us.sources.us_breadth_provider import (
        US_BREADTH_MEASUREMENT_CONTRACT,
    )

    assert KR_BREADTH_MEASUREMENT_CONTRACT.to_dict() == US_BREADTH_MEASUREMENT_CONTRACT.to_dict()


def test_latest_cached_breadth_session_reads_one_file(monkeypatch):
    cache = _Cache({}, {})
    assert mod.latest_cached_breadth_session(SESSIONS[-1], cache=cache) == SESSIONS[-1]
    assert mod.latest_cached_breadth_session("20260605", cache=cache) == "20260605"
