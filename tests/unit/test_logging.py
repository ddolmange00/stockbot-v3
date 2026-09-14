"""Tests for the JSON structured-logging formatter (engine/shared/utils/logging.py).

Pins the two fixed bugs: standard-attr leakage and non-serializable-arg crashes.
"""
from __future__ import annotations

import json
import logging
import sys

from stockbot.shared.utils.logging import JsonFormatter


def _fmt(attrs: dict) -> dict:
    record = logging.makeLogRecord(attrs)
    return json.loads(JsonFormatter().format(record))


def test_envelope_fields():
    doc = _fmt({"name": "v3_trader.x", "levelname": "INFO", "levelno": 20, "msg": "hello"})
    assert doc["level"] == "INFO"
    assert doc["logger"] == "v3_trader.x"
    assert doc["msg"] == "hello"
    assert "ts" in doc


def test_extra_key_included():
    doc = _fmt({"msg": "scan", "candidates": 5, "symbol": "005930"})
    assert doc["candidates"] == 5
    assert doc["symbol"] == "005930"


def test_standard_attrs_not_leaked():
    # The previous bug leaked process/thread/funcName/pathname/etc. into every line.
    doc = _fmt({"msg": "x", "candidates": 1})
    for noisy in ("processName", "process", "thread", "threadName", "pathname",
                  "filename", "funcName", "lineno", "module", "msecs",
                  "relativeCreated", "args", "levelno", "name"):
        assert noisy not in doc, f"standard attr {noisy!r} leaked into JSON"


def test_message_formatting_with_args():
    doc = _fmt({"msg": "n=%s", "args": (5,)})
    assert doc["msg"] == "n=5"


def test_malformed_third_party_message_args_do_not_crash_formatter():
    record = logging.makeLogRecord({"msg": ("request",), "args": ({},)})

    doc = json.loads(JsonFormatter().format(record))

    assert doc["msg"] == "('request',)"
    assert "format_error" in doc


def test_non_serializable_extra_does_not_crash():
    # A set / arbitrary object as an extra must be stringified, not raise.
    doc = _fmt({"msg": "x", "blob": {1, 2, 3}, "obj": object()})
    assert isinstance(doc["blob"], str)
    assert isinstance(doc["obj"], str)


def test_exception_captured():
    try:
        raise ValueError("boom")
    except ValueError:
        record = logging.makeLogRecord({"msg": "failed", "exc_info": sys.exc_info()})
    doc = json.loads(JsonFormatter().format(record))
    assert "exc" in doc
    assert "ValueError" in doc["exc"]
