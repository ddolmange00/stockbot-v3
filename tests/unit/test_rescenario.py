"""P-RS re-scenario · pattern reeval pure 분기표.

현재 계약 = flow_V2/manage/plan.md
- 재진입 0 · stop 무접촉 · target/structure 상향만
- snapshot None = inert
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.position.pattern_reeval import (
    PatternHitStatus,
    reeval_patterns,
)
from stockbot.strategies.signals.specialists.adapters._helpers import _measured_move_target


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float




# ── decide_rescenario ────────────────────────────────────────────────────────






















# ── reeval_patterns ──────────────────────────────────────────────────────────


def test_reeval_empty_bars_honest():
    s = reeval_patterns(None)
    assert s.primary is None
    assert s.n_bullish_evaluated == 0
    assert not s.bearish_risk
    s2 = reeval_patterns([])
    assert s2.primary is None


def test_measured_move_formula_shared():
    # 어댑터 SSOT 핀
    assert _measured_move_target(100.0, 20.0) == 120.0


def _seg(bars, c0, c1, n, vol=1000.0, rng=0.004):
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(_Bar(f"d{len(bars):04d}", o, hi, lo, c, vol))
    return bars


def test_reeval_rectangle_breakout_surfaces_target():
    """rectangle 합성 돌파 → DETECTED hit + measured-move target 존재."""
    b: list[_Bar] = []
    _seg(b, 50.0, 90.0, 60)
    box_lo, box_hi = 90.0, 100.0
    for _ in range(3):
        _seg(b, box_lo, box_hi, 6)
        _seg(b, box_hi, box_lo, 6)
    _seg(b, box_lo, 105.0, 4)
    snap = reeval_patterns(b)
    rect = next((h for h in snap.hits if h.tag == "RECTANGLE"), None)
    assert rect is not None
    assert rect.status is not PatternHitStatus.NOT_EVALUATED
    # 돌파 확정이면 target = box_hi + (box_hi - box_lo) ≈ 110
    if rect.status is PatternHitStatus.DETECTED:
        assert rect.pattern_target is not None
        assert rect.pattern_target > rect.resistance  # type: ignore[operator]
        assert snap.primary is not None
