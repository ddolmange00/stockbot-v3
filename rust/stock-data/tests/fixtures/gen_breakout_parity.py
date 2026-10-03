"""Regenerate ``breakout_parity.json`` — the legacy verdicts that
``stock_data::structure::breakout`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/bin/python rust/stock-data/tests/fixtures/gen_breakout_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* ``detect_52w_breakout`` — stockbot/strategies/signals/specialists/momentum.py:78-116
* ``detect_rectangle_breakout`` — stockbot/strategies/signals/specialists/rectangle_breakout.py:157-283
* ``is_stale_breakout`` — stockbot/scenario/scenario_template.py:292-311

Inputs are whole-won KR prices (scale 0): Python receives them as floats, which is
exactly what the legacy code computes on. The file holds

* ``series`` — named bar arrays ``[open, high, low, close, volume]``, oldest first;
* ``momentum`` / ``rectangle`` — boundary cases: a series slice ``[start, end)``,
  bar ``patches`` ``[index, open, high, low, close, volume]`` applied before
  slicing, optional parameter overrides, and the legacy result (``null`` = the
  legacy ``None``, i.e. not evaluated);
* ``sweeps`` — two seeded, regime-switching "realistic" series judged at every
  window end (compact rows, columns in ``sweep_columns``), so the detectors meet
  swings and rails nobody placed by hand;
* ``stale`` — curated ``is_stale_breakout`` cases;
* ``boundary_scan`` — every exact decimal boundary in a price range for the three
  price thresholds, with the legacy float verdict where it disagrees with the
  exact one. The rectangle confirm is expected to disagree: ``1.0 + 0.005`` is
  ``1.00499999999999989...`` in binary, so a close equal to ``box_top x 1.005``
  passes the legacy ``close <= confirm_level`` test as a breakout.

Floats are written as their ``repr`` strings (see ``dump``). Deterministic:
re-running on an unchanged ``stockbot/`` rewrites the same bytes.

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called — the
``momentum``/``rectangle_breakout`` specialists and ``scenario.scenario_template`` — are not
imported from HEAD any more: they were deleted or may change without the golden following them, and
the committed ``breakout_parity.json`` is the golden the Rust side is checked against. To
regenerate, check revision ``ecfbff83`` (the one that wrote the committed bytes; re-run there on
2026-10-04 it rewrites them byte for byte) out into a scratch worktree (``git worktree add <dir>
ecfbff83``) and run this file from that revision. This file keeps the description of what each value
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
