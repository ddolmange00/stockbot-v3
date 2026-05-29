"""Tests for the live trading runtime boot (v3_trader/runtime/live_boot.py)."""
from __future__ import annotations

import httpx
import pytest

from common.utils.env_loader import Settings
from v3_trader.execution.kis_config import KisConfigError
from v3_trader.runtime.live_boot import build_live_runtime
from v3_trader.runtime.run_mode import SENTINEL_NAME, RunMode

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
NOW = "2026-05-29T06:00:00+00:00"
ACCT = "12345678"


def _settings(tmp_path, **overrides):
    base = {
        "KIS_ENV": "paper",
        "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k" * 36,
        "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": ACCT,
        "KIS_ACCOUNT_PD": "01",
        "ENABLE_TRADING": "false",
        "SHARED_STATE_DIR": str(tmp_path / "state"),
        "SHARED_LOG_DIR": str(tmp_path / "logs"),
    }
    base.update(overrides)
    base = {k: v for k, v in base.items() if v is not None}
    return Settings(base, "test")


def _http():
    # token is never called in b3-① boot; a trivial transport satisfies construction.
    return httpx.Client(transport=httpx.MockTransport(
        lambda req: httpx.Response(200, json={"access_token": "t", "expires_in": 86400})))


def _build(tmp_path, **overrides):
    http = _http()
    rt = build_live_runtime(_settings(tmp_path, **overrides), now_iso=NOW, nonce="ab12", http=http)
    return rt, http


def test_boot_produces_mode_stamped_run_id(tmp_path):
    rt, http = _build(tmp_path)
    with http:
        assert rt.run_id == "paper-20260529060000-ab12"
        assert rt.mode is RunMode.PAPER


def test_boot_secures_partition(tmp_path):
    rt, http = _build(tmp_path)
    with http:
        assert rt.partition.state_dir == tmp_path / "state" / "paper"
        assert rt.partition.log_dir == tmp_path / "logs" / "paper"
        assert (rt.partition.state_dir / SENTINEL_NAME).exists()
        assert (rt.partition.log_dir / SENTINEL_NAME).exists()


def test_boot_provenance_account_hashed(tmp_path):
    rt, http = _build(tmp_path)
    with http:
        prov = rt.run_context.to_dict()
        assert prov["broker"] == "kis_paper"
        assert prov["market"] == "KR"
        assert prov["source"] == "orchestrator"
        assert prov["run_id"] == rt.run_id
        assert ACCT not in prov["account_hash"]


def test_redacted_summary_has_no_secret(tmp_path):
    rt, http = _build(tmp_path)
    with http:
        blob = str(rt.redacted())
        assert rt.config.app_key not in blob
        assert rt.config.app_secret not in blob
        assert ACCT not in blob
        assert "paper-20260529060000-ab12" in blob


def test_boot_refuses_non_paper(tmp_path):
    http = _http()
    with http, pytest.raises(KisConfigError):
        build_live_runtime(_settings(tmp_path, KIS_ENV="prod"), now_iso=NOW, nonce="x", http=http)


def test_boot_idempotent_same_mode(tmp_path):
    # Re-booting the same mode partition must not fail (sentinel matches).
    rt1, h1 = _build(tmp_path)
    with h1:
        pass
    rt2, h2 = _build(tmp_path)
    with h2:
        assert rt2.partition.state_dir == rt1.partition.state_dir
