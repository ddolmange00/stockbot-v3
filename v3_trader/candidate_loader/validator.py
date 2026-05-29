"""Validate a raw candidate JSON dict before use by v3_trader.

Three rejection reasons:
1. Schema violation — parse_candidate_file raises CandidateSchemaError
2. Stale trading date — file is from a different trading date
3. Expired — expires_at is in the past
4. Data quality — status is CORRUPT or STALE
"""
from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime
from typing import Any

from common.contracts.candidate_schema import (
    CandidateFile,
    CandidateSchemaError,
    parse_candidate_file,
)
from common.utils.time_utils import is_expired, trading_date_str


@dataclass(frozen=True)
class ValidationResult:
    ok: bool
    candidate_file: CandidateFile | None
    reason: str = ""


def validate(
    raw: dict[str, Any],
    today: str | None = None,
    now: datetime | None = None,
) -> ValidationResult:
    """Parse and validate a candidate dict.

    Args:
        raw: Deserialized JSON dict.
        today: YYYY-MM-DD override (defaults to UTC today).
        now: Reference time for the expiry check (defaults to real utc_now()).
            Injected so expiry evaluation is deterministic in tests.

    Returns:
        ValidationResult with ok=True and populated candidate_file on success.
    """
    if today is None:
        today = trading_date_str()

    try:
        cf = parse_candidate_file(raw)
    except CandidateSchemaError as exc:
        return ValidationResult(ok=False, candidate_file=None, reason=f"schema_error: {exc}")

    if cf.trading_date != today:
        return ValidationResult(
            ok=False,
            candidate_file=None,
            reason=f"stale_date: file trading_date={cf.trading_date}, today={today}",
        )

    if is_expired(cf.expires_at, now=now):
        return ValidationResult(
            ok=False,
            candidate_file=None,
            reason=f"expired: expires_at={cf.expires_at}",
        )

    if cf.data_quality.status in ("STALE", "CORRUPT"):
        return ValidationResult(
            ok=False,
            candidate_file=None,
            reason=f"data_quality: status={cf.data_quality.status}",
        )

    return ValidationResult(ok=True, candidate_file=cf)
