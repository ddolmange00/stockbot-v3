"""Regenerate ``rows_merge_parity.json`` — the pre-commit merges of the non-bar collectors, which
``stock_data::rows_merge`` must reproduce:

* ``python/stockbot_io/normalize/events.py`` ``merge_events`` (first receipt · next revision on a new
  payload · ``regresses`` hold — the DART ``dart_major_reports.regresses`` policy and none);
* ``python/stockbot_io/jobs/ingest_market_context.py`` ``merge_rows`` (features first receipt · conflict
  lines with ``_value_text``), shared by ``_open_commit`` and ``ingest_symbol_features``;
* ``python/stockbot_io/jobs/ingest_events.py`` ``merge_rows`` (immutable SEC events);
* ``python/stockbot_io/jobs/ingest_fundamentals.py`` ``merge_rows`` (immutable DART source revisions,
  corrections append with ``dart_fundamentals.fact_id``).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_rows_merge_parity.py

Every value comes from calling those Python functions on the rows below; error cases record the
exception class and message. Rows are recorded whole (the merges hand back the caller's own rows,
copied or with replaced columns, so the full row is the observable). Deterministic: re-running on an
unchanged tree rewrites the same bytes.

FROZEN (CLEAN-4, 2026-10-04): the Python code this generator called (``normalize/events.py`` ``merge_events``, ``ingest_market_context.merge_rows``, ``ingest_events.merge_rows`` and ``ingest_fundamentals.merge_rows``)
now delegates to its Rust port, so re-running it would record Rust against itself; the committed
``rows_merge_parity.json`` is the golden the Rust side is checked against and no longer changes. To regenerate,
check the revision that ran it out into a scratch worktree (``git worktree add <dir> 4abb5334``; the note once named aa350644, a pre-rebase copy of that commit no branch keeps — 4abb5334 re-run 2026-10-04 rewrites the committed bytes) and
run it there. This file keeps the description of what each value came from; it imports nothing.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (CLEAN-4); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
