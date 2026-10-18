"""One desk run's Python observations: the two rows only a Python process can state.

Since ``desk_sections.v2`` this job does not project screen sections. The Rust desk
(``stock-host`` ``legacy_import::desk_projection``) reads the durable sources the market-data axes
write and this store, and builds every section the desk reads itself. The network axes (KIS,
Binance, Hyperliquid) and the five-minute market-data axes are collected by Rust
(``stock-surface desk-collect``, lead 6e 2026-10-14 — the Python collection path is deleted).
Yahoo and Bybit are not read (2026-10-18, their terms forbid automated collection): the
``tokenized_markets`` section, whose only source was Bybit, left the desk.
What only a Python process can observe is published here as ``observation`` rows:

* ``job_facts`` — the trading mode, the redacted order-gate verdict and the roots this job
  resolved (the reader's §14 path check), stamped with the run's ``fetched_at_utc`` (the desk's
  ``system`` section is dated by it, not by the shared heartbeat). No credential or account
  value is published;
* ``kr_calendar`` — the XKRX holiday table (``exchange_calendars`` stays a Python capability) so
  the desk can mark a brief written on a confirmed non-trading day.

The sections whose producer is retired stay as seeded (``seed.py``, ``LEGACY_FROZEN``). The
Python projection of the same sections that this job ran until v1 is kept, unscheduled, as the
parity reference (``reference.py``) the Rust projection is checked against.
"""
from __future__ import annotations

from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.shared.paths import DATA_LEDGER_DIR, resolve_observe_dir, resolve_state_dir
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now
from stockbot.surface.desk_sections.common import (
    SURFACE_SNAPSHOT_SCHEMA,
    _project_order_capability,
    _resolve_trade_mode,
)
from stockbot.surface.desk_sections.store import DeskSectionStore, Observation, PublishReceipt

log = get_logger(__name__)

JOB_FACTS_SCHEMA = "desk_job_facts.v1"
KR_CALENDAR_SCHEMA = "xkrx_holidays.v1"

#: Sections seeded once from the last legacy export (``origin = LEGACY_FROZEN``). ``candidates``
#: and ``intake_funnel`` (the retired KR display scan) left with the Rust ``FROZEN`` list
#: (e99086187, 2026-10-14): the desk no longer imports them, so the seed no longer copies them.
LEGACY_FROZEN_SECTIONS: tuple[str, ...] = (
    "positions",
    "auto",
    "watchlist",
    "sector_rs",
    "market_flow_analysis",
    "watchlist_disclosures",
    "external_context_features",
    "benchmark_race",
    "interpretation",
)

#: Sections the Rust desk projects (``legacy_import::desk_projection``). ``sector_flow`` moved here
#: from :data:`LEGACY_FROZEN_SECTIONS` when its producer came back (``data_jobs/sector_flow.py`` →
#: ``data/observe/sector_flow_snapshot_KR.json``); a seeded row of that name is no longer read.
PROJECTED_SECTIONS: tuple[str, ...] = (
    "system",
    "producer_roots",
    "market_briefs",
    "briefing_session",
    "market_flows",
    "us_market",
    "kr_market_news",
    "watchlist_news",
    "macro_release_analysis",
    "public_figure_posts",
    "open_gap_forecast",
    "kr_index_live",
    "kr_night_live",
    "fx_live",
    "external_position_consensus",
    "kr_earnings",
    "kr_macro_calendar",
    "section_health",
    "sector_flow",
)


def _absolute_or_none(path: str | Path) -> str | None:
    try:
        return str(Path(path).resolve())
    except OSError:
        return None


def build_job_facts(settings: Any, *, fetched_at_utc: str) -> dict[str, Any]:
    """The facts of this job the desk projects into ``system`` and ``producer_roots``.

    ``fetched_at_utc`` is this run's cutoff: the time the facts were stated, which the desk's
    ``system`` section is dated by. The store heartbeat is not this job's clock (the Rust
    collector moves it too), so a stopped job shows as an old ``system`` time, never as a fresh
    one (lead 46 2026-10-14, ec/02). The row therefore changes on every run.
    """
    import sys

    mode = _resolve_trade_mode(settings)
    env = (settings.get("KIS_ENV", "") or "").strip().lower()
    state_dir = resolve_state_dir(settings)
    ledger_root = settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR
    return {
        "schema": JOB_FACTS_SCHEMA,
        "mode": mode,
        "env": env,
        "order_capability": _project_order_capability(settings, mode=mode, env=env),
        "state_dir_resolved": _absolute_or_none(state_dir),
        "observe_dir_resolved": _absolute_or_none(resolve_observe_dir(settings)),
        "ledger_dir_resolved": _absolute_or_none(ledger_root),
        "cwd": _absolute_or_none("."),
        "state_dir_exists": Path(state_dir).exists(),
        "entrypoint": Path(sys.argv[0]).name if sys.argv and sys.argv[0] else None,
        "fetched_at_utc": fetched_at_utc,
    }


def build_kr_calendar(calendar: Any = None) -> dict[str, Any]:
    """The XKRX holiday table: what ``_kr_confirmed_non_trading_session`` answers, as data.

    A date is a *confirmed* non-trading day when it is an ad-hoc closure, or when it lies inside
    the calendar's session bounds and is not a session. Outside the bounds the calendar does not
    know (never a holiday). Weekdays that are closed and weekend days that are open are listed;
    every other day follows the weekday rule.
    """
    from stockbot.markets.kr.calendar.kr_calendar import (
        KR_AD_HOC_CLOSURES,
        XkrxHolidayCalendar,
        XkrxSessionTable,
        _cached_calendar,
    )

    if calendar is None:
        # The day's session table when one is memoised (no 1-2 s pandas build every run).
        calendar = _cached_calendar()
    ad_hoc = sorted(f"{d[:4]}-{d[4:6]}-{d[6:]}" for d in KR_AD_HOC_CLOSURES)
    if isinstance(calendar, XkrxHolidayCalendar):
        cal = calendar._cal
        first: date = cal.first_session.date()
        last: date = cal.last_session.date()
        sessions = {day.date() for day in cal.sessions}
    elif isinstance(calendar, XkrxSessionTable):
        def _day(text: str) -> date:
            return date(int(text[:4]), int(text[4:6]), int(text[6:]))

        first, last = _day(calendar._first), _day(calendar._last)
        sessions = {_day(text) for text in calendar._sessions}
    else:
        return {
            "schema": KR_CALENDAR_SCHEMA,
            "status": "UNAVAILABLE",
            "ad_hoc_closures": ad_hoc,
            "blank_reason": "XKRX 캘린더 미가용 — 휴장 확정 판정 불가(모름은 휴장이 아님)",
        }
    closed_weekdays: list[str] = []
    open_weekend: list[str] = []
    day = first
    while day <= last:
        if day.weekday() < 5:
            if day not in sessions:
                closed_weekdays.append(day.isoformat())
        elif day in sessions:
            open_weekend.append(day.isoformat())
        day += timedelta(days=1)
    return {
        "schema": KR_CALENDAR_SCHEMA,
        "status": "OBSERVED",
        "first_session": first.isoformat(),
        "last_session": last.isoformat(),
        "closed_weekdays": closed_weekdays,
        "open_weekend_days": open_weekend,
        "ad_hoc_closures": ad_hoc,
        "blank_reason": None,
    }


@dataclass(frozen=True)
class DeskCollect:
    observations: dict[str, Observation]
    generated_at_utc: str


def collect_desk_observations(
    settings: Any,
    *,
    now: datetime | None = None,
    calendar: Any = None,
) -> DeskCollect:
    """This run's two observations (no file is written here)."""
    now = now or utc_now()
    cutoff = now.astimezone(UTC).isoformat()
    observed: dict[str, Observation] = {
        "job_facts": Observation(build_job_facts(settings, fetched_at_utc=cutoff), cutoff),
        "kr_calendar": Observation(build_kr_calendar(calendar), cutoff),
    }
    return DeskCollect(observations=observed, generated_at_utc=cutoff)


def run_desk_collect(
    settings: Any,
    *,
    store: DeskSectionStore,
    now: datetime | None = None,
    calendar: Any = None,
) -> PublishReceipt:
    """Collect and publish one run; only rows whose content changed are rewritten."""
    run = collect_desk_observations(settings, now=now, calendar=calendar)
    return store.publish(
        generated_at_utc=run.generated_at_utc,
        surface_schema=SURFACE_SNAPSHOT_SCHEMA,
        observations=run.observations,
    )


__all__ = [
    "LEGACY_FROZEN_SECTIONS",
    "PROJECTED_SECTIONS",
    "build_job_facts",
    "build_kr_calendar",
    "collect_desk_observations",
    "run_desk_collect",
]
