"""Tests for out_telegram.alerts -- the non-critical Telegram notifier.

Network is never hit: httpx.MockTransport handlers simulate 200 / non-200 / connection error.
The contract under test: disabled without real credentials, never raises on failure, and the
bot token never leaks into a log/exception (asserted via caplog).
"""
from __future__ import annotations

import threading

import httpx
import pytest

from engine.activation.candidate_loader.models import (
    LoadReport,
    RejectedFile,
    RejectReason,
    SkippedFile,
    SkipReason,
)
from engine.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from out_telegram.alerts import (
    BackgroundNotifier,
    TelegramNotifier,
    format_load_report,
    make_alert_sink,
)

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
# make_alert_sink (P1-1) — durable log + Telegram fan-out, fail-soft
# --------------------------------------------------------------------------- #
def _durable_body(tmp_path, stem: str = "alerts") -> str:
    # D4: 알림은 날짜파티션(alerts-<date>.jsonl)에 자기-라우팅 → span 으로 전 파티션 읽기.
    from engine.shared.utils.log_partition import dated_log_partition_paths
    return "".join(p.read_text(encoding="utf-8") for p in dated_log_partition_paths(tmp_path, stem))


def test_alert_sink_writes_durable_and_fans_out(tmp_path):
    sent: list[str] = []
    log_path = tmp_path / "alerts.jsonl"
    alert = make_alert_sink(durable_log=log_path, notify=lambda m: sent.append(m) or True)
    alert("naked surplus 005930")
    assert sent == ["naked surplus 005930"]
    body = _durable_body(tmp_path)
    assert "naked surplus 005930" in body
    assert "at_utc" in body


def test_alert_sink_notify_failure_is_swallowed(tmp_path):
    # a raising notifier must NEVER propagate into the loop — and the durable write already happened.
    log_path = tmp_path / "alerts.jsonl"

    def _boom(_m):
        raise RuntimeError("telegram down")

    alert = make_alert_sink(durable_log=log_path, notify=_boom)
    alert("daily loss breached")  # must not raise
    assert "daily loss breached" in _durable_body(tmp_path)  # durable survived


def test_alert_sink_durable_failure_still_notifies(tmp_path):
    # durable append fails (parent is a FILE → mkdir raises OSError) but the fan-out still fires
    # (durability is best-effort; the CRITICAL log + Telegram are the floor).
    blocker = tmp_path / "blocked"
    blocker.write_text("x", encoding="utf-8")
    sent: list[str] = []
    alert = make_alert_sink(durable_log=blocker / "alerts.jsonl", notify=lambda m: sent.append(m) or True)
    alert("equity stale")  # must not raise
    assert sent == ["equity stale"]


def test_alert_sink_no_notify_and_no_log_just_logs(tmp_path):
    # both optional: a pure CRITICAL-log sink (no token, no durable path) must not crash.
    make_alert_sink()("kill switch resting buy")  # must not raise


def test_alert_sink_with_real_notifier_send(tmp_path):
    # end-to-end with a TelegramNotifier (MockTransport) — the sink calls notifier.send.
    captured: list[httpx.Request] = []

    def _capture(req):
        captured.append(req)
        return httpx.Response(200, json={"ok": True})

    n = TelegramNotifier(_TOKEN, _CHAT, transport=httpx.MockTransport(_capture))
    alert = make_alert_sink(durable_log=tmp_path / "a.jsonl", notify=n.send)
    alert("CUMULATIVE DRAWDOWN limit breached")
    assert len(captured) == 1


# --------------------------------------------------------------------------- #
# BackgroundNotifier (P1-1 safety) — non-blocking fan-out, never blocks the loop
# --------------------------------------------------------------------------- #
class _RecordingNotifier:
    """A duck-typed notifier: records sends, signals an Event, never hits the network."""

    def __init__(self, *, enabled: bool = True, boom: bool = False) -> None:
        self.enabled = enabled
        self.sent: list[str] = []
        self.event = threading.Event()
        self._boom = boom

    def send(self, text: str) -> bool:
        if self._boom:
            self.event.set()
            raise RuntimeError("inner send failed")
        self.sent.append(text)
        self.event.set()
        return True


def test_background_notifier_delivers_async():
    inner = _RecordingNotifier()
    bg = BackgroundNotifier(inner)
    assert bg.send("hazard") is True          # returns immediately (enqueue), does not block on send
    assert inner.event.wait(timeout=2.0)      # the daemon thread drained + delivered
    assert inner.sent == ["hazard"]


def test_background_notifier_disabled_is_passthrough_noop():
    inner = _RecordingNotifier(enabled=False)
    bg = BackgroundNotifier(inner)
    assert bg.enabled is False
    assert bg.send("x") is False              # disabled → no enqueue, no thread, no send
    assert inner.sent == []


def test_background_notifier_drain_error_never_propagates():
    # inner.send raising happens ON THE DAEMON THREAD — send() (the loop's call) must still return True
    # and never see the exception.
    inner = _RecordingNotifier(boom=True)
    bg = BackgroundNotifier(inner)
    assert bg.send("x") is True
    assert inner.event.wait(timeout=2.0)      # drain attempted; process did not crash


def test_background_notifier_flush_delivers_terminal_alert():
    # P1-1 (Codex MAJOR): a terminal alert enqueued right before exit must be DELIVERED by flush(),
    # not lost when the daemon thread is killed at process exit.
    inner = _RecordingNotifier()
    bg = BackgroundNotifier(inner)
    bg.send("ORDER LOOP HALT — trading not started")
    bg.flush(timeout=2.0)
    assert inner.sent == ["ORDER LOOP HALT — trading not started"]


def test_background_notifier_flush_noop_when_never_started():
    # disabled notifier → no thread ever started → flush is a no-op that returns promptly (no hang).
    inner = _RecordingNotifier(enabled=False)
    bg = BackgroundNotifier(inner)
    bg.flush(timeout=0.5)
    assert inner.sent == []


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
