"""Tests for the shared causal zigzag swing detector (specialists/_swings.py)."""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.structure.producers._swings import (
    Swing,
    SwingParams,
    contraction_depths,
    detect_swings,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _seg(bars, c0, c1, n, rng=0.004):
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, 1000.0))
    return bars


def test_empty_and_tiny() -> None:
    assert detect_swings([]) == []
    assert detect_swings([_Bar("d0", 1, 1, 1, 1, 1)]) == []


def test_detects_alternating_swings() -> None:
    # up 40 → down 40 → up 40 produces at least one H then one L (confirmed, trailing leg excluded)
    bars: list[_Bar] = []
    _seg(bars, 50, 100, 40)
    _seg(bars, 100, 60, 40)
    _seg(bars, 60, 100, 40)
    swings = detect_swings(bars)
    assert len(swings) >= 2
    kinds = [s.kind for s in swings]
    # first confirmed swing after an initial up-leg is a HIGH
    assert "H" in kinds and "L" in kinds
    # swing prices are real extremes
    for s in swings:
        assert s.price > 0


def test_no_confirmed_high_in_pure_uptrend_lookahead_safe() -> None:
    # a monotonic uptrend's top is the ACTIVE (unconfirmed) leg → never emitted as a swing HIGH.
    # (a starting swing LOW may be confirmed; the look-ahead guard is specifically the active high.)
    bars: list[_Bar] = []
    _seg(bars, 50, 150, 60)
    assert all(s.kind != "H" for s in detect_swings(bars))


def test_contraction_depths() -> None:
    swings = [Swing(0, "H", 100.0), Swing(5, "L", 80.0), Swing(10, "H", 95.0), Swing(15, "L", 85.0)]
    depths = contraction_depths(swings)
    # H->L pairs: (100-80)/100=0.2, (95-85)/95≈0.105
    assert len(depths) == 2
    assert abs(depths[0] - 0.2) < 1e-9


def test_min_leg_bars_param() -> None:
    # a very large min_leg_bars suppresses short legs → fewer/no swings
    bars: list[_Bar] = []
    _seg(bars, 50, 100, 8)
    _seg(bars, 100, 60, 8)
    _seg(bars, 60, 100, 8)
    strict = SwingParams(min_leg_bars=50)
    assert detect_swings(bars, strict) == []


# ── A3-① vol_strength metadata (P8) ─────────────────────────────────────────────────────────────

def test_vol_strength_none_by_default_byte_identical() -> None:
    # volumes 미주입 → 모든 pivot.vol_strength is None = pre-A3 거동보존(byte-identical).
    bars: list[_Bar] = []
    _seg(bars, 50, 100, 40)
    _seg(bars, 100, 60, 40)
    _seg(bars, 60, 100, 40)
    swings = detect_swings(bars)
    assert swings  # 최소 한 스윙 확정
    assert all(s.vol_strength is None for s in swings)
    # volumes=None 명시도 동일(디폴트 경로와 같은 Swing 동등).
    assert detect_swings(bars, volumes=None) == swings


def test_vol_strength_computed_from_trailing_20_mean() -> None:
    # 균일 거래량 1000 배경에 pivot 봉만 스파이크 → vol_strength = pivot / 직전20평균.
    bars: list[_Bar] = []
    _seg(bars, 50, 100, 40)
    _seg(bars, 100, 60, 40)
    _seg(bars, 60, 100, 40)
    swings = detect_swings(bars)
    assert swings
    vols = [1000.0] * len(bars)
    piv = swings[0].idx
    vols[piv] = 3000.0  # 직전 20봉은 전부 1000 → 3000/1000 = 3.0
    tagged = detect_swings(bars, volumes=vols)
    # 스윙 검출 자체는 불변(거래량은 검출에 무관) — idx/kind/price 동일.
    assert [(s.idx, s.kind, s.price) for s in tagged] == [(s.idx, s.kind, s.price) for s in swings]
    z = next(s for s in tagged if s.idx == piv)
    assert abs(z.vol_strength - 3.0) < 1e-9


def test_vol_strength_none_when_no_prior_window_or_bad_mean() -> None:
    from stockbot.structure.producers._swings import _trailing_vol_strength

    assert _trailing_vol_strength([500.0, 1000.0], 0) is None      # idx0 = 직전 창 없음
    assert _trailing_vol_strength([0.0, 0.0, 900.0], 2) is None    # 직전 평균 0 → None
    assert _trailing_vol_strength([1000.0, float("nan")], 1) is None  # pivot 비유한 → None
    assert _trailing_vol_strength([1000.0, 2000.0], 5) is None     # idx 범위 밖 → None
    # 정상: 직전 2봉 평균 = 1000, pivot 2500 → 2.5
    assert abs(_trailing_vol_strength([800.0, 1200.0, 2500.0], 2) - 2.5) < 1e-9
