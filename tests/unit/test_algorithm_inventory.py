"""U0 — algorithm inventory guard (skeleton §6 / §9, updated for U2).

WHY: the scanner runs algorithms via TWO execution surfaces joined to one declarative registry by
string name — the SPECIALIST path (``specialist_runner._ENGINES`` function table, driven by
``route()``) and the ENRICH path (``enrich_runner.ENRICH_RUNNERS`` table, driven by
``run_enrichers``). This guard pins the WHOLE inventory as one SSOT so the registry, the function
table, and the enrich table can never silently drift apart: a registered ENRICH spec with no runner
row (dead toggle), or a runner row with no spec (un-toggleable / typo), fails here.

NOTE (U2): the ENRICH surface USED to be 12 ``if _enrich_on(toggle,"X")`` branches in
``run_scan`` (this guard AST-extracted those literals). U2 turned them into the ``ENRICH_RUNNERS``
table; the guard now reads that table directly. The "every enricher is toggle-gated" behavior is
guaranteed structurally by ``run_enrichers`` (it gates every row by ``_enrich_on``) and verified
behaviorally in ``test_enrich_runner``.
"""
from __future__ import annotations

from stockbot.strategies.engine_registry import (
    ENGINE_REGISTRY,
    SPECIALIST_CATEGORIES,
    EngineCategory,
    EngineToggleConfig,
    all_engine_names,
    registry_engine_names,
)
from stockbot.strategies.signals.enrich.enrich_runner import ENRICH_RUNNERS
from stockbot.strategies.signals.route.specialist_runner import _ENGINES


def test_registry_partitions_into_specialist_and_enrich() -> None:
    """Every registered engine is reachable by EXACTLY one execution path (no orphan, no leftover).

    registry names == (SPECIALIST path = ALWAYS+DAILY == _ENGINES keys) ⊔ (ENRICH path).
    """
    specialist_names = {
        spec.name for spec in ENGINE_REGISTRY if spec.category in SPECIALIST_CATEGORIES
    }
    enrich_names = {
        spec.name for spec in ENGINE_REGISTRY if spec.category is EngineCategory.ENRICH
    }

    # partition: disjoint and covers the whole registry (no engine in an unhandled category)
    assert specialist_names.isdisjoint(enrich_names)
    assert specialist_names | enrich_names == set(all_engine_names()), (
        "every EngineSpec must be SPECIALIST (ALWAYS/DAILY) or ENRICH — an uncategorized spec "
        "would never run and never toggle"
    )

    # SPECIALIST edge: registry names ⟷ the function table they dispatch to
    assert specialist_names == set(_ENGINES), (
        "registry SPECIALIST names must equal specialist_runner._ENGINES keys (spec-without-fn or "
        f"fn-without-spec is a bug). only-in-registry={specialist_names - set(_ENGINES)} "
        f"only-in-_ENGINES={set(_ENGINES) - specialist_names}"
    )


def test_enrich_registry_equals_runner_table() -> None:
    """ENRICH spec names ⟷ the ``ENRICH_RUNNERS`` table rows (the wired enrich surface, U2).

    Bidirectional: a registered ENRICH spec with no runner row (dead toggle) OR a runner row whose
    toggle name has no spec (un-toggleable / typo) both fail here. ``run_enrichers`` gates every row
    by ``_enrich_on(<row name>)``, so the row name IS the toggle — this pins them to the registry.
    """
    enrich_registry = set(registry_engine_names(EngineCategory.ENRICH))
    table_names = {name for name, _capped, _run in ENRICH_RUNNERS}

    assert enrich_registry == table_names, (
        "ENRICH registry names must equal the ENRICH_RUNNERS table names. "
        f"registered-but-no-runner={enrich_registry - table_names} "
        f"runner-but-unregistered={table_names - enrich_registry}"
    )
    # table names are unique (no duplicate row = no double-run)
    assert len(table_names) == len(ENRICH_RUNNERS)
    # market_breadth is scan-level (log-only, not a per-symbol enricher) — never a table row.
    assert "market_breadth" not in table_names


def test_disabling_unknown_engine_is_noop() -> None:
    """Pins the CURRENT unknown-name policy (skeleton §9 'unknown-name 현동작'): disabling a name
    that isn't a registered engine is a no-op — an env typo in SCAN_DISABLED_ENGINES must not
    silently break the funnel. U4 (AlgorithmRuntimeConfig) may change this; if so it changes HERE,
    deliberately and visibly, not by accident.
    """
    no_toggle = EngineToggleConfig()
    with_bogus = EngineToggleConfig(disabled=frozenset({"definitely_not_an_engine_xyz"}))

    for category in (EngineCategory.ALWAYS, EngineCategory.DAILY_STRUCTURE, EngineCategory.ENRICH):
        assert registry_engine_names(category, no_toggle) == registry_engine_names(
            category, with_bogus
        ), f"disabling an unknown name changed the enabled set for {category}"

    # and an unknown name is never itself "enabled"
    assert with_bogus.is_enabled("definitely_not_an_engine_xyz") is False
