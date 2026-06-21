"""KrxFactorMomentumProvider — live residual+dynamic momentum provider, network-free injected fetch.

Covers: top-N selection by turnover, the look-ahead gate (future bar excluded from stock AND index
windows), the index sourcing seam (residual needs it; a failed index fetch omits residual but keeps
dynamic), per-symbol fail-soft, total-universe fail-soft, the partial-submarket guard, lazy build-
once caching, and the single-instance dual-seam (one provider serves both factor lookups). NO network.
"""
from __future__ import annotations

import math

import pytest

from engine.shared.market_data.daily_bar import DailyBar
from v3_discord.scanner.datasources.krx_factor_provider import KrxFactorMomentumProvider
from v3_discord.scanner.datasources.krx_universe import KR_MIN_TURNOVER_KRW, UniverseRow
from v3_discord.scanner.factor_momentum import (
    DynamicMomentumParams,
    ResidualMomentumParams,
)

LATEST = "20260605"
_OK_TURNOVER = KR_MIN_TURNOVER_KRW * 2
_N = 430  # bars per series — covers lookback(252)+skip(21)+beta(126)+buffer

# small min_symbols so a handful of fake symbols still rank.
_RES_P = ResidualMomentumParams(min_symbols=3)
_DYN_P = DynamicMomentumParams(min_symbols=3)


def _row(ticker: str, turnover: float = _OK_TURNOVER) -> UniverseRow:
    return UniverseRow(
        ticker=ticker, close=10_000.0, market_cap_krw=200_000_000_000.0,
        turnover_krw=turnover, volume=1_000_000.0, shares=1_000_000.0,
    )


def _split_universe(rows: list[UniverseRow]):
    half = max(1, len(rows) // 2)
    kospi, kosdaq = rows[:half], rows[half:] or [rows[-1]]

    def fetch(date: str, mkt: str):
        return list(kospi) if mkt == "KOSPI" else list(kosdaq)

    return fetch


def _market_rets(n: int) -> list[float]:
    return [0.0006 + 0.012 * math.sin(i * 0.37) + (0.003 if i % 11 == 0 else 0.0) for i in range(n)]


def _index_fetch(start: str, end: str, ticker: str, *, n: int = _N) -> tuple[DailyBar, ...]:
    """A KOSPI index series (varied returns so OLS beta is estimable), ending at LATEST."""
    rets = _market_rets(n - 1)
    price = 2500.0
    bars = []
    for i in range(n):
        date = f"{i + 1:08d}"
        if i > 0:
            price = price * (1.0 + rets[i - 1])
        bars.append(DailyBar(date=date, open=price, high=price, low=price, close=price, volume=1.0))
    bars[-1] = DailyBar(date=end, open=price, high=price, low=price, close=price,
                        volume=bars[-1].volume)
    return tuple(bars)


def _stock_history(start: str, end: str, ticker: str, *, accel: float = 0.0,
                   n: int = _N) -> tuple[DailyBar, ...]:
    """Stock = 1.0*market + accelerating idiosyncratic excess (accel) — bigger accel → bigger
    residual momentum. Same varied market returns as the index so beta≈1."""
    rets = _market_rets(n - 1)
    price = 1000.0
    bars = []
    for i in range(n):
        date = f"{i + 1:08d}"
        if i > 0:
            price = price * (1.0 + rets[i - 1] + accel * i)
        bars.append(DailyBar(date=date, open=price, high=price, low=price, close=price, volume=1.0))
    bars[-1] = DailyBar(date=end, open=price, high=price, low=price, close=price, volume=1.0)
    return tuple(bars)


def _provider(rows, history_fetch, *, index_fetch=_index_fetch, top_n=10):
    return KrxFactorMomentumProvider(
        LATEST, top_n=top_n, residual_params=_RES_P, dynamic_params=_DYN_P,
        universe_fetch=_split_universe(rows), history_fetch=history_fetch, index_fetch=index_fetch,
    )


# ─────────────────────────────────────────────── selection / ranking


def test_residual_and_dynamic_rank_cross_sectionally():
    rows = [_row(f"{i:06d}") for i in range(1, 11)]

    def history_fetch(start, end, ticker):
        # higher ticker → bigger accel → stronger residual + dynamic momentum
        return _stock_history(start, end, ticker, accel=0.0000003 * int(ticker))

    prov = _provider(rows, history_fetch, top_n=50)
    weak_r = prov.get_residual_momentum("000001")
    strong_r = prov.get_residual_momentum("000010")
    assert weak_r is not None and strong_r is not None
    assert strong_r.rating > weak_r.rating
    weak_d = prov.get_dynamic_momentum("000001")
    strong_d = prov.get_dynamic_momentum("000010")
    assert weak_d is not None and strong_d is not None
    assert strong_d.rating > weak_d.rating


def test_top_n_selection_by_turnover():
    rows = [_row(f"{i:06d}", turnover=_OK_TURNOVER + i) for i in range(1, 11)]
    fetched: list[str] = []

    def history_fetch(start, end, ticker):
        fetched.append(ticker)
        return _stock_history(start, end, ticker, accel=0.0000003 * int(ticker))

    _provider(rows, history_fetch, top_n=3).get_residual_momentum("000010")
    assert set(fetched) == {"000010", "000009", "000008"}


# ─────────────────────────────────────────────── look-ahead gate


def test_lookahead_future_bar_excluded_from_stock_and_index():
    rows = [_row(f"{i:06d}") for i in range(1, 6)]

    def history_fetch(start, end, ticker):
        base = _stock_history(start, end, ticker, accel=0.0000003 * int(ticker))
        future = DailyBar(date="20260606", open=9e9, high=9e9, low=9e9, close=9e9, volume=1.0)
        return (*base, future)

    def index_fetch(start, end, ticker):
        base = _index_fetch(start, end, ticker)
        future = DailyBar(date="20260606", open=9e9, high=9e9, low=9e9, close=9e9, volume=1.0)
        return (*base, future)

    captured: dict[str, list[float]] = {}
    captured_index: list[list[float]] = []
    import v3_discord.scanner.datasources.krx_factor_provider as mod
    real_res = mod.compute_residual_momentum_map

    def spy(symbol_to_closes, market_closes, params=None):
        captured.update({s: list(c) for s, c in symbol_to_closes.items()})
        captured_index.append(list(market_closes))
        return real_res(symbol_to_closes, market_closes, params)

    mod.compute_residual_momentum_map = spy
    try:
        _provider(rows, history_fetch, index_fetch=index_fetch).get_residual_momentum("000001")
    finally:
        mod.compute_residual_momentum_map = real_res

    assert captured
    for closes in captured.values():
        assert 9e9 not in closes      # future stock bar excluded
    assert captured_index and 9e9 not in captured_index[0]   # future index bar excluded


# ─────────────────────────────────────────────── index sourcing seam


def test_index_fetch_failure_omits_residual_keeps_dynamic():
    """A failed/empty index fetch → residual momentum omitted (None) but dynamic momentum survives
    (it needs no market index — it's per-stock vol scaling)."""
    rows = [_row(f"{i:06d}") for i in range(1, 6)]

    def history_fetch(start, end, ticker):
        return _stock_history(start, end, ticker, accel=0.0000003 * int(ticker))

    def bad_index(start, end, ticker):
        raise RuntimeError("KRX index down")

    prov = _provider(rows, history_fetch, index_fetch=bad_index)
    assert prov.get_residual_momentum("000005") is None     # no index → no residual
    assert prov.get_dynamic_momentum("000005") is not None  # dynamic unaffected


# ─────────────────────────────────────────────── fail-soft / honesty


def test_one_symbol_fetch_raising_failsoft():
    rows = [_row(f"{i:06d}") for i in range(1, 6)]

    def history_fetch(start, end, ticker):
        if ticker == "000003":
            raise RuntimeError("pykrx transient")
        return _stock_history(start, end, ticker, accel=0.0000003 * int(ticker))

    prov = _provider(rows, history_fetch)
    assert prov.get_residual_momentum("000003") is None
    assert prov.get_dynamic_momentum("000005") is not None


def test_total_universe_failure_is_empty():
    def universe_fetch(date, mkt):
        raise RuntimeError("KRX down")

    prov = KrxFactorMomentumProvider(
        LATEST, top_n=10, residual_params=_RES_P, dynamic_params=_DYN_P,
        universe_fetch=universe_fetch,
        history_fetch=lambda s, e, t: _stock_history(s, e, t),
        index_fetch=_index_fetch,
    )
    assert prov.get_residual_momentum("000001") is None
    assert prov.get_dynamic_momentum("000001") is None


def test_partial_empty_submarket_is_empty():
    def universe_fetch(date, mkt):
        return [_row(f"{i:06d}") for i in range(1, 6)] if mkt == "KOSPI" else []

    prov = KrxFactorMomentumProvider(
        LATEST, top_n=10, residual_params=_RES_P, dynamic_params=_DYN_P,
        universe_fetch=universe_fetch,
        history_fetch=lambda s, e, t: _stock_history(s, e, t, accel=0.0000003 * int(t)),
        index_fetch=_index_fetch,
    )
    assert prov.get_residual_momentum("000001") is None


def test_lazy_build_once_caches():
    rows = [_row(f"{i:06d}") for i in range(1, 6)]
    hist_calls: list[str] = []
    index_calls = {"n": 0}

    def history_fetch(start, end, ticker):
        hist_calls.append(ticker)
        return _stock_history(start, end, ticker, accel=0.0000003 * int(ticker))

    def index_fetch(start, end, ticker):
        index_calls["n"] += 1
        return _index_fetch(start, end, ticker)

    prov = _provider(rows, history_fetch, index_fetch=index_fetch)
    prov.get_residual_momentum("000001")
    prov.get_dynamic_momentum("000002")  # second seam must NOT rebuild
    n_after = len(hist_calls)
    assert index_calls["n"] == 1          # index fetched once for the whole build
    prov.get_residual_momentum("000003")  # later lookup must not re-fetch
    assert len(hist_calls) == n_after


def test_date_alignment_handles_halted_session(monkeypatch):
    """A symbol MISSING one index trading date (a halt) is still calendar-aligned (carry-forward),
    so its returns pair with the index returns on the SAME dates (Codex MAJOR: positional trailing
    alignment was a silent bug). The residual map still rates it."""
    rows = [_row(f"{i:06d}") for i in range(1, 6)]

    def history_fetch(start, end, ticker):
        bars = list(_stock_history(start, end, ticker, accel=0.0000003 * int(ticker)))
        if ticker == "000002":
            # drop one interior session (a halt) — its date is in the index but not this symbol
            del bars[200]
        return tuple(bars)

    prov = _provider(rows, history_fetch)
    # halted symbol still aligned + rated (not dropped, not corrupted by a one-day shift)
    assert prov.get_residual_momentum("000002") is not None
    assert prov.get_residual_momentum("000005") is not None


def test_date_alignment_drops_leading_gap_symbol():
    """A symbol whose history STARTS after the index spine begins (leading gap) can't be aligned
    without fabricating a leading price → dropped from the residual cross-section (honest)."""
    rows = [_row(f"{i:06d}") for i in range(1, 6)]

    def history_fetch(start, end, ticker):
        full = _stock_history(start, end, ticker, accel=0.0000003 * int(ticker))
        if ticker == "000003":
            return full[150:]   # starts ~150 sessions into the index spine → leading gap
        return full

    prov = _provider(rows, history_fetch)
    assert prov.get_residual_momentum("000003") is None      # leading-gap symbol dropped
    assert prov.get_residual_momentum("000005") is not None  # full-history symbols still rated


def test_bad_latest_date_raises():
    with pytest.raises(ValueError):
        KrxFactorMomentumProvider("2026-06-05", top_n=10)
    with pytest.raises(ValueError):
        KrxFactorMomentumProvider("bad", top_n=10)
