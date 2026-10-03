"""Regenerate ``wait_better_parity.json`` — the EB-3 WaitBetter verdicts, scalers and family
policies that ``stock_strategy::wait_better`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-strategy/tests/fixtures/gen_wait_better_parity.py

Every value comes from calling the real Python functions of stockbot/entry/wait_better.py
(``evaluate_wait_better``, ``policy_for_family``, ``score_rvol_decay``, ``score_level_gap``,
``score_atr_ext``, ``score_time_min`` and the ``WaitBetterPolicy`` validation); nothing is
re-implemented here. Floats are recorded as ``repr`` text so the Rust side compares bit for bit.
Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.

FROZEN (STR-25 (C), 2026-10-03): the Python originals this generator called (``stockbot/entry/wait_better.py``) were
deleted once their Rust ports landed; the committed ``wait_better_parity.json`` is the golden the Rust side is
checked against and no longer changes. To regenerate, check the revision that ran it out into a
scratch worktree (``git worktree add <dir> 66fb5049``; the note once named ebb0c16a, a pre-rebase copy of that commit no branch keeps — 66fb5049 re-run 2026-10-04 rewrites the committed bytes) and run it there. This file keeps the
description of what each value came from; it imports nothing.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 (C)); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
