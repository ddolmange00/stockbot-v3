"""Regenerate ``expected.json`` — the Python projection of the desk sections for the inputs in
``sources/``, which the Rust projection (``stock_host::legacy_import::desk_projection``) must
reproduce (``tests/surface_desk_projection.rs``).

Run from the repository root with the project interpreter:

    .venv\\Scripts\\python.exe rust\\stock-host\\tests\\fixtures\\desk_projection\\gen_expected.py

Every expected section comes from calling the real Python projection — nothing is re-implemented
here: ``stockbot.surface.desk_sections.reference.project_desk_sections`` (the legacy export's own
readers composed as the v1 desk job ran them). The XKRX holiday table the Rust side reads as the
``kr_calendar`` observation is ``build.build_kr_calendar`` of the same ``exchange_calendars``
calendar the Python ``_kr_confirmed_non_trading_session`` asks.

Imports no retired module (``stockbot.shared.legacy_retirement``): the reference reads files and
two SQLite stores, no export, runner or portfolio graph. Writes only ``expected.json`` next to this
script; the throw-away state root (the sources copied, the two SQLite stores built from their JSON
rows exactly as the Rust test builds them) lives under the system temp directory and is removed.

Sources (``sources/``, built once from public official data samples and synthetic files):

* ``state/`` — the durable files under ``data/state`` (news/calendar caches, the market-context
  fallback, the kill switch and pause, the brief store, the public-figure digest caches);
* ``macro_release_snapshots.json`` — rows of ``macro_releases.sqlite3`` (``event_id,
  captured_at_utc, source_type, payload_json, raw_sha256``);
* ``public_figure_posts.json`` — rows of ``public_figure_posts.sqlite3``;
* ``store.json`` — the desk section store's frozen sections and observations. ``{state_dir}``-style
  placeholders in ``job_facts`` stay placeholders (the reference copies them verbatim; the Rust
  test substitutes its own root on both sides).

FROZEN (STR-25, 2026-10-03): the Python reference projection this generator called
(``stockbot.surface.desk_sections.reference`` / ``readers``) was deleted once the Rust projection
replaced it. The committed ``expected.json`` is the golden the Rust side is checked against and no
longer changes. To regenerate, check the last runnable revision out into a scratch worktree
(``git worktree add <dir> d1ce7707``) and run the original there. This file keeps the description of
what each expected value came from; it imports nothing.

Hand edits since the freeze (each a contract change, not Python output):

* 2026-10-14 (lead 46 approval, ec/02): ``job_facts`` carries the run's ``fetched_at_utc``
  (``sources/store.json``: ``2026-09-23T02:58:00+00:00``, before the store heartbeat on purpose)
  and the ``system`` section copies it — ``fetched_at_utc`` in all three cases and, where it is
  a time, the envelope's ``as_of`` (``full_a``, ``full_b``); ``empty`` has no store rows, so its
  ``fetched_at_utc`` is ``null`` with ``fetched_at_utc_blank_reason`` (``NOT_READY``: the job has
  not published its facts — the section is never dated by the heartbeat). Nothing else moved.
* 2026-10-14 (lead 6e, 84): ``kr_earnings_calendar.v2`` — the collector's file
  (``sources/state/kr_earnings_calendar.json``) holds every KR instrument by symbol with the causes
  of those without a next filing; the ``kr_earnings`` section keeps ``by_symbol`` and
  ``unavailable`` whole (no ``rows``; the consumers pick their symbols) and the missing file's
  ``blank_reason`` names the desk-collect axis (``empty``). Nothing else moved.
* 2026-10-14 (lead 6e, 84 ③): the retired KR display scan (``candidates``, ``intake_funnel``) left
  the frozen set — ``section_health`` no longer lists them, ``briefing_session`` has no
  ``candidate_scan`` / ``intake_funnel`` source date (nor their stale entries), and
  ``market_flows.freshness`` is judged from the board flows' own ``computed_at_utc``
  (``full_b``: ``fresh``, 3.3 h after it — was the scan's 10-day ``stale``). Nothing else moved.
* 2026-10-18 (tri2, the same change's consequences the edit above left out): ``full_b``'s
  ``market_flows.health`` and ``section_health.market_flows`` follow that ``fresh`` freshness
  (``LIVE``, as in ``full_a``), and ``producer_roots.observe_population`` is ``0`` in ``full_a``
  and ``full_b`` — it counted the frozen scan's ``candidates`` rows, which left the frozen set
  (``desk_sections`` populations: watchlist, candidates). Nothing else moved.
* 2026-10-18 (lead tri2 item 4): ``producer_roots`` no longer carries ``observe_population`` nor
  ``state_layer_anomaly`` (all three cases) — the observe layer's only section was the retired KR
  display scan, so its population was always ``0`` and the anomaly (state ``0`` while observe is
  not) could never fire; ``state_population`` (the frozen watchlist's rows) stays. Nothing else
  moved.
"""
from __future__ import annotations

import sys


def main() -> int:
    print("FROZEN — the Python sources this generator called were deleted (STR-25); "
          "see the module docstring.", file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
