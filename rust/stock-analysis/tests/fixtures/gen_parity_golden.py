"""Golden for `stock-analysis` rule parity — the Python modules' own outputs on synthetic inputs.

    <repo-venv python> rust/stock-analysis/tests/fixtures/gen_parity_golden.py

Writes ``parity_golden.json`` beside this file:

* ``metric_evaluations`` — 60 synthetic analysis documents over 4 sectors (ties, zeros, negative
  PER/PBR, missing values, short histories, market caps in two currencies, a sector under the
  minimum sample, a document with no sector) → each document's ``summarize`` observations, the
  annual history series ``evaluate`` reads, and ``evaluate(doc, peers)`` itself.
* ``piotroski`` — 300 random current/prior annual period pairs (missing fields, equal values,
  non-consecutive years, scope/currency/unit mismatches) → ``compute_piotroski_snapshot``.

Rust replays both (`tests/parity_golden.rs`); a rule change on either side fails it.

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called —
``stockbot.analysis.metric_evaluations`` and ``build_company_analysis.compute_piotroski_snapshot`` —
are not imported from HEAD any more: they were deleted or may change without the golden following
them, and the committed ``parity_golden.json`` is the golden the Rust side is checked against. To
regenerate, check revision ``dff78f28`` (the one that wrote the committed bytes; re-run there on
2026-10-04 it rewrites them byte for byte) out into a scratch worktree (``git worktree add <dir>
dff78f28``) and run this file from that revision. This file keeps the description of what each value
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
