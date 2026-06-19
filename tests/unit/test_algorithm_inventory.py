"""U0 — algorithm inventory guard (skeleton §6 / §9, unification §U0).

WHY THIS EXISTS:
The scanner runs algorithms via TWO execution paths joined to one declarative registry by string
name: the SPECIALIST path (``specialist_runner._ENGINES`` function table, driven by ``route()``)
and the ENRICH path (``scan_orchestrator`` ``if ... _enrich_on(toggle, "<name>")`` branches). The
SPECIALIST drift (registry ⟷ ``_ENGINES``) is already guarded by ``test_engine_registry``. The
ENRICH drift is NOT: nothing today asserts that every ENRICH spec has a live ``_enrich_on`` branch,
or that every ``_enrich_on`` toggle string is a real ENRICH spec. A typo'd toggle string would make
an enricher silently un-toggleable; a registered-but-unwired ENRICH spec would be a dead toggle.

This file pins the WHOLE algorithm inventory as one SSOT statement so the U1 (ProviderBundle) and
U2 (ENRICH_RUNNERS table) refactors are provably behavior-invariant: after the refactor these same
name sets must still partition and match. It changes no behavior — pure inventory assertion.

Drift-guard technique (same spirit as the adapter AST re-parse, d2ad9dd): the ENRICH toggle strings
are extracted from ``scan_orchestrator`` SOURCE via ``ast`` so the test reads what the funnel
actually wires, not a hand-maintained copy.
"""
from __future__ import annotations

import ast
from pathlib import Path

from v3_discord.scanner.engine_registry import (
    ENGINE_REGISTRY,
    SPECIALIST_CATEGORIES,
    EngineCategory,
    EngineToggleConfig,
    all_engine_names,
    registry_engine_names,
)
from v3_discord.scanner.pipeline import scan_orchestrator
from v3_discord.scanner.pipeline.specialist_runner import _ENGINES


def _run_scan_func() -> ast.FunctionDef:
    """The ``run_scan`` FunctionDef node from scan_orchestrator SOURCE (not a copy).

    Scoping to run_scan (not the whole module) keeps the inventory precise to the funnel and avoids
    counting a dead module-level helper's ``_enrich_on(..., "x")`` as wired (Codex CX strengthening).
    """
    src = Path(scan_orchestrator.__file__).read_text(encoding="utf-8")
    tree = ast.parse(src)
    for node in ast.walk(tree):
        if isinstance(node, ast.FunctionDef) and node.name == "run_scan":
            return node
    raise AssertionError("run_scan function not found in scan_orchestrator")


def _is_enrich_on_call(node: ast.AST) -> bool:
    return (
        isinstance(node, ast.Call)
        and isinstance(node.func, ast.Name)
        and node.func.id == "_enrich_on"
    )


def _is_enricher_call(node: ast.AST) -> bool:
    # bare ``enrich_*(...)`` calls (enrich_supply_short, enrich_news, ...). ``_enrich_on`` has a
    # leading underscore so startswith("enrich_") excludes it.
    return (
        isinstance(node, ast.Call)
        and isinstance(node.func, ast.Name)
        and node.func.id.startswith("enrich_")
    )


def _extract_enrich_toggle_names() -> set[str]:
    """Literal names passed to ``_enrich_on(toggle, "<name>")`` within ``run_scan``.

    Reflects the funnel's real enrich wiring (parses source, scoped to run_scan).
    """
    names: set[str] = set()
    for node in ast.walk(_run_scan_func()):
        if _is_enrich_on_call(node) and len(node.args) >= 2:
            second = node.args[1]
            if isinstance(second, ast.Constant) and isinstance(second.value, str):
                names.add(second.value)
    return names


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


def test_enrich_registry_equals_orchestrator_toggles() -> None:
    """ENRICH spec names ⟷ the ``_enrich_on(...)`` toggle strings actually wired in the orchestrator.

    This is the drift U2 (ENRICH_RUNNERS table) will refactor — lock it first. Bidirectional:
    an unwired ENRICH spec (dead toggle) OR a toggle string with no spec (silently un-toggleable,
    e.g. a typo) both fail here.
    """
    enrich_registry = set(registry_engine_names(EngineCategory.ENRICH))
    enrich_wired = _extract_enrich_toggle_names()

    assert enrich_registry == enrich_wired, (
        "ENRICH registry names must equal the orchestrator's _enrich_on toggle strings. "
        f"registered-but-unwired={enrich_registry - enrich_wired} "
        f"wired-but-unregistered={enrich_wired - enrich_registry}"
    )
    # market_breadth is scan-level (log-only, no _enrich_on, not an ENRICH spec) — so the wired set
    # is exactly the registry ENRICH set with nothing extra.
    assert "market_breadth" not in enrich_wired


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


def test_every_enricher_is_gated_by_toggle() -> None:
    """Every ``enrich_*(...)`` call in run_scan sits inside an ``if`` whose test calls ``_enrich_on``.

    This is the Codex strengthening of the U0 lock: it catches the drift class the name-set equality
    alone misses — a new enricher wired with NO toggle gate (un-toggleable, escapes
    SCAN_DISABLED_ENGINES). Combined with the name-set equality, the ENRICH wiring is fully pinned
    before U2 turns these branches into a registry-driven table.
    """
    run_scan = _run_scan_func()
    parents: dict[ast.AST, ast.AST] = {}
    for node in ast.walk(run_scan):
        for child in ast.iter_child_nodes(node):
            parents[child] = node

    enrich_calls = [n for n in ast.walk(run_scan) if _is_enricher_call(n)]
    assert enrich_calls, "no enrich_* calls found in run_scan — extractor or funnel changed shape"

    ungated: list[tuple[str, int]] = []
    for call in enrich_calls:
        cur: ast.AST = call
        gated = False
        while cur in parents:
            cur = parents[cur]
            if isinstance(cur, ast.If) and any(
                _is_enrich_on_call(t) for t in ast.walk(cur.test)
            ):
                gated = True
                break
        if not gated:
            assert isinstance(call, ast.Call) and isinstance(call.func, ast.Name)
            ungated.append((call.func.id, call.lineno))

    assert not ungated, (
        "enrich_* calls NOT gated by an _enrich_on toggle (un-toggleable enricher escapes "
        f"SCAN_DISABLED_ENGINES): {ungated}"
    )
