"""Regenerate ``external_context_parity.json`` — the decision-feature bundle, its eligibility and
the shrink-only entry/exit decisions that ``stock_strategy::external_context`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-strategy/tests/fixtures/gen_external_context_parity.py

Every value comes from calling the real Python functions; nothing is re-implemented here:

* ``validate_external_context_policy`` — stockbot/analysis/external_context_policy.py
* ``build_decision_feature_bundle`` · ``evaluate_eligibility`` · ``DecisionFeatureBundle.to_dict``
  — stockbot/analysis/decision_feature_bundle.py
* ``decide_external_context_entry`` · ``evaluate_exit_with_external_context`` —
  stockbot/entry/entry_decider.py

The policies are the repository's ``config/external_context_policy.json`` and small test
policies; the evidence rows exercise every acceptance rule (arrival-time PIT cutoff, symbol
mapping, unusable status families, score/confidence ranges, the evidence-id key order) and float
cases where CPython's Neumaier ``sum`` and ``math.sumprod`` differ from naive addition.
Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.

FROZEN (STR-25 (C), 2026-10-03): the Python originals this generator called (``decision_feature_bundle``, ``external_context_policy`` and the external-context functions of ``entry_decider``) were
deleted once their Rust ports landed; the committed ``external_context_parity.json`` is the golden the Rust side is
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
