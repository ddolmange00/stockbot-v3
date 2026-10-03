"""Regenerate ``breakout_geometry_parity.json`` — the legacy verdicts that
``stock_data::structure::breakout_geometry`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/bin/python rust/stock-data/tests/fixtures/gen_breakout_geometry_parity.py

Every legacy verdict comes from calling the real Python function; nothing is
re-implemented here:

* ``LevelRespect.evaluate``, breakout branch (``candidate_type`` SWING_BREAKOUT,
  signals ``price`` + ``resistance``) — stockbot/entry/activation/conditions.py:196-252
* ``evaluate_invalidation`` for ``trigger_level_break_intraday``, with the
  queue's setup-phase guard ``evaluate_setup_phase_guard(archetype="breakout")``
  — stockbot/scenario/invalidation.py:240-283,577-598 and
  stockbot/entry/band_advance.py:134-181 (the queue passes the guard's
  ``suppressed_conditions`` at stockbot/scenario/scenario_queue.py:1849,1868)

``resistance_break`` has no pure legacy entry point: it is the first test of
``Watcher._breakout`` (``price < trigger`` → WATCH, stockbot/entry/watch/watcher.py:710),
which the generator evaluates as that comparison.

Prices are integers at a stated scale. Python receives ``raw / 10**scale`` as a
float, which is exactly what the legacy code multiplies; ``exact`` is the
decimal verdict (``fractions.Fraction``), the Rust contract. The curated cases
all have ``legacy == exact``; the scan below searches every exact boundary in a
price range for a float verdict that disagrees and records any it finds.

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called —
``stockbot.entry.activation.conditions``, ``entry.band_advance`` and ``scenario.invalidation`` — are
not imported from HEAD any more: they were deleted or may change without the golden following them,
and the committed ``breakout_geometry_parity.json`` is the golden the Rust side is checked against.
To regenerate, check revision ``879a5c23`` (the one that wrote the committed bytes; re-run there on
2026-10-04 it rewrites them byte for byte) out into a scratch worktree (``git worktree add <dir>
879a5c23``) and run this file from that revision. This file keeps the description of what each value
came from; it imports nothing and no test runs it.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 sweep); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
