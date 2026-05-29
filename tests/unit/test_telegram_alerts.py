"""Tests for v3_trader/telegram/alerts.py.

No real HTTP calls — covers disabled behavior, config parsing, and formatting.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

from common.utils.env_loader import Settings
from v3_trader.candidate_loader.loader import LoadReport, RejectedFile, load_report
from v3_trader.telegram.alerts import TelegramNotifier, format_load_report

_SAMPLE = Path("shared/candidates/sample_US_PREMARKET_2026-05-29.json")
# Fixed reference clock so the load (which checks expiry) is deterministic.
_NOW = datetime(2026, 5, 29, 6, 0, tzinfo=UTC)


class TestTelegramNotifierConfig:
    def test_disabled_when_token_missing(self):
        n = TelegramNotifier("", "12345")
        assert n.enabled is False

    def test_disabled_when_chat_id_missing(self):
        n = TelegramNotifier("realtoken", "")
        assert n.enabled is False

    def test_disabled_when_placeholder_token(self):
        n = TelegramNotifier("your-telegram-bot-token", "your-chat-id")
        assert n.enabled is False

    def test_enabled_when_configured(self):
        n = TelegramNotifier("123:ABCdef", "987654")
        assert n.enabled is True

    def test_send_returns_false_when_disabled(self):
        n = TelegramNotifier("", "")
        assert n.send("hello") is False

    def test_from_settings_disabled_for_placeholders(self):
        settings = Settings({
            "TELEGRAM_BOT_TOKEN": "your-telegram-bot-token",
            "TELEGRAM_CHAT_ID": "your-chat-id",
        }, source="test")
        n = TelegramNotifier.from_settings(settings)
        assert n.enabled is False

    def test_from_settings_enabled_for_real_values(self):
        settings = Settings({
            "TELEGRAM_BOT_TOKEN": "123:ABCdef",
            "TELEGRAM_CHAT_ID": "987654",
        }, source="test")
        n = TelegramNotifier.from_settings(settings)
        assert n.enabled is True


class TestFormatLoadReport:
    def _report(self, tmp_path: Path) -> LoadReport:
        raw = json.loads(_SAMPLE.read_text())
        (tmp_path / "US_PREMARKET_2026-05-29.json").write_text(json.dumps(raw))
        return load_report(tmp_path, today="2026-05-29", log_path=tmp_path / "log.jsonl", now=_NOW)

    def test_includes_header_and_counts(self, tmp_path):
        report = self._report(tmp_path)
        msg = format_load_report(report, "2026-05-29")
        assert "2026-05-29" in msg
        assert "유효 파일 1개" in msg
        assert "후보 2개" in msg

    def test_includes_top_symbols(self, tmp_path):
        report = self._report(tmp_path)
        msg = format_load_report(report, "2026-05-29")
        assert "NVDA" in msg
        assert "META" in msg

    def test_empty_report(self):
        msg = format_load_report(LoadReport(), "2026-05-29")
        assert "유효 파일 0개" in msg

    def test_rejection_reasons_shown(self):
        report = LoadReport(
            accepted=[],
            rejected=[RejectedFile(filename="KR_INTRADAY_2026-05-29.json", reason="expired: ...")],
        )
        msg = format_load_report(report, "2026-05-29")
        assert "제외" in msg
        assert "KR_INTRADAY_2026-05-29.json" in msg
        assert "expired" in msg
