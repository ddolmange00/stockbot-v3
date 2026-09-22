"""Structured logging setup for V3.

Usage:
    from stockbot.shared.utils.logging import get_logger
    log = get_logger("stockbot.app.scan.scanner")
    log.info("scan complete", extra={"candidates": 5})
"""
from __future__ import annotations

import json
import logging
import sys
from datetime import UTC, datetime
from typing import Any

from stockbot.shared.utils.redaction import redact, redact_text

# Canonical set of standard LogRecord *instance* attributes. Built from a real
# record so it is version-correct (e.g. py3.12 adds taskName). The previous code
# subtracted ``LogRecord.__dict__`` — the CLASS dict — which does not contain the
# per-instance attrs (process, thread, funcName, pathname, ...), so all of that
# noise leaked into every JSON line. We also add the derived/aliased names.
_STANDARD_ATTRS = set(vars(logging.makeLogRecord({}))) | {"message", "asctime", "taskName"}


class JsonFormatter(logging.Formatter):
    """Emit each log record as a single JSON line.

    Only caller-supplied ``extra`` keys are added beyond the fixed envelope; the
    standard LogRecord machinery attributes are excluded. Serialization never
    crashes the caller — non-JSON values fall back to ``str`` via ``default``.
    """

    def format(self, record: logging.LogRecord) -> str:
        format_error: str | None = None
        try:
            message = record.getMessage()
        except Exception as exc:
            # Third-party libraries occasionally pass malformed ``msg``/``args`` pairs
            # (pykrx does this while reporting a failed HTTP response). Logging must not
            # obscure the original failure with a second formatter traceback. Do not
            # serialize ``record.args`` here: arbitrary arguments may contain secrets.
            message = str(record.msg)
            format_error = f"{type(exc).__name__}: {exc}"
        doc: dict[str, Any] = {
            "ts": datetime.now(UTC).isoformat(),
            "level": record.levelname,
            "logger": record.name,
            "msg": message,
        }
        if format_error is not None:
            doc["format_error"] = format_error
        if record.exc_info:
            doc["exc"] = self.formatException(record.exc_info)
        for k, v in record.__dict__.items():
            if k not in _STANDARD_ATTRS and k not in doc:
                doc[k] = v
        # default=str: a non-serializable extra value (dataclass, set, Decimal,
        # etc.) must never raise and kill the logging call site.
        return json.dumps(redact(doc), ensure_ascii=False, default=str)


class RedactionFilter(logging.Filter):
    """Credential scrub for EVERY root handler, JSON formatted or not.

    ``JsonFormatter`` redacts the document it builds, which protects callers that use it
    directly, but the plain-text path (``json_output=False``) has no such step. Filters run
    inside ``Handler.handle`` for both paths, so the message, the ``%``-args, the caller's
    ``extra`` fields and the exception text are scrubbed before any formatter sees them.
    ``exc_text`` is pre-rendered here because that is the only hook the stdlib text
    formatter reuses instead of re-formatting the raw traceback.

    A record carrying ``%``-args is rendered ONCE here and then kept as a plain message:
    redacting the format string on its own would turn ``"token=%s"`` into a string with no
    placeholder left, and the later ``msg % args`` would fail and drop the whole line.
    """

    _EXC = logging.Formatter()

    def filter(self, record: logging.LogRecord) -> bool:
        if record.args:
            try:
                rendered = record.getMessage()
            except Exception as exc:
                # Same contract as JsonFormatter: a malformed msg/args pair must not hide the
                # original failure, and ``args`` is never serialized (it may carry secrets).
                rendered = str(record.msg)
                record.format_error = f"{type(exc).__name__}: {exc}"
            record.msg = redact_text(rendered)
            record.args = None
        elif isinstance(record.msg, str):
            record.msg = redact_text(record.msg)
        else:
            record.msg = redact(record.msg)
        for key, value in list(record.__dict__.items()):
            if key not in _STANDARD_ATTRS:
                record.__dict__[key] = redact(value)
        if record.exc_info and not record.exc_text:
            record.exc_text = redact_text(self._EXC.formatException(record.exc_info))
        return True


_configured = False


def configure_logging(level: str = "INFO", json_output: bool = True) -> None:
    global _configured
    if _configured:
        return
    handler = logging.StreamHandler(sys.stdout)
    handler.addFilter(RedactionFilter())
    if json_output:
        handler.setFormatter(JsonFormatter())
    logging.root.setLevel(getattr(logging, level.upper(), logging.INFO))
    logging.root.addHandler(handler)
    _configured = True


def get_logger(name: str) -> logging.Logger:
    configure_logging()
    return logging.getLogger(name)
