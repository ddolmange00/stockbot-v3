"""Structured logging setup for V3.

Usage:
    from common.utils.logging import get_logger
    log = get_logger("v3_discord.scanner")
    log.info("scan complete", extra={"candidates": 5})
"""
from __future__ import annotations

import json
import logging
import sys
from datetime import UTC, datetime
from typing import Any


class JsonFormatter(logging.Formatter):
    """Emit each log record as a single JSON line."""

    def format(self, record: logging.LogRecord) -> str:
        doc: dict[str, Any] = {
            "ts": datetime.now(UTC).isoformat(),
            "level": record.levelname,
            "logger": record.name,
            "msg": record.getMessage(),
        }
        if record.exc_info:
            doc["exc"] = self.formatException(record.exc_info)
        extra_keys = set(record.__dict__) - logging.LogRecord.__dict__.keys() - {
            "message", "asctime"
        }
        for k in extra_keys:
            doc[k] = getattr(record, k)
        return json.dumps(doc, ensure_ascii=False)


_configured = False


def configure_logging(level: str = "INFO", json_output: bool = True) -> None:
    global _configured
    if _configured:
        return
    handler = logging.StreamHandler(sys.stdout)
    if json_output:
        handler.setFormatter(JsonFormatter())
    logging.root.setLevel(getattr(logging, level.upper(), logging.INFO))
    logging.root.addHandler(handler)
    _configured = True


def get_logger(name: str) -> logging.Logger:
    configure_logging()
    return logging.getLogger(name)
