"""Single runtime mode contract for the trading system.

Credentials, account ids, and fixed numeric limits may come from env. The authority
that decides whether the system can send broker orders must not.
"""
from __future__ import annotations

from enum import StrEnum


class TradingSystemMode(StrEnum):
    """Runtime behavior selected by the executable entrypoint, not by env toggles."""

    SHADOW_RECORD = "shadow_record"
    PAPER_EXECUTION = "paper_execution"

    @classmethod
    def parse(cls, raw: str | None) -> TradingSystemMode:
        value = (raw or cls.SHADOW_RECORD.value).strip().lower()
        try:
            return cls(value)
        except ValueError as exc:
            allowed = ", ".join(m.value for m in cls)
            raise ValueError(f"unknown trading system mode {raw!r}; expected one of: {allowed}") from exc
