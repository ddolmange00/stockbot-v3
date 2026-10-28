"""Retention of the data jobs' dated logs (``<state>/logs/<job>/[<prefix>-]<YYYY-MM-DD>.log``).

Each job already writes one file per day (that is the rotation); without a bound the directories
only grow. A run removes its own job directory's dated files older than :data:`KEEP_DAYS` — by the
date in the name, never by mtime, and only names of that shape (anything else in the directory is
left alone). Failures are ignored: a log that cannot be removed is no reason to fail the job.
"""

from __future__ import annotations

import re
from datetime import date, timedelta
from pathlib import Path

#: Days of dated logs a job directory keeps.
KEEP_DAYS = 90

_DATED = re.compile(r"^(?:.+-)?(\d{4}-\d{2}-\d{2})\.log$")


def prune_dated_logs(
    directory: Path, today: date, keep_days: int = KEEP_DAYS, *, suffix: str = ".log"
) -> list[str]:
    """Remove ``directory``'s dated files (``[<prefix>-]<YYYY-MM-DD><suffix>``, the logs by default — the grade fill's
    ``.jsonl`` records too) older than ``keep_days`` before ``today``; return their names."""
    cutoff = today - timedelta(days=keep_days)
    removed: list[str] = []
    dated = (
        _DATED
        if suffix == ".log"
        else re.compile(rf"^(?:.+-)?(\d{{4}}-\d{{2}}-\d{{2}}){re.escape(suffix)}$")
    )
    try:
        entries = list(Path(directory).iterdir())
    except OSError:
        return removed
    for path in entries:
        match = dated.match(path.name)
        if not match or not path.is_file():
            continue
        try:
            day = date.fromisoformat(match.group(1))
        except ValueError:
            continue
        if day < cutoff:
            try:
                path.unlink()
            except OSError:
                continue
            removed.append(path.name)
    return sorted(removed)
