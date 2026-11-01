"""Which macro ledger events are release events — shared by the BLS schedule parser and the ledger reader.

Two leaks put rows into ``macro_releases.sqlite3`` that are not the release their ``kind`` names
(measured 2026-11-01, read-only):

* the BLS ICS classifier matched the *substring* ``"employment situation"``, so the annual
  "Employment Situation of Veterans" (10:00 ET) became NFP — ``US:BLS:NFP:2025-03-20`` and
  ``US:BLS:NFP:2026-04-28``, each carrying the then-current NFP change as its ``actual``;
* the retired FairEconomy weekly export (stopped 2026-10-18, ``official_macro_releases`` module
  doc) minted a standalone ``US:FAIRECONOMY_WEEKLY_EXPORT:*`` event whenever its title matched no
  official schedule row — e.g. the ADP release (08:15 ET) as ``…:NFP:2026-09-02``.

The snapshots stay as they are (append-only evidence); :func:`release_scope_exclusion` decides at
read time, with a reason code, which folded rows are not release events.  The consensus a
FairEconomy row joined to an official event lives in that official event's own snapshot
(``consensus_source``), so excluding the standalone rows does not touch the join.

One definition, two languages: the Rust readers that fold the same ledger themselves (the desk
brief's calendar ``desk_collect::us_market_brief`` and ``legacy_import::desk_projection::
macro_release``) follow ``rust/stock-host/src/legacy_import/desk_projection/macro_release/scope.rs``
— the same codes, exact-title table, release clock and retired sources.  Both sides test their
constants and their classifier against one case table,
``rust/stock-host/tests/fixtures/macro_release_scope/cases.json``.
"""
from __future__ import annotations

import re
from collections.abc import Mapping
from datetime import datetime
from typing import Any
from zoneinfo import ZoneInfo

RELEASE_SCOPE_VERSION = "macro-release-scope.v1"

#: BLS ICS ``SUMMARY`` → our kind.  **Exact title only** (the BEA/Census rule): every other BLS
#: release whose title contains one of these words is a different release.  Measured in the BLS ICS
#: (https://www.bls.gov/schedule/news_release/bls.ics, fetched 2026-11-01, 313 VEVENTs
#: 2025-01-03..2026-12-30, sha256 92a35011…e501): "Employment Situation" ×23, "Consumer Price Index"
#: ×23, "Producer Price Index" ×23, all 08:30 ET; the neighbours that the old substring rule could
#: catch or nearly catch — "Employment Situation of Veterans" ×2, "Employment Cost Index",
#: "Employment Characteristics of Families", "County Employment and Wages", "U.S. Import and Export
#: Price Indexes" — are other releases.  The feed carries no GDP/PCE/FOMC/core-CPI title (those
#: schedules come from BEA and the Fed).
BLS_RELEASE_TITLE_KINDS: dict[str, str] = {
    "employment situation": "NFP",
    "consumer price index": "CPI",
    "producer price index": "PPI",
}
# The only variation accepted around an exact title: a reference-period suffix
# ("Employment Situation for December 2024").  It names the data month, never another release.
_REFERENCE_PERIOD_SUFFIX = re.compile(
    r" for (?:january|february|march|april|may|june|july|august|september|october|november|december)"
    r" \d{4}$"
)
#: The release clock of the tracked BLS kinds — 69 of 69 in the feed above.  Used only for ledger
#: rows written before the parser kept the title (``source_title``): those cannot be re-classified
#: by title, and every misclassified one measured is a 10:00 ET release.  A measured fallback for
#: old rows, not a rule for new ones (a titled row is judged by its title alone).
BLS_RELEASE_CLOCK_ET = (8, 30)
#: Schedule sources that no longer own which releases exist.  US rows only: the official schedules
#: (BLS · BEA · Census · Fed) cover the US, and FairEconomy's foreign rows have no official
#: counterpart here (they stay readable as the past foreign schedule).
RETIRED_US_SCHEDULE_SOURCES = frozenset({"FAIRECONOMY_WEEKLY_EXPORT"})
_US_COUNTRIES = frozenset({"US", "USD"})
_ET = ZoneInfo("America/New_York")

#: A US row whose schedule came from a retired source (``RETIRED_US_SCHEDULE_SOURCES``).
EXCLUDED_RETIRED_SCHEDULE = "RETIRED_SUPPLEMENTAL_SCHEDULE"
#: A BLS row whose stored title does not classify as its kind under the exact-title rule.
EXCLUDED_BLS_TITLE = "BLS_TITLE_NOT_THIS_RELEASE"
#: A BLS row with no stored title, of a tracked kind, scheduled off its release clock.
EXCLUDED_BLS_CLOCK = "BLS_UNTITLED_OFF_RELEASE_CLOCK"


def normalized_title(title: object) -> str:
    return re.sub(r"\s+", " ", str(title or "").strip().lower())


def bls_release_kind(title: object) -> str | None:
    """The kind of a BLS ICS title, or ``None`` when it is not one of the tracked releases."""
    normalized = normalized_title(title)
    return BLS_RELEASE_TITLE_KINDS.get(_REFERENCE_PERIOD_SUFFIX.sub("", normalized))


def _origin(row: Mapping[str, Any]) -> tuple[str, str, str]:
    """``(country, schedule source, kind)`` of a row.

    Every collector mints ``<COUNTRY>:<SOURCE>:<KIND>:<DATE>`` once, at the source that scheduled
    the event, so the id is the identity read first: ``schedule_source`` is a folded field (the
    latest non-null capture wins) and calendar rows projected from the ledger do not repeat it.
    """
    parts = str(row.get("event_id") or "").split(":")
    if len(parts) >= 4 and all(parts[:3]):
        country, source, kind = parts[0], parts[1], parts[2]
    else:
        country = str(row.get("country") or "US")
        source = str(row.get("schedule_source") or "")
        kind = ""
    kind = str(row.get("kind") or row.get("name") or kind)
    return country.strip().upper(), source.strip().upper(), kind.strip().upper()


def release_scope_exclusion(row: Mapping[str, Any]) -> str | None:
    """Why this folded ledger row (or a calendar row projected from it) is not a release event.

    ``None`` = a release event (or nothing here can tell otherwise).
    """
    country, source, kind = _origin(row)
    if country in _US_COUNTRIES and source in RETIRED_US_SCHEDULE_SOURCES:
        return EXCLUDED_RETIRED_SCHEDULE
    if source != "BLS":
        return None
    title = row.get("source_title")
    if title is not None:
        return None if bls_release_kind(title) == kind else EXCLUDED_BLS_TITLE
    if kind not in BLS_RELEASE_TITLE_KINDS.values():
        return None
    try:
        scheduled = datetime.fromisoformat(str(row.get("scheduled_at_utc") or "").replace("Z", "+00:00"))
    except ValueError:
        return None
    if scheduled.tzinfo is None:
        return None
    local = scheduled.astimezone(_ET)
    return None if (local.hour, local.minute) == BLS_RELEASE_CLOCK_ET else EXCLUDED_BLS_CLOCK


def empty_exclusions() -> dict[str, Any]:
    return {"policy_version": RELEASE_SCOPE_VERSION, "counts": {}, "event_ids": {}}


def add_exclusion(exclusions: dict[str, Any], reason: str, event_id: str) -> None:
    """Count ``event_id`` under ``reason`` once (``counts[reason] == len(event_ids[reason])``)."""
    ids = exclusions["event_ids"].setdefault(reason, [])
    if event_id in ids:
        return
    ids.append(event_id)
    ids.sort()
    exclusions["counts"][reason] = len(ids)


__all__ = [
    "BLS_RELEASE_CLOCK_ET",
    "BLS_RELEASE_TITLE_KINDS",
    "EXCLUDED_BLS_CLOCK",
    "EXCLUDED_BLS_TITLE",
    "EXCLUDED_RETIRED_SCHEDULE",
    "RELEASE_SCOPE_VERSION",
    "RETIRED_US_SCHEDULE_SOURCES",
    "add_exclusion",
    "bls_release_kind",
    "empty_exclusions",
    "normalized_title",
    "release_scope_exclusion",
]
