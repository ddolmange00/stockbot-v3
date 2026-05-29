"""Time utilities — timezone-aware helpers."""
from __future__ import annotations

from datetime import UTC, datetime, timedelta
from zoneinfo import ZoneInfo

# A market's "trading date" is its CALENDAR date in the exchange's local timezone, not UTC.
# KR opens 09:00 KST (00:00 UTC) and the scanner writes premarket candidates in the KST early
# morning (= prior UTC day); comparing those against a UTC "today" would reject same-day files.
MARKET_TIMEZONES: dict[str, str] = {
    "KR": "Asia/Seoul",
    "US": "America/New_York",
}


def utc_now() -> datetime:
    return datetime.now(UTC)


def utc_now_iso() -> str:
    return utc_now().isoformat()


def trading_date_str(dt: datetime | None = None) -> str:
    """Return YYYY-MM-DD for the given datetime (or now) in UTC."""
    if dt is None:
        dt = utc_now()
    return dt.strftime("%Y-%m-%d")


def market_trading_date(market: str, dt: datetime | None = None) -> str:
    """Return YYYY-MM-DD for `market` in its exchange-local timezone.

    Raises KeyError for an unknown market (callers validate against MARKETS first). `dt`
    defaults to now; if given it must be timezone-aware (UTC instants are fine -- they are
    converted into the market timezone before the date is taken).
    """
    tz = ZoneInfo(MARKET_TIMEZONES[market])
    base = dt if dt is not None else utc_now()
    return base.astimezone(tz).strftime("%Y-%m-%d")


def is_expired(expires_at_iso: str) -> bool:
    """Return True if the ISO-8601 timestamp is in the past."""
    try:
        exp = datetime.fromisoformat(expires_at_iso.replace("Z", "+00:00"))
    except ValueError:
        return True
    return utc_now() > exp


def candidate_expires_at(trading_date: str, hours_from_open: float = 7.0) -> str:
    """Return an ISO-8601 expiry string for a candidate file.

    Default: expire 7 hours after UTC midnight of trading_date, which
    roughly covers a full US/KR trading day. Callers should override for
    their specific market.
    """
    base = datetime.strptime(trading_date, "%Y-%m-%d").replace(tzinfo=UTC)
    exp = base + timedelta(hours=hours_from_open)
    return exp.isoformat()
