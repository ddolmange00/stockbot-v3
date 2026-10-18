#!/usr/bin/env python3
"""Analysis requests — answer the desk's on-demand analysis requests (종목분석 생성 요청).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\analysis_requests.py
        [--env-file env\\trade.env] [--watch-seconds 0] [--poll-seconds 3] [--max-per-run 0]

The Rust desk (``stock-surface serve``, ``POST /api/v1/analysis/request``, plan/UI.md §19.1) queues
one request per instrument the owner opens without an analysis (or with one older than 20 hours) in
``data/state/analysis_requests.sqlite`` (WAL; schema :data:`DDL` = the server's ``DDL``, compared by
``tests/unit/test_data_jobs.py`` with its golden). One run of this job:

1. marks requests not finished within 72 hours ``EXPIRED`` (the desk may ask again);
2. takes the next request — a crashed run's ``RUNNING`` one first, then ``QUEUED`` oldest first — moves
   it to ``RUNNING`` and runs :func:`write_deep_sections`, the one place the result is produced and
   stored; the row becomes ``DONE`` (+ the analysis id) or ``FAILED`` (+ the reason in the desk's
   words);
3. records its last check in the ``worker`` row (every run, also with nothing to do) — the desk tells
   "waiting for the job" from "the job is not running" with it.
4. after a request is answered (``DONE`` already written, so the desk does not wait for it), fetches
   that instrument's ownership filings (RPT-N5) — ``ownership.py --symbol`` in its own process,
   :data:`OWNERSHIP_MAX_CALLS` requests at most; a failure is logged, never the request's. The
   scheduled ownership run covers it too (the requests are in its scope), a day later at most.

An empty queue ends at once with no log line (the ``worker`` row only). A run that finds another
holding the lock ends silently (that run drains the queue). ``--watch-seconds N`` keeps polling every
``--poll-seconds`` for N seconds before ending, so a request is picked up within seconds instead of at
the next scheduled start; the analysis itself (tens of seconds per instrument) dominates either way.

Results — :func:`write_deep_sections`: the analysis the batch job makes — KR = ``scripts/analyze_stock.py``
``analyze_once`` (the account-less ``KIS_QUOTE_*`` client + DART, through
``company_analysis.live_clients``); US = the batch job's two US steps for one name (T4.1-B,
:func:`us_analyzer`): the SEC pre-fetch ``ownership.py --symbol <S> --fetch-only``, then the Rust
assembler ``stock-analysis company-us --symbol <S> --mode commit --json …`` whose receipt row gives
the analysis id (not stored → the request FAILED with the assembler's answer) — then that one
instrument's ``company_analysis_scores`` (the batch job's own code, the Rust ``stock-analysis scores
--symbols``: :func:`score_instrument`). No new analysis logic. Both store the analysis in the
analysis lake (``analysis_deep.v1``), where the desk reads it.

No trading authority: no order, no account, no runtime database; the trading names of the credential
file never enter the process (``_common.producer_settings``).

Exit: 0 = every request answered or nothing to do · 2 = at least one request failed (its row carries
the reason) · 5 = fenced.
"""
from __future__ import annotations

import argparse
import os
import sqlite3
import subprocess
import sys
import threading
import time
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any, NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_PROVIDER,
    JobLog,
    add_common_arguments,
    enter_cwd,
    guarded,
    producer_settings,
    single_run,
)

JOB = "analysis_requests"
#: The ownership job one answered request runs (module doc, step 4).
OWNERSHIP_JOB = Path(__file__).resolve().parent / "ownership.py"
#: Its request budget per instrument (KR: the histories and two years of reports; US: two years
#: of Form 4 filings).
OWNERSHIP_MAX_CALLS = {"KR": 50, "US": 300}
OWNERSHIP_TIMEOUT_SECONDS = 900
#: The scorer: ``stock-analysis scores`` (the batch job ``analysis-scores.cmd`` runs the same code).
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
#: One instrument's scores read the whole market's peers (stage 1 and every stored analysis).
SCORES_TIMEOUT_SECONDS = 600
DB_NAME = "analysis_requests.sqlite"
SCHEMA = "analysis_requests.v1"
#: The queue's schema — the same text as ``analysis_request.rs`` ``DDL`` (whichever side opens the
#: file first applies it; the test compares the two).
DDL = """\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS requests (
  request_id TEXT PRIMARY KEY,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('QUEUED', 'RUNNING', 'DONE', 'FAILED', 'EXPIRED')),
  requested_at_us INTEGER NOT NULL,
  started_at_us INTEGER,
  completed_at_us INTEGER,
  detail TEXT,
  analysis_id TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS requests_by_instrument ON requests (market, symbol, requested_at_us);
CREATE INDEX IF NOT EXISTS requests_waiting ON requests (requested_at_us) WHERE state = 'QUEUED';
CREATE UNIQUE INDEX IF NOT EXISTS requests_one_active ON requests (market, symbol) WHERE state IN ('QUEUED', 'RUNNING');
CREATE TABLE IF NOT EXISTS worker (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  checked_at_us INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  watch_until_us INTEGER,
  current_request_id TEXT,
  current_started_at_us INTEGER
) STRICT;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'analysis_requests.v1');
"""
#: A request not finished within this window is expired (``analysis_request.rs`` ``WINDOW_HOURS``).
WINDOW_US = 72 * 3_600 * 1_000_000


class Unavailable(Exception):
    """The analysis cannot run at all (no credential, no quote connection): the reason as said."""


class Request(NamedTuple):
    request_id: str
    market: str
    symbol: str
    state: str


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument(
        "--watch-seconds",
        type=float,
        default=0.0,
        help="keep polling the queue this long before ending (default 0 = one pass)",
    )
    parser.add_argument(
        "--poll-seconds", type=float, default=3.0, help="poll interval with --watch-seconds"
    )
    parser.add_argument(
        "--max-per-run",
        type=int,
        default=0,
        help="analyses per run at most (default 0 = until the queue is empty)",
    )
    parser.add_argument(
        "--compute-bin",
        default=DEFAULT_COMPUTE_BIN,
        help="stock-analysis: the scorer (scores --symbols after each answered request) and the US "
             "assembler (company-us)",
    )
    return parser


def to_us(moment: datetime) -> int:
    return int(moment.timestamp() * 1_000_000)


# ── the queue ────────────────────────────────────────────────────────────────


def open_queue(state_dir: Path) -> sqlite3.Connection:
    """``<state>/analysis_requests.sqlite`` — created with :data:`DDL` when absent, WAL, autocommit
    (write transactions are explicit ``BEGIN IMMEDIATE``)."""
    path = Path(state_dir) / DB_NAME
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
        "UPDATE requests SET state = 'EXPIRED', completed_at_us = ? "
        "WHERE state IN ('QUEUED', 'RUNNING') AND requested_at_us < ?",
        (now_us, now_us - WINDOW_US),
    ).rowcount


def due(conn: sqlite3.Connection, now_us: int, skip: set[str]) -> list[Request]:
    """Active requests within the window: RUNNING (a crashed run's — this run holds the lock) first,
    then QUEUED oldest first. ``skip`` = ids this run already answered."""
    rows = conn.execute(
        "SELECT request_id, market, symbol, state FROM requests "
        "WHERE state IN ('QUEUED', 'RUNNING') AND requested_at_us >= ? "
        "ORDER BY state = 'QUEUED', requested_at_us, request_id",
        (now_us - WINDOW_US,),
    ).fetchall()
    return [Request(*row) for row in rows if row[0] not in skip]


def claim(conn: sqlite3.Connection, request: Request, now_us: int) -> bool:
    """``RUNNING`` + start time, only while it is still active (never a row the desk expired)."""
    return conn.execute(
        "UPDATE requests SET state = 'RUNNING', started_at_us = ? "
        "WHERE request_id = ? AND state IN ('QUEUED', 'RUNNING')",
        (now_us, request.request_id),
    ).rowcount == 1


def finish(
    conn: sqlite3.Connection,
    request_id: str,
    *,
    ok: bool,
    now_us: int,
    detail: str | None = None,
    analysis_id: str | None = None,
) -> None:
    conn.execute(
        "UPDATE requests SET state = ?, completed_at_us = ?, detail = ?, analysis_id = ? "
        "WHERE request_id = ? AND state = 'RUNNING'",
        ("DONE" if ok else "FAILED", now_us, (detail or "")[:300] or None, analysis_id, request_id),
    )


def heartbeat(
    conn: sqlite3.Connection,
    now_us: int,
    *,
    watch_until_us: int | None,
    current: Request | None = None,
) -> None:
    conn.execute(
        "INSERT INTO worker (id, checked_at_us, pid, watch_until_us, current_request_id, "
        "current_started_at_us) VALUES (1, ?, ?, ?, ?, ?) ON CONFLICT (id) DO UPDATE SET "
        "checked_at_us = excluded.checked_at_us, pid = excluded.pid, "
        "watch_until_us = excluded.watch_until_us, current_request_id = excluded.current_request_id, "
        "current_started_at_us = excluded.current_started_at_us",
        (
            now_us,
            os.getpid(),
            watch_until_us,
            current.request_id if current else None,
            now_us if current else None,
        ),
    )


# ── the result: the one place it is produced and stored ──────────────────────


def score_command(binary: str | Path, data_root: Path, market: str, symbol: str) -> list[str]:
    """The scorer's call for one instrument: ``stock-analysis scores --symbols`` over the analysis lake the
    producer stored it in (``analysis_lake_dir``), committing."""
    from stockbot.shared.paths import analysis_lake_dir

    return [
        str(binary), "scores", "--markets", market, "--symbols", symbol,
        "--data-root", str(data_root), "--lake-root", str(analysis_lake_dir(data_root / "observe")),
        "--mode", "commit",
    ]


def score_instrument(binary: str | Path, data_root: Path, market: str, symbol: str, log: JobLog) -> str:
    """That one instrument's ``company_analysis_scores`` (horizon scores, sleeves, ``metric_evaluations``
    against every stored analysis of the market, the financial comparison) — the batch job's own code,
    ``stock-analysis scores --symbols`` (:func:`score_command`) in its own process. Its lines go to this
    job's log; the result is the word of its ``outcome <M>:<S> <word>`` line (``written`` · ``skipped`` ·
    ``failed`` · ``write_error``), else why there is none. Never raises."""
    if not Path(binary).is_file():
        return f"failed (no scorer: {binary})"
    try:
        proc = subprocess.run(
            score_command(binary, data_root, market, symbol),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
            timeout=SCORES_TIMEOUT_SECONDS,
        )
    except subprocess.TimeoutExpired:
        return f"failed (timeout {SCORES_TIMEOUT_SECONDS}s)"
    except OSError as exc:
        return f"failed ({type(exc).__name__})"
    outcome = None
    for line in (proc.stdout + proc.stderr).splitlines():
        if line.startswith(f"outcome {market}:{symbol} "):
            outcome = line.rsplit(" ", 1)[-1]
        elif line.strip():
            log(f"[{JOB}] {market}:{symbol} scorer: {line}")
    return outcome or f"failed (exit {proc.returncode})"


def write_deep_sections(
    analyze: Callable[[str, str, datetime], str],
    market: str,
    symbol: str,
    now: datetime,
    data_root: Path,
    log: JobLog,
    score: Callable[[str, str], str] | None = None,
) -> str:
    """Produce and store one instrument's analysis; return its id. **The one place** that decides
    what the request produces and where it is stored — today ``analyze`` (the batch producer) writes
    the instrument page's analysis, then ``score(market, symbol)`` recomputes the instrument's scores
    (:func:`score_instrument`; ``None`` = not scored here). A score failure leaves the analysis
    standing (the 30-minute batch scores it again)."""
    timings: dict[str, float] = {}
    try:
        from stockbot.analysis.produce_company_analysis import SECTION_TIMINGS

        token = SECTION_TIMINGS.set(timings)
    except ImportError:  # an analyzer without the producer module (tests' fakes)
        SECTION_TIMINGS = token = None
    started = time.monotonic()
    try:
        analysis_id = analyze(market, symbol, now)
    finally:
        if SECTION_TIMINGS is not None:
            SECTION_TIMINGS.reset(token)
    analyzed = time.monotonic() - started
    started = time.monotonic()
    try:
        outcome = score(market, symbol) if score is not None else "not run (no scorer)"
    except Exception as exc:
        outcome = f"failed ({type(exc).__name__})"
    scored = time.monotonic() - started
    log(f"[{JOB}] {market}:{symbol} scores {outcome}")
    log(f"[{JOB}] {market}:{symbol} time {stage_times(analyzed, timings, scored)}")
    return analysis_id


def fetch_ownership(market: str, symbol: str, env_file: str | None, data_root: Path, log: JobLog) -> None:
    """Module doc, step 4: one instrument's ownership filings, its own process; never raises."""
    if not env_file:
        log(f"[{JOB}] {market}:{symbol} ownership skipped — no env file")
        return
    command = [sys.executable, str(OWNERSHIP_JOB), "--market", market, "--symbol", symbol,
               "--env-file", str(env_file), "--data-root", str(data_root),
               "--max-calls", str(OWNERSHIP_MAX_CALLS[market])]  # fmt: skip
    try:
        proc = subprocess.run(
            command,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
            timeout=OWNERSHIP_TIMEOUT_SECONDS,
        )
    except (subprocess.TimeoutExpired, OSError) as exc:
        log(f"[{JOB}] {market}:{symbol} ownership not fetched — {type(exc).__name__}")
        return
    log(f"[{JOB}] {market}:{symbol} ownership exit={proc.returncode}")


def stage_times(analyzed: float, sections: dict[str, float], scored: float) -> str:
    """Where one request's time went, for the log: the analysis (its section loaders run at once —
    each one's own wall time, slowest first; their sum exceeds the total) and the scores."""
    parts = " · ".join(f"{name} {seconds:.1f}s" for name, seconds in sorted(sections.items(), key=lambda item: -item[1]))
    return f"analyze {analyzed:.1f}s" + (f" (sections at once: {parts})" if parts else "") + f" · scores {scored:.1f}s"


class AnalysisNotStored(Exception):
    """The US assembler did not store the document — its answer, as the request's reason."""

    def __init__(self, desk_reason: str) -> None:
        super().__init__(desk_reason)
        self.desk_reason = desk_reason


def us_analyzer(
    *, compute_bin: str | Path, env_file: str | Path, data_root: Path, observe_dir: Path,
    state_dir: Path, log: JobLog,
) -> Callable[[str, str, datetime], str]:
    """US (module doc): the batch job's two steps for one name — ``company_analysis``'s commands,
    receipt reader and outcome rule, so a desk request and the batch store the same document."""
    import company_analysis as batch  # the batch job, same folder

    def analyze(market: str, symbol: str, now: datetime) -> str:
        target = ["--symbol", symbol]
        fetched = batch.run_step(
            batch.us_prefetch_command(target, names=1, env_file=env_file, data_root=data_root,
                                      filings_bin=batch.DEFAULT_FILINGS_BIN),
            label=f"[{JOB}] US:{symbol} pre-fetch (ownership.py --fetch-only)",
            timeout=OWNERSHIP_TIMEOUT_SECONDS, log=log, echo=False,
        )
        if fetched not in batch.PREFETCH_OK:
            log(f"[{JOB}] US:{symbol} pre-fetch did not run through (exit {fetched}) — assembling from the lakes")
        work = Path(state_dir) / JOB
        work.mkdir(parents=True, exist_ok=True)
        receipt = work / "us_request.receipt.json"
        receipt.unlink(missing_ok=True)
        assembled = batch.run_step(
            batch.us_assemble_command(compute_bin, target, data_root=data_root,
                                      observe_dir=observe_dir, receipt=receipt),
            label=f"[{JOB}] US:{symbol} company-us", timeout=batch.US_ASSEMBLE_TIMEOUT_SECONDS, log=log,
        )
        # A receipt cut off before this name's row is `시간 초과/중단(<exit>)`: the request FAILED
        # with that reason, and the desk may ask again.
        identity, reason, _cut_off = batch.us_answer(batch.read_us_receipt(receipt), symbol, assembled)
        if identity is None:
            raise AnalysisNotStored(f"미장 분석 문서를 저장하지 못함 — company-us {reason}"[:300])
        return identity["analysis_id"]

    return analyze


def live_analyzer_for(
    settings: Any, missing: str | None, log: JobLog, *, compute_bin: str | Path = DEFAULT_COMPUTE_BIN,
    env_file: str | Path | None = None,
):
    """``market -> analyze(market, symbol, now) -> analysis_id``: KR = the batch producer through the
    batch job's clients (``company_analysis.live_clients``), US = :func:`us_analyzer`; built once
    per market per run."""

    def build(market: str):
        if missing:
            raise Unavailable("분석에 필요한 설정 파일이 없음")
        if market == "US":
            if not Path(compute_bin).is_file():
                raise Unavailable("미장 분석 조립기(stock-analysis)가 설치되지 않음")
            from stockbot.shared.paths import resolve_observe_dir, resolve_state_dir

            observe_dir = Path(resolve_observe_dir(settings))
            return us_analyzer(
                compute_bin=compute_bin, env_file=env_file or "", data_root=observe_dir.parent,
                observe_dir=observe_dir, state_dir=Path(resolve_state_dir(settings)), log=log,
            )
        import company_analysis  # the batch job, same folder — its producer wiring as is

        try:
            clients = company_analysis.live_clients(settings, market, log)
        except Exception as exc:  # authentication or the network, before any analysis
            raise Unavailable(f"시세 연결 실패({type(exc).__name__})") from exc
        if clients is None:
            raise Unavailable("시세 조회 자격증명(계좌 없는 KIS_QUOTE)이 설정되지 않음")
        analyze_stock = clients["analyze"]

        def analyze(market: str, symbol: str, now: datetime) -> str:
            receipt = analyze_stock.analyze_once(
                settings, symbol=symbol, fallback_name=symbol,
                quote_client=clients["quote_client"],
                dart_get_bytes=clients["dart_get_bytes"],
                dart_get_json=clients["dart_get_json"], now=now, project_surface=False,
                report_discovery_fn=clients["report_discovery_fn"],
            )
            return str(receipt["analysis_id"])

        return analyze

    return build


# ── the run ──────────────────────────────────────────────────────────────────


def _import_producer() -> None:
    """Import what answering a request imports (the batch producer) — the same modules
    :func:`live_analyzer_for` imports on the first request (the scorer is its own process)."""
    try:
        import company_analysis

        company_analysis.load_analyze_stock()
    except Exception:  # the request path imports again and reports its own failure
        return


def main(
    argv: list[str] | None = None,
    *,
    now_fn: Callable[[], datetime] | None = None,
    analyzer_for: Callable[[str], Callable[[str, str, datetime], str]] | None = None,
    sleep: Callable[[float], None] = time.sleep,
    monotonic: Callable[[], float] = time.monotonic,
    ownership_for: Callable[[str, str], None] | None = None,
    score_for: Callable[[str, str], str] | None = None,
) -> int:
    """``ownership_for`` = the step-4 fetch (market, symbol), ``score_for`` = the scorer (market, symbol)
    → outcome; by default the live ones (``fetch_ownership`` · :func:`score_instrument` with
    ``--compute-bin``) with the live analyzer and none with an injected one (tests' fakes)."""
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    from stockbot.shared.paths import resolve_observe_dir, resolve_state_dir

    settings, missing = producer_settings(args.env_file)
    state_dir = Path(resolve_state_dir(settings))
    data_root = Path(resolve_observe_dir(settings)).parent
    clock = now_fn or (lambda: datetime.now(UTC))

    with single_run(state_dir, JOB) as acquired:
        if not acquired:
            return EXIT_OK  # the run holding the lock drains the queue (a watch run, or a long one)
        conn = open_queue(state_dir)
        try:
            return _run(args, conn, settings, missing, state_dir, data_root, clock,
                        analyzer_for, sleep, monotonic, ownership_for, score_for)
        finally:
            conn.close()


def _run(args, conn, settings, missing, state_dir, data_root, clock, analyzer_for, sleep,
         monotonic, ownership_for=None, score_for=None) -> int:
    log = JobLog(state_dir, JOB)
    if ownership_for is None and analyzer_for is None:
        def ownership_for(market: str, symbol: str) -> None:
            fetch_ownership(market, symbol, args.env_file, data_root, log)
    if score_for is None and analyzer_for is None:
        def score_for(market: str, symbol: str) -> str:
            return score_instrument(args.compute_bin, data_root, market, symbol, log)
    start = monotonic()
    watch_until_us = (
        to_us(clock()) + int(args.watch_seconds * 1_000_000) if args.watch_seconds > 0 else None
    )
    answered: set[str] = set()

    def expired() -> bool:
        return monotonic() - start >= args.watch_seconds

    def poll() -> list[Request]:
        now_us = to_us(clock())
        expire(conn, now_us)
        heartbeat(conn, now_us, watch_until_us=watch_until_us)
        return due(conn, now_us, answered)

    # Nothing to do writes nothing but the worker row: no log line — and in a one-pass run no
    # producer import. A watch run imports the producer in the background while it polls, so a
    # request arriving during the window does not wait for it (~0.6 s, +~40 MB for the window;
    # imports only — no client, no network, no file).
    waiting = poll()
    if not waiting and args.watch_seconds > 0 and analyzer_for is None:
        threading.Thread(target=_import_producer, name="analysis-requests-warm", daemon=True).start()
    while not waiting:
        if expired():
            return EXIT_OK
        sleep(max(args.poll_seconds, 0.2))
        waiting = poll()

    build = analyzer_for or live_analyzer_for(
        settings, missing, log, compute_bin=args.compute_bin, env_file=args.env_file,
    )
    analyzers: dict[str, Any] = {}

    def answer(request: Request) -> bool:
        now = clock()
        if not claim(conn, request, to_us(now)):
            return True  # the desk expired it meanwhile: nothing to answer
        heartbeat(conn, to_us(now), watch_until_us=watch_until_us, current=request)
        try:
            analyze = analyzers.get(request.market)
            if analyze is None:
                analyze = analyzers[request.market] = build(request.market)
            analysis_id = write_deep_sections(
                analyze, request.market, request.symbol, now, data_root, log, score_for
            )
        except Unavailable as exc:
            detail = str(exc)
        except Exception as exc:
            # A producer error that states its own reason (OpenDART maintenance, …) shows that reason.
            detail = getattr(exc, "desk_reason", None) or f"원천 조회·저장 중 멈춤({type(exc).__name__})"
        else:
            finish(conn, request.request_id, ok=True, now_us=to_us(clock()),
                   analysis_id=analysis_id)
            log(f"[{JOB}] {request.request_id} {request.market}:{request.symbol} done")
            if ownership_for is not None:
                ownership_for(request.market, request.symbol)
            return True
        finish(conn, request.request_id, ok=False, now_us=to_us(clock()), detail=detail)
        log(f"[{JOB}] {request.request_id} {request.market}:{request.symbol} failed — {detail}")
        return False

    def body(log: JobLog) -> int:
        nonlocal waiting
        ran = succeeded = failed = 0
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
        log(f"[{JOB}] ran={ran} succeeded={succeeded} failed={failed} left={len(waiting)}")
        return EXIT_PROVIDER if failed else EXIT_OK

    log(f"[{JOB}] start pid={os.getpid()} due={len(waiting)} watch_seconds={args.watch_seconds:g}")
    return guarded(JOB, log, body)


if __name__ == "__main__":
    raise SystemExit(main())
