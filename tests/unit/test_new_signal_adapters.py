"""Funnel-threading tests for the three ported V2 signals wired as daily-structure specialists:
connors_rsi_engine / anchored_vwap_engine / mtf_confluence_engine.

Verifies the detector -> adapter -> vote chain end-to-end (real detectors, no mock), the three
honest states (DETECTED / EVALUATED_FALSE / NOT_EVALUATED), registration in the engine runner,
and routing via ``run_all_specialists``. family_scores must stay empty (soft tag, no ranking weight),
and any emitted key_levels / playbooks must be candidate-schema whitelisted.
"""
from __future__ import annotations

import datetime as dt

from stockbot.shared.contracts.candidate_schema import ACTIVATION_CONDITIONS, PLAYBOOKS
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.scanner_models import BarData, ClassifiedCandidate, ScoutResult
from stockbot.strategies.signals.route import engine_router
from stockbot.strategies.signals.route.specialist_runner import (
    _ENGINES,
    run_all_specialists,
    run_specialist,
)

# --------------------------------------------------------------------------- #
# fixtures
# --------------------------------------------------------------------------- #

def _bar() -> BarData:
    return BarData(
        symbol="X", trading_date="20240614", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=8.0,
    )


def _classified(history: tuple[DailyBar, ...] | None, *, attempted: bool = False) -> ClassifiedCandidate:
    scout = ScoutResult(symbol="X", bar=_bar(), scout_score=50.0, rvol_score=50.0,
                        level_proximity_score=50.0)
    return ClassifiedCandidate(
        scout=scout, candidate_types=["SWING_BREAKOUT"], completed_daily_history=history,
        daily_history_attempted=attempted,
    )


def _rising_weekday_bars(n: int, *, rising: bool = True) -> tuple[DailyBar, ...]:
    bars: list[DailyBar] = []
    day = dt.date(2024, 1, 1)  # Monday
    while len(bars) < n:
        if day.weekday() < 5:
            c = 100.0 + (len(bars) * 0.2 if rising else 0.0)
            bars.append(DailyBar(day.strftime("%Y%m%d"), c - 0.5, c + 1.0, c - 1.0, c, 500.0))
        day += dt.timedelta(days=1)
    return tuple(bars)


def _falling_bars(n: int) -> tuple[DailyBar, ...]:
    bars: list[DailyBar] = []
    day = dt.date(2024, 1, 1)
    while len(bars) < n:
        if day.weekday() < 5:
            c = 200.0 - len(bars) * 0.4
            bars.append(DailyBar(day.strftime("%Y%m%d"), c + 0.5, c + 1.0, c - 1.0, c, 500.0))
        day += dt.timedelta(days=1)
    return tuple(bars)


_NEW_ENGINES = ("connors_rsi_engine", "anchored_vwap_engine", "mtf_confluence_engine")


# --------------------------------------------------------------------------- #
# registration + routing
# --------------------------------------------------------------------------- #

def test_new_engines_registered_and_routed():
    for name in _NEW_ENGINES:
        assert name in _ENGINES
        assert name in engine_router._DAILY_STRUCTURE_ENGINES


def test_no_history_emits_not_evaluated_not_stub():
    prefixes = {
        "connors_rsi_engine": "CONNORS_RSI",
        "anchored_vwap_engine": "ANCHORED_VWAP",
        "mtf_confluence_engine": "MTF",
    }
    for name, prefix in prefixes.items():
        vote = run_specialist(name, _classified(None))
        assert vote.engine_name == name
        assert vote.votes == [f"{prefix}_NOT_EVALUATED:NO_DAILY_HISTORY"]
        assert vote.family_scores == {}


def test_short_history_unusable_not_evaluated():
    short = tuple(DailyBar(f"2024010{i+1}", 100.0, 101.0, 99.0, 100.0, 1000.0) for i in range(5))
    for name, prefix in (
        ("connors_rsi_engine", "CONNORS_RSI"),
        ("anchored_vwap_engine", "ANCHORED_VWAP"),
        ("mtf_confluence_engine", "MTF"),
    ):
        vote = run_specialist(name, _classified(short))
        assert vote.votes == [f"{prefix}_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY"]


# --------------------------------------------------------------------------- #
# detected (real detector -> adapter -> tag)
# --------------------------------------------------------------------------- #

def test_connors_oversold_tag_on_falling_series():
    vote = run_specialist("connors_rsi_engine", _classified(_falling_bars(150)))
    assert any(v.startswith("CONNORS_RSI_") and "OVERSOLD" in v for v in vote.votes)
    assert vote.family_scores == {}


def test_mtf_aligned_tag_on_rising_series():
    vote = run_specialist("mtf_confluence_engine", _classified(_rising_weekday_bars(140)))
    assert vote.votes == ["MTF_ALIGNED"]
    assert vote.family_scores == {}


def test_mtf_evaluated_false_on_falling_series():
    vote = run_specialist("mtf_confluence_engine", _classified(_falling_bars(140)))
    assert vote.votes == ["MTF_EVALUATED_FALSE"]


def test_anchored_vwap_tag_present_on_pivot_low_rebound():
    # 20d pivot low then a rebound -> a near-anchor (or above/below) signal, not neutral.
    bars: list[DailyBar] = []
    day = dt.date(2024, 1, 1)
    for i in range(25):
        c = 100.0 - i * 0.5
        bars.append(DailyBar(day.strftime("%Y%m%d"), c, c + 1, c - 1, c, 500.0))
        day += dt.timedelta(days=1)
    for i in range(15):
        c = 88.0 + i * 0.3
        bars.append(DailyBar(day.strftime("%Y%m%d"), c - 0.5, c + 1, c - 1, c, 500.0))
        day += dt.timedelta(days=1)
    vote = run_specialist("anchored_vwap_engine", _classified(tuple(bars)))
    assert vote.engine_name == "anchored_vwap_engine"
    assert vote.votes  # some tag emitted (not NOT_EVALUATED stub)
    assert not vote.votes[0].startswith("ANCHORED_VWAP_NOT_EVALUATED")
    assert vote.family_scores == {}
    # any support level emitted is a real positive VWAP, not fabricated
    for lvl in vote.key_levels.values():
        assert lvl > 0


# --------------------------------------------------------------------------- #
# funnel path + schema whitelist
# --------------------------------------------------------------------------- #

def test_run_all_specialists_includes_new_engines_when_history_attempted():
    classified = _classified(_rising_weekday_bars(140))
    engines = engine_router.route(classified)
    votes = run_all_specialists(engines, classified)
    names = {v.engine_name for v in votes}
    for name in _NEW_ENGINES:
        assert name in names


def test_emitted_levels_and_playbooks_whitelisted():
    # exercise every new engine on a rich series; whatever they emit must validate.
    classified = _classified(_rising_weekday_bars(300))
    for name in _NEW_ENGINES:
        vote = run_specialist(name, classified)
        assert vote.family_scores == {}
        for pb in vote.allowed_playbooks:
            assert pb in PLAYBOOKS
        for ac in vote.activation_conditions:
            assert ac in ACTIVATION_CONDITIONS
        for key in vote.key_levels:
            assert key in ("support", "resistance")
