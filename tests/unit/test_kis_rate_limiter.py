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

from stockbot.shared.kis.auth import KisTokenManager
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.kis.config import PAPER_TR_IDS, KisConfig
from stockbot.shared.kis.rate_limiter import KisRateLimiter, parse_calls_per_sec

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


# ════════════ F-8(PLAN §6-1): 앱키 단위 공유 limiter — 브레이크·카운터 프로세스 전역화 ════════════
#
# KIS 스로틀(EGW00201)은 앱키 단위인데, 스캔 데몬 스레드가 스캔마다 `KisRateLimiter()` 를 새로
# 만들어 같은 KIS_QUOTE_* 앱키에 limiter 가 2+개였다 — 한쪽의 note_rate_limited 브레이크를
# 다른 쪽이 못 보고, kis_calls_in_window 는 자기 limiter 콜만 세서 과소보고. 원인 = 구
# 2-프로세스 세계관("the scanner builds its own")의 가정이 D1 재설계(스캔 in-process)에서
# 미승계(F-3 과 같은 클래스). 수정 = 앱키 키 공유 레지스트리 + 락(데몬/메인 스레드 공유).


def _fresh_registry(monkeypatch):
    from stockbot.shared.kis import rate_limiter as rl

    monkeypatch.setattr(rl, "_SHARED_LIMITERS", {})
    return rl


def test_f8_same_app_key_shares_one_limiter(monkeypatch):
    rl = _fresh_registry(monkeypatch)
    a = rl.shared_limiter("appkey-A" * 4)
    b = rl.shared_limiter("appkey-A" * 4)
    assert a is b, "같은 앱키 = 같은 limiter (앱키당 1개 불변식)"


def test_f8_different_app_keys_are_isolated(monkeypatch):
    rl = _fresh_registry(monkeypatch)
    assert rl.shared_limiter("appkey-A" * 4) is not rl.shared_limiter("appkey-B" * 4)


def test_f8_brake_is_visible_across_holders(monkeypatch):
    """스캔 스레드가 받은 rate-limit 브레이크를 매매 루프도 본다(공유의 존재 이유)."""
    rl = _fresh_registry(monkeypatch)
    clock = _Clock()
    lim = rl.shared_limiter(
        "appkey-A" * 4, mono_fn=clock.mono, sleep_fn=clock.sleep,
    )
    lim2 = rl.shared_limiter("appkey-A" * 4)
    lim.note_rate_limited()       # "스캔 스레드"가 EGW00201 수신
    lim2.acquire()                # "매매 루프"의 다음 콜
    assert clock.slept, "공유 limiter 면 브레이크가 다른 보유자의 acquire 를 지연시켜야"


def test_f8_counter_aggregates_across_holders(monkeypatch):
    rl = _fresh_registry(monkeypatch)
    clock = _Clock()
    lim = rl.shared_limiter("appkey-A" * 4, mono_fn=clock.mono, sleep_fn=clock.sleep)
    lim2 = rl.shared_limiter("appkey-A" * 4)
    lim.acquire()
    lim2.acquire()
    lim.acquire()
    assert lim.calls_in_window(60.0) == 3, "카운터가 보유자 합산이어야(과소보고 해소)"


def test_f8_cap_conflict_first_wins_with_warning(monkeypatch, caplog):
    """같은 앱키에 다른 cap 요청(env 불일치 표면화) — 최초 생성이 이기고 warning."""
    import logging

    rl = _fresh_registry(monkeypatch)
    a = rl.shared_limiter("appkey-A" * 4, max_calls_per_sec=4.0)
    with caplog.at_level(logging.WARNING):
        b = rl.shared_limiter("appkey-A" * 4, max_calls_per_sec=8.0)
    assert a is b and a.proactive_cap_enabled
    assert any("cap" in r.message.lower() for r in caplog.records), "cap 충돌은 표면화돼야"


def test_f8_secret_not_stored_as_registry_key(monkeypatch):
    """레지스트리 키 = 앱키 해시(시크릿 평문을 dict 키로 보관 금지 — 덤프/디버깅 누출 차단)."""
    rl = _fresh_registry(monkeypatch)
    secret = "very-secret-app-key-material-123456"
    rl.shared_limiter(secret)
    assert secret not in rl._SHARED_LIMITERS, "앱키 평문이 레지스트리 키로 저장됨"


def test_f8_acquire_rechecks_gate_after_sleep():
    """멀티스레드 정합: sleep 중 다른 보유자가 게이트를 더 밀면 깨어나서 재검사해야 한다.

    (구 단일스레드 구현은 1회 sleep 후 무조건 진행 — 공유 후엔 브레이크를 뚫는 구멍.)
    """
    clock = _Clock()
    lim = KisRateLimiter(mono_fn=clock.mono, sleep_fn=clock.sleep)
    lim.note_rate_limited()  # gate = t+2.0

    orig_sleep = clock.sleep

    def sleep_and_extend(secs: float) -> None:
        orig_sleep(secs)
        # 첫 sleep 에서 깨어나는 순간 다른 스레드가 브레이크를 또 밟았다고 모델
        if len(clock.slept) == 1:
            lim.note_rate_limited()

    lim._sleep = sleep_and_extend  # type: ignore[assignment]
    lim.acquire()
    assert len(clock.slept) >= 2, "연장된 게이트를 재검사 없이 통과했다"


def test_f8_build_quote_client_uses_shared_limiter(monkeypatch):
    """배선 검증(프로덕션 배치): build_quote_client 2회 = 같은 앱키 = 같은 limiter 인스턴스."""
    import httpx

    from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
    from stockbot.shared.utils.env_loader import Settings

    _fresh_registry(monkeypatch)
    settings = Settings(
        {
            "KIS_QUOTE_APP_KEY": "q" * 36, "KIS_QUOTE_APP_SECRET": "s" * 180,
            "KIS_QUOTE_ENV": "prod", "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
            "DATA_STATE_DIR": "/tmp/f8-test-state",
        },
        "test",
    )
    http = httpx.Client(transport=httpx.MockTransport(lambda r: httpx.Response(200, json={})))
    try:
        c1 = build_quote_client(settings, http=http)
        c2 = build_quote_client(settings, http=http)
        assert c1._transport._rate_limiter is c2._transport._rate_limiter, (
            "스캔이 매번 새 limiter 를 만들면 매매 루프와 브레이크가 갈린다(F-8 원 결함)"
        )
    finally:
        http.close()


# ════════════ F-5(PLAN §6-1): 틱 총 콜 계측 — 예산 회계의 관측 축 정직화 ════════════
#
# 구 예산 회계는 후보 스냅샷만 세서 실 콜량의 ~12%만 통제했다(감사: N=12 에서 목표 ~25 vs 실제
# 205콜). F-4(분봉 13N→~N)·F-7(C 12→8)로 분자가 줄었고 F-8(limiter 앱키 공유)로 정확한 합산이
# 가능해졌다 — total_calls 누적 카운터로 틱 전후 차 = **틱당 실 KIS 콜**을 리포트에 노출한다.
# (예산 집행 재정의 본체는 W1 벌크가 2(N+C) 항을 붕괴시킨 뒤 — 월요일 probe 게이트.)


def test_f5_total_calls_accumulates():
    clock = _Clock()
    lim = _limiter(clock)
    assert lim.total_calls == 0
    for _ in range(5):
        lim.acquire()
    assert lim.total_calls == 5


def test_f5_total_calls_not_trimmed_by_retention():
    """rolling counter(calls_in_window)와 달리 total 은 리텐션에 잘리지 않는다(틱 전후 차의 기반)."""
    clock = _Clock()
    lim = _limiter(clock)
    lim.acquire()
    clock.t += 500.0  # 리텐션(120s) 훨씬 밖
    lim.acquire()
    assert lim.calls_in_window(60.0) == 1  # rolling 은 잘림
    assert lim.total_calls == 2            # total 은 보존


def test_f5_order_tick_reports_calls_this_tick():
    """배선: order_tick 리포트에 틱당 실 콜 필드가 있고 틱 전후 total 차로 계산된다."""
    import inspect

    from stockbot.app.runtime import order_loop as ol

    assert "kis_calls_this_tick" in [f.name for f in __import__("dataclasses").fields(ol.OrderTickReport)]
    src = inspect.getsource(ol.order_tick)
    assert "total_calls" in src, "틱 전후 total 스냅샷 차가 아니면 롤링 창과 혼동된다"


def test_f5_observe_reports_calls_this_pass():
    import dataclasses
    import inspect

    from stockbot.app.runtime import observe_loop as obs

    assert "kis_calls_this_pass" in [f.name for f in dataclasses.fields(obs.ObserveReport)]
    assert "total_calls" in inspect.getsource(obs.observe_once)
