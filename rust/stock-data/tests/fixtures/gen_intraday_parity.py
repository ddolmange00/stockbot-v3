"""Regenerate ``intraday_parity.json`` — the legacy RVOL answers that
``stock_data::intraday`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/bin/python rust/stock-data/tests/fixtures/gen_intraday_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* ``session_elapsed_frac`` / ``compute_rvol_pace``
  — stockbot/strategies/signals/specialists/intraday_signals.py:399-458
* ``KisIndicatorFeed._session_elapsed_frac`` / ``get_rvol`` (the X-1 ``tick_rvol``
  source; its daily baseline is pre-seeded, so no KIS call is made)
  — stockbot/markets/kr/feed/kis_indicator_feed.py:432-482
* ``RvolBandClassifier.classify`` on an empty percentile pool (cold start)
  — stockbot/entry/activation/rvol_band.py:141-153,197-238

The two legacy RVOL paths must agree with each other; the generator asserts it.
``expected`` is the legacy float rounded the way CPython ``round(x, 4)`` rounds
(the exact binary value, half to even), as an integer at scale 4.

Instants are KST wall clock. 2026-09-22 (Tue) is a KR trading day, 2026-09-19 a
Saturday, 2026-09-24 Chuseok (closed; the stub calendar below says so, as the
XKRX table does).

FROZEN (STR-25 sweep, 2026-10-04): the Python originals this generator called —
``stockbot.markets.kr.feed.kis_indicator_feed`` (deleted in the STR-25 sweep),
``entry.activation.rvol_band`` and ``specialists.intraday_signals`` — are not imported from HEAD any
more: they were deleted or may change without the golden following them, and the committed
``intraday_parity.json`` is the golden the Rust side is checked against. To regenerate, check
revision ``879a5c23`` (the one that wrote the committed bytes; re-run there on 2026-10-04 it
rewrites them byte for byte) out into a scratch worktree (``git worktree add <dir> 879a5c23``) and
run this file from that revision. This file keeps the description of what each value came from; it
imports nothing and no test runs it.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 sweep); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
