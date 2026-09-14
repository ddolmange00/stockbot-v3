"""Tests for limit_reaper — pure stale-timeout + plan-invalidation reap decisions (P4 L3)."""
from __future__ import annotations

from datetime import UTC, datetime

import pytest

from stockbot.shared.quant.limit_reaper import (
    ReapDecision,
    ReapParams,
    ReapTrigger,
    decide_plan_invalidation,
    decide_stale_timeout,
    decide_support_lost,
    decide_volume_gone,
)

UTC = UTC


def _t(h: int = 0, m: int = 0, s: int = 0) -> datetime:
    return datetime(2026, 6, 15, h, m, s, tzinfo=UTC)


# --------------------------------------------------------------------------- #
# ReapDecision invariants
# --------------------------------------------------------------------------- #
def test_reap_decision_should_reap_requires_trigger() -> None:
    with pytest.raises(ValueError):
        ReapDecision(should_reap=True, trigger=None, detail="x")


def test_reap_decision_no_reap_forbids_trigger() -> None:
    with pytest.raises(ValueError):
        ReapDecision(should_reap=False, trigger=ReapTrigger.STALE_TIMEOUT, detail="x")


# --------------------------------------------------------------------------- #
# stale timeout
# --------------------------------------------------------------------------- #
def test_not_stale_before_timeout() -> None:
    d = decide_stale_timeout(submitted_at=_t(9, 0, 0), now=_t(9, 0, 30), timeout_sec=60)
    assert d.should_reap is False
    assert d.trigger is None


def test_stale_after_timeout() -> None:
    d = decide_stale_timeout(submitted_at=_t(9, 0, 0), now=_t(9, 2, 0), timeout_sec=60)
    assert d.should_reap is True
    assert d.trigger is ReapTrigger.STALE_TIMEOUT


def test_exactly_at_timeout_reaps() -> None:
    # elapsed == timeout (not < timeout) => stale
    d = decide_stale_timeout(submitted_at=_t(9, 0, 0), now=_t(9, 1, 0), timeout_sec=60)
    assert d.should_reap is True


def test_cooldown_suppresses_refire() -> None:
    # stale, but a reap was attempted 10s ago and cooldown is 30s => suppress
    d = decide_stale_timeout(
        submitted_at=_t(9, 0, 0),
        now=_t(9, 2, 0),
        timeout_sec=60,
        last_reap_at=_t(9, 1, 50),
        cooldown_sec=30,
    )
    assert d.should_reap is False


def test_cooldown_elapsed_allows_reap() -> None:
    d = decide_stale_timeout(
        submitted_at=_t(9, 0, 0),
        now=_t(9, 2, 0),
        timeout_sec=60,
        last_reap_at=_t(9, 1, 0),  # 60s ago, cooldown 30s elapsed
        cooldown_sec=30,
    )
    assert d.should_reap is True


def test_naive_datetime_rejected() -> None:
    naive = datetime(2026, 6, 15, 9, 0, 0)  # no tzinfo
    with pytest.raises(ValueError):
        decide_stale_timeout(submitted_at=naive, now=_t(9, 2, 0), timeout_sec=60)
    with pytest.raises(ValueError):
        decide_stale_timeout(submitted_at=_t(9, 0, 0), now=naive, timeout_sec=60)


def test_bad_timeout_rejected() -> None:
    for bad in (-1.0, float("nan"), float("inf")):
        with pytest.raises(ValueError):
            decide_stale_timeout(submitted_at=_t(9, 0, 0), now=_t(9, 2, 0), timeout_sec=bad)


def test_bad_cooldown_rejected() -> None:
    with pytest.raises(ValueError):
        decide_stale_timeout(
            submitted_at=_t(9, 0, 0), now=_t(9, 2, 0), timeout_sec=60, cooldown_sec=-5
        )


def test_future_submitted_at_fails_loud() -> None:
    # submitted_at after now (clock skew) => negative elapsed; must raise, NOT silently no-reap
    with pytest.raises(ValueError, match="future"):
        decide_stale_timeout(submitted_at=_t(9, 5, 0), now=_t(9, 0, 0), timeout_sec=60)


# --------------------------------------------------------------------------- #
# plan invalidation
# --------------------------------------------------------------------------- #
def test_plan_invalidated_at_or_below_stop() -> None:
    assert decide_plan_invalidation(plan_stop=1000, reference_price=1000).should_reap is True
    assert decide_plan_invalidation(plan_stop=1000, reference_price=999).should_reap is True


def test_plan_not_invalidated_above_stop() -> None:
    d = decide_plan_invalidation(plan_stop=1000, reference_price=1001)
    assert d.should_reap is False
    assert d.trigger is None


def test_plan_invalidation_trigger_label() -> None:
    d = decide_plan_invalidation(plan_stop=1000, reference_price=950)
    assert d.trigger is ReapTrigger.PLAN_INVALIDATED


@pytest.mark.parametrize("bad", [float("nan"), float("inf"), 0.0, -1.0])
def test_plan_invalidation_garbage_price_no_reap(bad: float) -> None:
    # an unusable price must NEVER fabricate an invalidation (would cancel live ladders on a gap)
    assert decide_plan_invalidation(plan_stop=1000, reference_price=bad).should_reap is False


@pytest.mark.parametrize("bad", [float("nan"), float("inf"), 0.0, -1.0])
def test_plan_invalidation_garbage_stop_no_reap(bad: float) -> None:
    assert decide_plan_invalidation(plan_stop=bad, reference_price=900).should_reap is False


# --------------------------------------------------------------------------- #
# S0D X-4: SUPPORT_LOST (지지 이탈, 장중 근사)
# --------------------------------------------------------------------------- #
def test_support_lost_below_threshold_reaps() -> None:
    # support 100, buffer 0.5% -> threshold 99.5; price 99.0 < 99.5 -> reap
    d = decide_support_lost(support_level=100.0, reference_price=99.0, buffer_pct=0.5)
    assert d.should_reap is True
    assert d.trigger is ReapTrigger.SUPPORT_LOST
    assert "intraday_approx" in d.detail  # honest: never claims a close-confirmed break


def test_support_lost_exactly_at_threshold_no_reap() -> None:
    # price == threshold (99.5) is NOT below -> no reap (boundary)
    assert decide_support_lost(support_level=100.0, reference_price=99.5, buffer_pct=0.5).should_reap is False


def test_support_lost_just_below_threshold_reaps() -> None:
    assert decide_support_lost(support_level=100.0, reference_price=99.49, buffer_pct=0.5).should_reap is True


def test_support_lost_above_support_no_reap() -> None:
    assert decide_support_lost(support_level=100.0, reference_price=101.0, buffer_pct=0.5).should_reap is False


@pytest.mark.parametrize("bad", [None, float("nan"), float("inf"), 0.0, -1.0])
def test_support_lost_garbage_support_no_reap(bad) -> None:
    assert decide_support_lost(support_level=bad, reference_price=99.0, buffer_pct=0.5).should_reap is False


@pytest.mark.parametrize("bad", [None, float("nan"), float("inf"), 0.0, -1.0])
def test_support_lost_garbage_price_no_reap(bad) -> None:
    assert decide_support_lost(support_level=100.0, reference_price=bad, buffer_pct=0.5).should_reap is False


@pytest.mark.parametrize("bad", [float("nan"), float("inf"), 100.0, -1.0])
def test_support_lost_bad_buffer_fails_loud(bad: float) -> None:
    with pytest.raises(ValueError):
        decide_support_lost(support_level=100.0, reference_price=99.0, buffer_pct=bad)


# --------------------------------------------------------------------------- #
# S0D X-4: VOLUME_GONE (거래량 실종)
# --------------------------------------------------------------------------- #
def test_volume_gone_below_floor_reaps() -> None:
    d = decide_volume_gone(rvol=0.8, rvol_floor=1.0)
    assert d.should_reap is True
    assert d.trigger is ReapTrigger.VOLUME_GONE


def test_volume_gone_at_floor_no_reap() -> None:
    # rvol == floor is NOT below -> no reap (boundary)
    assert decide_volume_gone(rvol=1.0, rvol_floor=1.0).should_reap is False


def test_volume_gone_above_floor_no_reap() -> None:
    assert decide_volume_gone(rvol=2.5, rvol_floor=1.0).should_reap is False


@pytest.mark.parametrize("bad", [None, float("nan"), float("inf"), -0.5, True])
def test_volume_gone_missing_producer_fail_open(bad) -> None:
    # None (no producer) / non-finite / negative / bool -> NO reap (fail-open, not "volume gone")
    assert decide_volume_gone(rvol=bad, rvol_floor=1.0).should_reap is False


@pytest.mark.parametrize("bad", [float("nan"), float("inf"), 0.0, -1.0])
def test_volume_gone_bad_floor_fails_loud(bad: float) -> None:
    with pytest.raises(ValueError):
        decide_volume_gone(rvol=0.5, rvol_floor=bad)


# --------------------------------------------------------------------------- #
# S0D X-4: ReapParams validation
# --------------------------------------------------------------------------- #
def test_reap_params_defaults() -> None:
    p = ReapParams()
    assert p.support_lost_buffer_pct == 0.5
    assert p.rvol_floor == 1.0


@pytest.mark.parametrize("bad", [float("nan"), 100.0, -1.0])
def test_reap_params_bad_buffer_fails_loud(bad: float) -> None:
    with pytest.raises(ValueError):
        ReapParams(support_lost_buffer_pct=bad)


@pytest.mark.parametrize("bad", [float("nan"), 0.0, -1.0])
def test_reap_params_bad_floor_fails_loud(bad: float) -> None:
    with pytest.raises(ValueError):
        ReapParams(rvol_floor=bad)
