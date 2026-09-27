"""Allowlisted, robots-respecting original-document fetch for the semantic producers.

Policy (all deterministic — a refusal is a stated reason, never a silent skip):

* **https only**, and the host of *every hop* must be declared: a ``document`` host may be read,
  a ``redirector`` host (e.g. ``finnhub.io`` news links) may only redirect. Redirects are followed
  by hand (at most :data:`MAX_REDIRECTS`) so a hop to an undeclared host is refused before any
  request is made to it.
* **robots.txt** of every hop's host is honoured for :data:`USER_AGENT` (``urllib.robotparser``);
  a robots file that cannot be read for a transport reason refuses the page for this run
  (conservative), a 4xx robots answer means "no rules" (the robots standard).
* **Size cap** and a **text-only** content type; the body is decoded by the HTTP charset, else the
  document's ``<meta charset>``, else UTF-8 with replacement.

The allowlist is a reviewed config file (``config/news_body_sources.json``): each entry names the
host, its role and the review note. Official API hosts (OpenDART, SEC EDGAR) are not in that file —
they are reached only through their own clients with their own terms (API key / fair-access UA).
"""
from __future__ import annotations

import json
import re
import time
import urllib.robotparser
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any
from urllib.parse import urljoin, urlparse

import httpx

USER_AGENT = "stockbot-v3-desk-research"
MAX_REDIRECTS = 3
MAX_BODY_BYTES = 3_000_000
TIMEOUT_SEC = 20.0
ROBOTS_TTL_SEC = 24 * 3600
_TEXT_TYPES = ("text/html", "application/xhtml+xml", "text/plain")
_META_CHARSET = re.compile(rb"""<meta[^>]+charset\s*=\s*["']?([A-Za-z0-9_\-]+)""", re.IGNORECASE)
ALLOWLIST_SCHEMA = "news_body_sources.v1"


class FetchRefused(Exception):
    """A deterministic policy refusal (host, robots, type, size) — ``reason`` is shown as is."""

    def __init__(self, code: str, reason: str) -> None:
        super().__init__(reason)
        self.code = code
        self.reason = reason


@dataclass(frozen=True)
class RawResponse:
    status: int
    headers: Mapping[str, str]
    body: bytes


# (url) → RawResponse without following redirects. Tests inject a fake; production = httpx.
HttpGet = Callable[[str], RawResponse]


@dataclass(frozen=True)
class SourcePolicy:
    """The declared hosts: ``documents`` may be read, ``redirectors`` may only redirect."""

    documents: frozenset[str]
    redirectors: frozenset[str] = frozenset()
    notes: Mapping[str, str] = field(default_factory=dict)

    @classmethod
    def load(cls, path: str | Path) -> SourcePolicy:
        raw = json.loads(Path(path).read_text(encoding="utf-8"))
        if not isinstance(raw, dict) or raw.get("schema") != ALLOWLIST_SCHEMA:
            raise ValueError(f"{path}: schema must be {ALLOWLIST_SCHEMA}")
        documents: set[str] = set()
        redirectors: set[str] = set()
        notes: dict[str, str] = {}
        for entry in raw.get("hosts") or []:
            if not isinstance(entry, dict):
                continue
            host = str(entry.get("host") or "").strip().lower()
            role = str(entry.get("role") or "").strip().upper()
            if not host or role not in {"DOCUMENT", "REDIRECTOR"}:
                raise ValueError(f"{path}: every host needs host + role DOCUMENT|REDIRECTOR")
            (documents if role == "DOCUMENT" else redirectors).add(host)
            notes[host] = str(entry.get("review") or "")
        return cls(frozenset(documents), frozenset(redirectors), notes)


@dataclass
class FetchedPage:
    url: str
    final_url: str
    host: str
    text: str
    raw_bytes: int
    charset: str


def default_http_get(url: str) -> RawResponse:
    with (
        httpx.Client(timeout=TIMEOUT_SEC, follow_redirects=False) as client,
        client.stream("GET", url, headers={"User-Agent": USER_AGENT}) as response,
    ):
        chunks: list[bytes] = []
        size = 0
        for chunk in response.iter_bytes():
            size += len(chunk)
            if size > MAX_BODY_BYTES:
                raise FetchRefused("TOO_LARGE", f"원문이 크기 상한({MAX_BODY_BYTES}바이트)을 넘음")
            chunks.append(chunk)
        return RawResponse(response.status_code, dict(response.headers), b"".join(chunks))


def _header(headers: Mapping[str, str], name: str) -> str:
    lowered = name.lower()
    for key, value in headers.items():
        if key.lower() == lowered:
            return str(value)
    return ""


def _decode(body: bytes, content_type: str) -> tuple[str, str]:
    match = re.search(r"charset\s*=\s*([A-Za-z0-9_\-]+)", content_type, re.IGNORECASE)
    candidates = [match.group(1)] if match else []
    meta = _META_CHARSET.search(body[:4096])
    if meta:
        candidates.append(meta.group(1).decode("ascii", "ignore"))
    for charset in candidates:
        try:
            return body.decode(charset), charset.lower()
        except (LookupError, UnicodeDecodeError):
            continue
    return body.decode("utf-8", errors="replace"), "utf-8"


class RobotsCache:
    """robots.txt per host, kept on disk for :data:`ROBOTS_TTL_SEC` (one read per host per day)."""

    def __init__(self, cache_dir: str | Path, http_get: HttpGet, *, clock: Callable[[], float] = time.time):
        self._dir = Path(cache_dir)
        self._get = http_get
        self._clock = clock
        self._memo: dict[str, urllib.robotparser.RobotFileParser | None] = {}

    def _path(self, host: str) -> Path:
        return self._dir / f"robots_{re.sub(r'[^a-z0-9.-]', '_', host)}.json"

    def _load(self, host: str) -> urllib.robotparser.RobotFileParser | None:
        """The host's rules; ``None`` = robots could not be read (refuse this run)."""
        if host in self._memo:
            return self._memo[host]
        path = self._path(host)
        record: dict[str, Any] | None = None
        try:
            cached = json.loads(path.read_text(encoding="utf-8"))
            if isinstance(cached, dict) and self._clock() - float(cached.get("fetched_at", 0)) < ROBOTS_TTL_SEC:
                record = cached
        except (OSError, ValueError, TypeError):
            record = None
        if record is None:
            try:
                response = self._get(f"https://{host}/robots.txt")
            except FetchRefused:
                self._memo[host] = None
                return None
            except Exception:
                self._memo[host] = None
                return None
            if 400 <= response.status < 500:
                record = {"fetched_at": self._clock(), "status": response.status, "lines": []}
            elif 200 <= response.status < 300:
                text, _charset = _decode(response.body, _header(response.headers, "content-type"))
                record = {"fetched_at": self._clock(), "status": response.status,
                          "lines": text.splitlines()[:5000]}
            else:
                # 3xx/5xx robots: rules unknown — refuse this run, do not cache.
                self._memo[host] = None
                return None
            try:
                self._dir.mkdir(parents=True, exist_ok=True)
                tmp = path.with_suffix(".tmp")
                tmp.write_text(json.dumps(record, ensure_ascii=False), encoding="utf-8")
                tmp.replace(path)
            except OSError:
                pass
        parser = urllib.robotparser.RobotFileParser()
        parser.parse([str(line) for line in record.get("lines") or []])
        self._memo[host] = parser
        return parser

    def allowed(self, url: str) -> bool | None:
        host = (urlparse(url).hostname or "").lower()
        parser = self._load(host)
        if parser is None:
            return None
        return parser.can_fetch(USER_AGENT, url)


def fetch_allowlisted(
    url: str,
    *,
    policy: SourcePolicy,
    robots: RobotsCache,
    http_get: HttpGet,
) -> FetchedPage:
    """GET ``url`` under the policy. Raises :class:`FetchRefused` (deterministic) or any
    transport exception (transient — the caller retries next run and caches nothing)."""
    current = url
    for _hop in range(MAX_REDIRECTS + 1):
        parsed = urlparse(current)
        host = (parsed.hostname or "").lower()
        if parsed.scheme != "https":
            raise FetchRefused("NOT_HTTPS", "https 아닌 원문 주소")
        if host not in policy.documents and host not in policy.redirectors:
            raise FetchRefused("HOST_NOT_ALLOWED", f"허용 목록 밖 발행처({host or '주소 없음'})")
        # Every hop's host is asked — a redirector's robots govern its own link too.
        verdict = robots.allowed(current)
        if verdict is None:
            raise FetchRefused("ROBOTS_UNREADABLE", f"{host} robots.txt 를 읽지 못함 — 이번 실행은 수집 보류")
        if not verdict:
            raise FetchRefused("ROBOTS_DISALLOW", f"{host} robots.txt 가 수집을 허용하지 않음")
        response = http_get(current)
        if 300 <= response.status < 400:
            location = _header(response.headers, "location")
            if not location:
                raise FetchRefused("BAD_REDIRECT", "이동 응답에 목적지 없음")
            current = urljoin(current, location)
            continue
        if host not in policy.documents:
            raise FetchRefused("REDIRECTOR_ONLY", f"{host} 는 이동 전용으로만 허용됨")
        if response.status >= 400:
            if response.status in {401, 402, 403, 451}:
                raise FetchRefused("ACCESS_DENIED", f"{host} 가 접근을 거부함(HTTP {response.status})")
            if response.status == 404 or response.status == 410:
                raise FetchRefused("GONE", f"원문 없음(HTTP {response.status})")
            raise httpx.HTTPStatusError(
                f"HTTP {response.status}", request=httpx.Request("GET", current),
                response=httpx.Response(response.status),
            )
        content_type = _header(response.headers, "content-type").lower()
        if content_type and not content_type.startswith(_TEXT_TYPES):
            raise FetchRefused("NOT_TEXT", f"문서 형식이 글이 아님({content_type.split(';')[0]})")
        if len(response.body) > MAX_BODY_BYTES:
            raise FetchRefused("TOO_LARGE", f"원문이 크기 상한({MAX_BODY_BYTES}바이트)을 넘음")
        text, charset = _decode(response.body, content_type)
        return FetchedPage(
            url=url, final_url=current, host=host, text=text,
            raw_bytes=len(response.body), charset=charset,
        )
    raise FetchRefused("TOO_MANY_REDIRECTS", f"이동이 {MAX_REDIRECTS}번을 넘음")


__all__ = [
    "ALLOWLIST_SCHEMA",
    "USER_AGENT",
    "FetchRefused",
    "FetchedPage",
    "HttpGet",
    "RawResponse",
    "RobotsCache",
    "SourcePolicy",
    "default_http_get",
    "fetch_allowlisted",
]
