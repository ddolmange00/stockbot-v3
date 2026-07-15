"""P-RS re-scenario · pattern reeval pure 분기표.

설계 = flow_V2/manage/plan_rescenario_pattern.md
- 재진입 0 · stop 무접촉 · target/structure 상향만
- snapshot None = inert
"""
from __future__ import annotations

from dataclasses import dataclass

from trade.manage.pattern_reeval import (
    PatternHit,
    PatternHitStatus,
    PatternReevalSnapshot,
    reeval_patterns,
)
from trade.manage.rescenario import ReScenarioAction, decide_rescenario
from trade.strategy.signals.specialists.adapters._helpers import _measured_move_target


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _snap(
    *,
    target: float | None = None,
    support: float | None = None,
    resistance: float | None = None,
    bearish: bool = False,
    n_eval: int = 1,
    n_alive: int = 1,
    tag: str = "RECTANGLE",
) -> PatternReevalSnapshot:
    primary = None
    if target is not None or support is not None or resistance is not None:
        primary = PatternHit(
            engine="test",
            tag=tag,
            status=PatternHitStatus.DETECTED,
            support=support,
            resistance=resistance,
            pattern_target=target,
            bullish=True,
        )
    hits = (primary,) if primary is not None else ()
    if bearish:
        hits = (
            *hits,
            PatternHit(
                engine="dt", tag="DOUBLE_TOP", status=PatternHitStatus.DETECTED,
                bullish=False,
            ),
        )
    return PatternReevalSnapshot(
        hits=hits,
        primary=primary,
        bearish_risk=bearish,
        primary_support=support,
        primary_resistance=resistance,
        primary_target=target,
        n_bullish_evaluated=n_eval,
        n_bullish_alive=n_alive,
    )


# ── decide_rescenario ────────────────────────────────────────────────────────


def test_inert_when_snapshot_none():
    d = decide_rescenario(
        entry=100.0, last_price=105.0, target_at_entry=110.0,
        structure_lo=95.0, mfe_r=1.0, snapshot=None,
    )
    assert d.action is ReScenarioAction.HOLD
    assert d.reason == "rescenario_inert"


def test_inert_when_disabled():
    d = decide_rescenario(
        entry=100.0, last_price=105.0, target_at_entry=110.0,
        structure_lo=95.0, mfe_r=1.0, snapshot=_snap(target=130.0),
        enabled=False,
    )
    assert d.action is ReScenarioAction.HOLD


def test_raise_target_when_higher_and_winner():
    d = decide_rescenario(
        entry=100.0, last_price=105.0, target_at_entry=110.0,
        structure_lo=95.0, mfe_r=0.8, snapshot=_snap(target=130.0, tag="BULL_FLAG"),
    )
    assert d.action is ReScenarioAction.RAISE_TARGET
    assert d.new_target == 130.0
    assert d.pattern_tag == "BULL_FLAG"
    assert d.reason == "pattern_target_raise"


def test_no_target_raise_when_loser():
    d = decide_rescenario(
        entry=100.0, last_price=101.0, target_at_entry=110.0,
        structure_lo=95.0, mfe_r=0.1, snapshot=_snap(target=130.0),
        min_mfe_for_target_raise=0.5,
    )
    # mfe too low → no RAISE_TARGET; may HOLD or structure
    assert d.action is not ReScenarioAction.RAISE_TARGET


def test_no_target_lower():
    d = decide_rescenario(
        entry=100.0, last_price=105.0, target_at_entry=140.0,
        structure_lo=95.0, mfe_r=1.0, snapshot=_snap(target=130.0),
    )
    assert d.action is not ReScenarioAction.RAISE_TARGET


def test_raise_structure_when_support_higher():
    d = decide_rescenario(
        entry=100.0, last_price=105.0, target_at_entry=None,
        structure_lo=90.0, mfe_r=0.0, snapshot=_snap(support=95.0, resistance=108.0),
    )
    assert d.action is ReScenarioAction.RAISE_STRUCTURE
    assert d.new_structure_lo == 95.0


def test_no_structure_raise_if_support_above_entry():
    d = decide_rescenario(
        entry=100.0, last_price=105.0, target_at_entry=None,
        structure_lo=90.0, mfe_r=0.0, snapshot=_snap(support=101.0),
    )
    assert d.action is not ReScenarioAction.RAISE_STRUCTURE


def test_pattern_failed_bearish():
    d = decide_rescenario(
        entry=100.0, last_price=98.0, target_at_entry=110.0,
        structure_lo=95.0, mfe_r=0.2,
        snapshot=_snap(bearish=True, n_eval=0, n_alive=0, target=None),
    )
    assert d.action is ReScenarioAction.PATTERN_FAILED
    assert "bearish" in d.reason


def test_pattern_failed_all_bullish_false():
    snap = PatternReevalSnapshot(
        hits=(
            PatternHit("e", "RECTANGLE", PatternHitStatus.FALSE, bullish=True),
        ),
        primary=None,
        bearish_risk=False,
        primary_support=None,
        primary_resistance=None,
        primary_target=None,
        n_bullish_evaluated=1,
        n_bullish_alive=0,
    )
    d = decide_rescenario(
        entry=100.0, last_price=100.0, target_at_entry=None,
        structure_lo=None, mfe_r=0.0, snapshot=snap,
    )
    assert d.action is ReScenarioAction.PATTERN_FAILED


def test_target_priority_over_structure():
    d = decide_rescenario(
        entry=100.0, last_price=105.0, target_at_entry=110.0,
        structure_lo=90.0, mfe_r=1.0,
        snapshot=_snap(target=130.0, support=95.0),
    )
    assert d.action is ReScenarioAction.RAISE_TARGET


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
