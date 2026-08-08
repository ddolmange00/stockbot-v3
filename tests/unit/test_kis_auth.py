"""Tests for the KIS token manager (trade/shared/kis/auth.py).

Uses httpx.MockTransport for deterministic issuance and a stepped fake clock for
expiry/cooldown. No real network, no real credentials.
"""
from __future__ import annotations

import json
import os
from datetime import UTC, datetime, timedelta

import httpx
import pytest
from trade.shared.kis.auth import KisAuthError, KisTokenManager, _fingerprint
from trade.shared.kis.config import PAPER_TR_IDS, KisConfig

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
    from trade.shared.utils.atomic_json import write_json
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


def test_persisted_token_cache_is_0600(tmp_path):
    """SH-6.5: 발급된 토큰이 디스크에 영속될 때 파일은 0600(비밀 at-rest 보호).

    캐시 파일엔 access_token(Bearer 비밀)이 들어간다 — group/other 가 읽으면 계정 탈취.
    _persist_cache → write_json(mkstemp 0600) 경로를 E2E 로 잠근다(atomic_json 회귀와 이중 방어)."""
    import stat

    if os.name == "nt":
        pytest.skip("Windows ACLs do not expose POSIX 0600 mode bits")

    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    cache = tmp_path / "kis_token.paper.fp.json"
    transport, calls = _transport([_ok_body(token="secret-bearer")])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock, cache_path=cache)
        assert mgr.token() == "secret-bearer"   # 발급 → _persist_cache 로 디스크 기록
    assert calls["n"] == 1                        # 실제 HTTP 발급이 일어났는지(캐시 히트 아님)
    assert cache.exists()                        # 실제 영속됐는지 확인(테스트 무의미화 방지)
    mode = stat.S_IMODE(os.stat(cache).st_mode)
    assert mode == 0o600, f"token cache must be 0600, got {oct(mode)}"
    assert not (mode & (stat.S_IRGRP | stat.S_IROTH))  # group/other 읽기 불가


def test_token_cache_path_keyed_by_env_and_fingerprint(tmp_path):
    """The cache filename includes the credential fingerprint, so DIFFERENT app keys
    use SEPARATE files (no cross-credential thrash) and the SAME key shares one file."""
    from trade.shared.kis.auth import _fingerprint, token_cache_path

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


# --------------------------------------------------------------------------------------
# 2026-06-13 09:00 boot-storm root fix — cross-process single-flight + cooldown-wait.
# 실측(6/12): observe/order가 같은 초 부팅 → 동시 발급 → KIS 1/min 제한 → order 403 →
# supervisor 2/4/8/16s 재시작이 전부 60s cooldown 안 → 5크래시 → 영구 halt(38초).
# --------------------------------------------------------------------------------------


def _write_cache(cache, token, expires_at, app_key="k" * 36, app_secret="s" * 180):
    """A valid cache file as another process's KisTokenManager would persist it."""
    cache.parent.mkdir(parents=True, exist_ok=True)
    cache.write_text(json.dumps({
        "fingerprint": _fingerprint(app_key, app_secret),
        "access_token": token,
        "expires_at_iso": expires_at.isoformat(),
    }))


def test_concurrent_issuance_single_flight_one_post(tmp_path):
    """Two managers (two 'processes') sharing one cache: both cold-miss and call token()
    CONCURRENTLY. The flock single-flight must produce EXACTLY ONE issuance POST — the loser
    waits on the lock, re-checks the cache, and adopts the winner's token (the 09:00
    observe/order collision, fixed: no 403, no crash)."""
    import threading
    import time as time_mod

    cache = tmp_path / "tok.json"
    calls = {"n": 0}

    def handler(request: httpx.Request) -> httpx.Response:
        calls["n"] += 1
        time_mod.sleep(0.25)  # widen the race window: the loser MUST hit the lock while we issue
        return httpx.Response(200, json=_ok_body(token="winner-token"))

    transport = httpx.MockTransport(handler)
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    with httpx.Client(transport=transport) as http1, httpx.Client(transport=transport) as http2:
        m1 = KisTokenManager(_config(), http1, now_fn=clock, cache_path=cache)
        m2 = KisTokenManager(_config(), http2, now_fn=clock, cache_path=cache)
        results: dict[str, str] = {}
        barrier = threading.Barrier(2)

        def run(name, mgr):
            barrier.wait()
            results[name] = mgr.token()

        t1 = threading.Thread(target=run, args=("a", m1))
        t2 = threading.Thread(target=run, args=("b", m2))
        t1.start()
        t2.start()
        t1.join()
        t2.join()

    assert calls["n"] == 1  # single flight: exactly one POST for the whole cohort
    assert results["a"] == "winner-token" and results["b"] == "winner-token"


def test_cooldown_waits_and_retries_with_cache_path(tmp_path):
    """With a shared cache wired, a cooldown that previously raised immediately now WAITS the
    remainder (bounded) and retries — a transient 403 self-heals in <=cooldown instead of
    feeding the supervisor restart storm into a permanent halt."""
    cache = tmp_path / "tok.json"
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    sleeps: list[float] = []

    def fake_sleep(sec: float) -> None:
        sleeps.append(sec)
        clock.advance(sec)  # the wall clock moves while we sleep

    transport, calls = _transport([(403, {"msg_cd": "EGW00133"}), _ok_body(token="t-recovered")])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(
            _config(), http, now_fn=clock, cache_path=cache,
            reissue_cooldown_sec=60, sleep_fn=fake_sleep,
        )
        with pytest.raises(KisAuthError):  # first attempt: rate-limited 403, loud
            mgr.token()
        clock.advance(2)  # supervisor-style quick restart, still inside the 60s cooldown
        assert mgr.token() == "t-recovered"  # waited ~58s, then reissued — no raise
    assert calls["n"] == 2
    assert sleeps and 50 <= sleeps[0] <= 60  # waited the cooldown REMAINDER, not a fixed 60


def test_cooldown_wait_adopts_cache_written_meanwhile(tmp_path):
    """If ANOTHER process issues while we wait out the cooldown, the post-wait cache re-check
    adopts its token — no second POST at all."""
    cache = tmp_path / "tok.json"
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))

    def sleep_and_let_other_process_win(sec: float) -> None:
        clock.advance(sec)
        _write_cache(cache, "other-proc-token", clock.now + timedelta(hours=23))

    transport, calls = _transport([(403, {"msg_cd": "EGW00133"}), _ok_body(token="never-used")])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(
            _config(), http, now_fn=clock, cache_path=cache,
            reissue_cooldown_sec=60, sleep_fn=sleep_and_let_other_process_win,
        )
        with pytest.raises(KisAuthError):
            mgr.token()
        clock.advance(1)
        assert mgr.token() == "other-proc-token"
    assert calls["n"] == 1  # the wait ended in a cache adoption, not a reissue


def test_cooldown_without_cache_path_still_raises_immediately():
    """Legacy contract preserved: with NO shared cache there is no cross-process winner to wait
    for — the cooldown raises immediately exactly as before (test_cooldown_blocks_reissue...)."""
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    transport, calls = _transport([(403, {"msg_cd": "EGW00133"}), _ok_body()])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock, reissue_cooldown_sec=60)
        with pytest.raises(KisAuthError):
            mgr.token()
        clock.advance(2)
        with pytest.raises(KisAuthError):  # still inside cooldown -> immediate raise (no wait)
            mgr.token()
    assert calls["n"] == 1


def test_force_adopts_other_process_refresh_from_cache(tmp_path):
    """force=True means the server rejected OUR token. If the cache meanwhile holds a DIFFERENT
    valid token (another process already force-refreshed), adopt it instead of double-issuing."""
    cache = tmp_path / "tok.json"
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    transport, calls = _transport([_ok_body(token="t-old"), _ok_body(token="t-mine")])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock, cache_path=cache)
        assert mgr.token() == "t-old"  # POST #1
        # another process force-refreshed and persisted a NEW token
        _write_cache(cache, "t-other", clock.now + timedelta(hours=23))
        assert mgr.token(force=True) == "t-other"  # adopted, no POST #2
    assert calls["n"] == 1


def test_force_reissues_when_cache_holds_same_rejected_token(tmp_path):
    """force=True with the cache still holding the SAME rejected token must reissue (the cache
    is stale evidence, not a fresher credential)."""
    cache = tmp_path / "tok.json"
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    transport, calls = _transport([_ok_body(token="t-rejected"), _ok_body(token="t-fresh")])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock, cache_path=cache)
        assert mgr.token() == "t-rejected"      # POST #1 (also persisted to cache)
        assert mgr.token(force=True) == "t-fresh"  # cache == rejected -> reissue, POST #2
    assert calls["n"] == 2


def test_lock_timeout_degrades_to_unlocked_issue(tmp_path):
    """A waiter that cannot acquire the issuance lock within lock_timeout_sec proceeds WITHOUT
    it (pre-fix uncoordinated behavior) — the protective loop must never deadlock on the lock."""
    from trade.shared.utils.file_lock import try_lock_exclusive

    cache = tmp_path / "tok.json"
    lock_path = tmp_path / "tok.json.lock"
    lock_path.write_text("", encoding="utf-8")
    held = open(lock_path, "a+", encoding="utf-8")  # noqa: SIM115 - held across the call
    try:
        assert try_lock_exclusive(held, nonblocking=False)  # simulate a stuck holder
        clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
        transport, calls = _transport([_ok_body(token="t-unlocked")])
        with httpx.Client(transport=transport) as http:
            mgr = KisTokenManager(
                _config(), http, now_fn=clock, cache_path=cache,
                sleep_fn=lambda _s: None, lock_timeout_sec=0.05,
            )
            assert mgr.token() == "t-unlocked"  # degraded but NOT deadlocked
        assert calls["n"] == 1
    finally:
        held.close()


def test_lock_backend_failure_degrades_to_unlocked_issue(tmp_path, monkeypatch):
    """An unavailable OS lock backend still degrades to uncoordinated issuance."""
    import trade.shared.kis.auth as auth_mod

    monkeypatch.setattr(
        auth_mod,
        "try_lock_exclusive",
        lambda *_args, **_kwargs: (_ for _ in ()).throw(OSError("lock unavailable")),
    )
    cache = tmp_path / "tok.json"
    clock = _Clock(datetime(2026, 5, 29, tzinfo=UTC))
    transport, calls = _transport([_ok_body(token="t-noflock")])
    with httpx.Client(transport=transport) as http:
        mgr = KisTokenManager(_config(), http, now_fn=clock, cache_path=cache)
        assert mgr.token() == "t-noflock"
    assert calls["n"] == 1 and cache.exists()  # issued + persisted, just without coordination
