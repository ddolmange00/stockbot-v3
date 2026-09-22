from __future__ import annotations

import io
import json
import logging
import sys

import pytest

from stockbot.shared.utils.logging import (
    JsonFormatter,
    RedactionFilter,
    configure_logging,
)
from stockbot.shared.utils.redaction import REDACTED, SecretValue, redact, redact_text


@pytest.mark.parametrize("key", ["KIS_APP_KEY", "app-secret", "Authorization", "account_no",
                                "access_token", "password", "cookie", "CANO", "api.key"])
def test_nested_secret_values_excluded_from_logs_and_snapshots(key):
    payload = {"health": "DEGRADED", "nested": [{key: "synthetic-do-not-publish"}]}
    snapshot = json.dumps(redact(payload))
    log = JsonFormatter().format(logging.makeLogRecord({"msg": "health", "snapshot": payload}))
    assert "synthetic-do-not-publish" not in snapshot + log
    assert "DEGRADED" in snapshot
    assert REDACTED in log


@pytest.mark.parametrize("text", [
    "token=synthetic-do-not-publish", "Bearer synthetic-do-not-publish",
    'app-secret="synthetic-do-not-publish"',
    "https://api.telegram.org/botsynthetic-do-not-publish/sendMessage",
    "https://synthetic-do-not-publish@host/health",
])
def test_secret_values_excluded_from_messages_and_tracebacks(text):
    try:
        raise RuntimeError(text)
    except RuntimeError:
        record = logging.makeLogRecord({"msg": "failure %s", "args": (text,), "exc_info": sys.exc_info()})
    assert "synthetic-do-not-publish" not in JsonFormatter().format(record)


def test_explicit_opaque_secret_and_cyclic_snapshot_are_safe():
    secret = SecretValue("synthetic-do-not-publish")
    assert str(secret) == repr(secret) == REDACTED
    payload = {"opaque": secret}
    payload["cycle"] = payload
    encoded = json.dumps(redact(payload))
    assert "synthetic-do-not-publish" not in encoded
    assert len(encoded) < 2000


#: Never a real credential — a synthetic marker string the assertions search for.
SYNTHETIC = "synthetic-do-not-publish"

#: Operational fields whose names merely CONTAIN a credential word. Losing them is a safety
#: failure of its own: ``account_equity_krw`` is the daily-loss gate denominator.
_OPERATIONAL = {
    "account_equity_krw": 10_500_000.0,
    "claim_token": "claim-0001",
    "canonical_path": "data/state/runtime_state.json",
    "decision_token": "decision-42",
    "cano_free_field": "kept",
}
_CREDENTIAL_KEYS = ("kis_app_secret", "CANO", "ACCOUNT_NO", "telegram_bot_token")


def test_operational_values_survive_while_credentials_are_dropped():
    payload = dict(_OPERATIONAL, **dict.fromkeys(_CREDENTIAL_KEYS, SYNTHETIC))
    scrubbed = redact(payload)
    for key, value in _OPERATIONAL.items():
        assert scrubbed[key] == value, key
    for key in _CREDENTIAL_KEYS:
        assert scrubbed[key] == REDACTED, key
    assert SYNTHETIC not in json.dumps(scrubbed)


def test_keys_are_preserved_so_two_entries_cannot_collide_into_one():
    scrubbed = redact({"app_secret": "a", "kis_app_secret": "b"})
    assert set(scrubbed) == {"app_secret", "kis_app_secret"}
    assert list(scrubbed.values()) == [REDACTED, REDACTED]


def test_free_text_keeps_operational_assignments_and_drops_credentials():
    text = " ".join(f"{key}={value}" for key, value in _OPERATIONAL.items())
    assert redact_text(text) == text
    for key in _CREDENTIAL_KEYS:
        assert SYNTHETIC not in redact_text(f"{key}={SYNTHETIC}"), key


def test_plain_text_handler_path_is_redacted_by_the_root_filter():
    """``json_output=False`` has no JsonFormatter, so the scrub must live in the filter."""
    stream = io.StringIO()
    handler = logging.StreamHandler(stream)
    handler.setFormatter(logging.Formatter("%(levelname)s %(message)s %(context)s"))
    handler.addFilter(RedactionFilter())
    try:
        raise RuntimeError(f"boot failed app_secret={SYNTHETIC}")
    except RuntimeError:
        record = logging.makeLogRecord({
            "msg": "submit %s", "args": (f"app_secret={SYNTHETIC}",),
            "levelname": "ERROR", "exc_info": sys.exc_info(),
            "context": {"account_no": SYNTHETIC, "account_equity_krw": 10_500_000.0},
        })
    handler.handle(record)
    written = stream.getvalue()
    assert SYNTHETIC not in written, written
    assert "10500000" in written
    assert REDACTED in written


@pytest.mark.parametrize("template", ["submit %s", "app_secret=%s", "malformed %d %d"])
def test_percent_args_survive_redaction_without_losing_the_line(template):
    stream = io.StringIO()
    handler = logging.StreamHandler(stream)
    handler.setFormatter(logging.Formatter("%(message)s"))
    handler.addFilter(RedactionFilter())
    handler.handle(logging.makeLogRecord({"msg": template, "args": (f"app_secret={SYNTHETIC}",)}))
    written = stream.getvalue()
    assert SYNTHETIC not in written, written
    assert written.strip(), "a redacted record must still produce a line"


def test_configure_logging_attaches_the_filter_to_a_root_handler():
    configure_logging()
    assert any(
        isinstance(f, RedactionFilter) for handler in logging.root.handlers for f in handler.filters
    )
