"""Regenerate ``bars_ingest_parity.json`` — the bars-ingest verdicts that ``stock_data::bars_ingest``
must reproduce: the snapshot merge (``merge_with_committed``), the lineage markers (``coverage:`` ·
``bar-status:`` · ``LISTED:`` scopes and their parse), the row builder (``bars_row``: price scale and
integer ticks from exact decimals), the commit snapshot plan (``ingest_bars.snapshot_for_commit``)
and the KIS 1-minute bar assembly (``providers/kis_minute.py``: the KR cumulative-turnover chain and
the per-bar checks).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_bars_ingest_parity.py

Every value comes from calling the real Python functions of ``python/stockbot_io/normalize/bars.py``,
``python/stockbot_io/jobs/ingest_bars.py`` and ``python/stockbot_io/providers/kis_minute.py`` (the
minute pager runs against a canned quote client, so its whole collection-and-assembly path is the one
the backfill runs); nothing is re-implemented here. Error cases record the exception class and its
message text, because the messages are what job manifests carry. Decimals and floats are recorded as
text. The snapshot cases commit their "already committed" generation into a temporary lake through
``stockcore.lake_commit_bars`` and record the rows and lineage that lake read back, so the Rust side
plans from the same committed state. Deterministic: re-running on an unchanged tree rewrites the same
bytes.

FROZEN (STR-25 S6, 2026-10-04): the Python code this generator called (``normalize/bars.py``, ``ingest_bars.snapshot_for_commit`` and the bar assembly of ``providers/kis_minute.py``)
now delegates to its Rust port, so re-running it would record Rust against itself; the committed
``bars_ingest_parity.json`` is the golden the Rust side is checked against and no longer changes. To regenerate,
check the revision that ran it out into a scratch worktree (``git worktree add <dir> e08421b3``; the note once named 2944ffd9, a pre-rebase copy of that commit no branch keeps — e08421b3 re-run 2026-10-04 rewrites the committed bytes) and
run it there. This file keeps the description of what each value came from; it imports nothing.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 S6); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
