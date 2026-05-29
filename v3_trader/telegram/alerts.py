"""Telegram notifications for v3_trader.

Transport (TelegramNotifier) + message formatting (format_load_report).

Security:
- Bot token is never logged.
- If token/chat_id is missing or still a placeholder, the notifier is
  disabled and send() is a no-op (returns False) rather than raising —
  paper/dev runs should not crash for lack of Telegram config.
"""
from __future__ import annotations

import logging

import httpx

from common.utils.env_loader import Settings
from common.utils.logging import get_logger
from v3_trader.candidate_loader.loader import LoadReport

logger = get_logger(__name__)

# The Telegram Bot API embeds the bot token in the request URL path
# (.../bot<TOKEN>/sendMessage). httpx/httpcore log full request URLs at DEBUG,
# so if the root logger is ever raised to DEBUG the token would leak in plain
# text. Pin these library loggers to WARNING in this authed module so the
# token can never reach the logs regardless of global log level.
for _noisy in ("httpx", "httpcore"):
    logging.getLogger(_noisy).setLevel(logging.WARNING)

_API_BASE = "https://api.telegram.org"
_PLACEHOLDER_PREFIX = "your-"
_TOP_N_PER_FILE = 5


class TelegramNotifier:
    """Sends messages to a single Telegram chat via the Bot API."""

    def __init__(
        self,
        bot_token: str,
        chat_id: str,
        *,
        enabled: bool = True,
        timeout: float = 10.0,
    ) -> None:
        self._token = bot_token
        self._chat_id = chat_id
        self._timeout = timeout
        self.enabled = enabled and self._is_configured(bot_token, chat_id)

    @staticmethod
    def _is_configured(token: str, chat_id: str) -> bool:
        if not token or not chat_id:
            return False
        return not (token.startswith(_PLACEHOLDER_PREFIX) or chat_id.startswith(_PLACEHOLDER_PREFIX))

    @classmethod
    def from_settings(cls, settings: Settings, *, timeout: float = 10.0) -> TelegramNotifier:
        token = settings.get("TELEGRAM_BOT_TOKEN", "") or ""
        chat_id = settings.get("TELEGRAM_CHAT_ID", "") or ""
        return cls(token, chat_id, timeout=timeout)

    def send(self, text: str) -> bool:
        """Send a message. Returns True on success, False if disabled or on error."""
        if not self.enabled:
            logger.info("Telegram disabled — skipping send")
            return False

        url = f"{_API_BASE}/bot{self._token}/sendMessage"
        payload = {
            "chat_id": self._chat_id,
            "text": text,
            "parse_mode": "HTML",
            "disable_web_page_preview": True,
        }
        try:
            resp = httpx.post(url, json=payload, timeout=self._timeout)
            resp.raise_for_status()
        except httpx.HTTPError as exc:
            # Never log self._token; only the error type/status.
            logger.error("Telegram send failed", extra={"error": str(exc)})
            return False
        return True


def format_load_report(report: LoadReport, today: str) -> str:
    """Build an HTML Telegram message summarizing a candidate load."""
    lines: list[str] = [
        f"<b>📥 Candidate Load — {today}</b>",
        f"유효 파일 {len(report.accepted)}개 · 후보 {report.total_candidates}개 · 제외 {len(report.rejected)}개",
    ]

    for cf in report.accepted:
        lines.append("")
        lines.append(f"<b>{cf.market} {cf.scan_mode}</b> ({len(cf.candidates)}) · DQ={cf.data_quality.status}")
        for c in cf.candidates[:_TOP_N_PER_FILE]:
            lines.append(f"  #{c.rank} {c.symbol} · ctx {c.context_score:.0f}")
        if len(cf.candidates) > _TOP_N_PER_FILE:
            lines.append(f"  …외 {len(cf.candidates) - _TOP_N_PER_FILE}개")

    if report.rejected:
        lines.append("")
        lines.append("<b>제외</b>")
        for rf in report.rejected:
            lines.append(f"  {rf.filename}: {rf.reason}")

    return "\n".join(lines)
