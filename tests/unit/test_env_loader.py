"""Tests for common/utils/env_loader.py — including boot guards."""
from pathlib import Path

import pytest

from common.utils.env_loader import (
    BootGuardError,
    DiscordEnvGuard,
    EnvLoadError,
    TraderEnvGuard,
    load_env,
)

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------

def _write_env(tmp_path, lines: list[str]) -> Path:
    p = tmp_path / "test.env"
    p.write_text("\n".join(lines) + "\n")
    return p


# ---------------------------------------------------------------------------
# load_env parsing
# ---------------------------------------------------------------------------

class TestLoadEnv:
    def test_basic_parse(self, tmp_path):
        p = _write_env(tmp_path, ["FOO=bar", "NUM=42"])
        s = load_env(p)
        assert s.get("FOO") == "bar"
        assert s.get("NUM") == "42"

    def test_strips_double_quotes(self, tmp_path):
        p = _write_env(tmp_path, ['TOKEN="abc123"'])
        s = load_env(p)
        assert s.get("TOKEN") == "abc123"

    def test_strips_single_quotes(self, tmp_path):
        p = _write_env(tmp_path, ["TOKEN='abc123'"])
        s = load_env(p)
        assert s.get("TOKEN") == "abc123"

    def test_comments_ignored(self, tmp_path):
        p = _write_env(tmp_path, ["# comment", "FOO=bar"])
        s = load_env(p)
        assert s.get("FOO") == "bar"
        assert not s.has("# comment")

    def test_blank_lines_ignored(self, tmp_path):
        p = _write_env(tmp_path, ["", "FOO=bar", ""])
        s = load_env(p)
        assert s.get("FOO") == "bar"

    def test_missing_file_raises(self, tmp_path):
        with pytest.raises(EnvLoadError, match="not found"):
            load_env(tmp_path / "missing.env")

    def test_missing_equals_raises(self, tmp_path):
        p = _write_env(tmp_path, ["BADLINE"])
        with pytest.raises(EnvLoadError, match="missing '='"):
            load_env(p)

    def test_empty_key_raises(self, tmp_path):
        p = _write_env(tmp_path, ["=value"])
        with pytest.raises(EnvLoadError, match="empty key"):
            load_env(p)

    def test_value_with_equals_sign(self, tmp_path):
        p = _write_env(tmp_path, ["URL=https://host:9443/path?a=b"])
        s = load_env(p)
        assert s.get("URL") == "https://host:9443/path?a=b"

    def test_require_present(self, tmp_path):
        p = _write_env(tmp_path, ["TOKEN=secret"])
        s = load_env(p)
        assert s.require("TOKEN") == "secret"

    def test_require_missing_raises(self, tmp_path):
        p = _write_env(tmp_path, ["FOO=bar"])
        s = load_env(p)
        with pytest.raises(EnvLoadError, match="TOKEN"):
            s.require("TOKEN")

    def test_get_int(self, tmp_path):
        p = _write_env(tmp_path, ["N=10"])
        s = load_env(p)
        assert s.get_int("N", 0) == 10

    def test_get_int_default(self, tmp_path):
        p = _write_env(tmp_path, [])
        s = load_env(p)
        assert s.get_int("MISSING", 99) == 99

    def test_get_int_invalid_raises(self, tmp_path):
        p = _write_env(tmp_path, ["N=notanint"])
        s = load_env(p)
        with pytest.raises(EnvLoadError, match="must be int"):
            s.get_int("N", 0)

    def test_get_bool_true_variants(self, tmp_path):
        for val in ("true", "TRUE", "1", "YES", "ON"):
            p = _write_env(tmp_path, [f"FLAG={val}"])
            s = load_env(p)
            assert s.get_bool("FLAG") is True, val

    def test_get_bool_false_variants(self, tmp_path):
        for val in ("false", "FALSE", "0", "no", "off"):
            p = _write_env(tmp_path, [f"FLAG={val}"])
            s = load_env(p)
            assert s.get_bool("FLAG") is False, val

    def test_contains(self, tmp_path):
        p = _write_env(tmp_path, ["FOO=bar"])
        s = load_env(p)
        assert "FOO" in s
        assert "MISSING" not in s


# ---------------------------------------------------------------------------
# DiscordEnvGuard
# ---------------------------------------------------------------------------

class TestDiscordEnvGuard:
    def test_clean_env_passes(self, tmp_path):
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "SCAN_INTERVAL_SEC=300",
        ])
        s = load_env(p)
        DiscordEnvGuard.check(s)  # should not raise

    @pytest.mark.parametrize("key", [
        "KIS_APP_KEY", "KIS_APP_SECRET", "KIS_ACCOUNT_NO",
    ])
    def test_kis_key_rejected(self, tmp_path, key):
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            f"{key}=should-not-be-here",
        ])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="KIS"):
            DiscordEnvGuard.check(s)

    def test_enable_trading_true_rejected(self, tmp_path):
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "ENABLE_TRADING=true",
        ])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="ENABLE_TRADING"):
            DiscordEnvGuard.check(s)

    def test_enable_trading_false_passes(self, tmp_path):
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "ENABLE_TRADING=false",
        ])
        s = load_env(p)
        DiscordEnvGuard.check(s)  # should not raise


# ---------------------------------------------------------------------------
# TraderEnvGuard
# ---------------------------------------------------------------------------

class TestTraderEnvGuard:
    def test_paper_env_passes(self, tmp_path):
        p = _write_env(tmp_path, [
            "KIS_ENV=paper",
            "KIS_BASE_URL=https://openapivts.koreainvestment.com:29443",
            "ENABLE_TRADING=false",
        ])
        s = load_env(p)
        TraderEnvGuard.check(s)

    def test_prod_trading_disabled_passes(self, tmp_path):
        p = _write_env(tmp_path, [
            "KIS_ENV=prod",
            "KIS_BASE_URL=https://openapi.koreainvestment.com:9443",
            "ENABLE_TRADING=false",
        ])
        s = load_env(p)
        TraderEnvGuard.check(s)

    def test_prod_trading_enabled_with_confirm_passes(self, tmp_path):
        p = _write_env(tmp_path, [
            "KIS_ENV=prod",
            "ENABLE_TRADING=true",
            "CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND",
        ])
        s = load_env(p)
        TraderEnvGuard.check(s)

    def test_prod_trading_enabled_without_confirm_raises(self, tmp_path):
        p = _write_env(tmp_path, [
            "KIS_ENV=prod",
            "ENABLE_TRADING=true",
        ])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="CONFIRM_LIVE_TRADING"):
            TraderEnvGuard.check(s)

    def test_prod_trading_enabled_wrong_confirm_raises(self, tmp_path):
        p = _write_env(tmp_path, [
            "KIS_ENV=prod",
            "ENABLE_TRADING=true",
            "CONFIRM_LIVE_TRADING=yes",
        ])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="CONFIRM_LIVE_TRADING"):
            TraderEnvGuard.check(s)

    def test_invalid_kis_env_raises(self, tmp_path):
        p = _write_env(tmp_path, ["KIS_ENV=staging"])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="KIS_ENV"):
            TraderEnvGuard.check(s)

    def test_missing_kis_env_raises(self, tmp_path):
        p = _write_env(tmp_path, ["ENABLE_TRADING=false"])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="KIS_ENV"):
            TraderEnvGuard.check(s)

    def test_paper_env_with_prod_url_raises(self, tmp_path):
        p = _write_env(tmp_path, [
            "KIS_ENV=paper",
            "KIS_BASE_URL=https://openapi.koreainvestment.com:9443",
            "ENABLE_TRADING=false",
        ])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="prod"):
            TraderEnvGuard.check(s)
