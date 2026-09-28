#!/usr/bin/env python3
"""Outlook summaries — answer the desk's 종목 종합 전망 explanation requests (``outlook-summary-v1``).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\outlook_summaries.py
        [--db data\\state\\outlook_summaries.sqlite] [--watch-seconds 0] [--poll-seconds 3]
        [--max-per-run 0] [--model gemma4:12b]

The Rust desk (``stock-surface serve``, ``POST /api/v1/instrument/outlook/summary``, plan/UI.md §19.2)
queues one request per instrument and fact bundle in ``data/state/outlook_summaries.sqlite`` (WAL;
schema :data:`DDL` = ``outlook.rs`` ``DDL``, compared by ``tests/unit/test_outlook_summaries.py``). The
row carries the bundle itself (``facts_json`` — the facts the desk showed, frozen with their digest), so
this job explains exactly what the page shows and reads nothing else. One run:

1. marks requests not finished within 6 hours ``EXPIRED``;
2. takes the next request (a crashed run's ``RUNNING`` one first, then ``QUEUED`` oldest first) →
   ``RUNNING``; a bundle already explained under this prompt revision is ``DONE`` without a call;
   otherwise :func:`stockbot.analysis.outlook_summary.explain` through the local LLM
   (``llm_runtime.OllamaSession`` — loaded on the first call, unloaded when the run ends, the
   machine-wide generation lock held meanwhile) → one ``summaries`` row (``PRODUCED`` with the
   paragraphs, or ``LLM_UNAVAILABLE`` with the reason — never a template) and the request ``DONE`` /
   ``FAILED``;
3. records its last check in the ``worker`` row every run.

An empty queue ends at once with no log line and without touching the model. No trading authority:
no credential, no network but the local Ollama server, no runtime database.

Exit: 0 = every request answered or nothing to do · 2 = at least one request failed.
"""
from __future__ import annotations

import argparse
import json
import os
import sqlite3
import sys
import time
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any, NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_PROVIDER,
    REPO,
    JobLog,
    bootstrap_paths,
    enter_cwd,
    guarded,
    single_run,
)

JOB = "outlook_summaries"
DB_REL = Path("data") / "state" / "outlook_summaries.sqlite"
SCHEMA = "outlook_summaries.v1"
#: The queue's schema — the same text as ``outlook.rs`` ``DDL``.
DDL = """\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS requests (
  request_id TEXT PRIMARY KEY,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL,
  facts_digest TEXT NOT NULL,
  facts_json TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('QUEUED', 'RUNNING', 'DONE', 'FAILED', 'EXPIRED')),
  requested_at_us INTEGER NOT NULL,
  started_at_us INTEGER,
  completed_at_us INTEGER,
  detail TEXT
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS requests_one_active ON requests (market, symbol) WHERE state IN ('QUEUED', 'RUNNING');
CREATE INDEX IF NOT EXISTS requests_waiting ON requests (requested_at_us) WHERE state = 'QUEUED';
CREATE TABLE IF NOT EXISTS summaries (
  market TEXT NOT NULL,
  symbol TEXT NOT NULL,
  facts_digest TEXT NOT NULL,
  prompt_revision TEXT NOT NULL,
  model TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('PRODUCED', 'LLM_UNAVAILABLE')),
  status_reason TEXT,
  summary_json TEXT,
  generated_at_us INTEGER NOT NULL,
  elapsed_ms INTEGER,
  PRIMARY KEY (market, symbol, facts_digest, prompt_revision)
) STRICT;
CREATE TABLE IF NOT EXISTS worker (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  checked_at_us INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  current_request_id TEXT,
  current_started_at_us INTEGER
) STRICT;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'outlook_summaries.v1');
"""
#: ``outlook.rs`` ``WINDOW_HOURS``.
WINDOW_US = 6 * 3_600 * 1_000_000
#: Summaries kept per instrument (older bundles' explanations are dropped).
KEEP_PER_INSTRUMENT = 20


class Request(NamedTuple):
    request_id: str
    market: str
    symbol: str
    facts_digest: str
    facts_json: str
    state: str


def to_us(moment: datetime) -> int:
    return int(moment.timestamp() * 1_000_000)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    parser.add_argument("--cwd", default=str(REPO), help="working directory data/ resolves against")
    parser.add_argument("--db", default=None, help=f"the queue (default <cwd>/{DB_REL.as_posix()})")
    parser.add_argument("--log-dir", default=None,
                        help="state directory for the lock and the log (default <db>'s folder)")
    parser.add_argument("--watch-seconds", type=float, default=0.0)
    parser.add_argument("--poll-seconds", type=float, default=3.0)
    parser.add_argument("--max-per-run", type=int, default=0)
    parser.add_argument("--model", default=None, help="local Ollama model (default: the desk's)")
    return parser


# ── the queue ────────────────────────────────────────────────────────────────


def open_queue(path: Path) -> sqlite3.Connection:
    path.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(path, timeout=2.0, isolation_level=None)
    mode = conn.execute("PRAGMA journal_mode = WAL").fetchone()[0]
    if str(mode).lower() != "wal":
        conn.close()
        raise RuntimeError(f"{path}: journal_mode is {mode!r}, expected 'wal'")
    conn.executescript(DDL)
    schema = conn.execute("SELECT value FROM meta WHERE key = 'schema'").fetchone()
    if schema is None or schema[0] != SCHEMA:
        conn.close()
        raise RuntimeError(f"{path}: schema {schema and schema[0]!r}, expected {SCHEMA!r}")
    return conn


def expire(conn: sqlite3.Connection, now_us: int) -> int:
    return conn.execute(
        "UPDATE requests SET state = 'EXPIRED', completed_at_us = ?, detail = '처리 시간 초과' "
        "WHERE state IN ('QUEUED', 'RUNNING') AND requested_at_us < ?",
        (now_us, now_us - WINDOW_US),
    ).rowcount


def due(conn: sqlite3.Connection, now_us: int, skip: set[str]) -> list[Request]:
    rows = conn.execute(
        "SELECT request_id, market, symbol, facts_digest, facts_json, state FROM requests "
        "WHERE state IN ('QUEUED', 'RUNNING') AND requested_at_us >= ? "
        "ORDER BY state = 'QUEUED', requested_at_us, request_id",
        (now_us - WINDOW_US,),
    ).fetchall()
    return [Request(*row) for row in rows if row[0] not in skip]


def claim(conn: sqlite3.Connection, request: Request, now_us: int) -> bool:
    return conn.execute(
        "UPDATE requests SET state = 'RUNNING', started_at_us = ? "
        "WHERE request_id = ? AND state IN ('QUEUED', 'RUNNING')",
        (now_us, request.request_id),
    ).rowcount == 1


def finish(conn: sqlite3.Connection, request_id: str, *, ok: bool, now_us: int,
           detail: str | None = None) -> None:
    conn.execute(
        "UPDATE requests SET state = ?, completed_at_us = ?, detail = ? "
        "WHERE request_id = ? AND state = 'RUNNING'",
        ("DONE" if ok else "FAILED", now_us, (detail or "")[:300] or None, request_id),
    )


def heartbeat(conn: sqlite3.Connection, now_us: int, current: Request | None = None) -> None:
    conn.execute(
        "INSERT INTO worker (id, checked_at_us, pid, current_request_id, current_started_at_us) "
        "VALUES (1, ?, ?, ?, ?) ON CONFLICT (id) DO UPDATE SET checked_at_us = excluded.checked_at_us, "
        "pid = excluded.pid, current_request_id = excluded.current_request_id, "
        "current_started_at_us = excluded.current_started_at_us",
        (now_us, os.getpid(), current.request_id if current else None, now_us if current else None),
    )


def produced(conn: sqlite3.Connection, request: Request, prompt: str) -> bool:
    return conn.execute(
        "SELECT 1 FROM summaries WHERE market = ? AND symbol = ? AND facts_digest = ? "
        "AND prompt_revision = ? AND status = 'PRODUCED'",
        (request.market, request.symbol, request.facts_digest, prompt),
    ).fetchone() is not None


def store(conn: sqlite3.Connection, request: Request, *, prompt: str, model: str, status: str,
          reason: str | None, summary: dict[str, Any] | None, now_us: int, elapsed_ms: int) -> None:
    conn.execute("BEGIN IMMEDIATE")
    try:
        conn.execute(
            "INSERT INTO summaries (market, symbol, facts_digest, prompt_revision, model, status, "
            "status_reason, summary_json, generated_at_us, elapsed_ms) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) "
            "ON CONFLICT (market, symbol, facts_digest, prompt_revision) DO UPDATE SET "
            "model = excluded.model, status = excluded.status, status_reason = excluded.status_reason, "
            "summary_json = excluded.summary_json, generated_at_us = excluded.generated_at_us, "
            "elapsed_ms = excluded.elapsed_ms WHERE summaries.status != 'PRODUCED'",
            (request.market, request.symbol, request.facts_digest, prompt, model, status, reason,
             json.dumps(summary, ensure_ascii=False) if summary is not None else None, now_us, elapsed_ms),
        )
        # Keep the latest explanations of the instrument only (a cache, not a ledger).
        conn.execute(
            "DELETE FROM summaries WHERE market = ? AND symbol = ? AND rowid NOT IN ("
            "SELECT rowid FROM summaries WHERE market = ? AND symbol = ? "
            "ORDER BY generated_at_us DESC LIMIT ?)",
            (request.market, request.symbol, request.market, request.symbol, KEEP_PER_INSTRUMENT),
        )
        conn.execute("COMMIT")
    except Exception:
        conn.execute("ROLLBACK")
        raise


def enqueue_packet(conn: sqlite3.Connection, data: dict[str, Any], now_us: int) -> str:
    """Queue ``data`` (a ``ui.instrument_outlook.v1`` ``data`` object) the way the desk's POST does —
    the packet shape ``outlook.rs`` ``submit`` writes. For operators and the isolated check; the desk
    itself queues through its POST."""
    market, symbol, digest = data["market"], data["symbol"], data["facts_digest"]
    packet = {
        "schema": "ui.instrument_outlook.v1", "facts_revision": "outlook.facts.v1",
        "market": market, "symbol": symbol, "name": data.get("name"),
        "decision_date": (data.get("basis") or {}).get("decision_date"),
        "last_trade_date": (data.get("basis") or {}).get("last_trade_date"),
        "conclusions": data.get("conclusions"), "facts": data.get("facts") or [],
    }
    request_id = f"desk-outlook-{market.lower()}-{symbol}-{now_us}"
    conn.execute(
        "INSERT INTO requests (request_id, market, symbol, facts_digest, facts_json, state, requested_at_us) "
        "VALUES (?, ?, ?, ?, ?, 'QUEUED', ?)",
        (request_id, market, symbol, digest, json.dumps(packet, ensure_ascii=False), now_us),
    )
    return request_id


# ── the run ──────────────────────────────────────────────────────────────────


def main(
    argv: list[str] | None = None,
    *,
    now_fn: Callable[[], datetime] | None = None,
    chat_session: Callable[[str], Any] | None = None,
    sleep: Callable[[float], None] = time.sleep,
    monotonic: Callable[[], float] = time.monotonic,
) -> int:
    """``chat_session(model)`` = a context manager with ``.chat(model, messages, schema)`` (tests hand
    in a fake; the default is ``llm_runtime.OllamaSession``)."""
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    bootstrap_paths()
    from stockbot.analysis import outlook_summary as summary_mod

    db = Path(args.db) if args.db else Path(args.cwd) / DB_REL
    state_dir = Path(args.log_dir) if args.log_dir else db.parent
    clock = now_fn or (lambda: datetime.now(UTC))
    with single_run(state_dir, JOB) as acquired:
        if not acquired:
            return EXIT_OK
        conn = open_queue(db)
        try:
            return _run(args, conn, state_dir, clock, chat_session, sleep, monotonic, summary_mod)
        finally:
            conn.close()


def _default_session(model: str) -> Any:
    from stockbot.analysis import llm_runtime
    from stockbot.analysis.outlook_summary import default_options

    availability = llm_runtime.ensure_ollama(model)
    if not availability.available:
        raise llm_runtime.LlmUnavailable(availability.reason or "로컬 LLM 사용 불가")
    return llm_runtime.OllamaSession(model=model, options=default_options(), timeout=600.0)


def _run(args, conn, state_dir, clock, chat_session, sleep, monotonic, summary_mod) -> int:
    log = JobLog(state_dir, JOB)
    start = monotonic()
    answered: set[str] = set()
    model = args.model or summary_mod.DEFAULT_LOCAL_LLM_MODEL
    prompt = summary_mod.PROMPT_REVISION

    def expired() -> bool:
        return monotonic() - start >= args.watch_seconds

    def poll() -> list[Request]:
        now_us = to_us(clock())
        expire(conn, now_us)
        heartbeat(conn, now_us)
        return due(conn, now_us, answered)

    waiting = poll()
    while not waiting:
        if expired():
            return EXIT_OK
        sleep(max(args.poll_seconds, 0.2))
        waiting = poll()

    session_holder: dict[str, Any] = {}

    def session() -> Any:
        if "s" not in session_holder:
            factory = chat_session or _default_session
            session_holder["s"] = factory(model)
        return session_holder["s"]

    def answer(request: Request) -> bool:
        now = clock()
        if not claim(conn, request, to_us(now)):
            return True
        heartbeat(conn, to_us(now), current=request)
        if produced(conn, request, prompt):
            finish(conn, request.request_id, ok=True, now_us=to_us(clock()), detail="이미 만든 요약")
            return True
        try:
            packet = json.loads(request.facts_json)
            if packet.get("market") != request.market or packet.get("symbol") != request.symbol:
                raise ValueError("요청 행과 사실 묶음의 종목이 다름")
        except Exception as exc:
            finish(conn, request.request_id, ok=False, now_us=to_us(clock()),
                   detail=f"사실 묶음을 읽지 못함({type(exc).__name__})")
            return False
        try:
            chat = summary_mod.ollama_chat(session())
        except Exception as exc:
            reason = f"AI 요약 생성 실패 — {type(exc).__name__}: {exc}"[:400]
            outcome = summary_mod.Outcome("LLM_UNAVAILABLE", None, reason, 0, 0)
        else:
            outcome = summary_mod.explain(packet, chat=chat, model=model)
        store(conn, request, prompt=prompt, model=model, status=outcome.status, reason=outcome.reason,
              summary=outcome.summary, now_us=to_us(clock()), elapsed_ms=outcome.elapsed_ms)
        ok = outcome.status == "PRODUCED"
        finish(conn, request.request_id, ok=ok, now_us=to_us(clock()),
               detail=None if ok else outcome.reason)
        log(f"[{JOB}] {request.request_id} {request.market}:{request.symbol} {outcome.status} "
            f"attempts={outcome.attempts} elapsed_ms={outcome.elapsed_ms}"
            + ("" if ok else f" — {outcome.reason}"))
        return ok

    def body(log: JobLog) -> int:
        nonlocal waiting
        ran = succeeded = failed = 0
        try:
            while True:
                if waiting and not (args.max_per_run and ran >= args.max_per_run):
                    request = waiting[0]
                    answered.add(request.request_id)
                    ok = answer(request)
                    ran += 1
                    succeeded += ok
                    failed += not ok
                elif expired() or (args.max_per_run and ran >= args.max_per_run):
                    break
                else:
                    sleep(max(args.poll_seconds, 0.2))
                waiting = poll()
        finally:
            held = session_holder.get("s")
            if held is not None and hasattr(held, "__exit__"):
                held.__exit__(None, None, None)  # unload the model, release the lock
        log(f"[{JOB}] ran={ran} succeeded={succeeded} failed={failed} left={len(waiting)}")
        return EXIT_PROVIDER if failed else EXIT_OK

    log(f"[{JOB}] start pid={os.getpid()} due={len(waiting)} model={model}")
    return guarded(JOB, log, body)


if __name__ == "__main__":
    raise SystemExit(main())
