"""Tests for the live trading runtime boot (stockbot/app/runtime/live_boot.py)."""
from __future__ import annotations

import httpx
import pytest

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.run_mode import SENTINEL_NAME, RunMode
from stockbot.shared.kis.config import KisConfigError
from stockbot.shared.utils.env_loader import Settings

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"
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
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_LEDGER_DIR": str(tmp_path / "logs"),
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


def test_boot_counterfactual_mode_routes_to_disjoint_partition(tmp_path):
    """D0-S1: mode=COUNTERFACTUAL → counterfactual-stamped run_id + 물리 disjoint 파티션(observe
    faithful-shadow 의 trade_events 가 paper 원장과 절대 같은 경로에 닿지 않게 — V2 dual-ledger 死 방화벽).
    config 는 여전히 paper(read-only) — mode 는 run_id stamp + 파티션만 바꾼다."""
    http = _http()
    rt = build_live_runtime(
        _settings(tmp_path), now_iso=NOW, nonce="ab12", http=http,
        mode=RunMode.COUNTERFACTUAL,
    )
    with http:
        assert rt.mode is RunMode.COUNTERFACTUAL
        assert rt.run_id == "counterfactual-20260529060000-ab12"
        assert rt.partition.state_dir == tmp_path / "state" / "counterfactual"
        assert rt.partition.log_dir == tmp_path / "logs" / "counterfactual"
        assert (rt.partition.state_dir / SENTINEL_NAME).exists()
        # paper 파티션은 생성조차 되지 않음(물리 disjoint·교차오염 0)
        assert not (tmp_path / "logs" / "paper").exists()


def test_boot_default_mode_is_paper_byte_identical(tmp_path):
    """mode 미지정 = PAPER(order_loop 부팅 byte-identical 보존 — 기존 호출부 무변경)."""
    rt, http = _build(tmp_path)
    with http:
        assert rt.mode is RunMode.PAPER
        assert rt.run_id.startswith("paper-")


def test_boot_provenance_account_hashed(tmp_path):
    rt, http = _build(tmp_path)
    with http:
        prov = rt.run_context.to_dict()
        assert prov["broker"] == "kis_paper"
        assert prov["market"] == "KR"
        assert prov["source"] == "orchestrator"
        assert prov["run_id"] == rt.run_id
        assert ACCT not in prov["account_hash"]


def test_boot_market_defaults_kr_when_env_unset(tmp_path):
    # R6-D: TRADER_MARKET unset -> "KR" (byte-identical to the pre-env literal).
    rt, http = _build(tmp_path)
    with http:
        assert rt.run_context.to_dict()["market"] == "KR"


def test_boot_market_from_trader_market_env(tmp_path):
    # R6-D: env-driven home market (run_context market system = KR|US) so us_flow can boot
    # the same runtime.
    rt, http = _build(tmp_path, TRADER_MARKET="US")
    with http:
        assert rt.run_context.to_dict()["market"] == "US"


def test_redacted_summary_has_no_secret(tmp_path):
    rt, http = _build(tmp_path)
    with http:
        blob = str(rt.redacted())
        assert rt.config.app_key not in blob
        assert rt.config.app_secret not in blob
        assert ACCT not in blob
        assert "paper-20260529060000-ab12" in blob


def test_boot_prod_routes_to_live_partition(tmp_path):
    """S4 F5 (honest rewrite — was ``test_boot_refuses_non_paper``, which only "passed" because the
    prod env kept a paper URL): a prod env with a matching prod URL boots into the PHYSICALLY
    disjoint LIVE partition — run_id ``live-*``, broker ``kis``, state/log under ``<root>/live/`` —
    never the paper store (S2-1 firewall). The two live gates are a downstream KisOrderClient
    concern, not build_live_runtime's."""
    http = _http()
    rt = build_live_runtime(
        _settings(tmp_path, KIS_ENV="prod", KIS_BASE_URL=PROD_URL),
        now_iso=NOW, nonce="ab12", http=http, mode=RunMode.LIVE,
    )
    with http:
        assert rt.mode is RunMode.LIVE
        assert rt.run_id == "live-20260529060000-ab12"
        assert rt.partition.state_dir == tmp_path / "state" / "live"
        assert rt.partition.log_dir == tmp_path / "logs" / "live"
        assert rt.run_context.to_dict()["broker"] == "kis"
        # paper partition is never even created — physically disjoint (no cross-mode bleed)
        assert not (tmp_path / "state" / "paper").exists()
        assert not (tmp_path / "logs" / "paper").exists()


def test_boot_refuses_prod_url_mismatch(tmp_path):
    """env↔URL consistency stays fail-closed BOTH ways: a prod env carrying a paper base URL is
    refused (KisConfigError), so a misconfigured prod run cannot silently boot on the paper host."""
    http = _http()
    with http, pytest.raises(KisConfigError):
        build_live_runtime(
            _settings(tmp_path, KIS_ENV="prod"),  # base URL stays PAPER_URL → mismatch
            now_iso=NOW, nonce="x", http=http, mode=RunMode.LIVE,
        )


def test_boot_idempotent_same_mode(tmp_path):
    # Re-booting the same mode partition must not fail (sentinel matches).
    rt1, h1 = _build(tmp_path)
    with h1:
        pass
    rt2, h2 = _build(tmp_path)
    with h2:
        assert rt2.partition.state_dir == rt1.partition.state_dir


def test_boot_asserts_run_id_mode_matches_partition(tmp_path, monkeypatch):
    """Fix G: build_live_runtime asserts the run_id's embedded mode equals the secured partition's
    mode BEFORE any write (the record-level half of the mode firewall). If make_run_id and
    resolve_partition ever derive different modes, boot fails closed rather than risk a cross-mode
    record landing in this partition."""
    import stockbot.app.runtime.live_boot as lb
    from stockbot.app.runtime.run_mode import RunMode, RunModeError, make_run_id

    # Force the run_id to be COUNTERFACTUAL-stamped while the partition stays PAPER (a simulated
    # derivation drift). The wired assert_run_id_mode must catch the mismatch.
    monkeypatch.setattr(
        lb, "make_run_id",
        lambda mode, stamp, nonce: make_run_id(RunMode.COUNTERFACTUAL, stamp, nonce),
    )
    http = _http()
    with http, pytest.raises(RunModeError):
        build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)


def test_boot_attaches_rate_limiter_disabled_by_default(tmp_path):
    """P2-4: boot attaches a per-process limiter; the proactive cap is OFF unless
    KIS_CALLS_PER_SEC is set (guards against silent regression to legacy no-throttle)."""
    from stockbot.shared.kis.rate_limiter import KisRateLimiter

    rt, http = _build(tmp_path)
    with http:
        assert isinstance(rt.rate_limiter, KisRateLimiter)
        assert rt.rate_limiter.proactive_cap_enabled is False


def test_boot_wires_kis_calls_per_sec(tmp_path):
    """KIS_CALLS_PER_SEC enables the proactive cap (env is actually read at boot)."""
    rt, http = _build(tmp_path, KIS_CALLS_PER_SEC="4")
    with http:
        assert rt.rate_limiter.proactive_cap_enabled is True


def test_boot_below_floor_cap_disabled(tmp_path):
    """A below-floor KIS_CALLS_PER_SEC is treated as misconfig -> cap disabled (safe)."""
    rt, http = _build(tmp_path, KIS_CALLS_PER_SEC="0.01")
    with http:
        assert rt.rate_limiter.proactive_cap_enabled is False
