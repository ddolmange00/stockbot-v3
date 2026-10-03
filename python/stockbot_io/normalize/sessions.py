"""Provider compatibility imports for the shared exchange-session source.

Collection, research and calendar export consume the same actual dated bounds.
"""
from stockbot.shared.calendar_sessions import (
    SessionError,
    exchange_calendar,
    exchange_sessions,
    is_trading_session,
    session_bounds_ns,
    session_close_on_or_before_ns,
)

__all__ = [
    "SessionError", "exchange_calendar", "exchange_sessions", "is_trading_session",
    "session_bounds_ns", "session_close_on_or_before_ns",
]
