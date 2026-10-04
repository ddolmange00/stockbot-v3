"""One process-wide lock around building an ``exchange_calendars`` calendar.

The XKRX calendar is not safe to build from two threads at once: its lunar-holiday rules write a
class-level cache (``exchange_calendars.pandas_extensions.korean_holiday.KoreanHoliday._computed_holidays``,
a pandas Series) while computing, and two first constructions racing on it raise
``ValueError: Length of values (…) does not match length of index (…)`` / ``KeyError`` (measured
2026-10-04 on exchange_calendars 4.13.2 · pandas 2.3.3: 3 of 3 fresh processes, 4–6 threads; XNYS
does not race). The analysis producers load their sections on a thread pool, so the first KR analysis
of every process asked for the calendar from several sections at the same moment: every bar of that
analysis became ``CALENDAR_UNKNOWN`` and its completed-daily basis ``NOT_READY``, while later analyses
of the same process — calendar already built — were fine.

Every builder in the analysis path goes through :func:`get_calendar`, so the package builds each
calendar once, serially; the package's own cache answers afterwards.
"""
from __future__ import annotations

import threading
from typing import Any

_BUILD_LOCK = threading.Lock()


def get_calendar(name: str) -> Any:
    """``exchange_calendars.get_calendar(name)`` under the process-wide build lock."""
    with _BUILD_LOCK:
        import exchange_calendars as xc

        return xc.get_calendar(name)


__all__ = ["get_calendar"]
