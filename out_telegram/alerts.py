"""Telegram notifier for the v3_trader candidate-load result.

Consumes a LoadReport (from candidate_loader) and pushes a human summary to Telegram so the
operator sees, per session: how many candidate files were accepted, which were rejected and
WHY (the RejectReason + detail), and how many were skipped. The loader deliberately surfaces
rejections precisely so this message can explain "왜 제외됐는지".

Safety contract (this is a NON-critical side channel; it must never affect trading):
  - The bot token is a SECRET: it is never logged, never put in an exception message, and the
    request URL (which embeds the token) is never logged. Only chat_id + HTTP status are.
  - If token/chat_id are unset or still the env-template placeholder ("your-..."), the notifier
    is DISABLED: send() is a logged no-op returning False. Boot does not fail for a missing
    token -- paper trading must run without Telegram.
  - A send failure (network/HTTP) is caught, logged as an error string (not raised), and
    returns False. A broker/loop must not die because Telegram is down. This is deliberate
    degradation with logging -- not a silent `except: pass`.
"""
from __future__ import annotations

import logging
import queue
import threading
import time
from collections.abc import Callable
from pathlib import Path

import httpx

from engine.activation.candidate_loader.models import LoadReport
from engine.shared.utils.log_partition import append_dated_jsonl
from engine.shared.utils.logging import get_logger

log = get_logger(__name__)

# httpx logs every request line at INFO, and the Telegram sendMessage URL embeds the bot
# token in its path (.../bot<TOKEN>/sendMessage). That would leak the secret into any INFO
# sink. Raise httpx's own logger above INFO so the token never reaches a log. (Our own logs
# only ever carry chat_id + status, never the url/token.)
logging.getLogger("httpx").setLevel(logging.WARNING)

_API = "https://api.telegram.org/bot{token}/sendMessage"
_PLACEHOLDER_PREFIX = "your-"
_TIMEOUT_S = 10.0


def _is_placeholder(value: str | None) -> bool:
    return not value or not value.strip() or value.strip().startswith(_PLACEHOLDER_PREFIX)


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


def format_load_report(report: LoadReport) -> str:
    """Build a plain-text summary of a LoadReport (no secrets, Telegram-safe)."""
    lines: list[str] = []
    n_ok, n_rej, n_skip = len(report.accepted), len(report.rejected), len(report.skipped)
    lines.append(f"[V3-trader] 후보 로드: 수용 {n_ok} / 제외 {n_rej} / 스킵 {n_skip}")

    for cf in report.accepted:
        syms = ", ".join(c.symbol for c in cf.candidates)
        lines.append(f"  ✓ {cf.market}/{cf.scan_mode} {cf.trading_date}: {len(cf.candidates)}개 [{syms}]")

    for r in report.rejected:
        mkt = r.market or "?"
        lines.append(f"  ✗ {mkt} 제외 ({r.reason.value}): {r.detail}")

    return "\n".join(lines)


class TelegramNotifier:
    """Sends plain-text messages to a Telegram chat. Disabled gracefully without credentials.

    `transport` is an injection seam for tests (httpx.MockTransport); production leaves it None.
    """

    def __init__(
        self,
        token: str | None,
        chat_id: str | None,
        *,
        transport: httpx.BaseTransport | None = None,
        timeout: float = _TIMEOUT_S,
    ) -> None:
        self._token = token
        self._chat_id = chat_id
        self._transport = transport
        self._timeout = timeout
        self.enabled = not (_is_placeholder(token) or _is_placeholder(chat_id))
        if not self.enabled:
            log.info("telegram_disabled", extra={"reason": "missing_or_placeholder_credentials"})

    @classmethod
    def from_settings(cls, settings, **kw) -> TelegramNotifier:
        """Build from a engine.shared.utils.env_loader.Settings (reads TELEGRAM_BOT_TOKEN/CHAT_ID)."""
        return cls(
            settings.get("TELEGRAM_BOT_TOKEN"),
            settings.get("TELEGRAM_CHAT_ID"),
            **kw,
        )

    def send(self, text: str) -> bool:
        """POST a message. Returns True on a 2xx send, False if disabled or on any failure.

        Never raises: a notifier outage must not propagate into the trading loop.
        """
        if not self.enabled:
            log.info("telegram_skip_disabled", extra={"chars": len(text)})
            return False

        url = _API.format(token=self._token)
        payload = {"chat_id": self._chat_id, "text": text, "disable_web_page_preview": True}
        try:
            with httpx.Client(transport=self._transport, timeout=self._timeout) as client:
                resp = client.post(url, json=payload)
        except httpx.HTTPError as exc:
            # error string only -- never the url/token
            log.error("telegram_send_failed", extra={"error": type(exc).__name__, "chat_id": self._chat_id})
            return False

        if resp.is_success:
            log.info("telegram_sent", extra={"chat_id": self._chat_id, "status": resp.status_code})
            return True
        log.error("telegram_send_rejected", extra={"chat_id": self._chat_id, "status": resp.status_code})
        return False

    def notify_load_report(self, report: LoadReport) -> bool:
        return self.send(format_load_report(report))


class BackgroundNotifier:
    """NON-BLOCKING Telegram fan-out for the trading loops (P1-1 safety, Codex CRITICAL).

    ``send(text)`` ENQUEUES and returns immediately; a daemon thread drains the queue and performs the
    blocking POST off the hot path. The order loop must NEVER block on network I/O — the alert sink is
    invoked from inside ``order_tick`` (e.g. a DATA_STALE alert fires BEFORE the stale protective SELL),
    so a slow Telegram POST (up to the notifier's timeout) would delay a protective exit / synthetic
    stop. With this wrapper the loop pays only a queue ``put`` (microseconds).

    Durability is unaffected: ``make_alert_sink`` writes the durable ``alerts.jsonl`` BEFORE calling
    ``notify`` (the floor), so a dropped/slow background send only costs the phone push, never the
    record. Bounded queue: if the sender stalls and the queue fills, the message is dropped with a log
    (back-pressure must never block the trading loop). NEVER raises into the caller. The wrapped
    notifier is the single source of enabled/disabled + secret hygiene (token never logged).
    """

    def __init__(self, notifier: TelegramNotifier, *, maxsize: int = 512) -> None:
        self._notifier = notifier
        self._q: queue.Queue[str] = queue.Queue(maxsize=maxsize)
        self._lock = threading.Lock()
        self._thread: threading.Thread | None = None

    @property
    def enabled(self) -> bool:
        return self._notifier.enabled

    def send(self, text: str) -> bool:
        """Enqueue *text* for background delivery. Returns False if disabled or the queue is full."""
        if not self._notifier.enabled:
            return False
        self._ensure_thread()
        try:
            self._q.put_nowait(text)
            return True
        except queue.Full:
            # back-pressure: never block the trading loop. The durable alerts.jsonl already has it.
            log.warning("telegram_queue_full_dropped", extra={"chars": len(text)})
            return False

    def _ensure_thread(self) -> None:
        # Lazily start (and restart if it ever died) the daemon drainer. Daemon so it never blocks
        # process exit; persists across supervised order-loop restarts (built once in main()).
        with self._lock:
            if self._thread is None or not self._thread.is_alive():
                self._thread = threading.Thread(
                    target=self._drain, name="telegram-notify", daemon=True
                )
                self._thread.start()

    def _drain(self) -> None:
        while True:
            text = self._q.get()
            try:
                self._notifier.send(text)
            except Exception as exc:  # the notifier already swallows HTTP errors; belt-and-suspenders
                log.error("telegram_drain_failed", extra={"error": type(exc).__name__})
            finally:
                self._q.task_done()  # let flush() know this item finished (delivered or failed)

    def flush(self, timeout: float = 5.0) -> None:
        """Best-effort: block up to ``timeout`` seconds for the queue to drain before the process exits.

        A TERMINAL alert (HALT / order-gate-closed / corrupt-store, enqueued right before a CLEAN
        process exit) would otherwise be LOST — the daemon thread is killed at exit before its POST
        completes (the durable alerts.jsonl survives, but the phone push is exactly the one the operator
        needs). Call this AFTER the supervised loop returns. Never raises; no-op if disabled / never
        started. Uses ``Queue.unfinished_tasks`` (what ``Queue.join`` waits on; ``task_done`` in _drain
        decrements it) so it returns as soon as every enqueued send finished, not on a fixed sleep.
        """
        if self._thread is None:
            return
        try:
            end = time.monotonic() + max(0.0, timeout)
            while self._q.unfinished_tasks > 0 and time.monotonic() < end:
                time.sleep(0.02)
        except Exception as exc:
            log.error("telegram_flush_failed", extra={"error": type(exc).__name__})
