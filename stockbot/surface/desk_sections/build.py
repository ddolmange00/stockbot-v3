"""One desk collection run: fetch the due network axes and publish what was observed.

Since ``desk_sections.v2`` this job does not project screen sections. The Rust desk
(``stock-host`` ``legacy_import::desk_projection``) reads the durable sources the market-data axes
write (``refresh_desk_market_data``) and this store, and builds every section the desk reads
itself. What only a Python process can observe is published here as ``observation`` rows:

* the network axes (:data:`NETWORK_AXES`) — Yahoo/KIS/Bybit/Hyperliquid calls, each fetched only
  when its TTL is due across one-shot runs (during its market's session at the axis TTL, outside
  it every 30 minutes; the night axis is the reverse). The payload is the axis' own collected
  value (``live_axes``) — the provider observation, never re-shaped for the screen;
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

from collections.abc import Callable, Mapping
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.app.runtime.idle_policy import kr_session_open, us_session_open
from stockbot.shared.paths import DATA_LEDGER_DIR, resolve_observe_dir, resolve_state_dir
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import parse_iso_or_none as _parse_iso
from stockbot.shared.utils.time_utils import utc_now
from stockbot.surface.desk_sections import live_axes
from stockbot.surface.desk_sections.common import (
    SURFACE_SNAPSHOT_SCHEMA,
    _project_order_capability,
    _resolve_trade_mode,
)
from stockbot.surface.desk_sections.store import DeskSectionStore, Observation, PublishReceipt

log = get_logger(__name__)

JOB_FACTS_SCHEMA = "desk_job_facts.v1"
KR_CALENDAR_SCHEMA = "xkrx_holidays.v1"

#: Sections seeded once from the last legacy export (``origin = LEGACY_FROZEN``).
LEGACY_FROZEN_SECTIONS: tuple[str, ...] = (
    "positions",
    "auto",
    "watchlist",
    "candidates",
    "sector_rs",
    "market_flow_analysis",
    "intake_funnel",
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
    "tokenized_markets",
    "external_position_consensus",
    "kr_earnings",
    "kr_macro_calendar",
    "section_health",
    "sector_flow",
)


@dataclass(frozen=True)
class AxisRule:
    """When a network axis is due: base TTL and which market's session shortens it."""

    base_ttl_sec: float
    market_open: Callable[[datetime], bool]


def _kr_open(now: datetime) -> bool:
    return kr_session_open(now)


def _us_open(now: datetime) -> bool:
    return us_session_open(now)


#: The live functions' own TTLs and session gates (``live_axes``), kept across one-shot runs
#: through the observation's ``fetched_at_utc``.
NETWORK_AXES: Mapping[str, AxisRule] = {
    "us_futures": AxisRule(live_axes._US_FUTURES_TTL_SEC, lambda now: _kr_open(now) or _us_open(now)),
    "us_realtime": AxisRule(live_axes._US_INDEX_TTL_SEC, _us_open),
    "kr_index_live": AxisRule(live_axes._KR_INDEX_TTL_SEC, _kr_open),
    "kr_night_live": AxisRule(live_axes._KR_NIGHT_TTL_SEC, lambda now: not _kr_open(now)),
    # USD/KRW (memo 2026-10-12 §1.3): every weekday at its own TTL — the night axis' 30-minute hold
    # in the KR session left the rate frozen on the KR briefing. Saturday/Sunday UTC = FX closed.
    "fx_live": AxisRule(live_axes._FX_TTL_SEC, lambda now: now.astimezone(UTC).weekday() < 5),
    "tokenized_markets": AxisRule(live_axes._TOKENIZED_MARKETS_TTL_SEC, lambda _now: True),
    "external_position_consensus": AxisRule(live_axes._STOCK_WHALE_TTL_SEC, lambda _now: True),
}


def axis_due(rule: AxisRule, fetched_at: str | None, now: datetime) -> bool:
    """Whether a network axis should be fetched this run."""
    at = _parse_iso(fetched_at)
    if at is None:
        return True
    ttl = live_axes._live_ttl_sec(rule.base_ttl_sec, market_open=rule.market_open(now))
    return (now - at).total_seconds() >= ttl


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


def not_requested(reason: str) -> dict[str, Any]:
    return {
        "status": "NOT_REQUESTED",
        "rows": [],
        "fetched_at_utc": None,
        "source": None,
        "blank_reason": reason,
    }


#: The legacy export's own reason for an axis this run did not fetch and never observed.
NO_NETWORK = "one-shot durable surface refresh did not request network enrichment"


@dataclass(frozen=True)
class DeskCollect:
    observations: dict[str, Observation]
    generated_at_utc: str


def collect_desk_observations(
    settings: Any,
    *,
    store: DeskSectionStore,
    now: datetime | None = None,
    allow_network: bool = True,
    calendar: Any = None,
) -> DeskCollect:
    """Fetch the due axes and assemble this run's observations (no file is written here)."""
    now = now or utc_now()
    cutoff = now.astimezone(UTC).isoformat()
    state_dir = resolve_state_dir(settings)
    prior = store.read_observations()
    fetched_before = store.axis_fetched_at()
    observed: dict[str, Observation] = {
        "job_facts": Observation(build_job_facts(settings, fetched_at_utc=cutoff), cutoff),
        "kr_calendar": Observation(build_kr_calendar(calendar), cutoff),
    }

    def due(axis: str) -> bool:
        return allow_network and axis_due(NETWORK_AXES[axis], fetched_before.get(axis), now)

    if due("us_futures"):
        futures = live_axes._us_futures_live()
        observed["us_futures"] = Observation(futures, cutoff)
    else:
        futures = prior.get("us_futures")
    if due("us_realtime"):
        observed["us_realtime"] = Observation(live_axes._us_realtime_live(settings), cutoff)
    if due("kr_index_live"):
        observed["kr_index_live"] = Observation(
            live_axes._kr_index_live(settings, prior=prior.get("kr_index_live")), cutoff
        )
    if due("kr_night_live"):
        pcts, observed_at = live_axes._us_futures_change_marks(futures)
        observed["kr_night_live"] = Observation(
            live_axes._kr_night_live(
                settings, us_futures_pcts=pcts, us_futures_observed_at=observed_at
            ),
            cutoff,
        )
    if due("fx_live"):
        observed["fx_live"] = Observation(live_axes._fx_live(), cutoff)
    if due("tokenized_markets"):
        observed["tokenized_markets"] = Observation(live_axes._tokenized_markets_live(), cutoff)
    if due("external_position_consensus"):
        watch = store.read_sections(["watchlist"]).get("watchlist")
        watch = watch if isinstance(watch, dict) else {}
        registration, _registration_error = live_axes._ownership_registration_rows(
            watch.get("rows") or [], state_dir, kr_error=watch.get("error")
        )
        observed["external_position_consensus"] = Observation(
            live_axes._stock_whale_live(registration), cutoff
        )
    return DeskCollect(observations=observed, generated_at_utc=cutoff)


def run_desk_collect(
    settings: Any,
    *,
    store: DeskSectionStore,
    now: datetime | None = None,
    allow_network: bool = True,
    calendar: Any = None,
) -> PublishReceipt:
    """Collect and publish one run; only rows whose content changed are rewritten."""
    run = collect_desk_observations(
        settings, store=store, now=now, allow_network=allow_network, calendar=calendar
    )
    return store.publish(
        generated_at_utc=run.generated_at_utc,
        surface_schema=SURFACE_SNAPSHOT_SCHEMA,
        observations=run.observations,
    )


__all__ = [
    "LEGACY_FROZEN_SECTIONS",
    "NETWORK_AXES",
    "NO_NETWORK",
    "PROJECTED_SECTIONS",
    "axis_due",
    "build_job_facts",
    "build_kr_calendar",
    "collect_desk_observations",
    "not_requested",
    "run_desk_collect",
]
