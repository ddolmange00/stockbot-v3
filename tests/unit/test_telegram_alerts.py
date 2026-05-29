"""Tests for v3_trader.telegram.alerts -- the non-critical Telegram notifier.

Network is never hit: httpx.MockTransport handlers simulate 200 / non-200 / connection error.
The contract under test: disabled without real credentials, never raises on failure, and the
bot token never leaks into a log/exception (asserted via caplog).
"""
from __future__ import annotations

import httpx
import pytest

from common.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from v3_trader.candidate_loader.models import (
    LoadReport,
    RejectedFile,
    RejectReason,
    SkippedFile,
    SkipReason,
)
from v3_trader.telegram.alerts import TelegramNotifier, format_load_report

_TOKEN = "123456:REAL-SECRET-TOKEN"
_CHAT = "999"


def _item(sym: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=sym, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _cf() -> CandidateFile:
    return CandidateFile(
        schema_version=SCHEMA_VERSION, trading_date="2026-05-29", market="KR",
        scan_mode="INTRADAY", created_at_utc="2026-05-29T00:00:00+00:00",
        expires_at="2026-05-29T23:00:00+00:00",
        data_quality=DataQuality(status="OK", provider="test"),
        candidates=(_item("005930"), _item("000660")),
    )


def _report() -> LoadReport:
    return LoadReport(
        loaded_at_utc="2026-05-29T01:00:00+00:00",
        accepted=(_cf(),),
        rejected=(RejectedFile("US_INTRADAY.json", RejectReason.DATA_STALE,
                               "data_quality.status=STALE", market="US"),),
        skipped=(SkippedFile("sample_x.json", SkipReason.SAMPLE_FIXTURE),),
    )


def _ok_transport() -> httpx.MockTransport:
    return httpx.MockTransport(lambda req: httpx.Response(200, json={"ok": True}))


# --------------------------------------------------------------------------- #
# format_load_report (pure)
# --------------------------------------------------------------------------- #

def test_format_includes_counts_symbols_and_reasons():
    msg = format_load_report(_report())
    assert "수용 1 / 제외 1 / 스킵 1" in msg
    assert "005930" in msg and "000660" in msg
    assert "data_stale" in msg
    assert "STALE" in msg


def test_format_empty_report():
    empty = LoadReport(loaded_at_utc="t", accepted=(), rejected=(), skipped=())
    assert "수용 0 / 제외 0 / 스킵 0" in format_load_report(empty)


# --------------------------------------------------------------------------- #
# disabled paths -- no credentials => graceful no-op
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("token,chat", [
    (None, _CHAT), (_TOKEN, None), ("", _CHAT), (_TOKEN, ""),
    ("your-telegram-bot-token", _CHAT), (_TOKEN, "your-chat-id"),
])
def test_disabled_without_real_credentials(token, chat):
    n = TelegramNotifier(token, chat)
    assert n.enabled is False
    assert n.send("hi") is False


def test_enabled_with_real_credentials():
    n = TelegramNotifier(_TOKEN, _CHAT, transport=_ok_transport())
    assert n.enabled is True


# --------------------------------------------------------------------------- #
# send outcomes
# --------------------------------------------------------------------------- #

def test_send_success_returns_true():
    n = TelegramNotifier(_TOKEN, _CHAT, transport=_ok_transport())
    assert n.send("hello") is True


def test_send_non_2xx_returns_false_without_raising():
    t = httpx.MockTransport(lambda req: httpx.Response(403, json={"ok": False}))
    n = TelegramNotifier(_TOKEN, _CHAT, transport=t)
    assert n.send("hello") is False


def test_send_network_error_returns_false_without_raising():
    def _boom(req):
        raise httpx.ConnectError("down")
    n = TelegramNotifier(_TOKEN, _CHAT, transport=httpx.MockTransport(_boom))
    assert n.send("hello") is False


def test_payload_carries_chat_id_and_text():
    captured = {}

    def _capture(req: httpx.Request) -> httpx.Response:
        captured["url"] = str(req.url)
        captured["body"] = req.content.decode()
        return httpx.Response(200, json={"ok": True})

    n = TelegramNotifier(_TOKEN, _CHAT, transport=httpx.MockTransport(_capture))
    assert n.send("payload-test") is True
    assert _CHAT in captured["body"]
    assert "payload-test" in captured["body"]


def test_notify_load_report_sends_formatted_message():
    captured = {}

    def _capture(req: httpx.Request) -> httpx.Response:
        captured["body"] = req.content.decode()
        return httpx.Response(200, json={"ok": True})

    n = TelegramNotifier(_TOKEN, _CHAT, transport=httpx.MockTransport(_capture))
    assert n.notify_load_report(_report()) is True
    assert "005930" in captured["body"]


# --------------------------------------------------------------------------- #
# the token must never leak into logs
# --------------------------------------------------------------------------- #

def test_token_never_logged_on_failure(caplog):
    def _boom(req):
        raise httpx.ConnectError("down")
    n = TelegramNotifier(_TOKEN, _CHAT, transport=httpx.MockTransport(_boom))
    with caplog.at_level("DEBUG"):
        n.send("hello")
    assert "REAL-SECRET-TOKEN" not in caplog.text


def test_token_never_logged_on_non_2xx(caplog):
    t = httpx.MockTransport(lambda req: httpx.Response(401, json={"ok": False}))
    n = TelegramNotifier(_TOKEN, _CHAT, transport=t)
    with caplog.at_level("DEBUG"):
        n.send("hello")
    assert "REAL-SECRET-TOKEN" not in caplog.text
