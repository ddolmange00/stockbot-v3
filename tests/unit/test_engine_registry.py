"""Tests for engine_registry (toggle + metadata SSOT) and route() registry-derivation."""
from __future__ import annotations

from types import SimpleNamespace

import pytest

from stockbot.shared.utils.env_loader import Settings
from stockbot.strategies.engine_registry import (
    ENGINE_REGISTRY,
    SPECIALIST_CATEGORIES,
    EngineCategory,
    EngineRole,
    EngineSpec,
    EngineToggleConfig,
    all_engine_names,
    get_engine_spec,
    registry_engine_names,
)
from stockbot.strategies.signals.route.engine_router import route
from stockbot.strategies.signals.route.specialist_runner import _ENGINES

# The exact legacy lists route() used to return (behavior-invariance pins).
_EXPECTED_ALWAYS = ["liquidity_engine", "regime_engine", "close_strength_engine"]
_EXPECTED_DAILY = [
    "trend_state_engine", "trend_template_engine", "reversal_confirmation_engine", "overhead_supply_engine",
    "limit_up_engine",
    "weekly_levels_engine", "ma_levels_engine", "fibonacci_levels_engine",
    "trendline_levels_engine",
    "vcp_engine", "cup_handle_engine",
    "rectangle_breakout_engine", "ascending_triangle_engine", "bull_flag_engine",
    "falling_wedge_engine", "double_bottom_engine",
    "symmetrical_triangle_engine", "bull_pennant_engine", "inverse_head_shoulders_engine",
    "triple_bottom_engine", "rounding_bottom_engine", "island_bottom_engine",
    "descending_triangle_engine", "double_top_engine", "head_shoulders_top_engine",
    "price_channel_engine",
    "oversold_reversal_engine", "gapdown_reclaim_engine", "gap_up_continuation_engine",
    "momentum_breakout_engine", "pocket_pivot_engine", "bb_squeeze_engine",
    "ttm_squeeze_engine", "volume_money_surge_engine", "volume_dryup_engine",
    "pullback_52w_engine", "tail_reversion_engine", "connors_rsi_engine",
    "crr_engine", "momentum_pullback_engine",
    "wyckoff_spring_engine",  # 배치2 S10(2026-07-12) — 레인지 거짓이탈+리클레임 ENTRY_SETUP
    "anchored_vwap_engine", "mtf_confluence_engine",
]


def _classified(*, attempted: bool, history=None):
    return SimpleNamespace(daily_history_attempted=attempted, completed_daily_history=history)


# --------------------------------------------------------------------------- #
# DRIFT GUARD — registry names must exactly match the function table
# --------------------------------------------------------------------------- #
def test_registry_names_match_engine_functions() -> None:
    # only SPECIALIST categories (ALWAYS/DAILY_STRUCTURE) map to specialist_runner._ENGINES;
    # ENRICH lives on the separate enrich_* path.
    specialist = {
        spec.name for spec in ENGINE_REGISTRY if spec.category in SPECIALIST_CATEGORIES
    }
    functions = set(_ENGINES.keys())
    assert specialist == functions, (
        f"registry-only={specialist - functions}, functions-only={functions - specialist}"
    )


def test_enrich_registry_names_match_runner_toggles() -> None:
    """F10 DRIFT GUARD (2026-07-06): ENRICH-category registry spec names MUST 1:1-cover the
    enrich_runner.ENRICH_RUNNERS toggle names. The SPECIALIST guard above joins ALWAYS/DAILY names to
    specialist_runner._ENGINES; ENRICH lives on the separate enrich_* path (toggled by name in
    ENRICH_RUNNERS), so a registry spec with no matching runner row (or vice versa) — e.g. a rename
    typo — would silently never toggle/run. This pins the join for that path too.
    """
    from stockbot.strategies.signals.enrich.enrich_runner import ENRICH_RUNNERS

    registry_enrich = {
        spec.name for spec in ENGINE_REGISTRY if spec.category is EngineCategory.ENRICH
    }
    runner_toggles = {name for name, _capped, _run in ENRICH_RUNNERS}
    assert registry_enrich == runner_toggles, (
        f"registry-only={registry_enrich - runner_toggles}, "
        f"runner-only={runner_toggles - registry_enrich}"
    )


def test_registry_names_unique() -> None:
    names = list(all_engine_names())
    assert len(names) == len(set(names))


# --------------------------------------------------------------------------- #
# registry_engine_names — order + content
# --------------------------------------------------------------------------- #
def test_always_names_in_order() -> None:
    assert registry_engine_names(EngineCategory.ALWAYS) == _EXPECTED_ALWAYS


def test_daily_names_in_order() -> None:
    assert registry_engine_names(EngineCategory.DAILY_STRUCTURE) == _EXPECTED_DAILY


# --------------------------------------------------------------------------- #
# route() — behavior invariance (toggle=None == legacy)
# --------------------------------------------------------------------------- #
def test_route_no_history_only_always() -> None:
    assert route(_classified(attempted=False)) == _EXPECTED_ALWAYS


def test_route_with_history_always_plus_daily() -> None:
    got = route(_classified(attempted=True))
    assert got == _EXPECTED_ALWAYS + _EXPECTED_DAILY


def test_route_history_present_even_if_not_attempted() -> None:
    got = route(_classified(attempted=False, history=("bar",)))
    assert got == _EXPECTED_ALWAYS + _EXPECTED_DAILY


# --------------------------------------------------------------------------- #
# toggle
# --------------------------------------------------------------------------- #
def test_toggle_disables_named_engine() -> None:
    cfg = EngineToggleConfig(disabled=frozenset({"vcp_engine"}))
    daily = registry_engine_names(EngineCategory.DAILY_STRUCTURE, cfg)
    assert "vcp_engine" not in daily
    assert "momentum_breakout_engine" in daily  # others unaffected
    # route honors the toggle
    got = route(_classified(attempted=True), cfg)
    assert "vcp_engine" not in got


def test_toggle_disable_always_engine() -> None:
    cfg = EngineToggleConfig(disabled=frozenset({"regime_engine"}))
    assert registry_engine_names(EngineCategory.ALWAYS, cfg) == [
        "liquidity_engine", "close_strength_engine"
    ]


def test_toggle_from_settings() -> None:
    s = Settings({"SCAN_DISABLED_ENGINES": "vcp_engine, pocket_pivot_engine ,"}, "test")
    cfg = EngineToggleConfig.from_settings(s)
    assert cfg.disabled == frozenset({"vcp_engine", "pocket_pivot_engine"})
    assert not cfg.is_enabled("vcp_engine")
    assert cfg.is_enabled("momentum_breakout_engine")


def test_toggle_from_settings_empty() -> None:
    s = Settings({}, "test")
    cfg = EngineToggleConfig.from_settings(s)
    assert cfg.disabled == frozenset()
    # nothing disabled => route identical to legacy
    assert route(_classified(attempted=True), cfg) == _EXPECTED_ALWAYS + _EXPECTED_DAILY


def test_toggle_unknown_name_not_enabled() -> None:
    cfg = EngineToggleConfig()
    assert cfg.is_enabled("nonexistent_engine") is False


# --------------------------------------------------------------------------- #
# EngineSpec / metadata integrity
# --------------------------------------------------------------------------- #
def test_every_spec_has_pattern() -> None:
    for spec in ENGINE_REGISTRY:
        assert spec.pattern.strip()


def test_entry_setup_engines_emit_playbooks() -> None:
    # ENTRY_SETUP role must stamp at least one playbook; CONTEXT/COHORT/INFRA must not.
    for spec in ENGINE_REGISTRY:
        if spec.role is EngineRole.ENTRY_SETUP:
            assert spec.emits_playbooks, f"{spec.name} ENTRY_SETUP but no playbook"
        else:
            assert not spec.emits_playbooks, f"{spec.name} {spec.role} should not emit playbook"


def test_spec_rejects_empty_name() -> None:
    with pytest.raises(ValueError):
        EngineSpec("", EngineCategory.ALWAYS, EngineRole.INFRA, "x")


def test_get_engine_spec() -> None:
    assert get_engine_spec("vcp_engine").role is EngineRole.ENTRY_SETUP
    assert get_engine_spec("nope") is None


# --------------------------------------------------------------------------- #
# ENRICH engines (provider-gated path: ORB/VWAP, supply, news, ...)
# --------------------------------------------------------------------------- #
def test_enrich_engines_registered() -> None:
    enrich = set(registry_engine_names(EngineCategory.ENRICH))
    # 대표님 명시 ORB/VWAP = intraday_signals must be toggleable
    assert "intraday_signals" in enrich
    assert "supply_short" in enrich
    assert "news_velocity" in enrich
    assert "dart_disclosure" in enrich


def test_enrich_toggle_disables_intraday() -> None:
    cfg = EngineToggleConfig(disabled=frozenset({"intraday_signals"}))
    assert cfg.is_enabled("intraday_signals") is False
    assert cfg.is_enabled("sector_rs") is True  # others unaffected


def test_enrich_not_in_route() -> None:
    # ENRICH engines are gated at the orchestrator's enrich branch, NOT via route()
    got = route(_classified(attempted=True))
    assert "intraday_signals" not in got
    assert "supply_short" not in got
