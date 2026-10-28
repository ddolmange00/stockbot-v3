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
   words). Attempts are counted (lead 2026-10-19, the batch job's rule — :data:`MAX_ATTEMPTS`): while
   a row is ``RUNNING`` its ``detail`` is this job's attempt record ``시도 <n>/<max> · <단계> · <시작>``
   (:func:`attempt_record`, kept current at each step; the desk shows ``detail`` only for ``FAILED``,
   so the shared schema is unchanged). A ``RUNNING`` row found by a later run is one whose run died
   (this job holds its lock); after :data:`MAX_ATTEMPTS` such attempts the request is ``FAILED``
   ``같은 요청이 실행을 3번 끝내지 못함 — 마지막 시도: <단계> 단계에서 실행 사라짐(<시작> 시작)`` instead of
   being taken again until its 72-hour window ends;
3. records its last check in the ``worker`` row (every run, also with nothing to do) — the desk tells
   "waiting for the job" from "the job is not running" with it.
4. after a request is answered (``DONE`` already written, so the desk does not wait for it), fetches
   that instrument's ownership filings (RPT-N5) — ``ownership.py --symbol`` in its own process,
   :data:`OWNERSHIP_MAX_CALLS` requests at most; a failure is logged, never the request's. The
   scheduled ownership run covers it too (the requests are in its scope), a day later at most.
5. then that instrument's stock-grade inputs (정민님 2026-10-28: "종목분석할 때 나오는 종목만 … 그때그때 필요한 거만 호출")
   — ``grade_inputs.py --symbol <S>`` in its own process: the grade items the name lacks, read by their one-name
   producers (US surprise and news, KR news and statements), then its grade record written from what arrived
   (``<data>/state/grade_inputs/<M>-<market date>.records.json``, the one the desk reads for the instrument; the run's
   history beside it, ``.jsonl``). A failure is logged, never the request's.

An empty queue ends at once with no log line (the ``worker`` row only). A run that finds another
holding the lock ends silently (that run drains the queue). ``--watch-seconds N`` keeps polling every
``--poll-seconds`` for N seconds before ending, so a request is picked up within seconds instead of at
the next scheduled start; the analysis itself (tens of seconds per instrument) dominates either way.

Results — :func:`write_deep_sections`: the analysis the batch job makes — the batch job's two
steps for one name (:func:`assembler_analyzer`; US T4.1-B, KR T4.1-KR): the pre-fetch (US
``ownership.py --symbols-file <one name> --fetch-only``, KR ``stock-filings dart-documents``), then the
Rust assembler ``stock-analysis company-<m> --symbols-file <one name> --mode commit --json …`` whose
receipt row gives the analysis id (not stored → the request FAILED with the assembler's answer; a KR
class share without its issuer's filings → FAILED, not analyzed) — then that one instrument's
``company_analysis_scores`` (the batch job's own code, the Rust ``stock-analysis scores --symbols``:
:func:`score_instrument`). No new analysis logic. Both store the analysis in the analysis lake
(``analysis_deep.v1``), where the desk reads it.

No trading authority: no order, no account, no runtime database; the trading names of the credential
file never enter the process (``_common.producer_settings``).

Exit: 0 = every request answered or nothing to do · 2 = at least one request failed (its row carries
the reason) · 5 = fenced.
"""
from __future__ import annotations

import argparse
import os
import re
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
from _refdata import timed_out_lines

JOB = "analysis_requests"
#: The ownership job one answered request runs (module doc, step 4).
OWNERSHIP_JOB = Path(__file__).resolve().parent / "ownership.py"
#: Its request budget per instrument (KR: the histories and two years of reports; US: two years
#: of Form 4 filings).
OWNERSHIP_MAX_CALLS = {"KR": 50, "US": 300}
OWNERSHIP_TIMEOUT_SECONDS = 900
#: ``ownership.py --deadline-ns`` = this job's limit less this: its steps end before the limit (no step left running).
OWNERSHIP_MARGIN_S = 60
#: The grade input fill one answered request runs (module doc, step 5) and its limit (a name: two reads at most, the
#: consensus produce and one name's story rows).
GRADE_JOB = Path(__file__).resolve().parent / "grade_inputs.py"
GRADE_TIMEOUT_SECONDS = 600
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
#: Runs a request may take before it is closed (module doc, step 2) — the batch job's
#: ``company_analysis.MAX_ATTEMPTS_PER_DAY`` (the test holds them equal).
MAX_ATTEMPTS = 3
#: ``detail`` of a ``RUNNING`` row: this job's attempt record (:func:`attempt_record`).
_ATTEMPT = re.compile(r"^시도 (\d+)/\d+ · (.+) · (\S+)$")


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


def attempt_record(attempt: int, stage: str, started_us: int) -> str:
    """The ``detail`` of a ``RUNNING`` row (module doc, step 2): ``시도 <n>/<max> · <단계> · <시작>``."""
    started = datetime.fromtimestamp(started_us / 1_000_000, tz=UTC).isoformat()
    return f"시도 {attempt}/{MAX_ATTEMPTS} · {stage} · {started}"


def attempts_of(conn: sqlite3.Connection, request: Request) -> tuple[int, str | None]:
    """The runs ``request`` already took and the last one's stage and start (``None`` = none on record).

    A ``QUEUED`` row took none. A ``RUNNING`` row in a new run took its record's number (a row with
    no record — claimed before attempts were counted — took one)."""
    if request.state != "RUNNING":
        return 0, None
    row = conn.execute("SELECT detail FROM requests WHERE request_id = ?", (request.request_id,)).fetchone()
    match = _ATTEMPT.match(str(row[0] or "")) if row is not None else None
    if match is None:
        return 1, None
    return int(match.group(1)), f"{match.group(2)} 단계에서 실행 사라짐({match.group(3)} 시작)"


def mark_stage(conn: sqlite3.Connection, request_id: str, attempt: int, stage: str, started_us: int) -> None:
    """The ``RUNNING`` row's attempt record at a new step (where a run that dies stopped)."""
    conn.execute(
        "UPDATE requests SET detail = ? WHERE request_id = ? AND state = 'RUNNING'",
        (attempt_record(attempt, stage, started_us), request_id),
    )


def claim(conn: sqlite3.Connection, request: Request, now_us: int, *, attempt: int = 1) -> bool:
    """``RUNNING`` + start time + the attempt record, only while it is still active (never a row the
    desk expired)."""
    return conn.execute(
        "UPDATE requests SET state = 'RUNNING', started_at_us = ?, detail = ? "
        "WHERE request_id = ? AND state IN ('QUEUED', 'RUNNING')",
        (now_us, attempt_record(attempt, "시작", now_us), request.request_id),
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
    except subprocess.TimeoutExpired as exc:
        for line in timed_out_lines(exc):
            if line.strip():
                log(f"[{JOB}] {market}:{symbol} scorer: {line}")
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
    stage: Callable[[str], None] | None = None,
) -> str:
    """Produce and store one instrument's analysis; return its id. **The one place** that decides
    what the request produces and where it is stored — today ``analyze`` (the batch producer) writes
    the instrument page's analysis, then ``score(market, symbol)`` recomputes the instrument's scores
    (:func:`score_instrument`; ``None`` = not scored here). A score failure leaves the analysis
    standing (the 30-minute batch scores it again). ``stage(name)`` records each step on the row."""
    stage = stage or (lambda _name: None)
    timings: dict[str, float] = {}
    try:
        from stockbot.analysis.produce_company_analysis import SECTION_TIMINGS

        token = SECTION_TIMINGS.set(timings)
    except ImportError:  # an analyzer without the producer module (tests' fakes)
        SECTION_TIMINGS = token = None
    started = time.monotonic()
    stage("분석")
    try:
        analysis_id = analyze(market, symbol, now)
    finally:
        if SECTION_TIMINGS is not None:
            SECTION_TIMINGS.reset(token)
    analyzed = time.monotonic() - started
    started = time.monotonic()
    stage("점수")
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
               "--max-calls", str(OWNERSHIP_MAX_CALLS[market]),
               "--deadline-ns", str(time.time_ns() + (OWNERSHIP_TIMEOUT_SECONDS - OWNERSHIP_MARGIN_S) * 1_000_000_000)]  # fmt: skip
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
    except subprocess.TimeoutExpired as exc:
        for line in timed_out_lines(exc):
            if line.strip():
                log(f"[{JOB}] {market}:{symbol} ownership: {line}")
        log(f"[{JOB}] {market}:{symbol} ownership not fetched — timeout ({OWNERSHIP_TIMEOUT_SECONDS}s)")
        return
    except OSError as exc:
        log(f"[{JOB}] {market}:{symbol} ownership not fetched — {type(exc).__name__}")
        return
    log(f"[{JOB}] {market}:{symbol} ownership exit={proc.returncode}")


def fill_grade_inputs(market: str, symbol: str, env_file: str | None, data_root: Path, log: JobLog) -> None:
    """Module doc, step 5: one instrument's stock-grade inputs, its own process; never raises."""
    command = [sys.executable, str(GRADE_JOB), "--market", market, "--symbol", symbol,
               "--data-root", str(data_root)]  # fmt: skip
    if env_file:
        command += ["--env-file", str(env_file)]
    try:
        proc = subprocess.run(
            command,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
            timeout=GRADE_TIMEOUT_SECONDS,
        )
    except subprocess.TimeoutExpired as exc:
        for line in timed_out_lines(exc):
            if line.strip():
                log(f"[{JOB}] {market}:{symbol} grade inputs: {line}")
        log(f"[{JOB}] {market}:{symbol} grade inputs not filled — timeout ({GRADE_TIMEOUT_SECONDS}s)")
        return
    except OSError as exc:
        log(f"[{JOB}] {market}:{symbol} grade inputs not filled — {type(exc).__name__}")
        return
    log(f"[{JOB}] {market}:{symbol} grade inputs exit={proc.returncode}")


def stage_times(analyzed: float, sections: dict[str, float], scored: float) -> str:
    """Where one request's time went, for the log: the analysis (its section loaders run at once —
    each one's own wall time, slowest first; their sum exceeds the total) and the scores."""
    parts = " · ".join(f"{name} {seconds:.1f}s" for name, seconds in sorted(sections.items(), key=lambda item: -item[1]))
    return f"analyze {analyzed:.1f}s" + (f" (sections at once: {parts})" if parts else "") + f" · scores {scored:.1f}s"


class AnalysisNotStored(Exception):
    """The assembler did not store the document — its answer, as the request's reason."""

    def __init__(self, desk_reason: str) -> None:
        super().__init__(desk_reason)
        self.desk_reason = desk_reason


#: The desk's words for a market's document.
MARKET_WORD = {"KR": "국장", "US": "미장"}


def assembler_analyzer(
    market: str, *, compute_bin: str | Path, env_file: str | Path, data_root: Path,
    observe_dir: Path, state_dir: Path, log: JobLog, stage: Callable[[str], None] | None = None,
) -> Callable[[str, str, datetime], str]:
    """A market's request (module doc): the batch job's two steps for one name — ``company_analysis``'s
    commands, receipt reader and outcome rule, so a desk request and the batch store the same
    document. ``stage(name)`` records each step on the request's row."""
    import company_analysis as batch  # the batch job, same folder

    stage = stage or (lambda _name: None)

    def analyze(_market: str, symbol: str, now: datetime) -> str:
        work = Path(state_dir) / JOB
        work.mkdir(parents=True, exist_ok=True)
        tag = market.lower()
        target = ["--symbol", symbol]
        if market == "KR":  # dart-documents reads a symbols file only
            symbols_file = work / f"{tag}_request.txt"
            symbols_file.write_text(f"{symbol}\n", encoding="utf-8")
            target = ["--symbols-file", str(symbols_file)]
        stage("사전 수집(ownership.py)" if market == "US" else "사전 수집(dart-documents)")
        fetched = batch.run_step(
            batch.prefetch_command(market, target, names=1, env_file=env_file,
                                   data_root=data_root, filings_bin=batch.DEFAULT_FILINGS_BIN,
                                   deadline_ns=batch.deadline_after(OWNERSHIP_TIMEOUT_SECONDS - OWNERSHIP_MARGIN_S)),
            label=(f"[{JOB}] US:{symbol} pre-fetch (ownership.py --fetch-only)" if market == "US"
                   else f"[{JOB}] KR:{symbol} pre-fetch (stock-filings dart-documents)"),
            timeout=OWNERSHIP_TIMEOUT_SECONDS, log=log, echo=market == "KR",
        )
        if fetched not in batch.PREFETCH_OK[market]:
            log(f"[{JOB}] {market}:{symbol} pre-fetch did not run through (exit {fetched}) — assembling from the lakes")
        receipt = work / f"{tag}_request.receipt.json"
        receipt.unlink(missing_ok=True)
        stage(f"조립({batch.ASSEMBLER[market]})")
        assembled = batch.run_step(
            batch.assemble_command(market, compute_bin, target, data_root=data_root,
                                   observe_dir=observe_dir, receipt=receipt),
            label=f"[{JOB}] {market}:{symbol} {batch.ASSEMBLER[market]}",
            timeout=batch.ASSEMBLE_TIMEOUT_SECONDS[market], log=log,
        )
        # A receipt cut off before this name's row is `시간 초과/중단(<exit>)`: the request FAILED
        # with that reason, and the desk may ask again.
        identity, reason, _cut_off = batch.answer(batch.read_receipt(receipt), symbol, assembled)
        if identity is None:
            raise AnalysisNotStored(
                f"{MARKET_WORD[market]} 분석 문서를 저장하지 못함 — {batch.ASSEMBLER[market]} {reason}"[:300]
            )
        return identity["analysis_id"]

    return analyze


def live_analyzer_for(
    settings: Any, missing: str | None, log: JobLog, *, compute_bin: str | Path = DEFAULT_COMPUTE_BIN,
    env_file: str | Path | None = None, stage: Callable[[str], None] | None = None,
):
    """``market -> analyze(market, symbol, now) -> analysis_id``: :func:`assembler_analyzer` of the
    market; built once per market per run (``stage`` = the run's current-request step recorder)."""

    def build(market: str):
        if missing:
            raise Unavailable("분석에 필요한 설정 파일이 없음")
        if not Path(compute_bin).is_file():
            raise Unavailable(f"{MARKET_WORD.get(market, market)} 분석 조립기(stock-analysis)가 설치되지 않음")
        from stockbot.shared.paths import resolve_observe_dir, resolve_state_dir

        observe_dir = Path(resolve_observe_dir(settings))
        return assembler_analyzer(
            market, compute_bin=compute_bin, env_file=env_file or "", data_root=observe_dir.parent,
            observe_dir=observe_dir, state_dir=Path(resolve_state_dir(settings)), log=log, stage=stage,
        )

    return build


# ── the run ──────────────────────────────────────────────────────────────────


def _import_producer() -> None:
    """Import what answering a request imports (the batch job's step helpers — the assemblers and
    the scorer are their own processes)."""
    try:
        import company_analysis  # noqa: F401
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
    grade_fill_for: Callable[[str, str], None] | None = None,
) -> int:
    """``ownership_for`` = the step-4 fetch (market, symbol), ``grade_fill_for`` = the step-5 fill (market, symbol),
    ``score_for`` = the scorer (market, symbol) → outcome; by default the live ones (``fetch_ownership`` ·
    :func:`fill_grade_inputs` · :func:`score_instrument` with ``--compute-bin``) with the live analyzer and none with
    an injected one (tests' fakes)."""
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
                        analyzer_for, sleep, monotonic, ownership_for, score_for, grade_fill_for)
        finally:
            conn.close()


def _run(args, conn, settings, missing, state_dir, data_root, clock, analyzer_for, sleep,
         monotonic, ownership_for=None, score_for=None, grade_fill_for=None) -> int:
    log = JobLog(state_dir, JOB)
    if ownership_for is None and analyzer_for is None:
        def ownership_for(market: str, symbol: str) -> None:
            fetch_ownership(market, symbol, args.env_file, data_root, log)
    if grade_fill_for is None and analyzer_for is None:
        def grade_fill_for(market: str, symbol: str) -> None:
            fill_grade_inputs(market, symbol, args.env_file, data_root, log)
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
    # import of the batch job. A watch run imports it in the background while it polls, so a
    # request arriving during the window does not wait for it (imports only — no client, no
    # network, no file; the assemblers are their own processes).
    waiting = poll()
    if not waiting and args.watch_seconds > 0 and analyzer_for is None:
        threading.Thread(target=_import_producer, name="analysis-requests-warm", daemon=True).start()
    while not waiting:
        if expired():
            return EXIT_OK
        sleep(max(args.poll_seconds, 0.2))
        waiting = poll()

    # The request being answered and its attempt (the step recorder writes them on its row).
    current: dict[str, Any] = {}

    def stage(name: str) -> None:
        if current:
            mark_stage(conn, current["id"], current["attempt"], name, current["started_us"])

    build = analyzer_for or live_analyzer_for(
        settings, missing, log, compute_bin=args.compute_bin, env_file=args.env_file, stage=stage,
    )
    analyzers: dict[str, Any] = {}

    def answer(request: Request) -> bool:
        now = clock()
        done, last = attempts_of(conn, request)
        if done >= MAX_ATTEMPTS:
            # Every run that took it died before an answer (module doc, step 2): close it, said.
            detail = f"같은 요청이 실행을 {done}번 끝내지 못함 — 마지막 시도: {last or '단계 기록 없음 · 실행 사라짐'}"
            finish(conn, request.request_id, ok=False, now_us=to_us(now), detail=detail)
            log(f"[{JOB}] {request.request_id} {request.market}:{request.symbol} failed — {detail}")
            return False
        if done:
            log(f"[{JOB}] {request.request_id} {request.market}:{request.symbol} again — its run died "
                f"({last or '단계 기록 없음'}), attempt {done + 1}/{MAX_ATTEMPTS}")  # fmt: skip
        if not claim(conn, request, to_us(now), attempt=done + 1):
            return True  # the desk expired it meanwhile: nothing to answer
        current.update(id=request.request_id, attempt=done + 1, started_us=to_us(now))
        heartbeat(conn, to_us(now), watch_until_us=watch_until_us, current=request)
        try:
            analyze = analyzers.get(request.market)
            if analyze is None:
                analyze = analyzers[request.market] = build(request.market)
            analysis_id = write_deep_sections(
                analyze, request.market, request.symbol, now, data_root, log, score_for, stage,
            )
        except Unavailable as exc:
            detail = str(exc)
        except Exception as exc:
            # A producer error that states its own reason (OpenDART maintenance, …) shows that reason.
            detail = getattr(exc, "desk_reason", None) or f"원천 조회·저장 중 멈춤({type(exc).__name__})"
        else:
            current.clear()
            finish(conn, request.request_id, ok=True, now_us=to_us(clock()),
                   analysis_id=analysis_id)
            log(f"[{JOB}] {request.request_id} {request.market}:{request.symbol} done")
            if ownership_for is not None:
                ownership_for(request.market, request.symbol)
            if grade_fill_for is not None:
                grade_fill_for(request.market, request.symbol)
            return True
        current.clear()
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
