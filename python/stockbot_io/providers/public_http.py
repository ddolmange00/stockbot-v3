"""키 없는(또는 쿼리 키) 공개 원천 HTTP — DAT-24 오픈 데이터 수집기 공통 전송층.

한 곳에 두는 규칙(원천마다 복제하지 않는다):

* **간격·재시도**: 호출 사이 최소 간격(``min_interval_s``), 429·503·5xx·전송 실패는 ``Retry-After``(상한) 또는
  1·2·4초 뒤 다시(최대 ``retries``). 그 밖의 거부는 :class:`~stockbot_io.providers.base.ProviderError`.
* **비밀 없는 오류 문구**: 오류에는 호스트·경로·HTTP 상태만 싣는다 — 쿼리 문자열(data.go.kr ``serviceKey``·Alpha
  Vantage ``apikey``)은 어디에도 옮기지 않는다. ``secrets`` 로 받은 값은 예외 문구에서 한 번 더 지운다.
* **수신 사실**: 응답마다 ``received_ns``(수신 완료 순간) · ``sha256``(본문 바이트) · ``last_modified_ns``(서버가 말한
  ``Last-Modified``, 없거나 해석 불가면 None — 지어내지 않는다).
* **큰 파일**: :meth:`PublicHttp.download` 는 스트리밍으로 파일에 쓰고(메모리에 올리지 않는다) 상한을 넘으면 지우고
  실패한다. 같은 이름의 완성 파일이 있으면 다시 받지 않는다는 판단은 호출자 몫이다(캐시 경로 = 원천 판본).
"""

from __future__ import annotations

import contextlib
import hashlib
import os
import time
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass
from email.utils import parsedate_to_datetime
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

import httpx

from .base import ProviderError

RETRY_STATUSES = frozenset({429, 500, 502, 503, 504})
MAX_RETRY_AFTER_S = 60.0
DEFAULT_TIMEOUT_S = 60.0
DEFAULT_MAX_BYTES = 256 * 1024 * 1024
CHUNK = 1024 * 1024


@dataclass(frozen=True)
class Fetched:
    """응답 하나의 사실. ``body`` 는 :meth:`PublicHttp.get` 만, ``path`` 는 :meth:`PublicHttp.download` 만 채운다."""

    url_label: str
    status: int
    received_ns: int
    sha256: str
    size: int
    last_modified_ns: int | None
    headers: Mapping[str, str]
    body: bytes | None = None
    path: Path | None = None


def url_label(url: str) -> str:
    """오류·계보에 쓰는 이름 — 호스트 + 경로(쿼리 없음)."""
    parts = urlsplit(url)
    return f"{parts.netloc}{parts.path}"


def last_modified_ns(headers: Mapping[str, str]) -> int | None:
    text = headers.get("last-modified") or headers.get("Last-Modified")
    if not text:
        return None
    try:
        moment = parsedate_to_datetime(text)
    except (TypeError, ValueError, IndexError):
        return None
    if moment is None or moment.tzinfo is None:
        return None
    return int(moment.timestamp()) * 1_000_000_000


class PublicHttp:
    """GET(본문) · POST(JSON) · download(파일) 세 가지."""

    def __init__(
        self,
        http: httpx.Client,
        *,
        user_agent: str = "stockbot-v3 open-data collector",
        min_interval_s: float = 0.25,
        retries: int = 3,
        sleep: Callable[[float], None] = time.sleep,
        monotonic: Callable[[], float] = time.monotonic,
        now_ns: Callable[[], int] = time.time_ns,
        secrets: Iterable[str] = (),
    ) -> None:
        if "\n" in user_agent or "\r" in user_agent or not user_agent.strip():
            raise ProviderError("User-Agent 가 비었거나 줄바꿈을 담았다")
        self._http = http
        self._headers = {"User-Agent": user_agent, "Accept-Encoding": "gzip, deflate"}
        self._min_interval_s = min_interval_s
        self._retries = retries
        self._sleep = sleep
        self._monotonic = monotonic
        self._now_ns = now_ns
        self._secrets = tuple(s for s in secrets if s)
        self._last: float | None = None
        self.calls = 0

    # ── 공통 ───────────────────────────────────────────────────────────────
    def _scrub(self, text: str) -> str:
        for secret in self._secrets:
            text = text.replace(secret, "***")
        return text

    def _pace(self) -> None:
        if self._last is not None:
            wait = self._min_interval_s - (self._monotonic() - self._last)
            if wait > 0:
                self._sleep(wait)
        self._last = self._monotonic()

    def _wait(self, response: httpx.Response | None, attempt: int) -> None:
        seconds = 0.0
        if response is not None:
            with contextlib.suppress(ValueError):
                seconds = float(response.headers.get("Retry-After", "") or 0)
        self._sleep(min(seconds, MAX_RETRY_AFTER_S) if seconds > 0 else float(2**attempt))

    def _request(
        self,
        method: str,
        url: str,
        *,
        params: Mapping[str, str] | None,
        headers: Mapping[str, str] | None,
        json_body: Any,
        timeout: float,
        allow: Iterable[int],
    ) -> httpx.Response:
        allowed = set(allow) | {200}
        label = url_label(url)
        last = f"{label}: 시도 없음"
        for attempt in range(self._retries + 1):
            self._pace()
            self.calls += 1
            try:
                response = self._http.request(
                    method,
                    url,
                    params=dict(params) if params else None,
                    headers={**self._headers, **(headers or {})},
                    json=json_body,
                    timeout=timeout,
                    follow_redirects=True,
                )
            except httpx.HTTPError as exc:
                last = f"{label}: 전송 실패 ({type(exc).__name__})"
                if attempt < self._retries:
                    self._wait(None, attempt)
                    continue
                break
            if response.status_code in allowed:
                return response
            last = f"{label}: HTTP {response.status_code}"
            if response.status_code in RETRY_STATUSES and attempt < self._retries:
                self._wait(response, attempt)
                continue
            break
        raise ProviderError(self._scrub(last))

    # ── public ─────────────────────────────────────────────────────────────
    def get(
        self,
        url: str,
        *,
        params: Mapping[str, str] | None = None,
        headers: Mapping[str, str] | None = None,
        timeout: float = DEFAULT_TIMEOUT_S,
        max_bytes: int = DEFAULT_MAX_BYTES,
        allow: Iterable[int] = (),
    ) -> Fetched:
        """본문 전체. ``allow`` = 200 밖에 오류로 보지 않을 상태(예: 404 = 그날 파일 없음)."""
        response = self._request(
            "GET", url, params=params, headers=headers, json_body=None, timeout=timeout, allow=allow
        )
        return self._fetched(url, response, max_bytes)

    def post_json(
        self,
        url: str,
        body: Any,
        *,
        headers: Mapping[str, str] | None = None,
        timeout: float = DEFAULT_TIMEOUT_S,
        max_bytes: int = DEFAULT_MAX_BYTES,
    ) -> Fetched:
        response = self._request(
            "POST", url, params=None, headers=headers, json_body=body, timeout=timeout, allow=()
        )
        return self._fetched(url, response, max_bytes)

    def _fetched(self, url: str, response: httpx.Response, max_bytes: int) -> Fetched:
        content = response.content
        if len(content) > max_bytes:
            raise ProviderError(f"{url_label(url)}: 응답 {len(content)} 바이트 > 상한 {max_bytes}")
        return Fetched(
            url_label=url_label(url),
            status=response.status_code,
            received_ns=int(self._now_ns()),
            sha256=hashlib.sha256(content).hexdigest(),
            size=len(content),
            last_modified_ns=last_modified_ns(response.headers),
            headers=dict(response.headers),
            body=content,
        )

    def download(
        self,
        url: str,
        dest: Path,
        *,
        timeout: float = 600.0,
        max_bytes: int = 2 * 1024 * 1024 * 1024,
    ) -> Fetched:
        """스트리밍으로 ``dest`` 에 쓴다(같은 폴더 ``.part`` → 완성 뒤 이름 바꿈). 실패하면 조각을 지운다."""
        label = url_label(url)
        dest.parent.mkdir(parents=True, exist_ok=True)
        part = dest.with_name(dest.name + ".part")
        last = f"{label}: 시도 없음"
        for attempt in range(self._retries + 1):
            self._pace()
            self.calls += 1
            digest = hashlib.sha256()
            size = 0
            try:
                with self._http.stream(
                    "GET", url, headers=self._headers, timeout=timeout, follow_redirects=True
                ) as response:
                    if response.status_code != 200:
                        last = f"{label}: HTTP {response.status_code}"
                        if response.status_code in RETRY_STATUSES and attempt < self._retries:
                            self._wait(response, attempt)
                            continue
                        break
                    with part.open("wb") as handle:
                        for chunk in response.iter_bytes(CHUNK):
                            size += len(chunk)
                            if size > max_bytes:
                                raise ProviderError(f"{label}: {size} 바이트 > 상한 {max_bytes}")
                            digest.update(chunk)
                            handle.write(chunk)
                        handle.flush()
                        os.fsync(handle.fileno())
                    headers = dict(response.headers)
                os.replace(part, dest)
                return Fetched(
                    url_label=label,
                    status=200,
                    received_ns=int(self._now_ns()),
                    sha256=digest.hexdigest(),
                    size=size,
                    last_modified_ns=last_modified_ns(headers),
                    headers=headers,
                    path=dest,
                )
            except httpx.HTTPError as exc:
                last = f"{label}: 전송 실패 ({type(exc).__name__})"
                with contextlib.suppress(OSError):
                    part.unlink()
                if attempt < self._retries:
                    self._wait(None, attempt)
                    continue
                break
            except ProviderError:
                with contextlib.suppress(OSError):
                    part.unlink()
                raise
        with contextlib.suppress(OSError):
            part.unlink()
        raise ProviderError(self._scrub(last))


def published_ns(fetched: Fetched, *, at_least: int | None = None) -> tuple[int, str]:
    """원천 공개 시각의 보수적 하한이 아니라 **상한 쪽** — ``Last-Modified`` 가 있고 수신 이전이면 그것, 아니면 수신 순간.

    ``at_least`` (원 공시 시각 등)가 더 늦으면 그것(그래도 수신을 넘지 않는다). 반환 = (순간, 근거 표기).
    """
    candidate, basis = fetched.received_ns, "receipt"
    if fetched.last_modified_ns is not None and fetched.last_modified_ns <= fetched.received_ns:
        candidate, basis = fetched.last_modified_ns, "last_modified"
    if at_least is not None and at_least > candidate:
        candidate, basis = min(at_least, fetched.received_ns), "primary"
    return candidate, basis


__all__ = [
    "DEFAULT_MAX_BYTES",
    "Fetched",
    "PublicHttp",
    "last_modified_ns",
    "published_ns",
    "url_label",
]
