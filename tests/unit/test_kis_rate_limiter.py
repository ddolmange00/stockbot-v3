"""Tests for the KIS client-side rate limiter (P2-4 / P2-7) and its transport wiring.

Two layers:
  - pure limiter logic with an injected monotonic clock + sleep (deterministic).
  - transport integration via KisReadOnlyClient (acquire per HTTP attempt; the
    reactive cooldown is engaged on a KIS rate-limit code). The legacy path
    (rate_limiter=None) keeps the exact prior behaviour — covered by test_kis_client.
"""
from __future__ import annotations

import httpx
import pytest

from engine.shared.kis.rate_limiter import KisRateLimiter, parse_calls_per_sec
from v3_trader.execution.kis_auth import KisTokenManager
from v3_trader.execution.kis_client import KisReadOnlyClient
from v3_trader.execution.kis_config import PAPER_TR_IDS, KisConfig

BASE = "https://openapivts.koreainvestment.com:29443"


# -- a controllable clock: sleep advances simulated time (models wall-clock) --------


class _Clock:
    def __init__(self) -> None:
        self.t = 0.0
        self.slept: list[float] = []

    def mono(self) -> float:
        return self.t

    def sleep(self, secs: float) -> None:
        self.slept.append(secs)
        self.t += secs


def _limiter(clock: _Clock, **kw) -> KisRateLimiter:
    return KisRateLimiter(mono_fn=clock.mono, sleep_fn=clock.sleep, **kw)


# -- parse_calls_per_sec ------------------------------------------------------------


@pytest.mark.parametrize(
    "raw,expected",
    [
        (None, None), ("", None), ("   ", None), ("4", 4.0), ("2.5", 2.5),
        ("0", None), ("-1", None), ("x", None), ("nan", None), ("inf", None),
        ("0.5", 0.5),    # exactly the safety floor is allowed
        ("0.1", None),   # below floor -> disabled (would freeze protective reads)
        ("0.01", None),  # fat-finger -> disabled, never honoured
    ],
)
def test_parse_calls_per_sec(raw, expected):
    assert parse_calls_per_sec(raw) == expected


# -- pure limiter logic -------------------------------------------------------------


def test_disabled_cap_never_sleeps_but_counts():
    clock = _Clock()
    lim = _limiter(clock)  # no cap
    assert lim.proactive_cap_enabled is False
    lim.acquire()
    lim.acquire()
    assert clock.slept == []  # no throttling
    assert lim.calls_in_window(60.0) == 2  # counter still records (P2-7)


def test_proactive_cap_spaces_calls():
    clock = _Clock()
    lim = _limiter(clock, max_calls_per_sec=4.0)  # min interval 0.25s
    assert lim.proactive_cap_enabled is True
    lim.acquire()            # t=0, next allowed at 0.25
    lim.acquire()            # t=0 < 0.25 -> sleep 0.25
    assert clock.slept == [0.25]
    assert lim.calls_in_window(60.0) == 2


def test_reactive_cooldown_brakes_next_acquire():
    clock = _Clock()
    lim = _limiter(clock, cooldown_sec=2.0)  # cap off, cooldown on
    lim.note_rate_limited()  # gate -> t+2.0
    lim.acquire()            # waits out the cooldown
    assert clock.slept == [2.0]


def test_cooldown_wins_over_cap_when_later():
    clock = _Clock()
    lim = _limiter(clock, max_calls_per_sec=100.0, cooldown_sec=2.0)
    lim.note_rate_limited()  # gate to t+2 (>> the 0.01s cap interval)
    lim.acquire()
    assert clock.slept == [2.0]  # the later gate (cooldown) is honoured, not shortened


def test_zero_cooldown_is_noop():
    clock = _Clock()
    lim = _limiter(clock, cooldown_sec=0.0)
    lim.note_rate_limited()
    lim.acquire()
    assert clock.slept == []  # nothing to wait out


def test_counter_window_excludes_old_calls():
    clock = _Clock()
    lim = _limiter(clock)
    lim.acquire()            # call at t=0
    clock.t = 70.0
    lim.acquire()            # call at t=70
    assert lim.calls_in_window(60.0) == 1  # t=0 call is older than 60s -> excluded
    assert lim.calls_in_window(120.0) == 2


def test_counter_trims_beyond_retention():
    clock = _Clock()
    lim = _limiter(clock)
    lim.acquire()            # t=0
    clock.t = 130.0          # beyond _COUNTER_WINDOW_SEC (120) -> trimmed
    assert lim.calls_in_window(120.0) == 0


def test_counter_window_clamped_to_retention():
    clock = _Clock()
    lim = _limiter(clock)
    lim.acquire()            # t=0
    clock.t = 100.0
    lim.acquire()            # t=100
    # asking beyond retention (120s) is clamped, never silently widening the window
    assert lim.calls_in_window(300.0) == lim.calls_in_window(120.0) == 2


def test_repeated_rate_limit_cooldown_is_bounded():
    clock = _Clock()
    lim = _limiter(clock, cooldown_sec=2.0)
    lim.note_rate_limited()  # gate -> t+2
    lim.note_rate_limited()  # max(2, 0+2) = 2 — does NOT accumulate to 4/6
    lim.note_rate_limited()
    lim.acquire()
    assert clock.slept == [2.0]  # bounded by one cooldown, not the sum


# -- transport integration (via the read-only client) -------------------------------


def _config():
    return KisConfig(
        env="paper", base_url=BASE, app_key="SECRETKEY", app_secret="SECRETSEC",
        account_no="12345678", account_pd="01", tr_ids=PAPER_TR_IDS, enable_trading=False,
    )


def _router(routes: dict[str, list]):
    state = dict.fromkeys(routes, 0)

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86400})
        for key, seq in routes.items():
            if key in request.url.path:
                i = min(state[key], len(seq) - 1)
                state[key] += 1
                item = seq[i]
                status, body = item if isinstance(item, tuple) else (200, item)
                return httpx.Response(status, json=body)
        return httpx.Response(404, json={"rt_cd": "404", "msg_cd": "NOPATH"})

    return httpx.MockTransport(handler), state


def _balance_body(rows):
    return {"rt_cd": "0", "msg_cd": "MCA00000", "output1": rows, "output2": [{}]}


class _SpyLimiter:
    """Records the transport's calls to the limiter protocol (wiring assertions)."""

    def __init__(self) -> None:
        self.acquires = 0
        self.rate_limited = 0

    def acquire(self) -> None:
        self.acquires += 1

    def note_rate_limited(self) -> None:
        self.rate_limited += 1


def _client(transport, rate_limiter):
    cfg = _config()
    http = httpx.Client(transport=transport)
    tokens = KisTokenManager(cfg, http)
    client = KisReadOnlyClient(
        cfg, tokens, http, sleep_fn=lambda _s: None, rate_limiter=rate_limiter
    )
    return client, http


def test_transport_acquires_once_per_attempt():
    transport, _ = _router({"inquire-balance": [_balance_body([])]})
    spy = _SpyLimiter()
    client, http = _client(transport, spy)
    with http:
        client.get_balance()
    assert spy.acquires == 1          # one HTTP attempt = one acquire (token POST is separate)
    assert spy.rate_limited == 0


def test_transport_acquires_each_retry_and_notes_rate_limit():
    transport, state = _router({"inquire-balance": [
        {"rt_cd": "1", "msg_cd": "EGW00201", "msg1": "초당 거래건수 초과"},
        _balance_body([]),
    ]})
    spy = _SpyLimiter()
    client, http = _client(transport, spy)
    with http:
        client.get_balance()
    assert state["inquire-balance"] == 2  # retried once
    assert spy.acquires == 2              # acquire before BOTH attempts
    assert spy.rate_limited == 1          # rate-limit code braked the process


def test_transport_notes_rate_limit_on_non_200():
    transport, _ = _router({"inquire-balance": [
        (429, {"rt_cd": "1", "msg_cd": "EGW00201"}),
        _balance_body([]),
    ]})
    spy = _SpyLimiter()
    client, http = _client(transport, spy)
    with http:
        client.get_balance()
    assert spy.rate_limited == 1


def test_real_limiter_counts_and_brakes_through_client():
    """End-to-end with a real limiter: the call is counted and a rate-limit engages
    the cooldown so a subsequent acquire waits it out."""
    clock = _Clock()
    lim = _limiter(clock, cooldown_sec=2.0)
    transport, _ = _router({"inquire-balance": [
        {"rt_cd": "1", "msg_cd": "EGW00201"},
        _balance_body([]),
    ]})
    cfg = _config()
    http = httpx.Client(transport=transport)
    tokens = KisTokenManager(cfg, http)
    client = KisReadOnlyClient(cfg, tokens, http, sleep_fn=lambda _s: None, rate_limiter=lim)
    with http:
        client.get_balance()
    assert lim.calls_in_window(60.0) == 2  # both attempts counted
    # the rate-limit code engaged the cooldown; the RETRY's acquire waited it out
    # (the transport backoff sleep is a separate no-op injected on the client).
    assert 2.0 in clock.slept
