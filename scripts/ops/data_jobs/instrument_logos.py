#!/usr/bin/env python3
"""Instrument logos — fetch each atlas instrument's logo **once** into one SQLite file.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\instrument_logos.py
        [--markets KR,US] [--data-root data] [--db PATH] [--workers 4] [--limit N] [--sample N]
        [--retry-missed-after-days 30] [--refresh]

The desk's 관계망 (plan/UI.md §21.2) draws a node per instrument with its logo; the Rust surface
serves the bytes from ``<data-root>/state/instrument_logos.sqlite`` (``GET /api/v1/atlas/logo``,
read only) and draws the name's first letter when there is none. This job is the only writer.

* **Roster** = what the atlas draws: KR = ``kis_sector_master.json`` stock rows (group ``ST``),
  US = ``us_universe_master.json`` symbols with their listing venue.
* **Sources** (public image hosts, no key, no account): :data:`SOURCES` in order — the first
  answer that is a PNG or a clean SVG within :data:`MAX_BYTES` is kept. No terms of use grant
  reuse of these images explicitly; the store is for this owner's local, non-distributed desk
  only (stated in the report). Nothing is fetched on a request — the desk never calls out.
* **Safety of stored bytes**: PNG by magic number; SVG only without script, event handlers,
  ``javascript:``, ``foreignObject``, entity declarations or external references
  (:func:`clean_svg`). The route also serves them sandboxed.
* **Once**: an instrument with a stored logo is not fetched again (``--refresh`` to redo); one
  every source refused is recorded in ``misses`` with the reason and retried only after
  ``--retry-missed-after-days``.
* Storage = one SQLite file (rollback journal, so the read-only surface opens it without a WAL
  index), table ``logos`` (bytes as BLOB) + ``misses`` + ``meta.schema = instrument_logos.v1``.
  No file per instrument, no JSON.

No trading authority, no credential: the process reads no env file.

Exit: 0 = done · 2 = every request of the run failed (network down) · 3 = the store could not be
written.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import random
import re
import sqlite3
import sys
import time
import urllib.error
import urllib.request
from collections import Counter
from collections.abc import Callable, Iterable
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parent))

JOB = "instrument_logos"
SCHEMA = "instrument_logos.v1"
MAX_BYTES = 64 * 1024
TIMEOUT_S = 10.0
USER_AGENT = "stockbot-desk-logo/1 (personal, non-distributed desk)"

DDL = """
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS logos (
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  code TEXT NOT NULL,
  source TEXT NOT NULL,
  source_url TEXT NOT NULL,
  content_type TEXT NOT NULL CHECK (content_type IN ('image/png', 'image/svg+xml')),
  bytes BLOB NOT NULL,
  sha256 TEXT NOT NULL,
  fetched_at_us INTEGER NOT NULL,
  PRIMARY KEY (market, code)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS misses (
  market TEXT NOT NULL,
  code TEXT NOT NULL,
  tried TEXT NOT NULL,
  reason TEXT NOT NULL,
  attempted_at_us INTEGER NOT NULL,
  PRIMARY KEY (market, code)
) WITHOUT ROWID;
"""


class Member(NamedTuple):
    market: str
    code: str
    venue: str | None = None


def naver_kr(m: Member) -> list[str]:
    return [f"https://ssl.pstatic.net/imgstock/fn/real/logo/stock/Stock{m.code}.svg"]


def naver_us(m: Member) -> list[str]:
    # Naver's overseas logo names follow the listing venue: NASDAQ ".O", NYSE bare, NYSE
    # American ".K" (tried, then bare).
    sym = m.code
    suffix = {"NASDAQ": [".O"], "NYSE": [""], "AMEX": [".K", ""], "NYSEAMERICAN": [".K", ""]}
    return [
        f"https://ssl.pstatic.net/imgstock/fn/real/logo/stock/Stock{sym}{s}.svg"
        for s in suffix.get((m.venue or "").upper(), [".O", ""])
    ]


def parqet_us(m: Member) -> list[str]:
    return [f"https://assets.parqet.com/logos/symbol/{m.code}?format=png&size=64"]


#: market → [(source name, member → candidate URLs)], tried in order.
SOURCES: dict[str, list[tuple[str, Callable[[Member], list[str]]]]] = {
    "KR": [("naver", naver_kr)],
    "US": [("naver", naver_us), ("parqet", parqet_us)],
}

_SVG_REFUSE = re.compile(
    rb"<\s*script|\son[a-z]+\s*=|javascript:|<\s*foreignObject|<!ENTITY|<\s*iframe|<\s*object|<\s*embed"
    rb"|(?:xlink:)?href\s*=\s*[\"']\s*(?:https?:|//|data:text)",
    re.IGNORECASE,
)


def clean_svg(data: bytes) -> str | None:
    """Why an SVG is refused, or None when it is clean."""
    head = data.lstrip()[:200].lower()
    if not (head.startswith(b"<svg") or head.startswith(b"<?xml")):
        return "SVG 이 아님"
    if b"<svg" not in data.lower():
        return "SVG 요소 없음"
    hit = _SVG_REFUSE.search(data)
    return f"SVG 에 허용하지 않는 내용({hit.group(0)[:20]!r})" if hit else None


def accept(content_type: str, data: bytes) -> tuple[str | None, str | None]:
    """(stored content type, refusal reason)."""
    if not data:
        return None, "빈 응답"
    if len(data) > MAX_BYTES:
        return None, f"{len(data)}B > {MAX_BYTES}B"
    kind = (content_type or "").split(";")[0].strip().lower()
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        return "image/png", None
    if kind == "image/svg+xml" or data.lstrip()[:5].lower() in (b"<svg ", b"<svg>", b"<?xml"):
        reason = clean_svg(data)
        return (None, reason) if reason else ("image/svg+xml", None)
    return None, f"이미지 형식 아님({kind or '형식 없음'})"


def http_get(url: str) -> tuple[int, str, bytes]:
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT_S) as response:
            return response.status, response.headers.get("Content-Type", ""), response.read(MAX_BYTES + 1)
    except urllib.error.HTTPError as exc:
        return exc.code, "", b""


def fetch_one(m: Member, get: Callable[[str], tuple[int, str, bytes]]) -> dict:
    tried: list[str] = []
    reasons: list[str] = []
    for source, urls_of in SOURCES[m.market]:
        for url in urls_of(m):
            tried.append(url)
            try:
                status, content_type, data = get(url)
            except (OSError, TimeoutError, ValueError) as exc:
                reasons.append(f"{source}: {type(exc).__name__}")
                continue
            if status != 200:
                reasons.append(f"{source}: HTTP {status}")
                continue
            stored, why = accept(content_type, data)
            if stored:
                return {"member": m, "source": source, "url": url, "content_type": stored, "bytes": data}
            reasons.append(f"{source}: {why}")
    return {"member": m, "miss": "; ".join(reasons) or "원천 없음", "tried": tried}


def roster(data_root: Path, markets: Iterable[str]) -> list[Member]:
    out: list[Member] = []
    if "KR" in markets:
        master = json.loads((data_root / "state" / "kis_sector_master.json").read_text(encoding="utf-8"))
        seen: set[str] = set()
        for board in ("KOSPI", "KOSDAQ"):
            for code, row in sorted((master.get("markets") or {}).get(board, {}).items()):
                if isinstance(row, list) and len(row) >= 2 and row[1] == "ST" and code not in seen:
                    seen.add(code)
                    out.append(Member("KR", code, board))
    if "US" in markets:
        universe = json.loads((data_root / "state" / "us_universe_master.json").read_text(encoding="utf-8"))
        seen = set()
        for row in universe.get("symbols") or []:
            sym = str(row.get("symbol") or "").strip().upper().replace("/", ".")
            if sym and sym not in seen and re.fullmatch(r"[A-Z0-9.\-]{1,12}", sym):
                seen.add(sym)
                out.append(Member("US", sym, row.get("exchange")))
    return out


def open_store(path: Path) -> sqlite3.Connection:
    path.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(path, timeout=30)
    conn.execute("PRAGMA journal_mode=DELETE")
    conn.executescript(DDL)
    conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('schema', ?)", (SCHEMA,))
    conn.commit()
    return conn


def now_us() -> int:
    return int(time.time() * 1_000_000)


def run(args: argparse.Namespace, log: Callable[[str], None], get=http_get) -> int:
    data_root = Path(args.data_root)
    db = Path(args.db) if args.db else data_root / "state" / "instrument_logos.sqlite"
    markets = [m.strip().upper() for m in args.markets.split(",") if m.strip()]
    members = roster(data_root, markets)
    try:
        conn = open_store(db)
    except sqlite3.Error as exc:
        log(f"[{JOB}] store {db} not writable — {exc}")
        return 3
    have = {(m, c) for m, c in conn.execute("SELECT market, code FROM logos")}
    cutoff = now_us() - int(args.retry_missed_after_days * 86_400 * 1_000_000)
    recent_miss = {
        (m, c) for m, c in conn.execute("SELECT market, code FROM misses WHERE attempted_at_us >= ?", (cutoff,))
    }
    todo = [
        m for m in members
        if args.refresh or ((m.market, m.code) not in have and (m.market, m.code) not in recent_miss)
    ]
    if args.sample:
        todo = random.Random(20260928).sample(todo, min(args.sample, len(todo)))
    if args.limit:
        todo = todo[: args.limit]
    log(f"[{JOB}] roster {len(members)} · stored {len(have)} · recent misses {len(recent_miss)} · to fetch {len(todo)}")
    started = time.monotonic()
    stats: Counter[str] = Counter()
    reasons: Counter[str] = Counter()
    stored_bytes = 0
    with ThreadPoolExecutor(max_workers=max(1, args.workers)) as pool:
        for result in pool.map(lambda m: fetch_one(m, get), todo):
            m: Member = result["member"]
            try:
                if "miss" in result:
                    stats[f"{m.market}:miss"] += 1
                    for part in result["miss"].split("; "):
                        reasons[f"{m.market} {part.split(':', 1)[-1].strip()[:40]}"] += 1
                    conn.execute(
                        "INSERT OR REPLACE INTO misses VALUES (?, ?, ?, ?, ?)",
                        (m.market, m.code, json.dumps(result["tried"]), result["miss"], now_us()),
                    )
                else:
                    data: bytes = result["bytes"]
                    stats[f"{m.market}:{result['source']}"] += 1
                    stored_bytes += len(data)
                    conn.execute(
                        "INSERT OR REPLACE INTO logos VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                        (m.market, m.code, result["source"], result["url"], result["content_type"], data,
                         hashlib.sha256(data).hexdigest(), now_us()),
                    )
                    conn.execute("DELETE FROM misses WHERE market = ? AND code = ?", (m.market, m.code))
            except sqlite3.Error as exc:
                log(f"[{JOB}] write failed — {exc}")
                return 3
            if sum(stats.values()) % 200 == 0:
                conn.commit()
    conn.commit()
    elapsed = time.monotonic() - started
    total = len(todo)
    for market in markets:
        got = sum(v for k, v in stats.items() if k.startswith(f"{market}:") and not k.endswith(":miss"))
        miss = stats.get(f"{market}:miss", 0)
        asked = got + miss
        rate = f"{miss / asked * 100:.1f}%" if asked else "—"
        by_source = {k.split(":", 1)[1]: v for k, v in stats.items() if k.startswith(f"{market}:") and not k.endswith(":miss")}
        log(f"[{JOB}] {market}: asked {asked} · stored {got} {by_source} · missed {miss} · miss rate {rate}")
    for reason, count in reasons.most_common(8):
        log(f"[{JOB}]   miss reason {reason} × {count}")
    stored_total = conn.execute("SELECT COUNT(*), COALESCE(SUM(LENGTH(bytes)), 0) FROM logos").fetchone()
    conn.close()
    log(f"[{JOB}] fetched {total} in {elapsed:.1f}s · new bytes {stored_bytes} · store now {stored_total[0]} logos · {stored_total[1]} B")
    if total and stats and all(k.endswith(":miss") for k in stats) and all("HTTP" not in r for r in reasons):
        return 2
    return 0


def main(argv: list[str] | None = None) -> int:
    from _common import add_common_arguments, enter_cwd, run_job

    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    add_common_arguments(parser, env_file=False)
    parser.add_argument("--markets", default="KR,US")
    parser.add_argument("--data-root", default="data")
    parser.add_argument("--db", default=None, help="store path (default <data-root>/state/instrument_logos.sqlite)")
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--sample", type=int, default=0, help="a seeded random sample of the to-fetch list (measurement)")
    parser.add_argument("--retry-missed-after-days", type=float, default=30.0)
    parser.add_argument("--refresh", action="store_true")
    args = parser.parse_args(argv)
    enter_cwd(args.cwd)
    state = Path(args.data_root) / "state"
    return run_job(JOB, state, lambda log: run(args, log))


if __name__ == "__main__":
    sys.exit(main())
