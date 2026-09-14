"""KIS client-side call rate limiter + rolling call counter (P2-4 / P2-7).

A per-process throttle shared by EVERY KIS call a process makes. KIS rate-limits a
single app key process-wide (EGW00201), so the limiter is constructed ONCE per
process and injected into every :class:`~stockbot.shared.kis.transport.KisTransport`. In the
trader the read-only client (snapshots) and the order client (submissions) share
ONE instance via :class:`~stockbot.app.runtime.live_boot.LiveRuntime`, so the process
budget is honoured rather than double-counted; the scanner builds its own.

Two INDEPENDENT behaviours:

  1. REACTIVE cooldown (active whenever a limiter is injected, default ON):
     when the transport receives a KIS rate-limit code it calls
     :meth:`note_rate_limited`; the next :meth:`acquire` calls in this process then
     wait out a short, bounded cooldown. This turns the existing blind per-call
     retry — which re-issues calls while already over the limit and AMPLIFIES the
     storm (transport.py backoff) — into a process-wide brake. note_rate_limited
     only ever DELAYS the next call; it never itself re-sends a request, so it adds
     no double-submit risk. (The transport's own retry loop is what re-issues a
     request on an rt_cd rate-limit/token-expiry code; for the ORDER POST path that
     retry's correctness is the order client's concern — it reconciles against
     broker truth and never relies on "still flat" — and is independent of this
     limiter. See transport.py for the retry; that order re-POST behaviour is a
     pre-existing transport property, not introduced here.)

  2. PROACTIVE cap (opt-in via ``max_calls_per_sec``; default ``None`` = disabled):
     a min-interval spacer that caps outgoing calls at N/sec. Default OFF on purpose.
     현행 틱 콜 산식(F-4/F-7 이후) ≈ 1(잔고) + 2(N보유+C후보=8) + ~N(증분 분봉) — N=5 에서
     ~28콜/틱. 구 "~121 calls/tick" 서술은 F-4(분봉 13N→~N)·F-7(C 12→8) 이전 값(F-5 드리프트
     정정). cap 을 켤지의 판단 근거 = 틱 리포트의 ``kis_calls_this_tick``(실측·F-5) — W1 벌크
     시세(FHKST11300006)가 2(N+C) 항을 붕괴시킨 뒤 실측으로 재평가한다. Until then the
     reactive cooldown is the brake (env ``KIS_CALLS_PER_SEC``, per-app-key).

The rolling counter (:meth:`calls_in_window`) is the measurement substrate (P2-7):
the denominator for "calls/min vs limit". It counts transport calls; token
issuance (auth.py) is rare (≈once/24 h with the disk cache) and has its own
issuance cooldown, so it is out of scope here (honest scope, principle A).

Pure of hidden clocks: the caller injects a monotonic clock + sleep so tests drive
timing deterministically.

Thread-safety (F-8, PLAN §6-1): the original "NOT thread-safe — single-threaded tick
loops" note predates D1 — the scan now runs as an in-process daemon THREAD of the trade
runner and shares the SAME ``KIS_QUOTE_*`` app key with the tick loop, so the limiter
state is mutated from two threads. All state transitions now hold an internal lock;
``acquire`` sleeps OUTSIDE the lock and re-checks the gate afterwards (another holder
may have pushed it further while we slept). The uncontended-lock cost on the no-cap
hot path is negligible (~100 ns).

App-key sharing (F-8): KIS rate-limits per APP KEY process-wide (EGW00201), so two
limiter instances on one key are a split brain — one side's ``note_rate_limited``
brake is invisible to the other, and ``calls_in_window`` under-counts. The old world
had the scanner in its own process ("the scanner builds its own"); D1 moved it
in-process but each ``build_quote_client`` call still constructed a fresh limiter.
:func:`shared_limiter` is the fix: ONE limiter per app key per process, keyed by a
SHA-256 fingerprint (never the secret itself).
"""
from __future__ import annotations

import hashlib
import logging
import threading
import time
from collections import deque
from collections.abc import Callable

logger = logging.getLogger(__name__)

# Bounded retention for the call-timestamp ring; the counter queries a sub-window
# of this (default 60 s). Two minutes is enough for "calls/min" with headroom and
# keeps the deque O(calls in 120 s) — trivial for a few-hundred-calls/min process.
_COUNTER_WINDOW_SEC = 120.0
_DEFAULT_COOLDOWN_SEC = 2.0
# Safety floor for the OPT-IN proactive cap. The min-interval spacer is process-wide
# and content-blind, so a fat-finger like KIS_CALLS_PER_SEC=0.01 would space calls
# ~100 s apart and FREEZE a protective-stop / managed-position price read (Codex
# /codex-safety MAJOR). Below this floor we DISABLE the cap (fall back to reactive
# cooldown only) and warn, rather than honour a value that could stall live protection
# — the safe direction (the loop keeps running; the operator sees the warning).
_MIN_CALLS_PER_SEC = 0.5


def parse_calls_per_sec(raw: str | None) -> float | None:
    """Parse the ``KIS_CALLS_PER_SEC`` env value to a safe positive float, else ``None``.

    ``None`` (unset / blank / non-numeric / <= 0 / below the safety floor) disables the
    proactive cap — the safe default that leaves the loop's call cadence unchanged (only
    the reactive cooldown + counter remain active). Never raises: a malformed or unsafe
    value degrades to "no cap" rather than failing boot (the cap is an optimisation, not
    a gate). A value below ``_MIN_CALLS_PER_SEC`` is treated as a misconfiguration and
    disabled with a warning, so it can never stall a managed-position protective read.
    """
    if raw is None:
        return None
    raw = raw.strip()
    if not raw:
        return None
    try:
        value = float(raw)
    except (TypeError, ValueError):
        return None
    if value != value or value == float("inf") or value <= 0.0:  # NaN / inf / non-positive
        return None
    if value < _MIN_CALLS_PER_SEC:
        logger.warning(
            "KIS_CALLS_PER_SEC=%s is below the %.2f/s safety floor — proactive cap "
            "DISABLED (would stall protective reads); reactive cooldown stays active.",
            raw, _MIN_CALLS_PER_SEC,
        )
        return None
    return value


class KisRateLimiter:
    """Per-process KIS call throttle (reactive cooldown + opt-in proactive cap) + counter.

    One instance per process, shared by every transport in that process. See the
    module docstring for the two behaviours and why the cap defaults off.
    """

    def __init__(
        self,
        *,
        max_calls_per_sec: float | None = None,
        cooldown_sec: float = _DEFAULT_COOLDOWN_SEC,
        mono_fn: Callable[[], float] = time.monotonic,
        sleep_fn: Callable[[float], None] = time.sleep,
    ) -> None:
        self._min_interval = (
            1.0 / max_calls_per_sec
            if max_calls_per_sec is not None and max_calls_per_sec > 0.0
            else 0.0
        )
        self._cooldown = cooldown_sec if cooldown_sec > 0.0 else 0.0
        self._mono = mono_fn
        self._sleep = sleep_fn
        # mono time before which NO call may go out (advanced by the cap spacer and
        # by a rate-limit cooldown). -inf = nothing pending.
        self._next_allowed: float = float("-inf")
        self._calls: deque[float] = deque()  # mono timestamps of recent calls (counter)
        # F-5: 프로세스 수명 누적 총 콜 — 리텐션에 잘리지 않는 단조 카운터. 틱 전후 스냅샷 차 =
        # **틱당 실 KIS 콜**(예산 회계의 관측 축 — 구 회계는 후보 스냅샷만 세서 실 콜의 ~12%만 봤다).
        self._total_calls: int = 0
        # F-8: 데몬(스캔) + 메인(tick) 스레드가 한 인스턴스를 공유한다 — 상태 전이 전부 락 아래.
        self._lock = threading.Lock()

    @property
    def total_calls(self) -> int:
        """F-5: 누적 총 콜(단조·리텐션 무관). 틱 전후 차 = 틱당 실 콜."""
        with self._lock:
            return self._total_calls

    @property
    def proactive_cap_enabled(self) -> bool:
        """True when a positive ``max_calls_per_sec`` was configured."""
        return self._min_interval > 0.0

    def acquire(self) -> None:
        """Wait until a call may go out (cooldown + optional spacing), then record it.

        Called by the transport immediately before each HTTP attempt. With no cap
        and no pending cooldown this is O(1) and never sleeps — just records the
        call for the counter, so the no-op cost on the hot path is negligible.

        F-8: sleeps happen OUTSIDE the lock (a sleeping holder must not block the
        other thread's protective-read acquire), and the gate is RE-CHECKED after
        every sleep — while we slept, the other holder may have hit a rate-limit
        and pushed ``_next_allowed`` further (the old single-thread code slept once
        and proceeded unconditionally, which under sharing would drive through an
        extended brake).
        """
        while True:
            with self._lock:
                now = self._mono()
                if now >= self._next_allowed:
                    self._calls.append(now)
                    self._total_calls += 1
                    self._trim(now)
                    if self._min_interval > 0.0:
                        # Space the NEXT call. max(now, _next_allowed) so a just-served
                        # cooldown is not shortened by the spacer.
                        self._next_allowed = max(now, self._next_allowed) + self._min_interval
                    return
                wait = self._next_allowed - now
            self._sleep(wait)

    def note_rate_limited(self) -> None:
        """KIS returned a rate-limit code: brake the whole process for a bounded cooldown.

        Idempotent-ish under a storm: each call pushes the gate to ``now + cooldown``
        (via max), so sustained rate-limits keep the brake engaged while they last
        without unbounded growth.
        """
        if self._cooldown <= 0.0:
            return
        with self._lock:
            now = self._mono()
            self._next_allowed = max(self._next_allowed, now + self._cooldown)

    def calls_in_window(self, window_sec: float = 60.0) -> int:
        """Number of calls recorded in the last ``window_sec`` seconds (P2-7 counter).

        ``window_sec`` is clamped to the retention window (``_COUNTER_WINDOW_SEC``):
        timestamps older than retention are already trimmed, so a larger window would
        silently UNDER-count. Callers wanting calls/min use the 60 s default, well
        within retention.
        """
        with self._lock:
            now = self._mono()
            self._trim(now)
            if window_sec <= 0.0:
                return 0
            window_sec = min(window_sec, _COUNTER_WINDOW_SEC)
            cutoff = now - window_sec
            return sum(1 for t in self._calls if t >= cutoff)

    def _trim(self, now: float) -> None:
        # caller holds self._lock
        cutoff = now - _COUNTER_WINDOW_SEC
        while self._calls and self._calls[0] < cutoff:
            self._calls.popleft()


# ── F-8: 앱키 단위 공유 레지스트리 ──────────────────────────────────────────────────────────
# KIS 스로틀은 앱키 단위 → limiter 도 앱키당 1개(프로세스 내). 키 = SHA-256 지문(시크릿 평문을
# dict 키로 보관하면 덤프/디버깅에서 샌다 — auth.py 의 fingerprint-keyed 토큰 캐시와 동일 규율).
# 프로세스 로컬(module-level)이라 별도 프로세스(us_order_runner 등)는 자연히 독립 = KIS 의
# 프로세스-무관 앱키 스로틀과는 여전히 다르지만, 그건 키 분리(주/시세 키)가 담당하는 축이다.
_SHARED_LIMITERS: dict[str, KisRateLimiter] = {}
_SHARED_LOCK = threading.Lock()


def shared_limiter(
    app_key: str,
    *,
    max_calls_per_sec: float | None = None,
    mono_fn: Callable[[], float] = time.monotonic,
    sleep_fn: Callable[[float], None] = time.sleep,
) -> KisRateLimiter:
    """이 프로세스에서 ``app_key`` 를 쓰는 모든 KIS 클라이언트가 공유할 단일 limiter.

    최초 호출이 인스턴스를 만들고(cap 포함) 이후 호출은 그대로 반환한다. 같은 앱키에 **다른
    cap** 을 요청하면(예: 스캔은 ``KIS_CALLS_PER_SEC``, 매매 quote 스택은
    ``KIS_QUOTE_CALLS_PER_SEC`` 를 읽는 env 불일치) 최초 생성이 이기고 warning 으로 표면화한다
    — 스로틀은 앱키당 하나의 정책이어야 하며, 조용한 재구성은 이미 공유 중인 보유자의 거동을
    바꾼다(fail-soft: 콜 경로라 raise 대신 기존 유지).
    """
    key = hashlib.sha256(app_key.encode("utf-8")).hexdigest()[:16]
    with _SHARED_LOCK:
        existing = _SHARED_LIMITERS.get(key)
        if existing is not None:
            requested = (
                1.0 / max_calls_per_sec
                if max_calls_per_sec is not None and max_calls_per_sec > 0.0
                else 0.0
            )
            if requested != existing._min_interval:
                logger.warning(
                    "shared_limiter: app key %s already has a limiter with a different "
                    "proactive cap (existing interval %.3fs, requested %.3fs) — keeping the "
                    "existing one. Align KIS_CALLS_PER_SEC / KIS_QUOTE_CALLS_PER_SEC.",
                    key, existing._min_interval, requested,
                )
            return existing
        limiter = KisRateLimiter(
            max_calls_per_sec=max_calls_per_sec, mono_fn=mono_fn, sleep_fn=sleep_fn,
        )
        _SHARED_LIMITERS[key] = limiter
        return limiter
