"""Route classified candidates to specialist engines.

The run list is now DERIVED from engine_registry (the single source of truth for which engines
exist and whether they are toggled on) rather than from static lists here. route() returns the
ALWAYS engines plus — when daily history was wired/attached — the DAILY_STRUCTURE engines, each
filtered by the optional EngineToggleConfig. With no toggle the result is byte-identical to the
legacy list (test_engine_registry pins this), so this is a pure wiring change.

Stage-2 type-routed engines (momentum/orb/vwap/gap/swing/event) remain unregistered stubs and are
intentionally NOT routed — routing them would emit NOT_IMPLEMENTED:* noise that poisons
engine_votes / tag_verdict (원칙 D). The candidate_type itself is assigned independently by the
classifier and flows to trader activation; it does not depend on these stubs. When such an engine
is actually implemented, add an EngineSpec to the registry and a function to specialist_runner.
"""
from __future__ import annotations

from stockbot.shared.contracts.scanner_models import ClassifiedCandidate
from stockbot.strategies.engine_registry import (
    EngineCategory,
    EngineToggleConfig,
    registry_engine_names,
)

# Backward-compat aliases — the legacy static lists, now DERIVED from the registry (the SSOT).
# Existing call sites/tests that reference these names still resolve; the registry is the source of
# truth and these are just the untoggled full lists in funnel order.
_ALWAYS_RUN = registry_engine_names(EngineCategory.ALWAYS)
_DAILY_STRUCTURE_ENGINES = registry_engine_names(EngineCategory.DAILY_STRUCTURE)


def route(
    classified: ClassifiedCandidate, toggle: EngineToggleConfig | None = None
) -> list[str]:
    """Return deduplicated list of specialist engine names to run, in funnel order.

    ALWAYS engines run for every scout-passed candidate. DAILY_STRUCTURE engines run only when a
    daily-history provider was WIRED (attempted) — gating on "attempted" (not "history present")
    keeps behavior unchanged when no provider is wired (no NOT_EVALUATED spam per symbol), while a
    wired-but-empty fetch still surfaces an honest NO_DAILY_HISTORY vote. ``toggle`` (env
    SCAN_DISABLED_ENGINES) lets an operator disable engines by name without code changes; None =
    every engine on (legacy behavior).
    """
    engines: list[str] = registry_engine_names(EngineCategory.ALWAYS, toggle)
    if classified.daily_history_attempted or classified.completed_daily_history is not None:
        for engine in registry_engine_names(EngineCategory.DAILY_STRUCTURE, toggle):
            if engine not in engines:
                engines.append(engine)
    return engines
