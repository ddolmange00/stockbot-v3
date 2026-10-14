"""Regenerate ``python_expected.json`` — the answers of the Python dashboard
rules for the synthetic files in ``sources/``, which the Rust legacy importer
(``stock_host::legacy_import``) must reproduce.

Run from the repository root with the project interpreter:

    .venv\\Scripts\\python.exe rust\\stock-host\\tests\\fixtures\\legacy\\gen_python_expected.py

Reads only ``sources/`` (synthetic, no repository data); writes only
``python_expected.json`` next to this script. Every value comes from calling
the real Python function — nothing is re-implemented here:

* ``UniverseReader.search``                         (dashboard/universe_reader.py)
* ``_data_freshness`` / ``_offline_snapshot``       (dashboard/surface_reader.py)
* ``derive_alerts``                                 (dashboard/app.py)
* ``load_owner_requests`` + ``project_owner_requests`` (surface/owner_requests.py)
* ``load_term_structure`` + ``project_for_facts``   (markets/us/sources/vix_term_structure.py)
* ``kill_active_from_state``                        (shared/contracts/operator_control.py)
* ``OpsReader._runner_watchdog``                    (dashboard/ops_reader.py)

and, for the plan/UI.md §15 read models (``stage1``; the sources come from
``gen_stage1_sources.py``):

* ``scan_freshness`` / ``_age_minutes``             (surface/surface_export.py)
* ``AutoDeskReader._kr_pipeline_block`` / ``_positions_block`` / ``_trade_event``
  and ``auto_desk_reader._iter_jsonl``              (dashboard/auto_desk_reader.py)
* ``UsEntryDenyReader._book``                       (dashboard/us_entry_deny_reader.py)
* ``UsShadowPerfReader._open_rows``                 (dashboard/us_shadow_perf_reader.py)
* ``UsObserveReader.state``                         (dashboard/us_observe_reader.py)
* ``MarketBriefStore.catalog``                      (analysis/market_brief_store.py)
* ``is_expired`` / ``market_trading_date``          (shared/utils/time_utils.py)
* ``build_market_context`` ``data_sources.investor_flow`` (markets/kr/market_context/market_context_builder.py)

FROZEN (STR-25, 2026-10-03): the Python dashboard readers and export rules this generator called
were deleted with the retired legacy dashboard (9101) and its surface export. The committed
``python_expected.json`` is the golden the Rust side is checked against and no longer changes. To
regenerate, check the last runnable revision out into a scratch worktree
(``git worktree add <dir> d1ce7707``) and run the original there. This file keeps the description
of what each expected value came from; it imports nothing.

Hand edits since the freeze (each a contract change, not Python output):

* 2026-10-14 (lead 6e, 84): ``FALLBACK_IN_USE:kr_earnings`` retired with
  ``kr_earnings_calendar.v2`` (pattern and statutory dates are its defined method, each row carries
  its basis) — removed from ``surface.A`` / ``surface.B`` ``alerts`` and ``freshness.fallbacks``.
  Nothing else moved.
"""
from __future__ import annotations

import sys


def main() -> int:
    print("FROZEN — the Python sources this generator called were deleted (STR-25); "
          "see the module docstring.", file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
