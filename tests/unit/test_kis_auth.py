"""Tests for the KIS token manager (v3_trader/execution/kis_auth.py).

Uses httpx.MockTransport for deterministic issuance and a stepped fake clock for
expiry/cooldown. No real network, no real credentials.
"""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

import httpx
import pytest

from v3_trader.execution.kis_auth import KisAuthError, KisTokenManager, _fingerprint
from v3_trader.execution.kis_config import PAPER_TR_IDS, KisConfig

BASE = "https://openapivts.koreainvestment.com:29443"


def _config(app_key="k" * 36, app_secret="s" * 180):
    return KisConfig(
        env="paper",
        base_url=BASE,
        app_key=app_key,
        app_secret=app_secret,
        account_no="12345678",
        account_pd="01",
        tr_ids=PAPER_TR_IDS,
        enable_trading=False,
    )


class _Clock:
    def __init__(self, start: datetime):
        self.now = start

    def __call__(self) -> datetime:
        return self.now

    def advance(self, seconds: float):
        self.now += timedelta(seconds=seconds)


def _transport(responses):
    """responses: list of dicts -> JSON 200, or (status, dict) tuples."""
    calls = {"n": 0}

    def handler(request: httpx.Request) -> httpx.Response:
        idx = min(calls["n"], len(responses) - 1)
        calls["n"] += 1
        item = responses[idx]
        if isinstance(item, tuple):
            status, body = item
        else:
            status, body = 200, item
        return httpx.Response(status, json=body)

    return httpx.MockTransport(handler), calls


def _ok_body(token="tok-abc", expires_in=86400):
    return {"access_token": token, "token_type": "Bearer", "expires_in": expires_in}


def test_issue_and_cache_in_memory():
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    transport, calls = _transport([_ok_body()])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock)
        assert mgr.token() == "tok-abc"
        # second call within validity -> no new HTTP request
        assert mgr.token() == "tok-abc"
    assert calls["n"] == 1


def test_refresh_after_expiry():
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    transport, calls = _transport([_ok_body(token="t1"), _ok_body(token="t2")])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock, refresh_margin_sec=600)
        assert mgr.token() == "t1"
        # advance past (expires_in - margin) = 86400 - 600 = 85800s
        clock.advance(85801)
        assert mgr.token() == "t2"
    assert calls["n"] == 2


def test_cache_file_reused_without_http(tmp_path):
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    cache = tmp_path / "tok.json"
    transport, _calls = _transport([_ok_body(token="cached")])
    with httpx.Client(transport=transport) as http:
        mgr1 = KisTokenManager(_config(), http, now_fn=clock, cache_path=cache)
        assert mgr1.token() == "cached"
    # fresh manager, same cache, no in-memory token -> loads from disk, no HTTP
    transport2, calls2 = _transport([(500, {"msg_cd": "BOOM"})])
    with httpx.Client(transport=transport2) as http2:
        mgr2 = KisTokenManager(_config(), http2, now_fn=clock, cache_path=cache)
        assert mgr2.token() == "cached"
    assert calls2["n"] == 0


def test_cache_fingerprint_mismatch_ignored(tmp_path):
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    cache = tmp_path / "tok.json"
    # seed cache with a token bound to different credentials
    from common.utils.atomic_json import write_json
    write_json(cache, {
        "fingerprint": _fingerprint("other", "creds"),
        "access_token": "stale",
        "expires_at_iso": (clock.now + timedelta(hours=10)).isoformat(),
    })
    transport, calls = _transport([_ok_body(token="fresh")])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock, cache_path=cache)
        assert mgr.token() == "fresh"  # mismatch -> ignored, reissued
    assert calls["n"] == 1


def test_token_cache_path_keyed_by_env_and_fingerprint(tmp_path):
    """The cache filename includes the credential fingerprint, so DIFFERENT app keys
    use SEPARATE files (no cross-credential thrash) and the SAME key shares one file."""
    from common.kis.auth import _fingerprint, token_cache_path

    p1 = token_cache_path(tmp_path, "paper", "keyA", "secA")
    p2 = token_cache_path(tmp_path, "paper", "keyB", "secB")  # different creds
    p1_again = token_cache_path(tmp_path, "paper", "keyA", "secA")  # same creds
    assert p1 != p2                       # different keys -> different files
    assert p1 == p1_again                 # same key -> one shared file
    assert _fingerprint("keyA", "secA") in p1.name
    assert "keyA" not in str(p1) and "secA" not in str(p1)  # secret never in the path


def test_corrupt_cache_treated_as_miss_and_reissues(tmp_path):
    """A truncated/garbage cache file is a MISS, not a crash (Codex /codex-safety MAJOR).

    Enabling the disk cache (P2-3) must not let a damaged file take down a live auth probe.
    """
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    cache = tmp_path / "tok.json"
    cache.write_text("{not valid json")  # corrupt / partial write
    transport, calls = _transport([_ok_body(token="reissued")])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock, cache_path=cache)
        assert mgr.token() == "reissued"  # corrupt cache ignored, reissued via HTTP
    assert calls["n"] == 1


def test_persist_failure_returns_in_memory_token(tmp_path):
    """A token-cache WRITE failure must not turn a freshly issued token into an auth
    failure (Codex /codex-safety MAJOR). cache parent is a regular file → write raises
    AtomicWriteError → best-effort persist swallows it and returns the in-memory token."""
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    blocker = tmp_path / "blocked"
    blocker.write_text("i am a file, not a dir")
    cache = blocker / "tok.json"  # parent is a file -> mkdir/write fails
    transport, calls = _transport([_ok_body(token="tok-abc")])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock, cache_path=cache)
        assert mgr.token() == "tok-abc"  # issued + returned despite persist failure
    assert calls["n"] == 1
    assert not cache.exists()  # nothing was persisted


def test_cooldown_blocks_reissue_without_valid_token():
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    # first issue ok but already expired (expires_in tiny), forcing reissue need
    transport, _ = _transport([_ok_body(token="t1", expires_in=0), _ok_body(token="t2")])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock, refresh_margin_sec=0,
                              reissue_cooldown_sec=60)
        assert mgr.token() == "t1"
        clock.advance(1)  # token expired (expires_in=0), but within cooldown
        with pytest.raises(KisAuthError):
            mgr.token()


def test_http_error_no_secret_leak():
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    cfg = _config(app_key="SECRETKEY123", app_secret="SECRETSECRET")
    transport, _ = _transport([(403, {"msg_cd": "EGW00103", "msg1": "invalid"})])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(cfg, http, now_fn=clock)
        with pytest.raises(KisAuthError) as ei:
            mgr.token()
    msg = str(ei.value)
    assert "SECRETKEY123" not in msg
    assert "SECRETSECRET" not in msg
    assert "EGW00103" in msg  # diagnostic code is fine


def test_missing_access_token_raises():
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    transport, _ = _transport([{"msg_cd": "EGW00999", "msg1": "no token"}])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock)
        with pytest.raises(KisAuthError):
            mgr.token()


def test_non_object_token_body_raises_kisautherror():
    """Codex order-path #5-adjacent: a 200 token body that is a JSON array/scalar (not the
    envelope object) must raise KisAuthError — NOT AttributeError on payload.get — so a
    force-refresh during an order submit converges on the graceful (KisApiError, KisAuthError)
    submit guard instead of escaping and crashing the live loop after durable state is written.
    (At the AUTH PROBE, BEFORE any durable write, the same KisAuthError stays fail-loud.)"""
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    transport, _ = _transport([["not", "an", "object"]])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock)
        with pytest.raises(KisAuthError):
            mgr.token()
