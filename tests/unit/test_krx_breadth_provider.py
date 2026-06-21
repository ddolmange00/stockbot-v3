"""KrxMarketBreadthProvider — live market-breadth provider, network-free with injected fetch.

Covers: whole-market snapshot → regime, the same snapshot returned for every symbol (candidate-
invariant), submarket merge, fetch-failure / empty → None (omit), and lazy build-once caching. NO
network.
"""
from __future__ import annotations

import pytest

from engine.discovery.providers.krx_breadth_provider import KrxMarketBreadthProvider
from engine.discovery.providers.krx_ohlcv import OhlcvSnapshotRow

LATEST = "20260605"


def _row(ticker: str, *, open_: float, close: float, cap: float) -> OhlcvSnapshotRow:
    hi = max(open_, close)
    lo = min(open_, close)
    return OhlcvSnapshotRow(
        ticker=ticker, open=open_, high=hi, low=lo, close=close, volume=1000.0,
        market_cap_krw=cap,
    )


def _strong_snapshot(date: str, mkt: str):
    # 30 advancers, 10 decliners → adv/dec=3.0 → STRONG. split across submarkets.
    rows: dict[str, OhlcvSnapshotRow] = {}
    base = 0 if mkt == "KOSPI" else 1000
    n_adv = 20 if mkt == "KOSPI" else 10
    n_dec = 5
    i = base
    for _ in range(n_adv):
        rows[f"{i:06d}"] = _row(f"{i:06d}", open_=100.0, close=110.0, cap=1e11)
        i += 1
    for _ in range(n_dec):
        rows[f"{i:06d}"] = _row(f"{i:06d}", open_=100.0, close=90.0, cap=1e11)
        i += 1
    return rows


def test_strong_breadth_snapshot():
    prov = KrxMarketBreadthProvider(LATEST, snapshot_fetch=_strong_snapshot)
    snap = prov.get_market_breadth()
    assert snap is not None
    assert snap.advance_count == 30 and snap.decline_count == 10
    assert snap.health == "STRONG" and snap.is_bullish


def test_same_snapshot_every_call_candidate_invariant():
    prov = KrxMarketBreadthProvider(LATEST, snapshot_fetch=_strong_snapshot)
    a = prov.get_market_breadth()
    b = prov.get_market_breadth()
    assert a is b   # candidate-invariant: identical object, cached


def test_submarkets_merged():
    seen: list[str] = []

    def fetch(date, mkt):
        seen.append(mkt)
        return _strong_snapshot(date, mkt)

    KrxMarketBreadthProvider(LATEST, snapshot_fetch=fetch).get_market_breadth()
    assert seen == ["KOSPI", "KOSDAQ"]   # KR merges both submarkets


def test_fetch_failure_is_none():
    def fetch(date, mkt):
        raise RuntimeError("KRX down")

    assert KrxMarketBreadthProvider(LATEST, snapshot_fetch=fetch).get_market_breadth() is None


def test_empty_snapshot_is_none():
    assert (
        KrxMarketBreadthProvider(LATEST, snapshot_fetch=lambda d, m: {}).get_market_breadth()
        is None
    )


def test_partial_submarket_empty_is_none():
    # 보완(데이터무결성): 한 submarket(KOSDAQ)이라도 빈 응답이면 KOSPI-only breadth가 KR-wide로
    # 둔갑하지 않도록 None. (구버전: ALL-empty만 검사해 partial-empty를 STRONG breadth로 오인.)
    def partial_fetch(date: str, mkt: str):
        return _strong_snapshot(date, mkt) if mkt == "KOSPI" else {}

    assert KrxMarketBreadthProvider(LATEST, snapshot_fetch=partial_fetch).get_market_breadth() is None


def test_too_few_members_is_none():
    def fetch(date, mkt):
        # only 4 names total across both submarkets → < min_members (20) → None
        return {"000001": _row("000001", open_=100.0, close=110.0, cap=1e11)} if mkt == "KOSPI" \
            else {f"00000{i}": _row(f"00000{i}", open_=100.0, close=110.0, cap=1e11)
                  for i in (2, 3, 4)}

    assert KrxMarketBreadthProvider(LATEST, snapshot_fetch=fetch).get_market_breadth() is None


def test_lazy_build_once_caches():
    calls = {"n": 0}

    def fetch(date, mkt):
        calls["n"] += 1
        return _strong_snapshot(date, mkt)

    prov = KrxMarketBreadthProvider(LATEST, snapshot_fetch=fetch)
    prov.get_market_breadth()
    prov.get_market_breadth()
    assert calls["n"] == 2   # KOSPI + KOSDAQ once total (not re-fetched on second lookup)


def test_bad_latest_date_raises():
    with pytest.raises(ValueError):
        KrxMarketBreadthProvider("2026-06-05")
    with pytest.raises(ValueError):
        KrxMarketBreadthProvider("bad")
