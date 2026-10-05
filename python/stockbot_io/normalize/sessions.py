"""Provider compatibility imports for the shared exchange-session source.

Collection, research and calendar export consume the same actual dated bounds.
"""
from stockbot.shared.calendar_sessions import (
    KR_AD_HOC_CLOSURES,
    KR_PHASES,
    KR_SPECIAL_SESSIONS,
    SessionError,
    exchange_bounds_ns,
    exchange_calendar,
    exchange_sessions,
    is_trading_session,
    load_kr_special_sessions,
    session_bounds_ns,
    session_close_on_or_before_ns,
)

__all__ = [
    "KR_AD_HOC_CLOSURES", "KR_PHASES", "KR_SPECIAL_SESSIONS", "SessionError", "exchange_bounds_ns",
    "exchange_calendar", "exchange_sessions", "is_trading_session", "load_kr_special_sessions",
    "session_bounds_ns", "session_close_on_or_before_ns",
]
