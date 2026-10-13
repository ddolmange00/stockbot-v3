"""KIS 시세 전용 REST 클라이언트 — 계좌 없는 quote-split 키(`KIS_QUOTE_*`)로 시세 TR 만 부른다.

경계(`python/stockbot_io/README.md`):

* 키는 환경변수 **이름**으로만 읽는다(env 파일 로드 없음). 값은 로그·예외·manifest 어디에도 없다.
* 주문 능력이 구조적으로 없다 — GET 만, 경로는 ``/uapi/…/quotations/`` · ``/uapi/…/ranking/`` ·
  ``/uapi/…/ksdinfo/``(예탁원 일정 조회) 만,
  TR id 는 시세 접두(``FH`` 국내 · ``HH`` 해외)와 휴장일 조회 ``CTCA0903R`` 하나만 받는다. 계좌 변수
  (`KIS_QUOTE_ACCOUNT_NO` 등)가 보이면 시작하지 않는다(`stock-stream` 부트 가드와 같은 목록).
* `stockbot` import 0 — 레거시 러너의 `stockbot/shared/kis/auth.py` 를 부르지 않고, 대신 **같은
  토큰 캐시 파일·형식·잠금**을 쓴다. 같은 앱키의 발급 한도(분당 1회, EGW00133)를 두 코드가 나눠
  쓰므로 한쪽이 발급한 토큰을 다른 쪽이 그대로 써야 한다:
  ``<cache_dir>/kis_token.<env>.<fp16>.json`` = ``{fingerprint, access_token, expires_at_iso}``,
  ``fp16`` = ``sha256("<app_key>:<app_secret>")`` 앞 16자, 잠금 = 같은 경로 + ``.lock``(바이트 0 배타).

재시도: 초당 한도(EGW00201·HTTP 429)는 따로 센 지수 backoff(:data:`RATE_LIMIT_RETRIES` 번, 한 번 기다림 상한
:data:`RATE_LIMIT_BACKOFF_CAP_S`) 뒤 다시 — 2026-10-13 운영 분봉 적재에서 2회 만에 포기해 한 종목(012205)이
빠졌다(리드 46). 게이트웨이 5xx·전송 실패는 짧은 backoff 뒤 다시, 토큰 만료(EGW00121·EGW00123)는
강제 재발급 한 번 뒤 다시. 그 밖의 거부는 :class:`KisRejected`(:class:`~stockbot_io.providers.base.ProviderError`)
(메시지 = TR · HTTP · ``msg_cd`` · 서버 안내문 ``msg1`` 앞 80자(제어 문자 제거) — 본문 나머지는 옮기지 않는다. ``msg1`` 은
KIS 가 거절 사유로 주는 고정 문구라 키·토큰이 들어 있지 않다; ``OPSQ2001`` 처럼 같은 코드가 여러 원인을 덮을 때 진단에 쓴다).
"""

from __future__ import annotations

import contextlib
import hashlib
import json
import os
import sys
import tempfile
import time
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import IO, Any

import httpx

from .base import ProviderError

#: 환경별 허용 호스트(레거시 `env_loader._KIS_PROD_URLS`/`_KIS_PAPER_URLS` 와 같은 값).
PROD_URLS = frozenset(
    {"https://openapi.koreainvestment.com:9443", "https://openapi.koreainvestment.com"}
)
PAPER_URLS = frozenset(
    {"https://openapivts.koreainvestment.com:29443", "https://openapivts.koreainvestment.com"}
)
#: quote 네임스페이스에 있으면 안 되는 계좌·주문 변수(`rust/stock-stream/src/config.rs` 목록).
FORBIDDEN_QUOTE_VARS = (
    "KIS_QUOTE_ACCOUNT_NO",
    "KIS_QUOTE_ACCOUNT_PD",
    "KIS_QUOTE_ENABLE_TRADING",
    "KIS_QUOTE_CANO",
    "KIS_QUOTE_ACNT_PRDT_CD",
)
QUOTE_TR_PREFIXES = ("FH", "HH")
#: 접두가 시세 꼴이 아닌 조회 TR — 국내 휴장일 조회(개장일 ``opnd_yn``) · 국내 주식기본조회(상장일, ``CTPF1002R``).
#: 둘 다 ``/quotations/`` 경로의 GET 조회이고 계좌·주문 칸이 없다.
QUOTE_TR_IDS = frozenset({"CTCA0903R", "CTPF1002R"})
QUOTE_PATH_MARKERS = ("/quotations/", "/ranking/", "/ksdinfo/")
#: 응답 헤더 ``tr_cont`` 가 이 값이면 다음 쪽이 있다(다음 요청은 헤더 ``tr_cont: N``) — KIS 공식 예제의 연속조회.
MORE_PAGES = frozenset({"M", "F"})

TOKEN_PATH = "/oauth2/tokenP"
TOKEN_EXPIRED_CODES = frozenset({"EGW00121", "EGW00123"})
RATE_LIMIT_CODES = frozenset({"EGW00201"})
DEFAULT_EXPIRES_IN_S = 86_400
#: 만료 이만큼 전에 재발급한다(레거시와 같은 값 — 두 코드가 같은 캐시를 같은 기준으로 읽는다).
REFRESH_MARGIN = timedelta(seconds=600)
LOCK_TIMEOUT_S = 15.0
DEFAULT_TIMEOUT_S = 15.0
#: 호출 간 최소 간격 — 앱키 합산 한도(초당 20건) 아래로 한 프로세스가 머문다.
DEFAULT_MIN_INTERVAL_S = 0.07
MAX_RETRIES = 2
BACKOFF_BASE_S = 0.5
#: 초당 한도 거절의 재시도 횟수 — 다른 재시도와 따로 센다. 기다림 = min(0.5 × 2^n, 상한) 초: 0.5·1·2·4·8·8(합 23.5 초).
RATE_LIMIT_RETRIES = 6
RATE_LIMIT_BACKOFF_CAP_S = 8.0


@dataclass(frozen=True)
class QuoteCredentials:
    """quote-split 키. `repr` 은 값을 가린다."""

    app_key: str = field(repr=False)
    app_secret: str = field(repr=False)
    env: str
    base_url: str

    @classmethod
    def from_env(cls, environ: Mapping[str, str] | None = None) -> QuoteCredentials:
        """`KIS_QUOTE_*` 네 변수를 읽는다. 빠짐·계좌 변수·env/호스트 불일치는 `ProviderError`."""
        env = os.environ if environ is None else environ
        present = [name for name in FORBIDDEN_QUOTE_VARS if env.get(name)]
        if present:
            raise ProviderError(
                f"quote 키 네임스페이스에 계좌·주문 변수가 있다({', '.join(present)}) — 시세 전용 키가 아니다"
            )
        missing = [
            name
            for name in (
                "KIS_QUOTE_APP_KEY",
                "KIS_QUOTE_APP_SECRET",
                "KIS_QUOTE_ENV",
                "KIS_QUOTE_BASE_URL",
            )
            if not env.get(name)
        ]
        if missing:
            raise ProviderError(f"KIS quote 키 변수 부재: {', '.join(missing)}")
        kis_env = env["KIS_QUOTE_ENV"].strip().lower()
        base_url = env["KIS_QUOTE_BASE_URL"].strip().rstrip("/")
        allowed = {"prod": PROD_URLS, "paper": PAPER_URLS}.get(kis_env)
        if allowed is None:
            raise ProviderError(f"KIS_QUOTE_ENV 는 prod 또는 paper 여야 한다: {kis_env!r}")
        if base_url not in allowed:
            raise ProviderError(f"KIS_QUOTE_BASE_URL 이 KIS_QUOTE_ENV={kis_env} 의 호스트가 아니다")
        return cls(
            app_key=env["KIS_QUOTE_APP_KEY"].strip(),
            app_secret=env["KIS_QUOTE_APP_SECRET"].strip(),
            env=kis_env,
            base_url=base_url,
        )

    @property
    def fingerprint(self) -> str:
        """레거시 `auth._fingerprint` 와 같은 16자 — 캐시 파일이 어느 키의 것인지."""
        return hashlib.sha256(f"{self.app_key}:{self.app_secret}".encode()).hexdigest()[:16]


def token_cache_path(cache_dir: Path, credentials: QuoteCredentials) -> Path:
    """레거시 `auth.token_cache_path` 와 같은 이름."""
    return cache_dir / f"kis_token.{credentials.env}.{credentials.fingerprint}.json"


class KisRejected(ProviderError):
    """KIS 가 응답 본문으로 거절했다(``rt_cd`` ≠ 0). 호출자가 코드로 분기할 수 있게 ``msg_cd``·``msg1`` 을 싣는다."""

    def __init__(self, message: str, *, msg_cd: str, msg1: str) -> None:
        super().__init__(message)
        self.msg_cd = msg_cd
        self.msg1 = msg1


def _msg1_of(body: Mapping[str, Any] | None) -> str:
    text = str((body or {}).get("msg1") or "").strip()
    return "".join(ch for ch in text if ch.isprintable())[:80]


class KisQuoteClient:
    """시세 TR GET 한 가지만 하는 클라이언트."""

    def __init__(
        self,
        credentials: QuoteCredentials,
        http: httpx.Client,
        *,
        token_cache_dir: Path | None,
        now: Callable[[], datetime] = lambda: datetime.now(UTC),
        sleep: Callable[[float], None] = time.sleep,
        monotonic: Callable[[], float] = time.monotonic,
        min_interval_s: float = DEFAULT_MIN_INTERVAL_S,
        timeout_s: float = DEFAULT_TIMEOUT_S,
    ) -> None:
        self._credentials = credentials
        self._http = http
        self._cache = (
            token_cache_path(token_cache_dir, credentials) if token_cache_dir is not None else None
        )
        self._now = now
        self._sleep = sleep
        self._monotonic = monotonic
        self._min_interval_s = min_interval_s
        self._timeout_s = timeout_s
        self._token: str | None = None
        self._expires_at: datetime | None = None
        self._last_call: float | None = None
        #: 이 실행이 새로 발급했는가(manifest 사실 — 캐시 재사용과 구분).
        self.issued_token = False
        #: 발급한 토큰을 캐시에 쓰지 못한 사유(예외 종류). None = 썼거나 발급하지 않았다.
        self.cache_error: str | None = None
        #: 마지막 성공 응답의 헤더 ``tr_cont`` 원문(공백 제거, 없으면 ``""``) — 연속조회가 실제로 무엇을 말했는지의 계보.
        self.last_tr_cont: str | None = None
        #: 이 클라이언트가 초당 한도 거절(EGW00201·429) 뒤 다시 부른 횟수(실행 요약 사실).
        self.rate_limit_retries = 0

    # ── public ─────────────────────────────────────────────────────────────
    def get(self, path: str, tr_id: str, params: Mapping[str, str]) -> dict[str, Any]:
        """시세 TR 한 번. 성공(`rt_cd == "0"`) 본문을 돌려준다."""
        return self.get_page(path, tr_id, params)[0]

    def get_page(
        self, path: str, tr_id: str, params: Mapping[str, str], *, next_page: bool = False
    ) -> tuple[dict[str, Any], bool]:
        """연속조회 한 쪽 — ``(본문, 다음 쪽 있음)``. ``next_page`` = 직전 응답의 다음 쪽을 묻는다(헤더
        ``tr_cont: N``, 파라미터는 같게). 다음 쪽 판정 = 응답 헤더 ``tr_cont`` ∈ :data:`MORE_PAGES`."""
        if not path.startswith("/uapi/") or not any(m in path for m in QUOTE_PATH_MARKERS):
            raise ProviderError(f"시세 경로가 아니다: {path}")
        if not (tr_id.startswith(QUOTE_TR_PREFIXES) or tr_id in QUOTE_TR_IDS):
            raise ProviderError(f"시세 TR 이 아니다: {tr_id}")
        force = False
        last = f"{tr_id}: 시도 없음"
        rejected: tuple[str, str] | None = None
        attempt = 0
        rate_retries = 0
        while True:
            token = self._access_token(force=force)
            force = False
            self._pace()
            try:
                response = self._http.get(
                    self._credentials.base_url + path,
                    params=dict(params),
                    headers={
                        "authorization": f"Bearer {token}",
                        "appkey": self._credentials.app_key,
                        "appsecret": self._credentials.app_secret,
                        "tr_id": tr_id,
                        "custtype": "P",
                        "content-type": "application/json; charset=utf-8",
                        # 첫 쪽은 예전 그대로(헤더 없음) — 다음 쪽만 연속조회 표지를 싣는다.
                        **({"tr_cont": "N"} if next_page else {}),
                    },
                    timeout=self._timeout_s,
                )
            except httpx.HTTPError as exc:
                last = f"{tr_id}: 전송 실패 ({type(exc).__name__})"
                rejected = None
                if attempt == MAX_RETRIES:
                    break
                self._backoff(attempt)
                attempt += 1
                continue
            body = _json_object(response)
            msg_cd = str(body.get("msg_cd") or "") if body is not None else ""
            if response.status_code == 200 and body is not None and body.get("rt_cd") == "0":
                self.last_tr_cont = response.headers.get("tr_cont", "").strip()
                more = self.last_tr_cont in MORE_PAGES
                return body, more
            msg1 = _msg1_of(body)
            last = (
                f"{tr_id}: HTTP {response.status_code} rt_cd={body.get('rt_cd') if body else None} "
                f"msg_cd={msg_cd or '-'}" + (f" msg1={msg1!r}" if msg1 else "")
            )
            rejected = (msg_cd, msg1) if body is not None else None
            if msg_cd in RATE_LIMIT_CODES or response.status_code == 429:
                if rate_retries == RATE_LIMIT_RETRIES:
                    break
                self._sleep(min(BACKOFF_BASE_S * (2**rate_retries), RATE_LIMIT_BACKOFF_CAP_S))
                rate_retries += 1
                self.rate_limit_retries += 1
                continue
            if attempt == MAX_RETRIES:
                break
            if msg_cd in TOKEN_EXPIRED_CODES:
                force = True
            elif response.status_code >= 500:
                self._backoff(attempt)
            else:
                break
            attempt += 1
        if rejected is not None:
            raise KisRejected(last, msg_cd=rejected[0], msg1=rejected[1])
        raise ProviderError(last)

    # ── token ──────────────────────────────────────────────────────────────
    def _access_token(self, *, force: bool) -> str:
        now = self._now()
        if (
            not force
            and self._token is not None
            and self._expires_at is not None
            and now < self._expires_at
        ):
            return self._token
        rejected = self._token if force else None
        if self._load_cache(now, rejected):
            return self._token  # type: ignore[return-value]
        with _issuance_lock(self._cache, self._sleep, self._monotonic):
            # 기다리는 동안 다른 프로세스(레거시 러너 포함)가 발급했을 수 있다.
            if self._load_cache(self._now(), rejected):
                return self._token  # type: ignore[return-value]
            return self._issue()

    def _load_cache(self, now: datetime, rejected: str | None) -> bool:
        if self._cache is None:
            return False
        try:
            data = json.loads(self._cache.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return False  # 없음·손상 = 캐시 미스(내용은 로그에 남기지 않는다 — 토큰이 들어 있다)
        if not isinstance(data, dict) or data.get("fingerprint") != self._credentials.fingerprint:
            return False
        token, expires = data.get("access_token"), data.get("expires_at_iso")
        if (
            not isinstance(token, str)
            or not token
            or not isinstance(expires, str)
            or token == rejected
        ):
            return False
        try:
            expires_at = datetime.fromisoformat(expires)
        except ValueError:
            return False
        if expires_at.tzinfo is None or now >= expires_at:
            return False
        self._token, self._expires_at = token, expires_at
        return True

    def _issue(self) -> str:
        now = self._now()
        try:
            response = self._http.post(
                self._credentials.base_url + TOKEN_PATH,
                json={
                    "grant_type": "client_credentials",
                    "appkey": self._credentials.app_key,
                    "appsecret": self._credentials.app_secret,
                },
                timeout=self._timeout_s,
            )
        except httpx.HTTPError as exc:
            raise ProviderError(f"KIS 토큰 발급 전송 실패 ({type(exc).__name__})") from exc
        body = _json_object(response)
        if response.status_code != 200 or body is None:
            msg_cd = str(body.get("msg_cd") or "-") if body else "-"
            raise ProviderError(f"KIS 토큰 발급 거부: HTTP {response.status_code} msg_cd={msg_cd}")
        token = body.get("access_token")
        if not isinstance(token, str) or not token:
            raise ProviderError(
                f"KIS 토큰 응답에 access_token 없음 (msg_cd={body.get('msg_cd') or '-'})"
            )
        try:
            expires_in = int(body.get("expires_in", DEFAULT_EXPIRES_IN_S))
        except (TypeError, ValueError):
            expires_in = DEFAULT_EXPIRES_IN_S
        self._token = token
        self._expires_at = now + timedelta(seconds=expires_in) - REFRESH_MARGIN
        self.issued_token = True
        self._persist()
        return token

    def _persist(self) -> None:
        if self._cache is None or self._token is None or self._expires_at is None:
            return
        payload = json.dumps(
            {
                "fingerprint": self._credentials.fingerprint,
                "access_token": self._token,
                "expires_at_iso": self._expires_at.isoformat(),
            }
        )
        # 원자적 교체(같은 디렉터리 tmp → os.replace). 실패는 이 실행의 토큰을 무효로 만들지 않지만
        # 다음 실행(과 레거시 러너)이 다시 발급하게 되므로 사유를 남긴다(`cache_error` → manifest).
        tmp: str | None = None
        try:
            self._cache.parent.mkdir(parents=True, exist_ok=True)
            fd, tmp = tempfile.mkstemp(
                dir=self._cache.parent, prefix=self._cache.name, suffix=".tmp"
            )
            with os.fdopen(fd, "w", encoding="utf-8") as handle:
                handle.write(payload)
                handle.flush()
                os.fsync(handle.fileno())
            _replace(tmp, self._cache, self._sleep)
            tmp = None
        except OSError as exc:
            self.cache_error = type(exc).__name__
        finally:
            if tmp is not None:
                with contextlib.suppress(OSError):
                    os.unlink(tmp)

    # ── pacing ─────────────────────────────────────────────────────────────
    def _pace(self) -> None:
        now = self._monotonic()
        if self._last_call is not None:
            wait = self._min_interval_s - (now - self._last_call)
            if wait > 0:
                self._sleep(wait)
        self._last_call = self._monotonic()

    def _backoff(self, attempt: int) -> None:
        self._sleep(BACKOFF_BASE_S * (2**attempt))


def _replace(tmp: str, target: Path, sleep: Callable[[float], None]) -> None:
    """`os.replace` — Windows 에서 다른 프로세스가 대상 파일을 잠깐 열고 있으면 거부되므로(PermissionError)
    짧게 세 번 다시 한다. 그래도 안 되면 예외를 그대로 올린다."""
    for attempt in range(3):
        try:
            os.replace(tmp, target)
            return
        except PermissionError:
            if attempt == 2:
                raise
            sleep(0.05 * (attempt + 1))


def _json_object(response: httpx.Response) -> dict[str, Any] | None:
    try:
        body = response.json()
    except ValueError:
        return None
    return body if isinstance(body, dict) else None


@contextlib.contextmanager
def _issuance_lock(
    cache: Path | None, sleep: Callable[[float], None], monotonic: Callable[[], float]
):
    """레거시 `auth._try_lock` 과 같은 잠금(바이트 0 배타). 시간 안에 못 잡으면 잠금 없이 진행한다 —
    잠금 파일 때문에 수집이 멈추지 않게(레거시와 같은 판단)."""
    if cache is None:
        yield
        return
    handle: IO[bytes] | None = None
    try:
        cache.parent.mkdir(parents=True, exist_ok=True)
        handle = open(f"{cache}.lock", "a+b")  # noqa: SIM115 - 잠금 수명 = with 블록
    except OSError:
        handle = None
    locked = False
    if handle is not None:
        deadline = monotonic() + LOCK_TIMEOUT_S
        while not locked:
            locked = _try_lock(handle)
            if locked or monotonic() >= deadline:
                break
            sleep(0.2)
    try:
        yield
    finally:
        if handle is not None:
            if locked:
                _unlock(handle)
            handle.close()


def _try_lock(handle: IO[bytes]) -> bool:
    fd = handle.fileno()
    if sys.platform == "win32":
        import msvcrt

        try:
            if os.fstat(fd).st_size < 1:
                os.lseek(fd, 0, os.SEEK_END)
                os.write(fd, b"\0")
            handle.seek(0)
            msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)
            return True
        except OSError:
            return False
    import fcntl

    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return True
    except OSError:
        return False


def _unlock(handle: IO[bytes]) -> None:
    fd = handle.fileno()
    with contextlib.suppress(OSError):
        if sys.platform == "win32":
            import msvcrt

            handle.seek(0)
            msvcrt.locking(fd, msvcrt.LK_UNLCK, 1)
        else:
            import fcntl

            fcntl.flock(fd, fcntl.LOCK_UN)


__all__ = [
    "FORBIDDEN_QUOTE_VARS",
    "MORE_PAGES",
    "PAPER_URLS",
    "PROD_URLS",
    "QUOTE_TR_IDS",
    "KisQuoteClient",
    "KisRejected",
    "QuoteCredentials",
    "token_cache_path",
]
