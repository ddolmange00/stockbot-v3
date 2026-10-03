"""Golden for `stock_analysis::tag_edge` — the legacy tag-edge measurement's own outputs on synthetic inputs.

    <repo-venv python> rust/stock-analysis/tests/fixtures/gen_tag_edge_parity.py

Writes ``tag_edge_parity.json`` beside this file. Every value came from calling the Python original;
nothing was re-implemented:

* ``binomial`` — ``stockbot.learning.multiple_testing.binomial_sf_ge(k, n, p)`` over a grid (bounds,
  degenerate p, n up to 400).
* ``fdr`` — ``bh_qvalues`` / ``bhy_qvalues`` on p-value vectors (ties, ones, zeros, unsorted).
* ``stratified`` — ``stockbot.learning.stratified_test.stratified_2x2_test`` on stratum lists (empty,
  drop reasons, sub-floor, large strata) with its ``to_dict()``.
* ``round_trip`` — ``VerdictParams(round_trip_cost_pct=DEFAULT_ROUND_TRIP_PCT).round_trip_for(t)``
  (``stockbot.learning.measurement.reject_tracker.models``) for turnovers across the spread tiers and the
  unknown fallback, plus ``resolve_turnover_krw``.
* ``verdict`` — one synthetic KR cohort: 15 sessions (a holiday gap inside), 100 filler instruments per
  session (the reference probe's floor), candidate records with tags →
  ``reject_tracker.tag_verdict.run_tag_verdicts`` (hit / miss / unknown per record, with the reference the
  legacy resolved), ``tag_verdict.build_tag_report`` and ``reject_tracker.tag_edge_report.measure_tag_edges``
  over an explicit tag list (the Rust registry's names; the family column is the Python registry's and is
  not compared).

`tests/tag_edge_parity.rs` replays all of it against the Rust kernels, bit for bit.

FROZEN (STR-25 tag-edge port, 2026-10-04): ``reject_tracker`` (tag_verdict, tag_edge_report, models) was
deleted in the same change that ported it; the committed ``tag_edge_parity.json`` is the golden the Rust
side is checked against. To regenerate, check revision ``fd8043cf`` (the one that wrote the committed bytes)
out into a scratch worktree (``git worktree add <dir> fd8043cf``) and run this file from that revision. This
file keeps the description of what each value came from; it imports nothing and no test runs it.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 tag-edge port); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
