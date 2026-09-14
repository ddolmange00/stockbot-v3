"""Tests for the telegram surface + channel-neutral alert sink (S6-B2).

Network is never hit: httpx.MockTransport handlers simulate 200 / non-200 / connection error.
The contract under test: disabled without real credentials, never raises on failure, and the
bot token never leaks into a log/exception (asserted via caplog).
"""
from __future__ import annotations

import threading

import httpx
import pytest

from stockbot.app.runtime.main import QueueIntakeSummary
from stockbot.surface.notify import make_alert_sink
from stockbot.surface.telegram.notifier import (
    BackgroundNotifier,
    DeliveryOutcome,
    TelegramNotifier,
    format_queue_intake,
)

_TOKEN = "123456:REAL-SECRET-TOKEN"
_CHAT = "999"


def _summary() -> QueueIntakeSummary:
    return QueueIntakeSummary(
        reloaded_at_utc="2026-05-29T01:00:00+00:00",
        scenarios=2,
        symbols=("005930", "000660"),
    )


def _ok_transport() -> httpx.MockTransport:
    return httpx.MockTransport(lambda req: httpx.Response(200, json={"ok": True}))


# --------------------------------------------------------------------------- #
# make_alert_sink (P1-1) — durable log + Telegram fan-out, fail-soft
# --------------------------------------------------------------------------- #
def _durable_body(tmp_path, stem: str = "alerts") -> str:
    # D4: 알림은 날짜파티션(alerts-<date>.jsonl)에 자기-라우팅 → span 으로 전 파티션 읽기.
    from stockbot.shared.utils.log_partition import dated_log_partition_paths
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

    def __init__(
        self, *, enabled: bool = True, boom: bool = False, result: bool = True
    ) -> None:
        self.enabled = enabled
        self.sent: list[str] = []
        self.event = threading.Event()
        self._boom = boom
        self._result = result

    def send(self, text: str) -> bool:
        if self._boom:
            self.event.set()
            raise RuntimeError("inner send failed")
        self.sent.append(text)
        self.event.set()
        return self._result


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


def test_background_notifier_reports_enqueue_and_terminal_delivery():
    inner = _RecordingNotifier()
    receipts: list[DeliveryOutcome] = []
    bg = BackgroundNotifier(inner, receipt=receipts.append)
    assert bg.send("hazard") is True
    bg.flush(timeout=2.0)
    assert [outcome.status for outcome in receipts] == ["ENQUEUED", "SENT"]
    assert [outcome.attempt for outcome in receipts] == [0, 1]
    assert receipts[0].message_id == receipts[1].message_id


def test_background_notifier_reports_terminal_exception_detail():
    inner = _RecordingNotifier(boom=True)
    receipts: list[DeliveryOutcome] = []
    bg = BackgroundNotifier(inner, receipt=receipts.append)
    assert bg.send_tracked("stable-id", "hazard") is True
    bg.flush(timeout=2.0)
    assert receipts[-1] == DeliveryOutcome(
        message_id="stable-id",
        status="FAILED",
        attempt=1,
        detail="RuntimeError",
    )


def test_background_notifier_reports_disabled_and_rejected_details():
    disabled_receipts: list[DeliveryOutcome] = []
    disabled = BackgroundNotifier(
        _RecordingNotifier(enabled=False), receipt=disabled_receipts.append
    )
    assert disabled.send_tracked("disabled-id", "hazard") is False
    assert disabled_receipts == [
        DeliveryOutcome("disabled-id", "FAILED", 0, "notifier_disabled")
    ]

    rejected_receipts: list[DeliveryOutcome] = []
    rejected = BackgroundNotifier(
        _RecordingNotifier(result=False), receipt=rejected_receipts.append
    )
    assert rejected.send_tracked("rejected-id", "hazard") is True
    assert rejected.flush(timeout=2.0) is True
    assert rejected_receipts[-1] == DeliveryOutcome(
        "rejected-id", "FAILED", 1, "send_returned_false"
    )


def test_background_notifier_queue_full_and_flush_timeout_are_observable():
    started = threading.Event()
    release = threading.Event()

    class _BlockingNotifier:
        enabled = True

        def send(self, _text):
            started.set()
            release.wait(timeout=2.0)
            return True

    receipts: list[DeliveryOutcome] = []
    bg = BackgroundNotifier(_BlockingNotifier(), maxsize=1, receipt=receipts.append)
    assert bg.send_tracked("first", "one") is True
    assert started.wait(timeout=1.0)
    assert bg.send_tracked("second", "two") is True
    assert bg.send_tracked("third", "three") is False
    assert DeliveryOutcome("third", "FAILED", 0, "queue_full") in receipts
    assert bg.flush(timeout=0.0) is False
    release.set()
    assert bg.flush(timeout=2.0) is True


def test_background_notifier_flush_noop_when_never_started():
    # disabled notifier → no thread ever started → flush is a no-op that returns promptly (no hang).
    inner = _RecordingNotifier(enabled=False)
    bg = BackgroundNotifier(inner)
    bg.flush(timeout=0.5)
    assert inner.sent == []


# --------------------------------------------------------------------------- #
# format_queue_intake (pure)
# --------------------------------------------------------------------------- #

def test_format_includes_count_and_symbols():
    msg = format_queue_intake(_summary())
    assert "감시 2" in msg
    assert "005930" in msg and "000660" in msg


def test_format_empty_summary():
    empty = QueueIntakeSummary(reloaded_at_utc="t", scenarios=0, symbols=())
    assert "감시 0" in format_queue_intake(empty)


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


def test_notify_queue_intake_sends_formatted_message():
    captured = {}

    def _capture(req: httpx.Request) -> httpx.Response:
        captured["body"] = req.content.decode()
        return httpx.Response(200, json={"ok": True})

    n = TelegramNotifier(_TOKEN, _CHAT, transport=httpx.MockTransport(_capture))
    assert n.notify_queue_intake(_summary()) is True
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
