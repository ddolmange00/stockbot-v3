#!/usr/bin/env python3
"""K1 — Naver search data stored past the terms' 21-day server cache, out of the files.

    python -X utf8 scripts/ops/k1_purge_files.py --mode dry-run|commit [--now <ISO>]
        [--only 1,2,4,...,15,br] [--data-root <repo>/data] [--stock-root C:/stock]

NAVER API terms (2026-10-07), search API 2.4: "서버 보관: 이력 조회 목적으로 최대 21일 … 기간 경과 시에는
지체 없이 삭제" — search results and anything derived from them (2.3) may stay on a server at most
21 days, counted from when they were stored. Owner approval 2026-10-18 (source-terms addendum K1):
delete what was stored more than 21 days ago. The rule is the same for every item: an entry goes
when its stored time is before ``now - 21 days``; a younger one stays and is reported as kept with
the day it expires, so running the script again (at install, or any later day) removes the rest —
idempotent, nothing is removed twice and nothing young is removed early.

Stored time, per entry: the entry's own stamp when it has one, else the stamp of the row or file
that recorded it, else the file's modification time — the receipt names the basis per item.

=====  ======================================================  ========================================
item   what                                                    stored time · method
=====  ======================================================  ========================================
1      data/state/kr_market_news.json                          file ``generated_at_utc`` (all rows come
                                                               from one search) · rows ``[]``, status
                                                               ``EXPIRED``, ``expired_rows``
2      data/state/watchlist_news.json KR rows                  row ``fetched_at_utc`` · items ``[]`` +
                                                               ``items_expired`` (US rows untouched)
4      data/observe/semantic/news_semantic.json                item ``first_seen_at_utc``; the
                                                               ``first_seen`` map value · the Naver items
                                                               and the non-US URLs out, US kept
5      data/observe/semantic/cache/news/*.json                 ``fetched_at_utc`` · file deleted (body
                                                               fetched from a Naver-found URL)
6      data/observe/semantic/cache/digests/news_*·             ``created_at_utc`` · file deleted (LLM
       direction_news_*                                        output of a Naver-found article)
7      data/observe/surface_snapshot.json ·                    company analysis ``full.pit_cutoff`` ·
       surface_desk_snapshot.json (retired export)             watchlist row ``fetched_at_utc`` · section
                                                               stamps · the Naver entries out, the
                                                               structure kept; identical files written
                                                               once and copied
8      data/observe/tmp*.tmp                                   — · deleted (truncated temp copies of the
                                                               atomic writer; one written in the last
                                                               hour is an in-flight write and stays)
9      data/observe/candidates/KR_*.json                       file ``created_at_utc`` ·
                                                               ``provenance.news_digest`` out, the file
                                                               kept (run_retention reads the folder)
10     data/observe/desk_sections.sqlite (``--only 10``)       payload ``created_at_utc`` /
                                                               ``generated_at_utc`` · through the store's
                                                               publish (content_hash, revision)
11     data/state/session_briefs/KR/**.json with kr_news       brief ``generated_at`` · file deleted
       facts                                                   (LLM output; a body edit breaks the chain)
12     data/state/interpretation_brief.json                    ``generated_at_utc`` · file deleted
13     data/state/company_decision_packets/KR_*.json ·         packet ``analysis_lineage.pit_cutoff`` ·
       company_research_advice/KR_*.json                       advice ``generated_at_utc`` · deleted
14     data/observe/stock_analysis_worker.log*                 line ``ts`` · the relevance-filter lines
                                                               carrying title/URL samples out
15     <stock-root>/tmp/deploy-*/*.txt · *.log                 line ``ts`` · the same lines out
br     data/observe/broker_reports/*/*.json                    report only: a record keeps the
                                                               publisher's PDF, URL and registered_at;
                                                               a file name made from a search title is
                                                               bound to the data/inbox original (held)
=====  ======================================================  ========================================

Item 10 runs only when named (``--only 10``) and only with the desk store's writers stopped: the
tasks ``\\STOCK\\STOCK Data desk_sections`` and ``\\STOCK\\STOCK Data desk_collect`` Disabled (or not
registered), no writer heartbeat in the store's ``meta`` within the last 10 minutes (wall clock), and
the job's own lock ``data/state/data_jobs/desk_sections.lock`` taken for the publish (a desk_sections
run that starts meanwhile skips). Anything else refuses (exit 3) with the reason.

``dry-run`` reads only (nothing written, no lock taken, no directory made) and prints per item the
files, the entries removed and kept, the stored-time range removed, the expiry range kept and the
bytes freed. ``commit`` does the same work and writes: every rewrite goes through a temporary file
in the same folder and an atomic replace (a failure leaves the original as it was), then a receipt
``data/state/k1_purge/files-<date>.json`` (paths, counts, stored and published ranges — no title,
no URL). Exit: 0 · 2 a file failed (its original intact; the receipt says which) · 3 item 10
refused · 64 usage.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sqlite3
import subprocess
import sys
import time
from collections import Counter
from collections.abc import Callable, Iterable
from contextlib import suppress
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import IO, Any
from urllib.parse import urlparse

REPO = Path(__file__).resolve().parents[2]
if str(REPO) not in sys.path:
    sys.path.insert(0, str(REPO))

from stockbot.markets.kr.sources.naver_news import (  # noqa: E402
    NAVER_RETENTION_REASON,
    NAVER_SEARCH_RETENTION,
    NAVER_SEARCH_RETENTION_DAYS,
)

SCHEMA = "k1_purge_files.v1"
DEFAULT_ITEMS = ("1", "2", "4", "5", "6", "7", "8", "9", "11", "12", "13", "14", "15", "br")
ALL_ITEMS = ("1", "2", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "br")
EXIT_OK, EXIT_FAILED, EXIT_REFUSED, EXIT_USAGE = 0, 2, 3, 64
#: A temp file younger than this may be a write in flight (item 8 keeps it).
TMP_IN_FLIGHT = timedelta(hours=1)
#: Item 10: the store's writers must have been silent this long (wall clock).
DESK_QUIET = timedelta(minutes=10)
DESK_TASK_PATH = "\\STOCK\\"
DESK_TASKS = ("STOCK Data desk_sections", "STOCK Data desk_collect")
DESK_HEARTBEATS = ("generated_at_utc", "generated_at_utc.python", "generated_at_utc.rust")
#: Hosts of the US news feeds (Finnhub company and market news, the publishers they link). A URL
#: of a semantic file whose host is not US is Naver-found: KR news here comes only from Naver.
US_NEWS_HOSTS = frozenset({
    "finnhub.io", "news.google.com", "www.cnbc.com", "www.bloomberg.com", "www.reuters.com",
    "finance.yahoo.com", "www.marketwatch.com", "www.wsj.com", "seekingalpha.com",
    "www.benzinga.com", "www.chartmill.com", "fintel.io",
})
#: The relevance-filter INFO line of the retired logger form, with title|URL samples.
LOG_SAMPLE_LINE = re.compile(rb"naver_news relevance filter:.*samples=(?!None)")
LOG_TS = re.compile(rb'"ts":\s*"([^"]+)"')


# --------------------------------------------------------------------------- time


def parse_ts(value: object) -> datetime | None:
    """An ISO stamp as an aware UTC instant; naive, empty or unreadable = ``None``."""
    if isinstance(value, bytes):
        value = value.decode("ascii", "replace")
    if not isinstance(value, str) or not value.strip():
        return None
    try:
        moment = datetime.fromisoformat(value.strip().replace("Z", "+00:00"))
    except ValueError:
        return None
    if moment.tzinfo is None or moment.utcoffset() is None:
        return None
    return moment.astimezone(UTC)


def mtime_utc(path: Path) -> datetime:
    return datetime.fromtimestamp(path.stat().st_mtime, UTC)


def iso(moment: datetime | None) -> str | None:
    return None if moment is None else moment.astimezone(UTC).isoformat()


def stamp_or(path: Path, *candidates: tuple[object, str]) -> tuple[datetime, str]:
    """The first readable stamp of ``candidates`` ((value, basis) pairs), else the file's mtime."""
    for value, basis in candidates:
        moment = parse_ts(value)
        if moment is not None:
            return moment, basis
    return mtime_utc(path), "file_mtime"


# --------------------------------------------------------------------------- report


def _size(count: int) -> str:
    """Bytes for a person: MB from one MB up, else KB (a rewrite that adds a reason may grow)."""
    if abs(count) >= 1_048_576:
        return f"{count / 1_048_576:,.1f} MB"
    return f"{count / 1024:,.1f} KB"


def _range(values: Iterable[datetime]) -> list[str] | None:
    values = sorted(values)
    return [iso(values[0]), iso(values[-1])] if values else None


@dataclass
class Report:
    item: str
    title: str
    basis: str
    status: str = "OK"
    files_scanned: int = 0
    files_deleted: int = 0
    files_rewritten: int = 0
    removed: Counter = field(default_factory=Counter)
    kept: Counter = field(default_factory=Counter)
    held: int = 0
    bytes_freed: int = 0
    removed_stored: list[datetime] = field(default_factory=list)
    removed_published: list[datetime] = field(default_factory=list)
    kept_expiry: list[datetime] = field(default_factory=list)
    bases: Counter = field(default_factory=Counter)
    paths: list[dict[str, Any]] = field(default_factory=list)
    notes: list[str] = field(default_factory=list)
    error: str | None = None

    def entry(self, kind: str, stored: datetime, *, expired: bool, basis: str,
              published: object = None) -> None:
        self.bases[basis] += 1
        if expired:
            self.removed[kind] += 1
            self.removed_stored.append(stored)
            moment = parse_ts(published)
            if moment is not None:
                self.removed_published.append(moment)
        else:
            self.kept[kind] += 1
            self.kept_expiry.append(stored + NAVER_SEARCH_RETENTION)

    def refuse(self, reason: str) -> None:
        """Nothing was written: the counts read so far are what a write would have done."""
        self.status = "REFUSED"
        self.error = reason
        self.notes.append(
            f"would have removed {sum(self.removed.values())} entr(ies); nothing written")
        self.removed.clear()
        self.removed_stored.clear()
        self.removed_published.clear()

    def to_dict(self) -> dict[str, Any]:
        return {
            "item": self.item, "title": self.title, "basis": self.basis, "status": self.status,
            "files_scanned": self.files_scanned, "files_deleted": self.files_deleted,
            "files_rewritten": self.files_rewritten,
            "entries_removed": sum(self.removed.values()), "entries_removed_by_kind": dict(self.removed),
            "entries_kept": sum(self.kept.values()), "entries_kept_by_kind": dict(self.kept),
            "held": self.held, "bytes_freed": self.bytes_freed,
            "stored_range_removed": _range(self.removed_stored),
            "published_range_removed": _range(self.removed_published),
            "kept_expiry_range": _range(self.kept_expiry),
            "kept_expiry_by_date": dict(sorted(Counter(
                moment.date().isoformat() for moment in self.kept_expiry).items())),
            "stored_basis_counts": dict(self.bases),
            "paths": self.paths, "notes": self.notes, "error": self.error,
        }

    def line(self) -> str:
        removed = sum(self.removed.values())
        kept = sum(self.kept.values())
        out = (f"#{self.item:<3} {self.title:<34} {self.status:<11} files {self.files_scanned:>5} "
               f"del {self.files_deleted:>4} rew {self.files_rewritten:>3} · removed {removed:>6}")
        stored = _range(self.removed_stored)
        if stored:
            out += f" (stored {stored[0][:10]}..{stored[1][:10]})"
        out += f" · kept {kept:>6}"
        expiry = _range(self.kept_expiry)
        if expiry:
            out += f" (expire {expiry[0][:10]}..{expiry[1][:10]})"
        if self.held:
            out += f" · held {self.held}"
        out += f" · freed {_size(self.bytes_freed)}"
        return out


# --------------------------------------------------------------------------- writing


class _Sink:
    """Counts what a dry-run stream would have written."""

    def __init__(self) -> None:
        self.size = 0

    def write(self, data: bytes) -> int:
        self.size += len(data)
        return len(data)


def _replace_atomic(path: Path, produce: Callable[[IO[bytes]], None]) -> int:
    """Write through ``.<name>.k1purge-<pid>.part`` beside ``path``, fsync, then replace. Any failure
    removes the part file and leaves ``path`` as it was. Returns the new size."""
    part = path.with_name(f".{path.name}.k1purge-{os.getpid()}.part")
    try:
        with open(part, "wb") as handle:
            produce(handle)
            handle.flush()
            os.fsync(handle.fileno())
        for attempt in range(6):
            try:
                os.replace(part, path)
                break
            except PermissionError:
                if attempt == 5:
                    raise
                time.sleep(0.25 * (attempt + 1))
    except BaseException:
        with suppress(OSError):
            part.unlink()
        raise
    return path.stat().st_size


@dataclass
class Ctx:
    data: Path
    stock: Path
    now: datetime
    wall: datetime
    commit: bool
    task_states: Callable[[], dict[str, str]]
    quiet: timedelta = DESK_QUIET

    @property
    def cutoff(self) -> datetime:
        return self.now - NAVER_SEARCH_RETENTION

    def expired(self, stored: datetime) -> bool:
        return stored < self.cutoff

    def rel(self, path: Path) -> str:
        for root, label in ((self.data, "data"), (self.stock, str(self.stock))):
            with suppress(ValueError):
                return f"{label}/{path.relative_to(root).as_posix()}"
        return path.as_posix()

    def removal_record(self, count: int, stored: datetime, basis: str) -> dict[str, Any]:
        return {
            "count": count, "stored_at_utc": iso(stored), "stored_basis": basis,
            "removed_at_utc": iso(self.wall), "retention_days": NAVER_SEARCH_RETENTION_DAYS,
            "reason": NAVER_RETENTION_REASON,
        }

    def delete(self, rep: Report, path: Path, *, removed: int, basis: str) -> None:
        size = path.stat().st_size
        if self.commit:
            path.unlink()
        rep.files_deleted += 1
        rep.bytes_freed += size
        rep.paths.append({"path": self.rel(path), "action": "DELETE", "entries_removed": removed,
                          "bytes": size, "basis": basis})

    def rewrite(self, rep: Report, path: Path, data: bytes, *, removed: int, kept: int,
                copies: Iterable[Path] = ()) -> None:
        targets = [path, *copies]
        for target in targets:
            before = target.stat().st_size
            if self.commit:
                _replace_atomic(target, lambda handle: handle.write(data))
            rep.files_rewritten += 1
            rep.bytes_freed += before - len(data)
            rep.paths.append({"path": self.rel(target), "action": "REWRITE",
                              "entries_removed": removed, "entries_kept": kept,
                              "bytes_before": before, "bytes_after": len(data)})

    def rewrite_stream(self, rep: Report, path: Path, produce: Callable[[Any], None], *,
                       removed: int, kept: int) -> None:
        """``produce(out)`` writes the kept bytes (streamed: a dry-run counts them into a sink)."""
        before = path.stat().st_size
        if self.commit:
            after = _replace_atomic(path, produce)
        else:
            sink = _Sink()
            produce(sink)
            after = sink.size
        rep.files_rewritten += 1
        rep.bytes_freed += before - after
        rep.paths.append({"path": self.rel(path), "action": "REWRITE", "entries_removed": removed,
                          "entries_kept": kept, "bytes_before": before, "bytes_after": after})


# --------------------------------------------------------------------------- JSON


@dataclass(frozen=True)
class JsonFormat:
    indent: int | None
    ensure_ascii: bool
    separators: tuple[str, str]
    crlf: bool
    trailing_newline: bool


def detect_format(raw: bytes) -> JsonFormat:
    """The writer's layout of ``raw`` (indent, ASCII escapes, separators, line ends) so a rewrite
    keeps the file's shape."""
    head = raw[:65536].decode("utf-8", "replace")
    crlf = "\r\n" in head
    text = head.replace("\r\n", "\n")
    match = re.match(r"[\[{]\n( +)\S", text)
    indent = len(match.group(1)) if match else None
    ensure_ascii = re.search(rb"[\x80-\xff]", raw) is None and b"\\u" in raw
    key = re.search(r'"\s*:(.)', text)
    key_sep = ": " if key is None or key.group(1) == " " else ":"
    if indent is None:
        item = re.search(r'[\]}"\d],(.)', text)
        item_sep = ", " if item is not None and item.group(1) == " " else ","
    else:
        item_sep = ","
    return JsonFormat(indent, ensure_ascii, (item_sep, key_sep), crlf, raw.endswith(b"\n"))


def dump_json(doc: Any, fmt: JsonFormat) -> bytes:
    text = json.dumps(doc, ensure_ascii=fmt.ensure_ascii, indent=fmt.indent,
                      separators=fmt.separators, allow_nan=True)
    if fmt.trailing_newline:
        text += "\n"
    if fmt.crlf:
        text = text.replace("\n", "\r\n")
    return text.encode("utf-8")


def read_json(path: Path) -> tuple[Any, bytes] | None:
    """(document, raw bytes), or ``None`` when absent. Unreadable JSON raises ``ValueError``."""
    try:
        raw = path.read_bytes()
    except FileNotFoundError:
        return None
    return json.loads(raw.decode("utf-8-sig")), raw


def is_naver_source(value: object) -> bool:
    return "naver" in str(value or "").lower()


def host_of(url: object) -> str:
    try:
        return (urlparse(str(url or "")).hostname or "").lower()
    except ValueError:
        return ""


def news_token(url: str) -> str:
    """The semantic digest cache token of a news URL (``semantic.digest.digest_path``)."""
    return hashlib.sha256(f"NEWS|{url}".encode()).hexdigest()[:32]


# --------------------------------------------------------------------------- items 1, 2


def item_1(ctx: Ctx, rep: Report) -> None:
    path = ctx.data / "state" / "kr_market_news.json"
    loaded = read_json(path)
    if loaded is None:
        rep.status = "NOT_PRESENT"
        return
    doc, raw = loaded
    rep.files_scanned = 1
    rows = doc.get("rows") if isinstance(doc, dict) and isinstance(doc.get("rows"), list) else []
    if not rows:
        rep.notes.append("no rows stored")
        return
    stored, basis = stamp_or(path, (doc.get("generated_at_utc"), "generated_at_utc"))
    expired = ctx.expired(stored)
    for row in rows:
        rep.entry("row", stored, expired=expired, basis=basis,
                  published=row.get("published_at") if isinstance(row, dict) else None)
    if expired:
        doc = dict(doc)
        doc["rows"] = []
        doc["status"] = "EXPIRED"
        doc["expired_rows"] = ctx.removal_record(len(rows), stored, basis)
        ctx.rewrite(rep, path, dump_json(doc, detect_format(raw)), removed=len(rows), kept=0)


def _expire_items(ctx: Ctx, rep: Report, row: dict, stored: datetime, basis: str,
                  kind: str) -> int:
    """Row ``items`` that are Naver search results, removed when ``stored`` is past the window."""
    items = row.get("items") if isinstance(row.get("items"), list) else []
    naver = [i for i in items if isinstance(i, dict)
             and (row.get("market") == "KR" or is_naver_source(i.get("source")))]
    if not naver:
        return 0
    expired = ctx.expired(stored)
    for item in naver:
        rep.entry(kind, stored, expired=expired, basis=basis, published=item.get("published_at"))
    if not expired:
        return 0
    row["items"] = [i for i in items if not any(i is n for n in naver)]
    row["items_expired"] = ctx.removal_record(len(naver), stored, basis)
    return len(naver)


def item_2(ctx: Ctx, rep: Report) -> None:
    path = ctx.data / "state" / "watchlist_news.json"
    loaded = read_json(path)
    if loaded is None:
        rep.status = "NOT_PRESENT"
        return
    doc, raw = loaded
    rep.files_scanned = 1
    removed = 0
    for row in doc.get("rows") or []:
        if not isinstance(row, dict):
            continue
        stored, basis = stamp_or(path, (row.get("fetched_at_utc"), "row fetched_at_utc"),
                                 (doc.get("generated_at_utc"), "file generated_at_utc"))
        removed += _expire_items(ctx, rep, row, stored, basis, "item")
    if removed:
        ctx.rewrite(rep, path, dump_json(doc, detect_format(raw)), removed=removed,
                    kept=sum(rep.kept.values()))


# --------------------------------------------------------------------------- items 4, 5, 6


@dataclass
class SemanticIndex:
    """The semantic news file's URLs split US / Naver-found (module doc, items 4-6)."""

    us_hosts: frozenset[str]
    us_urls: set[str]
    kr_urls: set[str]

    def is_us(self, url: str) -> bool:
        return url in self.us_urls or (url not in self.kr_urls and host_of(url) in self.us_hosts)


def _is_naver_item(item: dict) -> bool:
    return (item.get("market") == "KR" or is_naver_source(item.get("source_name"))
            or "KR_MARKET_NEWS" in (item.get("origin") or []))


def semantic_index(ctx: Ctx) -> SemanticIndex:
    path = ctx.data / "observe" / "semantic" / "news_semantic.json"
    loaded = read_json(path) if path.exists() else None
    doc = loaded[0] if loaded else {}
    items = doc.get("items") if isinstance(doc.get("items"), dict) else {}
    us_urls = {url for url, item in items.items() if isinstance(item, dict) and not _is_naver_item(item)}
    kr_urls = {url for url, item in items.items() if isinstance(item, dict) and _is_naver_item(item)}
    hosts = US_NEWS_HOSTS | {host_of(url) for url in us_urls}
    return SemanticIndex(frozenset(h for h in hosts if h), us_urls, kr_urls)


def item_4(ctx: Ctx, rep: Report) -> None:
    path = ctx.data / "observe" / "semantic" / "news_semantic.json"
    loaded = read_json(path)
    if loaded is None:
        rep.status = "NOT_PRESENT"
        return
    doc, raw = loaded
    rep.files_scanned = 1
    index = semantic_index(ctx)
    file_stamp = (doc.get("generated_at_utc"), "file generated_at_utc")
    items = doc.get("items") if isinstance(doc.get("items"), dict) else {}
    gone_items = 0
    for url in list(items):
        item = items[url]
        if not isinstance(item, dict) or not _is_naver_item(item):
            continue
        stored, basis = stamp_or(path, (item.get("first_seen_at_utc"), "item first_seen_at_utc"),
                                 file_stamp)
        expired = ctx.expired(stored)
        rep.entry("item", stored, expired=expired, basis=basis, published=item.get("published_at"))
        if expired:
            del items[url]
            gone_items += 1
    first_seen = doc.get("first_seen") if isinstance(doc.get("first_seen"), dict) else {}
    gone_seen = 0
    for url in list(first_seen):
        if index.is_us(url):
            continue
        stored, basis = stamp_or(path, (first_seen[url], "first_seen value"), file_stamp)
        expired = ctx.expired(stored)
        rep.entry("first_seen", stored, expired=expired, basis=basis)
        if expired:
            del first_seen[url]
            gone_seen += 1
    rep.notes.append(f"US items kept {len(index.us_urls)} (outside K1)")
    if gone_items or gone_seen:
        doc.setdefault("k1_purges", []).append({
            "purged_at_utc": iso(ctx.wall), "items_removed": gone_items,
            "first_seen_removed": gone_seen, "retention_days": NAVER_SEARCH_RETENTION_DAYS,
            "reason": NAVER_RETENTION_REASON,
        })
        ctx.rewrite(rep, path, dump_json(doc, detect_format(raw)), removed=gone_items + gone_seen,
                    kept=sum(rep.kept.values()))


def _json_or_none(path: Path) -> dict | None:
    try:
        doc = json.loads(path.read_bytes().decode("utf-8-sig"))
    except (OSError, ValueError):
        return None
    return doc if isinstance(doc, dict) else None


def item_5(ctx: Ctx, rep: Report) -> None:
    folder = ctx.data / "observe" / "semantic" / "cache" / "news"
    if not folder.is_dir():
        rep.status = "NOT_PRESENT"
        return
    index = semantic_index(ctx)
    unreadable = 0
    for path in sorted(folder.glob("*.json")):
        rep.files_scanned += 1
        doc = _json_or_none(path)
        url = str((doc or {}).get("url") or "")
        if not url:
            unreadable += 1
            continue
        if index.is_us(url):
            continue
        stored, basis = stamp_or(path, (doc.get("fetched_at_utc"), "fetched_at_utc"))
        expired = ctx.expired(stored)
        rep.entry("body", stored, expired=expired, basis=basis)
        if expired:
            ctx.delete(rep, path, removed=1, basis=basis)
    if unreadable:
        rep.notes.append(f"{unreadable} file(s) without a readable url kept — not attributable")


def item_6(ctx: Ctx, rep: Report) -> None:
    folder = ctx.data / "observe" / "semantic" / "cache" / "digests"
    if not folder.is_dir():
        rep.status = "NOT_PRESENT"
        return
    index = semantic_index(ctx)
    urls = set(index.us_urls) | set(index.kr_urls)
    semantic = ctx.data / "observe" / "semantic" / "news_semantic.json"
    doc = _json_or_none(semantic) if semantic.exists() else None
    urls |= set((doc or {}).get("first_seen") or {})
    bodies = ctx.data / "observe" / "semantic" / "cache" / "news"
    if bodies.is_dir():
        for path in bodies.glob("*.json"):
            body = _json_or_none(path)
            if body and body.get("url"):
                urls.add(str(body["url"]))
    for path in folder.glob("news_*.json"):
        digest = _json_or_none(path)
        if digest and digest.get("key"):
            urls.add(str(digest["key"]))
    us_tokens = {news_token(url) for url in urls if index.is_us(url)}
    kr_tokens = {news_token(url) for url in urls if not index.is_us(url)}
    attribution = Counter()
    for path in sorted(folder.iterdir()):
        name = path.name
        if name.startswith("news_") and name.endswith(".json"):
            kind, token = "digest", name[len("news_"):-len(".json")]
        elif name.startswith("direction_news_") and name.endswith(".json"):
            kind, token = "direction", name[len("direction_news_"):-len(".json")]
        else:
            continue
        rep.files_scanned += 1
        if token in us_tokens:
            continue
        attribution["KR URL token" if token in kr_tokens else "not a US URL token"] += 1
        record = _json_or_none(path) or {}
        stored, basis = stamp_or(path, (record.get("created_at_utc"), "created_at_utc"))
        expired = ctx.expired(stored)
        rep.entry(kind, stored, expired=expired, basis=basis)
        if expired:
            ctx.delete(rep, path, removed=1, basis=basis)
    rep.notes.append("attribution " + ", ".join(f"{k}={v}" for k, v in sorted(attribution.items())))


# --------------------------------------------------------------------------- item 7


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(8 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def purge_snapshot(ctx: Ctx, rep: Report, doc: dict, path: Path) -> int:
    """The Naver entries of one surface snapshot past the window, out in place (item 7)."""
    snapshot_stamp = (doc.get("generated_at_utc"), "snapshot generated_at_utc")
    removed = 0
    analysis = doc.get("company_analysis") if isinstance(doc.get("company_analysis"), dict) else {}
    for item in analysis.get("items") or []:
        full = item.get("full") if isinstance(item, dict) and isinstance(item.get("full"), dict) else None
        if not full or not isinstance(full.get("news"), list):
            continue
        stored, basis = stamp_or(path, (full.get("pit_cutoff"), "analysis full.pit_cutoff"),
                                 snapshot_stamp)
        expired = ctx.expired(stored)
        kept_rows = []
        for row in full["news"]:
            naver = isinstance(row, dict) and (item.get("market") == "KR" or is_naver_source(row.get("source")))
            if not naver:
                kept_rows.append(row)
                continue
            rep.entry("company_news", stored, expired=expired, basis=basis, published=row.get("published_at"))
            if expired:
                removed += 1
            else:
                kept_rows.append(row)
        full["news"] = kept_rows
    news = doc.get("watchlist_news") if isinstance(doc.get("watchlist_news"), dict) else {}
    for row in news.get("rows") or []:
        if isinstance(row, dict):
            stored, basis = stamp_or(path, (row.get("fetched_at_utc"), "watchlist row fetched_at_utc"),
                                     (news.get("generated_at_utc"), "watchlist generated_at_utc"),
                                     snapshot_stamp)
            removed += _expire_items(ctx, rep, row, stored, basis, "watchlist_news")
    market = doc.get("kr_market_news") if isinstance(doc.get("kr_market_news"), dict) else {}
    rows = market.get("rows") if isinstance(market.get("rows"), list) else []
    if rows:
        stored, basis = stamp_or(path, (market.get("generated_at_utc"), "kr_market_news generated_at_utc"),
                                 snapshot_stamp)
        expired = ctx.expired(stored)
        for row in rows:
            rep.entry("kr_market_news", stored, expired=expired, basis=basis,
                      published=row.get("published_at") if isinstance(row, dict) else None)
        if expired:
            removed += len(rows)
            market["rows"] = []
            market["status"] = "EXPIRED"
            market["expired_rows"] = ctx.removal_record(len(rows), stored, basis)
    candidates = doc.get("candidates") if isinstance(doc.get("candidates"), dict) else {}
    removed += _drop_news_digest(ctx, rep, candidates, path, snapshot_stamp, "candidates news_digest")
    interp = doc.get("interpretation") if isinstance(doc.get("interpretation"), dict) else {}
    removed += _drop_interpretation_notes(ctx, rep, interp, path, snapshot_stamp)
    return removed


def _drop_news_digest(ctx: Ctx, rep: Report, holder: dict, path: Path,
                      fallback: tuple[object, str], kind: str) -> int:
    """``holder["news_digest"]`` (the scan's Naver news, one stored time) out when past the window:
    the key goes (absent = no news reference, as old files) and ``news_digest_removed`` says why."""
    digest = holder.get("news_digest")
    if not isinstance(digest, list) or not digest:
        return 0
    stored, basis = stamp_or(path, (holder.get("created_at_utc"), "created_at_utc"), fallback)
    expired = ctx.expired(stored)
    for row in digest:
        rep.entry(kind, stored, expired=expired, basis=basis,
                  published=row.get("published_at") if isinstance(row, dict) else None)
    if not expired:
        return 0
    del holder["news_digest"]
    holder["news_digest_removed"] = ctx.removal_record(len(digest), stored, basis)
    return len(digest)


def _drop_interpretation_notes(ctx: Ctx, rep: Report, interp: dict, path: Path,
                               fallback: tuple[object, str]) -> int:
    """The LLM interpretation's news notes (kr_news_notes: Naver titles; news_notes: written by
    the same call whose input held the Naver titles) emptied when past the window — the keys stay
    (the desk reads them)."""
    notes = [(key, interp.get(key)) for key in ("kr_news_notes", "news_notes")]
    notes = [(key, value) for key, value in notes if isinstance(value, list) and value]
    if not notes:
        return 0
    stored, basis = stamp_or(path, (interp.get("generated_at_utc"), "interpretation generated_at_utc"),
                             fallback)
    expired = ctx.expired(stored)
    count = 0
    for key, value in notes:
        for _ in value:
            rep.entry(key, stored, expired=expired, basis=basis)
        count += len(value)
    if not expired:
        return 0
    for key, _value in notes:
        interp[key] = []
    interp["news_notes_removed"] = ctx.removal_record(count, stored, basis)
    return count


def item_7(ctx: Ctx, rep: Report) -> None:
    observe = ctx.data / "observe"
    paths = [p for p in (observe / "surface_snapshot.json", observe / "surface_desk_snapshot.json")
             if p.exists()]
    if not paths:
        rep.status = "NOT_PRESENT"
        return
    groups: dict[str, list[Path]] = {}
    for path in paths:
        groups.setdefault(_sha256(path), []).append(path)
    if len(groups) < len(paths):
        rep.notes.append("the two snapshots are byte-identical — processed once, written to both")
    for group in groups.values():
        head = group[0]
        rep.files_scanned += len(group)
        raw = head.read_bytes()
        fmt = detect_format(raw)
        doc = json.loads(raw.decode("utf-8-sig"))
        del raw  # 143 MB each: hold one copy at a time
        removed = purge_snapshot(ctx, rep, doc, head)
        if removed:
            if len(group) > 1:
                # Counted once per content: the copies hold the same entries.
                rep.notes.append(f"{removed} entries removed per copy x {len(group)} copies")
            doc.setdefault("k1_purges", []).append({
                "purged_at_utc": iso(ctx.wall), "entries_removed": removed,
                "retention_days": NAVER_SEARCH_RETENTION_DAYS, "reason": NAVER_RETENTION_REASON,
            })
            data = dump_json(doc, fmt)
            del doc
            ctx.rewrite(rep, head, data, removed=removed, kept=sum(rep.kept.values()),
                        copies=group[1:])


# --------------------------------------------------------------------------- items 8, 9


def item_8(ctx: Ctx, rep: Report) -> None:
    observe = ctx.data / "observe"
    in_flight = 0
    for path in sorted(observe.glob("tmp*.tmp")):
        if not path.is_file():
            continue
        rep.files_scanned += 1
        modified = mtime_utc(path)
        if ctx.wall - modified < TMP_IN_FLIGHT:
            in_flight += 1
            continue
        rep.entry("temp file", modified, expired=True, basis="file_mtime")
        ctx.delete(rep, path, removed=1, basis="file_mtime (temp copy — deleted whatever its age)")
    if in_flight:
        rep.notes.append(f"{in_flight} temp file(s) written within the last hour kept (in-flight write)")


def item_9(ctx: Ctx, rep: Report) -> None:
    folder = ctx.data / "observe" / "candidates"
    if not folder.is_dir():
        rep.status = "NOT_PRESENT"
        return
    for path in sorted(folder.glob("KR_*.json")):
        rep.files_scanned += 1
        raw = path.read_bytes()
        doc = json.loads(raw.decode("utf-8-sig"))
        provenance = doc.get("provenance") if isinstance(doc, dict) else None
        if not isinstance(provenance, dict) or not provenance.get("news_digest"):
            continue
        # The digest's stored time is the scan file's own created_at_utc.
        holder = {"news_digest": provenance["news_digest"], "created_at_utc": doc.get("created_at_utc")}
        removed = _drop_news_digest(ctx, rep, holder, path, (None, "file_mtime"), "news_digest")
        if removed:
            del provenance["news_digest"]
            provenance["news_digest_removed"] = holder["news_digest_removed"]
            ctx.rewrite(rep, path, dump_json(doc, detect_format(raw)), removed=removed, kept=0)


# --------------------------------------------------------------------------- item 10


class TaskProbeError(RuntimeError):
    pass


def windows_task_states() -> dict[str, str]:
    """``{task name: State}`` of the desk tasks (``Get-ScheduledTask``, read only); a task that is
    not registered is ``ABSENT``."""
    names = ",".join(f"'{name}'" for name in DESK_TASKS)
    script = (
        f"foreach ($n in @({names})) {{ $t = Get-ScheduledTask -TaskPath '{DESK_TASK_PATH}' "
        "-TaskName $n -ErrorAction SilentlyContinue; if ($t) { \"$n|$($t.State)\" } "
        "else { \"$n|ABSENT\" } }"
    )
    try:
        done = subprocess.run(
            ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script],
            capture_output=True, text=True, timeout=90, check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise TaskProbeError(f"task state query failed ({type(exc).__name__})") from exc
    if done.returncode != 0:
        raise TaskProbeError(f"task state query exit {done.returncode}")
    states = {}
    for line in done.stdout.splitlines():
        name, sep, state = line.strip().partition("|")
        if sep:
            states[name] = state
    missing = [name for name in DESK_TASKS if name not in states]
    if missing:
        raise TaskProbeError(f"task state query answered no line for {missing}")
    return states


def desk_refusals(ctx: Ctx, meta: dict[str, str]) -> list[str]:
    """Why item 10 may not write now (empty = the writers are stopped)."""
    reasons = []
    try:
        states = ctx.task_states()
    except TaskProbeError as exc:
        reasons.append(f"작업 상태를 읽지 못함: {exc}")
        states = {}
    for name in DESK_TASKS:
        state = states.get(name)
        if state is not None and state not in ("Disabled", "ABSENT"):
            reasons.append(f"예약 작업 {DESK_TASK_PATH}{name} 상태 {state} — Disabled 로 멈춘 뒤 실행")
    for key in DESK_HEARTBEATS:
        beat = parse_ts(meta.get(key))
        if beat is not None and ctx.wall - beat < ctx.quiet:
            age = int((ctx.wall - beat).total_seconds())
            reasons.append(f"저장소 쓰기 {key} 가 {age}초 전 — {int(ctx.quiet.total_seconds() // 60)}분 조용한 뒤 실행")
    return reasons


def desk_section_edits(ctx: Ctx, rep: Report, db: Path) -> tuple[dict[str, Any], dict[str, str]]:
    """(the section payloads to publish, the store's meta) — read only."""
    con = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=10)
    try:
        con.execute("PRAGMA query_only=1")
        meta = dict(con.execute("SELECT key, value FROM meta").fetchall())
        rows = {name: (json.loads(payload), written)
                for name, payload, written in con.execute(
                    "SELECT name, payload, written_at_utc FROM section "
                    "WHERE name IN ('candidates', 'interpretation')")}
    finally:
        con.close()
    edits: dict[str, Any] = {}
    if "candidates" in rows:
        payload, written = rows["candidates"]
        if _drop_news_digest(ctx, rep, payload, db, (written, "row written_at_utc"),
                             "candidates news_digest"):
            edits["candidates"] = payload
    if "interpretation" in rows:
        payload, written = rows["interpretation"]
        if _drop_interpretation_notes(ctx, rep, payload, db, (written, "row written_at_utc")):
            edits["interpretation"] = payload
    return edits, meta


def item_10(ctx: Ctx, rep: Report) -> None:
    db = ctx.data / "observe" / "desk_sections.sqlite"
    if not db.exists():
        rep.status = "NOT_PRESENT"
        return
    rep.files_scanned = 1
    edits, meta = desk_section_edits(ctx, rep, db)
    reasons = desk_refusals(ctx, meta)
    if not edits:
        rep.notes.append("no section row past the window")
        if reasons:
            rep.notes.append("a write would be refused now: " + " · ".join(reasons))
        return
    if not ctx.commit:
        rep.paths.append({"path": ctx.rel(db), "action": "PUBLISH (pending)", "sections": sorted(edits)})
        if reasons:
            rep.notes.append("commit would refuse now: " + " · ".join(reasons))
        return
    if reasons:
        rep.refuse(" · ".join(reasons))
        return
    from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock
    from stockbot.surface.desk_sections.store import ORIGIN_LEGACY_FROZEN, DeskSectionStore

    lock_path = ctx.data / "state" / "data_jobs" / "desk_sections.lock"
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with open(lock_path, "a+", encoding="utf-8") as handle:
        if not try_lock_exclusive(handle, nonblocking=True):
            rep.refuse("desk_sections 작업이 잠금을 쥐고 있음(실행 중) — 끝난 뒤 실행")
            return
        try:
            before = db.stat().st_size
            receipt = DeskSectionStore(db).publish(
                generated_at_utc=iso(ctx.wall) or "",
                surface_schema=meta.get("surface_schema") or "surface_snapshot.v1",
                sections=edits, origin=ORIGIN_LEGACY_FROZEN, heartbeat=False,
            )
        finally:
            unlock(handle)
    rep.files_rewritten = 1
    rep.paths.append({"path": ctx.rel(db), "action": "PUBLISH", "sections": sorted(edits),
                      "revision": receipt.revision, "changed": list(receipt.changed),
                      "bytes_before": before, "bytes_after": db.stat().st_size})


# --------------------------------------------------------------------------- items 11, 12, 13


def _has_naver_news_fact(doc: dict) -> int:
    """How many facts of a session brief came from a Naver feed (``kr_news`` input)."""
    return sum(
        1 for fact in doc.get("facts") or []
        if isinstance(fact, dict) and (
            fact.get("input") == "kr_news"
            or any(name in str(fact.get("source") or "") for name in ("kr_market_news", "watchlist_news")))
    )


def item_11(ctx: Ctx, rep: Report) -> None:
    root = ctx.data / "state" / "session_briefs" / "KR"
    if not root.is_dir():
        rep.status = "NOT_PRESENT"
        return
    emptied: set[Path] = set()
    for path in sorted(root.rglob("*.json")):
        rep.files_scanned += 1
        doc = _json_or_none(path)
        if doc is None:
            rep.notes.append(f"unreadable brief kept: {ctx.rel(path)}")
            continue
        facts = _has_naver_news_fact(doc)
        if not facts:
            continue
        stored, basis = stamp_or(path, (doc.get("generated_at"), "brief generated_at"))
        expired = ctx.expired(stored)
        for _ in range(facts):
            rep.entry("kr_news fact", stored, expired=expired, basis=basis)
        if expired:
            ctx.delete(rep, path, removed=facts, basis=basis)
            emptied.add(path.parent)
    # A phase / date folder our deletions emptied goes too (the reader lists the folders).
    gone = {entry["path"] for entry in rep.paths if entry["action"] == "DELETE"}
    for folder in sorted(emptied, key=lambda p: len(p.parts), reverse=True):
        for candidate in (folder, folder.parent):
            if candidate == root or ctx.rel(candidate) in gone or not candidate.is_dir():
                continue
            if any(ctx.rel(child) not in gone for child in candidate.iterdir()):
                break
            if ctx.commit:
                candidate.rmdir()
            gone.add(ctx.rel(candidate))
            rep.paths.append({"path": ctx.rel(candidate), "action": "RMDIR (emptied)"})


def item_12(ctx: Ctx, rep: Report) -> None:
    path = ctx.data / "state" / "interpretation_brief.json"
    if not path.exists():
        rep.status = "NOT_PRESENT"
        return
    rep.files_scanned = 1
    doc = _json_or_none(path) or {}
    if "kr_news_blank_reason" in doc:
        # Written by the producer that takes no Naver input (interpretation_brief, K1).
        rep.notes.append("written without Naver input (kr_news_blank_reason present) — kept")
        return
    notes = len(doc.get("kr_news_notes") or [])
    stored, basis = stamp_or(path, (doc.get("generated_at_utc"), "generated_at_utc"))
    expired = ctx.expired(stored)
    rep.entry("brief", stored, expired=expired, basis=basis)
    rep.notes.append(f"kr_news_notes {notes} (the LLM call's input held the Naver titles)")
    if expired:
        ctx.delete(rep, path, removed=1, basis=basis)


def item_13(ctx: Ctx, rep: Report) -> None:
    state = ctx.data / "state"
    found = False
    for folder, stamp_of in (
        ("company_decision_packets",
         lambda doc: ((doc.get("analysis_lineage") or {}).get("pit_cutoff"), "analysis_lineage.pit_cutoff")),
        ("company_research_advice", lambda doc: (doc.get("generated_at_utc"), "generated_at_utc")),
    ):
        directory = state / folder
        if not directory.is_dir():
            continue
        found = True
        for path in sorted(directory.glob("KR_*.json")):
            rep.files_scanned += 1
            raw = path.read_bytes()
            if re.search(rb"(?i)naver", raw) is None:
                continue
            try:
                doc = json.loads(raw.decode("utf-8-sig"))
            except ValueError:
                doc = {}
            stored, basis = stamp_or(path, stamp_of(doc if isinstance(doc, dict) else {}))
            expired = ctx.expired(stored)
            rep.entry(folder, stored, expired=expired, basis=basis)
            if expired:
                ctx.delete(rep, path, removed=1, basis=basis)
    if not found:
        rep.status = "NOT_PRESENT"


# --------------------------------------------------------------------------- items 14, 15


def _sample_line_stamp(line: bytes, fallback: datetime) -> tuple[datetime, str] | None:
    """(stored time, basis) of a relevance-filter line carrying title/URL samples, else ``None``."""
    if b"aver" not in line or not LOG_SAMPLE_LINE.search(line):
        return None
    match = LOG_TS.search(line)
    stored = parse_ts(match.group(1)) if match else None
    return (stored, "line ts") if stored is not None else (fallback, "file_mtime")


def _filter_log(ctx: Ctx, rep: Report, path: Path, kind: str) -> None:
    """The sample-carrying lines of one log past the window, out; every other byte kept."""
    fallback = mtime_utc(path)
    removed = kept = 0
    with open(path, "rb") as handle:
        for line in handle:
            stamp = _sample_line_stamp(line, fallback)
            if stamp is None:
                continue
            expired = ctx.expired(stamp[0])
            rep.entry(kind, stamp[0], expired=expired, basis=stamp[1])
            removed += expired
            kept += not expired
    if not removed:
        return

    def produce(out: Any) -> None:
        with open(path, "rb") as source:
            for line in source:
                stamp = _sample_line_stamp(line, fallback)
                if stamp is not None and ctx.expired(stamp[0]):
                    continue
                out.write(line)

    ctx.rewrite_stream(rep, path, produce, removed=removed, kept=kept)


def item_14(ctx: Ctx, rep: Report) -> None:
    observe = ctx.data / "observe"
    paths = sorted(p for p in observe.glob("stock_analysis_worker.log*") if p.is_file())
    if not paths:
        rep.status = "NOT_PRESENT"
        return
    for path in paths:
        rep.files_scanned += 1
        _filter_log(ctx, rep, path, "log line")


def item_15(ctx: Ctx, rep: Report) -> None:
    tmp = ctx.stock / "tmp"
    if not tmp.is_dir():
        rep.status = "NOT_PRESENT"
        return
    for folder in sorted(tmp.glob("deploy-*")):
        if not folder.is_dir():
            continue
        for path in sorted([*folder.glob("*.txt"), *folder.glob("*.log")]):
            rep.files_scanned += 1
            _filter_log(ctx, rep, path, "log line")


# --------------------------------------------------------------------------- broker reports


_DISCOVERED_NAME = re.compile(r"^[0-9A-Z]{6}_[A-Za-z0-9.-]+_(?P<rest>.+)\.pdf$")


def item_br(ctx: Ctx, rep: Report) -> None:
    root = ctx.data / "observe" / "broker_reports"
    if not root.is_dir():
        rep.status = "NOT_PRESENT"
        return
    titled = 0
    for path in sorted(root.glob("*/*.json")):
        rep.files_scanned += 1
        doc = _json_or_none(path)
        if not doc or not str(doc.get("discovery_source") or "").startswith("NAVER_SEARCH"):
            continue
        rep.held += 1
        match = _DISCOVERED_NAME.match(str(doc.get("source_file") or ""))
        # The URL-built name (stockbot.analysis.discover_broker_reports) ends with a 10-hex digest.
        if match and not re.search(r"_[0-9a-f]{10}$", match.group("rest")):
            titled += 1
    rep.notes.append(
        "a Naver-discovered record keeps the publisher's PDF path, its own URL (source_url) and "
        "registered_at — none of the Naver answer is stored in the record")
    if titled:
        rep.notes.append(
            f"{titled} record(s) carry an inbox file name made from the search title (source_file/"
            "processed_relpath) — bound to the data/inbox original, held for the lead's decision")


ITEMS: dict[str, tuple[str, str, Callable[[Ctx, Report], None]]] = {
    "1": ("kr_market_news.json", "file generated_at_utc", item_1),
    "2": ("watchlist_news.json KR", "row fetched_at_utc", item_2),
    "4": ("news_semantic.json", "item first_seen_at_utc / first_seen value", item_4),
    "5": ("semantic cache/news", "fetched_at_utc", item_5),
    "6": ("semantic cache/digests news", "created_at_utc", item_6),
    "7": ("surface snapshots", "analysis pit_cutoff / row and section stamps", item_7),
    "8": ("observe tmp*.tmp", "temp copies (age not applied)", item_8),
    "9": ("candidates KR_* news_digest", "file created_at_utc", item_9),
    "10": ("desk_sections.sqlite", "payload created_at_utc / generated_at_utc", item_10),
    "11": ("session_briefs KR", "brief generated_at", item_11),
    "12": ("interpretation_brief.json", "generated_at_utc", item_12),
    "13": ("company packets/advice KR_*", "pit_cutoff / generated_at_utc", item_13),
    "14": ("stock_analysis_worker.log*", "line ts", item_14),
    "15": ("C:/stock/tmp deploy-* txt", "line ts", item_15),
    "br": ("broker_reports (report only)", "registered_at", item_br),
}


# --------------------------------------------------------------------------- run


def run(ctx: Ctx, only: Iterable[str]) -> tuple[list[Report], int]:
    reports: list[Report] = []
    code = EXIT_OK
    for key in only:
        title, basis, fn = ITEMS[key]
        rep = Report(key, title, basis)
        try:
            fn(ctx, rep)
        except Exception as exc:  # one file's failure: its original stays, the run goes on
            rep.status = "FAILED"
            rep.error = f"{type(exc).__name__}: {exc}"[:400]
        if rep.status == "FAILED":
            code = max(code, EXIT_FAILED)
        elif rep.status == "REFUSED":
            code = EXIT_REFUSED if code == EXIT_OK else code
        reports.append(rep)
    return reports, code


def write_receipt(ctx: Ctx, reports: list[Report], only: list[str], code: int) -> Path:
    folder = ctx.data / "state" / "k1_purge"
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / f"files-{ctx.wall.date().isoformat()}.json"
    doc = _json_or_none(path) if path.exists() else None
    if not doc or doc.get("schema") != SCHEMA:
        doc = {"schema": SCHEMA, "runs": []}
    doc["runs"].append({
        "ran_at_utc": iso(ctx.wall), "now_utc": iso(ctx.now), "cutoff_utc": iso(ctx.cutoff),
        "retention_days": NAVER_SEARCH_RETENTION_DAYS, "items": only, "exit": code,
        "rule": "entry removed when its stored time is before now - 21 days (NAVER API terms "
                "search 2.4, source-terms addendum K1, owner approval 2026-10-18)",
        "reports": [rep.to_dict() for rep in reports],
    })
    data = (json.dumps(doc, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    _replace_atomic(path, lambda handle: handle.write(data))
    return path


def parse_only(text: str | None) -> list[str]:
    if text is None:
        return list(DEFAULT_ITEMS)
    wanted = [part.strip().lstrip("#").lower() for part in text.split(",") if part.strip()]
    unknown = [part for part in wanted if part not in ITEMS]
    if unknown:
        raise ValueError(f"unknown item(s) {unknown}; known: {', '.join(ALL_ITEMS)}")
    return [key for key in ALL_ITEMS if key in wanted]


def main(argv: list[str] | None = None, *, task_states: Callable[[], dict[str, str]] | None = None,
         wall: datetime | None = None) -> int:
    parser = argparse.ArgumentParser(prog="k1_purge_files.py", description=__doc__.split("\n")[0])
    parser.add_argument("--mode", choices=("dry-run", "commit"), required=True)
    parser.add_argument("--now", help="retention reference instant (ISO with offset; default now)")
    parser.add_argument("--only", help="comma list of items (1,2,4..15,br); 10 only when named")
    parser.add_argument("--data-root", default=str(REPO / "data"))
    parser.add_argument("--stock-root", default="C:/stock")
    args = parser.parse_args(argv)
    try:
        only = parse_only(args.only)
    except ValueError as exc:
        print(exc, file=sys.stderr)
        return EXIT_USAGE
    wall = wall or datetime.now(UTC)
    now = wall
    if args.now:
        now = parse_ts(args.now)
        if now is None:
            print("--now needs an ISO instant with an offset", file=sys.stderr)
            return EXIT_USAGE
    data = Path(args.data_root)
    if not data.is_dir():
        print(f"data root {data} is not a directory", file=sys.stderr)
        return EXIT_USAGE
    ctx = Ctx(data=data, stock=Path(args.stock_root), now=now, wall=wall,
              commit=args.mode == "commit", task_states=task_states or windows_task_states)
    print(f"k1_purge_files {args.mode}: data={data} stock={ctx.stock} now={iso(now)} "
          f"cutoff={iso(ctx.cutoff)} items={','.join(only)}")
    if args.only is None:
        print("  item 10 (desk_sections.sqlite) runs only with --only 10, its writers stopped")
    reports, code = run(ctx, only)
    for rep in reports:
        print("  " + rep.line())
        for note in rep.notes:
            print(f"        - {note}")
        if rep.error:
            print(f"        ! {rep.error}")
    if ctx.commit:
        try:
            receipt = write_receipt(ctx, reports, only, code)
        except OSError as exc:
            print(f"  ! receipt not written ({type(exc).__name__}: {exc}) - the lines above are the record",
                  file=sys.stderr)
            return max(code, EXIT_FAILED)
        print(f"  receipt {receipt}")
    else:
        print("  dry-run: nothing written")
    return code


if __name__ == "__main__":
    raise SystemExit(main())
