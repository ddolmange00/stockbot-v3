"""Tests for engine/shared/utils/env_loader.py — including boot guards."""
from pathlib import Path

import pytest
from trade.shared.utils.env_loader import (
    BootGuardError,
    DiscordEnvGuard,
    EnvLoadError,
    SurfaceEnvGuard,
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

    def test_quoted_value_with_inline_comment(self, tmp_path):
        # V2-ported analyst keys carry an inline comment after the quoted value.
        p = _write_env(tmp_path, ['DART_API_KEY="abcdef0123"  # 발급키(40자리)'])
        s = load_env(p)
        assert s.get("DART_API_KEY") == "abcdef0123"

    def test_unquoted_value_with_inline_comment(self, tmp_path):
        p = _write_env(tmp_path, ["BOK_API_KEY=ZZZ999  # 한국은행 키"])
        s = load_env(p)
        assert s.get("BOK_API_KEY") == "ZZZ999"

    def test_hash_inside_quotes_preserved(self, tmp_path):
        # '#' inside quotes is part of the value, not a comment.
        p = _write_env(tmp_path, ['PW="a#b#c"'])
        s = load_env(p)
        assert s.get("PW") == "a#b#c"

    def test_hash_without_space_is_not_comment(self, tmp_path):
        # No preceding whitespace → '#' stays (secrets may contain '#').
        p = _write_env(tmp_path, ["TOKEN=abc#def"])
        s = load_env(p)
        assert s.get("TOKEN") == "abc#def"

    def test_url_fragment_hash_preserved(self, tmp_path):
        p = _write_env(tmp_path, ["URL=https://host/path#frag"])
        s = load_env(p)
        assert s.get("URL") == "https://host/path#frag"

    def test_unmatched_opening_quote_raises(self, tmp_path):
        # malformed value must fail loud, not silently recover (boot-guard input)
        p = _write_env(tmp_path, ['ENABLE_TRADING="true  # x'])
        with pytest.raises(EnvLoadError, match="unmatched opening quote"):
            load_env(p)

    def test_text_after_closing_quote_raises(self, tmp_path):
        p = _write_env(tmp_path, ['KEY="a"b"'])
        with pytest.raises(EnvLoadError, match="after closing quote"):
            load_env(p)

    def test_hash_flush_against_close_quote_raises(self, tmp_path):
        # '#' must be whitespace-introduced to be a comment, even after a quote
        p = _write_env(tmp_path, ['KEY="a"#x'])
        with pytest.raises(EnvLoadError, match="after closing quote"):
            load_env(p)

    def test_garbage_after_quote_space_raises(self, tmp_path):
        p = _write_env(tmp_path, ['KEY="a" garbage'])
        with pytest.raises(EnvLoadError, match="after closing quote"):
            load_env(p)

    def test_missing_equals_error_does_not_echo_line(self, tmp_path):
        # a malformed line could look like a secret; error must not echo it
        p = _write_env(tmp_path, ["SECRETLOOKINGLINE"])
        with pytest.raises(EnvLoadError) as ei:
            load_env(p)
        assert "SECRETLOOKINGLINE" not in str(ei.value)
        assert "missing '='" in str(ei.value)

    def test_recognized_true_false(self, tmp_path):
        p = _write_env(tmp_path, ["A=true", "B=false", "C=ON", "D=0"])
        s = load_env(p)
        assert s.get_bool("A") is True
        assert s.get_bool("B") is False
        assert s.get_bool("C") is True
        assert s.get_bool("D") is False

    def test_absent_or_empty_uses_default(self, tmp_path):
        p = _write_env(tmp_path, ["E="])
        s = load_env(p)
        assert s.get_bool("E", default=True) is True       # empty → default
        assert s.get_bool("MISSING", default=False) is False

    def test_unrecognized_bool_fails_closed(self, tmp_path):
        # a typo'd ENABLE_TRADING must NOT silently become False
        p = _write_env(tmp_path, ["ENABLE_TRADING=ture"])
        s = load_env(p)
        with pytest.raises(EnvLoadError, match="must be a boolean"):
            s.get_bool("ENABLE_TRADING")

    def test_inline_comment_bool_still_true(self, tmp_path):
        p = _write_env(tmp_path, ["ENABLE_TRADING=true  # turn on"])
        s = load_env(p)
        assert s.get_bool("ENABLE_TRADING") is True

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

    def test_account_no_rejected(self, tmp_path):
        # CANO is the structural firewall — it unlocks balance/orders, so it stays
        # hard-blocked even after the read-only relaxation.
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "KIS_ACCOUNT_NO=12345678",
        ])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="account"):
            DiscordEnvGuard.check(s)

    @pytest.mark.parametrize("key", ["KIS_APP_KEY", "KIS_APP_SECRET"])
    def test_readonly_app_key_allowed(self, tmp_path, key):
        # Phase 1-B relaxation: a quote-only app key/secret is permitted (scanner
        # needs live KR quotes). Without a CANO it cannot trade.
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            f"{key}=read-only-quote-key",
        ])
        s = load_env(p)
        DiscordEnvGuard.check(s)  # should not raise

    def test_app_key_secret_without_account_passes(self, tmp_path):
        # The intended discord shape: app key + secret, NO account number.
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "KIS_APP_KEY=key",
            "KIS_APP_SECRET=secret",
            "KIS_BASE_URL=https://openapi.koreainvestment.com:9443",
        ])
        s = load_env(p)
        DiscordEnvGuard.check(s)  # should not raise

    def test_app_key_with_account_still_rejected(self, tmp_path):
        # Even alongside a valid read-only key, an account number is rejected.
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "KIS_APP_KEY=key",
            "KIS_APP_SECRET=secret",
            "KIS_ACCOUNT_NO=12345678",
        ])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="account"):
            DiscordEnvGuard.check(s)

    def test_analysis_keys_allowed(self, tmp_path):
        # DART / BOK / Naver analysis keys were never KIS-scoped and must pass.
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "DART_API_KEY=dart",
            "BOK_API_KEY=bok",
            "NAVER_CLIENT_ID=nid",
            "NAVER_CLIENT_SECRET=nsecret",
        ])
        s = load_env(p)
        DiscordEnvGuard.check(s)  # should not raise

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
# SurfaceEnvGuard (keyless operational surface — stricter than DiscordEnvGuard)
# ---------------------------------------------------------------------------

class TestSurfaceEnvGuard:
    def test_clean_keyless_env_passes(self, tmp_path):
        # The intended surface shape: a bot/telegram token + display config, NO KIS env at all.
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "TELEGRAM_BOT_TOKEN=ttok",
            "DATA_OBSERVE_DIR=data/observe",
        ])
        s = load_env(p)
        SurfaceEnvGuard.check(s)  # should not raise

    def test_analysis_keys_allowed(self, tmp_path):
        # Non-KIS analysis keys are not the surface's concern; only KIS_* is forbidden.
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "DART_API_KEY=dart",
            "NAVER_CLIENT_ID=nid",
        ])
        s = load_env(p)
        SurfaceEnvGuard.check(s)  # should not raise

    @pytest.mark.parametrize(
        "key",
        [
            "KIS_APP_KEY",
            "KIS_APP_SECRET",
            "KIS_ACCOUNT_NO",
            "KIS_QUOTE_APP_KEY",
            "KIS_QUOTE_APP_SECRET",
            "KIS_ENV",
            "KIS_BASE_URL",
        ],
    )
    def test_any_kis_key_rejected(self, tmp_path, key):
        # Unlike DiscordEnvGuard (which permitted a read-only quote key), the keyless surface rejects
        # the WHOLE KIS namespace — it has no scan/quote capability, so any KIS_* is a misconfig.
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            f"{key}=whatever",
        ])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="KEYLESS"):
            SurfaceEnvGuard.check(s)

    def test_reject_message_lists_offending_key(self, tmp_path):
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "KIS_QUOTE_APP_KEY=q",
        ])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="KIS_QUOTE_APP_KEY"):
            SurfaceEnvGuard.check(s)

    def test_enable_trading_true_rejected(self, tmp_path):
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "ENABLE_TRADING=true",
        ])
        s = load_env(p)
        with pytest.raises(BootGuardError, match="ENABLE_TRADING"):
            SurfaceEnvGuard.check(s)

    def test_enable_trading_false_passes(self, tmp_path):
        p = _write_env(tmp_path, [
            "DISCORD_TOKEN=tok",
            "ENABLE_TRADING=false",
        ])
        s = load_env(p)
        SurfaceEnvGuard.check(s)  # should not raise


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
