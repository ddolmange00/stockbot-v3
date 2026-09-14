"""Market breadth — market-wide internals regime (V2 breadth_engine port)."""
from __future__ import annotations

import math

import pytest

from stockbot.market_data.market_context.market_breadth import (
    BreadthMember,
    MarketBreadthParams,
    compute_market_breadth,
)


def _members(n_adv: int, n_dec: int, n_unc: int = 0, *, caps: list[float] | None = None):
    out: list[BreadthMember] = []
    i = 0
    for _ in range(n_adv):
        out.append(BreadthMember(f"A{i}", open=100.0, close=110.0, market_cap_krw=1e11))
        i += 1
    for _ in range(n_dec):
        out.append(BreadthMember(f"D{i}", open=100.0, close=90.0, market_cap_krw=1e11))
        i += 1
    for _ in range(n_unc):
        out.append(BreadthMember(f"U{i}", open=100.0, close=100.0, market_cap_krw=1e11))
        i += 1
    if caps is not None:
        # override caps for concentration tests (members already counted for A/D)
        for j, c in enumerate(caps):
            if j < len(out):
                m = out[j]
                out[j] = BreadthMember(m.symbol, m.open, m.close, c)
    return out


# ─────────────────────────────────────────────── A/D counts (known values)


def test_advance_decline_counts():
    snap = compute_market_breadth(_members(30, 10, 5))
    assert snap is not None
    assert snap.advance_count == 30
    assert snap.decline_count == 10
    assert snap.unchanged_count == 5
    assert snap.advance_decline_ratio == pytest.approx(3.0)
    assert snap.member_count == 45


def test_strong_breadth_is_bullish():
    # adv/dec = 3.0 >= ad_strong(2.0), even caps → not top-heavy → STRONG.
    snap = compute_market_breadth(_members(30, 10, 0))
    assert snap is not None
    assert snap.health == "STRONG"
    assert snap.is_bullish and not snap.is_bearish


def test_weak_breadth_is_bearish():
    # adv/dec = 10/30 ≈ 0.33 <= ad_weak(0.8) → WEAK.
    snap = compute_market_breadth(_members(10, 30, 0))
    assert snap is not None
    assert snap.health == "WEAK"
    assert snap.is_bearish and not snap.is_bullish


def test_normal_breadth_is_neither():
    # adv/dec = 15/10 = 1.5 → between ad_normal(1.2) and ad_strong(2.0) → NORMAL.
    snap = compute_market_breadth(_members(15, 10, 0))
    assert snap is not None
    assert snap.health == "NORMAL"
    assert not snap.is_bullish and not snap.is_bearish


def test_decline_zero_uses_adv_count_no_div_zero():
    snap = compute_market_breadth(_members(25, 0, 0))
    assert snap is not None
    assert math.isfinite(snap.advance_decline_ratio)
    assert snap.health == "STRONG"  # all advancing


# ─────────────────────────────────────────────── concentration → deteriorating


def test_top_heavy_sub_normal_breadth_is_deteriorating():
    # narrow tape: weak A/D + a few mega-caps dominate the total market cap.
    members = []
    # 5 mega-caps that ADVANCE, 25 small names that DECLINE → adv/dec = 0.2 < ad_normal
    for k in range(5):
        members.append(BreadthMember(f"BIG{k}", open=100.0, close=101.0, market_cap_krw=1e14))
    for k in range(25):
        members.append(BreadthMember(f"SML{k}", open=100.0, close=99.0, market_cap_krw=1e11))
    snap = compute_market_breadth(members)
    assert snap is not None
    assert snap.top_n_concentration_pct >= 40.0
    assert snap.health == "DETERIORATING"
    assert snap.is_bearish


def test_concentration_value_known():
    # 10 names, caps: one is 90% of total → top-10 (all) concentration = 100%.
    members = [BreadthMember(f"S{k}", open=100.0, close=110.0, market_cap_krw=10.0) for k in range(30)]
    snap = compute_market_breadth(members, MarketBreadthParams(top_n_concentration=10))
    assert snap is not None
    # top-10 of 30 equal caps = 10/30 ≈ 33.33%.
    assert snap.top_n_concentration_pct == pytest.approx(33.33, abs=0.1)


# ─────────────────────────────────────────────── honest-None / robustness


def test_too_few_members_is_none():
    assert compute_market_breadth(_members(3, 2, 0)) is None  # < min_members=20


def test_nonfinite_bars_dropped_from_ad():
    members = _members(25, 5, 0)
    members.append(BreadthMember("BAD", open=math.nan, close=100.0, market_cap_krw=1e11))
    members.append(BreadthMember("BAD2", open=0.0, close=100.0, market_cap_krw=1e11))
    snap = compute_market_breadth(members)
    assert snap is not None
    assert snap.member_count == 30   # the two bad ones excluded from A/D


def test_params_validation():
    with pytest.raises(ValueError):
        MarketBreadthParams(ad_weak=2.0, ad_normal=1.2, ad_strong=2.0)  # not increasing
    with pytest.raises(ValueError):
        MarketBreadthParams(concentration_pct_max=0.0)
    with pytest.raises(ValueError):
        MarketBreadthParams(top_n_concentration=0)


# Market breadth is consumed at SCAN LEVEL (scan_orchestrator logs snapshot.health), NOT as a
# per-candidate engine_vote — so there is deliberately no vote/enrich helper to test here. The
# scan-level consumption (once per scan, never a candidate tag) is covered in
# test_scan_orchestrator.py::test_market_breadth_is_scan_level_not_a_candidate_tag.


def test_concentration_none_when_no_usable_caps():
    # audit-2 #6: all caps non-finite -> concentration is UNMEASURABLE (None), never a fabricated 0.0.
    members = _members(25, 5, caps=[math.nan] * 30)
    snap = compute_market_breadth(members)
    assert snap is not None
    assert snap.top_n_concentration_pct is None
    # with no concentration signal, the top-heavy override is skipped (health keys on A/D alone).
    assert snap.health != "DETERIORATING"
