"""Regenerate the plan/UI.md §15 (stage 1) part of ``sources/`` — the synthetic
inputs of the briefing read models.

Run from the repository root with the project interpreter:

    .venv/bin/python rust/stock-host/tests/fixtures/legacy/gen_stage1_sources.py

Writes only under ``sources/`` next to this script (and a temporary directory
it removes); reads no repository data. Deterministic: the clock is fixed and
nothing is fetched.

* ``surface_snapshot.json`` — the stage-0 sections are kept as they are; the
  stage-1 sections are (re)built and the whole document is finalized by the
  producer's own ``_finalize_surface_snapshot`` (section ``health``,
  ``source``, ``as_of``, ``error_code``, ``section_health``), then
  ``producer_revision``/``snapshot_id`` are pinned. Sections built by calling
  the producer on synthetic inputs: ``us_market`` (``_read_us_market`` +
  ``_merge_us_market_sections``), ``sector_rs``, ``market_flows``,
  ``market_flow_analysis``, ``intake_funnel``, ``briefing_session``,
  ``open_gap_forecast``, ``interpretation``, ``kr_earnings``,
  ``kr_market_news``, ``watchlist_disclosures``, ``stock_ownership_radar``,
  ``market_briefs``. Sections whose producer needs a network, SQLite or the
  full scan pipeline are written by hand in the producer's shape:
  ``candidates``, ``auto``, ``positions``, ``sector_flow``,
  ``tokenized_markets``, ``external_position_consensus``,
  ``external_context_features``, ``kr_macro_calendar``,
  ``macro_release_analysis``, ``public_figure_posts`` (and one disclosure's
  ``llm_digest``, which the producer attaches from a digest cache). In those,
  the market-flow source contract comes from ``build_market_context``, a post's
  digest from ``public_figure_digest._validate`` and its reaction reading from
  ``interpret_post_reactions`` — the producer's own shapes.
* ``us_shadow_book.json``, ``us_candidates/`` (validated by
  ``parse_candidate_file``), ``kr_trade_events/``, ``us_trade_events/`` and
  ``market_briefs/`` (valid briefs built with the ``MarketBrief`` contract,
  plus two defective files: a head defect and a body-only defect).

FROZEN (STR-25, 2026-10-03): the Python export producer (``stockbot.surface.surface_export``) and
readers this generator called were deleted with the retired legacy dashboard (9101) and its surface
export. The committed ``sources/`` are the golden the Rust side is checked against and no longer
change. To regenerate, check the last runnable revision out into a scratch worktree
(``git worktree add <dir> d1ce7707``) and run the original there. This file keeps the description
of what each expected value came from; it imports nothing.
"""
from __future__ import annotations

import sys


def main() -> int:
    print("FROZEN — the Python sources this generator called were deleted (STR-25); "
          "see the module docstring.", file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
