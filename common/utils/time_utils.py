"""Time utilities — timezone-aware helpers."""
from __future__ import annotations

from datetime import UTC, datetime, timedelta


def utc_now() -> datetime:
    return datetime.now(UTC)


def utc_now_iso() -> str:
    return utc_now().isoformat()


def trading_date_str(dt: datetime | None = None) -> str:
    """Return YYYY-MM-DD for the given datetime (or now) in UTC."""
    if dt is None:
        dt = utc_now()
    return dt.strftime("%Y-%m-%d")


def is_expired(expires_at_iso: str, now: datetime | None = None) -> bool:
    """Return True if the ISO-8601 timestamp is in the past.

    Args:
        expires_at_iso: ISO-8601 expiry timestamp.
        now: Reference "current time" (defaults to real utc_now()). Injectable
            so callers/tests can evaluate expiry against a fixed clock instead
            of the wall clock — expiry must be deterministic, not run-time-dependent.
    """
    try:
        exp = datetime.fromisoformat(expires_at_iso.replace("Z", "+00:00"))
    except ValueError:
        return True
    return (now or utc_now()) > exp


def candidate_expires_at(trading_date: str, hours_from_open: float = 7.0) -> str:
    """Return an ISO-8601 expiry string for a candidate file.

    Default: expire 7 hours after UTC midnight of trading_date, which
    roughly covers a full US/KR trading day. Callers should override for
    their specific market.
    """
    base = datetime.strptime(trading_date, "%Y-%m-%d").replace(tzinfo=UTC)
    exp = base + timedelta(hours=hours_from_open)
    return exp.isoformat()
