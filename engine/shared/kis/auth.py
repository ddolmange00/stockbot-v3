"""KIS OAuth token manager (Phase 5D).

Obtains and caches the KIS access token used as the Bearer credential on every
authenticated call. The token is long-lived (KIS returns expires_in≈86400s); we
refresh it a margin before expiry and never reissue more often than a cooldown
(KIS rate-limits token issuance, EGW00133).

SECRET DISCIPLINE (memory: feedback-http-client-secret-leak):
  - httpx/httpcore loggers are muted at import: their request logs include the
    URL and would otherwise surface the token-issuance body / Authorization.
  - The access token, appkey, and appsecret are NEVER logged or put in exceptions.
  - The on-disk cache binds the token to a fingerprint of the credentials so a
    token issued for one key pair can never be reused for another.

Pure of hidden clocks: the caller injects `now_fn` (defaults to utc_now) and the
httpx.Client, so tests drive issuance/expiry deterministically with a mock transport.
"""
from __future__ import annotations

import contextlib
import hashlib
import logging
import os
import time
from collections.abc import Callable
from datetime import datetime, timedelta
from pathlib import Path

import httpx

from engine.shared.kis.config import KisConfig
from engine.shared.utils.atomic_json import read_json_or_none, write_json
from engine.shared.utils.time_utils import utc_now

try:  # POSIX advisory lock for the cross-process issuance single-flight (darwin/linux).
    import fcntl

    _HAS_FLOCK = True
except ImportError:  # pragma: no cover - non-POSIX fallback: degrade to uncoordinated issuance
    _HAS_FLOCK = False

# Mute HTTP client loggers — their INFO/DEBUG records embed the request URL and
# can leak the token-issuance payload. Authenticated modules own this muting.
for _name in ("httpx", "httpcore"):
    logging.getLogger(_name).setLevel(logging.WARNING)

_TOKEN_PATH = "/oauth2/tokenP"
_DEFAULT_EXPIRES_IN = 86400
_DEFAULT_MARGIN_SEC = 600
_DEFAULT_COOLDOWN_SEC = 60
_DEFAULT_LOCK_TIMEOUT_SEC = 15.0  # issuance POST is ~1s; a waiter only needs to outlast one issuance
_LOCK_POLL_SEC = 0.2

logger = logging.getLogger(__name__)


class KisAuthError(Exception):
    """Raised when token issuance fails. Never carries the secret or token value."""


def _fingerprint(app_key: str, app_secret: str) -> str:
    digest = hashlib.sha256(f"{app_key}:{app_secret}".encode()).hexdigest()
    return digest[:16]


def token_cache_path(
    state_dir: str | Path, env: str, app_key: str, app_secret: str
) -> Path:
    """Path to the shared on-disk token cache (P2-3), keyed by env AND credential.

    The credential fingerprint is in the FILENAME (not only bound inside the file):
    processes holding DIFFERENT app keys then use SEPARATE files and never
    ping-pong-overwrite one shared cache (deep-review token-cache-cross-credential
    -thrash). Processes holding the SAME key share one file — the intended
    cross-process single-issuance. The fingerprint is a non-secret 16-hex SHA-256
    prefix; the token / appsecret are never part of the path.
    """
    fp = _fingerprint(app_key, app_secret)
    return Path(state_dir) / f"kis_token.{env}.{fp}.json"


class KisTokenManager:
    """Issues, caches, and refreshes the KIS access token for one KisConfig."""

    def __init__(
        self,
        config: KisConfig,
        http: httpx.Client,
        *,
        now_fn: Callable[[], datetime] = utc_now,
        cache_path: str | Path | None = None,
        refresh_margin_sec: int = _DEFAULT_MARGIN_SEC,
        reissue_cooldown_sec: int = _DEFAULT_COOLDOWN_SEC,
        sleep_fn: Callable[[float], None] = time.sleep,
        lock_timeout_sec: float = _DEFAULT_LOCK_TIMEOUT_SEC,
    ) -> None:
        self._config = config
        self._http = http
        self._now_fn = now_fn
        self._cache_path = Path(cache_path) if cache_path is not None else None
        self._margin = timedelta(seconds=refresh_margin_sec)
        self._cooldown = timedelta(seconds=reissue_cooldown_sec)
        self._sleep_fn = sleep_fn
        self._lock_timeout = lock_timeout_sec
        self._fp = _fingerprint(config.app_key, config.app_secret)

        self._access_token: str | None = None
        self._expires_at: datetime | None = None
        self._last_attempt: datetime | None = None

    # -- public ----------------------------------------------------------------

    def token(self, *, force: bool = False) -> str:
        """Return a valid Bearer token, issuing/refreshing as needed."""
        now = self._now_fn()
        if not force and self._valid(now):
            return self._access_token  # type: ignore[return-value]
        if not force and self._load_cache(now):
            return self._access_token  # type: ignore[return-value]
        return self._issue_coordinated(now, force=force)

    # -- cross-process single-flight (2026-06-13 09:00 boot-storm root fix) -----
    #
    # observe + order(+ scanner) launchd jobs boot the SAME second with the SAME app key, and the
    # 09:00-issued token expires at ~08:50 the NEXT day (24h - margin), so every weekday boot is a
    # guaranteed simultaneous cache-miss. KIS rate-limits issuance to 1/key/min: the loser got
    # http 403, crashed the loop, and the supervisor's 2/4/8/16s restarts all landed inside the
    # 60s client cooldown -> 5 crashes -> permanent breaker halt 38s after boot (2026-06-12 실측,
    # logs/launchd_order.out). The fix is coordination, not pacing:
    #   * an flock around issuance makes one process the single issuer; waiters then RE-CHECK the
    #     cache (the winner persisted before releasing) and adopt its token — no second POST,
    #     no 403, regardless of which process wins the ms-level boot race.
    #   * a cooldown that would previously raise immediately now WAITS (bounded, once) and
    #     re-checks the cache before retrying — a transient issuance failure self-heals in <=60s
    #     instead of feeding the supervisor's restart window. A persistent failure still raises
    #     (fail-loud) and halts, which is correct for a real auth outage.

    def _issue_coordinated(self, now: datetime, *, force: bool) -> str:
        """Single-flight issuance: lock -> re-check cache -> (cooldown-wait) -> issue."""
        if self._cache_path is None:
            # No shared cache -> no cross-process coordination possible; legacy behavior
            # (tests / ad-hoc tools). The cooldown then raises immediately as before.
            return self._issue(now, force=force)
        # Under force the server just REJECTED self._access_token; the cache is only useful if
        # another process already refreshed it to a DIFFERENT token. (None never equals a str,
        # so the non-force path adopts any valid cached token.)
        rejected = self._access_token if force else None
        lock_fd = self._try_lock()
        try:
            now = self._now_fn()  # re-read: lock acquisition may have waited on the winner
            if self._load_cache(now) and self._access_token != rejected:
                return self._access_token  # type: ignore[return-value]  # winner's fresh token
            return self._issue_after_cooldown_wait(now, force=force)
        finally:
            self._release_lock(lock_fd)

    def _issue_after_cooldown_wait(self, now: datetime, *, force: bool) -> str:
        """Wait out a live reissue-cooldown (bounded, once) instead of raising, then issue.

        The cooldown exists to respect KIS's 1/min issuance limit — but raising while a
        supervisor restarts every few seconds turns one transient 403 into a restart storm and
        a permanent breaker halt. Waiting the REMAINDER (<= cooldown) converts that into a
        single bounded stall on the boot path (mid-session calls hold a valid in-memory token
        and never reach here). After the wait the cache is re-checked — another process may
        have issued meanwhile. force skips the wait (it bypasses the cooldown by contract)."""
        if not force and self._last_attempt is not None:
            remaining = (self._cooldown - (now - self._last_attempt)).total_seconds()
            if remaining > 0:
                wait = min(remaining, self._cooldown.total_seconds())
                logger.warning(
                    "kis token issuance in cooldown — waiting %.0fs before retry", wait
                )
                self._sleep_fn(wait)
                now = self._now_fn()
                if self._load_cache(now):
                    return self._access_token  # type: ignore[return-value]
        return self._issue(now, force=force)

    def _try_lock(self) -> int | None:
        """Acquire the issuance flock (bounded). None = proceed UNLOCKED (degrade, never deadlock).

        flock is released by the OS when the holder's fd closes — including on crash — so there
        is no stale-lock state. A waiter that outlives ``lock_timeout_sec`` proceeds without the
        lock (the pre-fix uncoordinated behavior): the protective loop must never deadlock on a
        token-cache lock file."""
        if not _HAS_FLOCK or self._cache_path is None:
            return None
        lock_path = Path(f"{self._cache_path}.lock")
        try:
            lock_path.parent.mkdir(parents=True, exist_ok=True)
            fd = os.open(lock_path, os.O_CREAT | os.O_RDWR, 0o600)
        except OSError:
            return None  # unlockable path -> degrade to uncoordinated issuance
        deadline = time.monotonic() + self._lock_timeout
        while True:
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return fd
            except OSError:
                if time.monotonic() >= deadline:
                    os.close(fd)
                    logger.warning("kis token issuance lock timeout — proceeding unlocked")
                    return None
                self._sleep_fn(_LOCK_POLL_SEC)

    @staticmethod
    def _release_lock(fd: int | None) -> None:
        if fd is None:
            return
        # unlock/close failures are harmless — closing the fd releases the flock anyway,
        # and on process death the OS does it for us (no stale-lock state possible).
        with contextlib.suppress(OSError):
            fcntl.flock(fd, fcntl.LOCK_UN)
        with contextlib.suppress(OSError):
            os.close(fd)

    # -- internals -------------------------------------------------------------

    def _valid(self, now: datetime) -> bool:
        return (
            self._access_token is not None
            and self._expires_at is not None
            and now < self._expires_at
        )

    def _load_cache(self, now: datetime) -> bool:
        if self._cache_path is None:
            return False
        try:
            data = read_json_or_none(self._cache_path)
        except (ValueError, OSError):
            # A corrupt / unreadable cache (truncated JSON, bad perms, partial external
            # write) is a cache MISS, never a crash: a damaged token cache must not take
            # down a live order-loop auth probe (it would reissue under the cooldown).
            # JSONDecodeError is a ValueError; never log the file contents (may hold a token).
            return False
        if not isinstance(data, dict):
            return False
        if data.get("fingerprint") != self._fp:
            return False  # token belongs to different credentials — never reuse
        token = data.get("access_token")
        exp_iso = data.get("expires_at_iso")
        if not isinstance(token, str) or not isinstance(exp_iso, str):
            return False
        try:
            exp = datetime.fromisoformat(exp_iso)
        except ValueError:
            return False
        if now >= exp:
            return False
        self._access_token = token
        self._expires_at = exp
        return True

    def _issue(self, now: datetime, *, force: bool = False) -> str:
        # The local cooldown throttles the AUTO reissue path (no valid token yet).
        # A forced refresh is the caller's explicit response to the server having
        # rejected the token as expired — it must not be blocked by our timer
        # (the retry loop bounds how often this can happen; server-side issuance
        # rate-limits still surface as a non-200/error from the POST below).
        if (
            not force
            and self._last_attempt is not None
            and (now - self._last_attempt) < self._cooldown
        ):
            raise KisAuthError(
                "token reissue blocked by cooldown — KIS rate-limits issuance "
                "(no valid cached token available)"
            )
        self._last_attempt = now

        body = {
            "grant_type": "client_credentials",
            "appkey": self._config.app_key,
            "appsecret": self._config.app_secret,
        }
        try:
            resp = self._http.post(
                f"{self._config.base_url}{_TOKEN_PATH}", json=body
            )
        except httpx.HTTPError as exc:
            raise KisAuthError(f"token request transport error: {type(exc).__name__}") from exc

        if resp.status_code != 200:
            # Surface code + KIS msg_cd only — never the body (may echo secrets).
            msg_cd = _safe_msg_cd(resp)
            raise KisAuthError(f"token http {resp.status_code} msg_cd={msg_cd}")

        try:
            payload = resp.json()
        except ValueError as exc:
            raise KisAuthError("token response was not JSON") from exc
        if not isinstance(payload, dict):
            # A 200 token body that is a JSON array/scalar would AttributeError on payload.get
            # below — NOT a KisAuthError, so a force-refresh during an order submit (transport
            # token(force=True)) would ESCAPE the submit wrappers' (KisApiError, KisAuthError)
            # guard and crash the loop after durable state is written (Codex #5-adjacent). Raise
            # KisAuthError so it stays fail-loud at the AUTH PROBE (pre-write) AND graceful at the
            # post-write submit boundary — symmetric with the non-JSON token-body case above.
            raise KisAuthError("token response JSON was not an object")

        token = payload.get("access_token")
        if not isinstance(token, str) or not token:
            raise KisAuthError(f"token response missing access_token (msg_cd={payload.get('msg_cd')})")

        expires_in = payload.get("expires_in", _DEFAULT_EXPIRES_IN)
        try:
            expires_in = int(expires_in)
        except (TypeError, ValueError):
            expires_in = _DEFAULT_EXPIRES_IN

        self._access_token = token
        self._expires_at = now + timedelta(seconds=expires_in) - self._margin
        self._persist_cache()
        logger.info("kis token issued (expires_at=%s)", self._expires_at.isoformat())
        return token

    def _persist_cache(self) -> None:
        if self._cache_path is None or self._expires_at is None or self._access_token is None:
            return
        try:
            write_json(
                self._cache_path,
                {
                    "fingerprint": self._fp,
                    "access_token": self._access_token,
                    "expires_at_iso": self._expires_at.isoformat(),
                },
            )
        except OSError as exc:
            # Persisting the token is an optimisation (cross-process reuse); a write
            # failure (disk full / unwritable SHARED_STATE_DIR) must NOT turn a freshly
            # issued, in-memory token into an auth failure that stops live protection.
            # Log the error TYPE only — never the token/path contents. (AtomicWriteError
            # subclasses OSError.)
            logger.warning(
                "kis token cache persist failed (%s) — continuing on in-memory token",
                type(exc).__name__,
            )


def _safe_msg_cd(resp: httpx.Response) -> str:
    try:
        data = resp.json()
    except ValueError:
        return "?"
    cd = data.get("msg_cd") if isinstance(data, dict) else None
    return str(cd) if cd is not None else "?"
