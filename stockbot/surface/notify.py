"""Channel-neutral operator-alert core (S6-B2 — split out of the telegram surface).

The single source for the trader loops' operator-attention alert channel (P1-1). The sink is
CHANNEL-NEUTRAL: it logs at CRITICAL, writes a durable JSONL record, and fans out to an optional
``notify`` callable (any ``Callable[[str], bool]`` — the Telegram surface, a webhook, a test stub).
No transport is imported here; the delivery channel lives in the surface layer
(``surface.telegram.notifier``) and is injected as the ``notify`` callable.
"""
from __future__ import annotations

import logging
from collections.abc import Callable
from pathlib import Path

from stockbot.shared.utils.log_partition import append_dated_jsonl
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)


def make_alert_sink(
    *,
    durable_log: Path | None = None,
    notify: Callable[[str], bool] | None = None,
    logger: logging.Logger | None = None,
) -> Callable[[str], None]:
    """Build a CRITICAL-alert sink: ``log.critical`` + optional durable JSONL + optional fan-out.

    The single source for the trader loops' operator-attention alert channel (P1-1). Every call:
      1. logs the message at CRITICAL (the floor — always present, even with no token/disk),
      2. appends it to ``durable_log`` (JSONL) when given — a durable record survives a restart,
      3. fans it out to ``notify`` (e.g. a Telegram ``send``) when given — the operator's phone.

    NEVER raises: a durable-write OSError or a notify exception is logged and swallowed, because an
    alert side-channel must never propagate into (and crash) the trading loop it serves. The durable
    log is the floor, the Telegram fan-out the ceiling — order matters: durability before delivery so
    a slow/failing notifier can never cost the durable record.

    ``logger`` lets a caller preserve its own module logger (so the CRITICAL line is attributed to the
    loop, not this module); defaults to this module's logger.
    """
    sink_log = logger if logger is not None else log

    def _alert(message: str) -> None:
        sink_log.critical("loop_alert", extra={"alert": message})
        if durable_log is not None:
            try:
                # D4 날짜파티션: at_utc 의 KST 날짜로 자기-라우팅(<stem>-<date>.jsonl·per-tick bind 불요·
                # cross-midnight 정확). 파싱 불가 시 legacy(fallback). 닫힌 날짜 immutable → retention.
                append_dated_jsonl(durable_log, {"message": message})
            except OSError as exc:
                sink_log.error("alert_log_write_failed", extra={"error": repr(exc)})
        if notify is not None:
            try:
                notify(message)
            except Exception as exc:  # a side-channel must never crash the loop
                sink_log.error("alert_notify_failed", extra={"error": type(exc).__name__})

    return _alert
