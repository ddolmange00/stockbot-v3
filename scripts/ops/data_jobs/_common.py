"""Shared harness of the desk data jobs (``scripts/ops/data_jobs/*.py``).

A data job is one idempotent run of a producer the desk reads (``stock-surface`` LEGACY_IMPORT
sources, the lake ``features``). It replaces one slot of the retired analysis worker
(``scripts/ops/stock_analysis_worker.py``), which stops at the Rust cutover. The contract every
job keeps:

* **No trading authority.** A job never selects, sizes, enters or orders, never writes the
  runtime/execution databases and never imports a module the S8-H fence retires
  (``stockbot.shared.legacy_retirement.RETIRED_MODULES``). A job that finds one loaded after its
  run exits :data:`EXIT_FENCED` — the same producer would refuse to start once the Rust marker
  exists, so it is a defect to fix, not a warning.
* **No trading credential in the process.** :func:`producer_settings` reads the env file through
  the existing loader and drops every name of the account-bearing main credential namespace
  (``KIS_*`` except the account-less ``KIS_QUOTE_*`` split and the ``KIS_ENV`` mode token),
  ``TOSS_*`` and the trading enablement flags. Nothing is printed from it.
* **Outside the repository venv.** The scheduled interpreter is ``C:\\stock\\venv-desk`` with
  ``PYTHONPATH=<repo>\\python;<repo>``; the cutover inventory counts repo-venv interpreters as
  legacy (``rust/stock-host/README.md`` "Monday cutover").
* **One run at a time, visible.** An OS file lock under ``<state>/data_jobs/`` makes a second
  overlapping launch a logged skip (exit 0); every line goes to
  ``<state>/logs/<job>/<UTC date>.log`` with a UTC stamp and to stdout; a run removes its job's
  dated logs older than 90 days (``_logkeep.py``).

Exit codes: 0 = done (or nothing due, or skipped because a run is in progress) · 1 = usage or
configuration (missing credential file for a credentialed job, bad argument) · 2 = a provider or
producer failure (retry next run) · 3 = a write failure · 5 = fenced (a retired module was
imported or the legacy authority refused).
"""
from __future__ import annotations

import argparse
import contextlib
import io
import json
import os
import re
import sys
import time
from collections.abc import Callable, Iterator
from datetime import UTC, datetime
from pathlib import Path
from typing import IO

REPO = Path(__file__).resolve().parents[3]

if str(Path(__file__).resolve().parent) not in sys.path:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
from _logkeep import KEEP_DAYS as LOG_KEEP_DAYS  # noqa: E402
from _logkeep import prune_dated_logs  # noqa: E402

EXIT_OK = 0
EXIT_USAGE = 1
EXIT_PROVIDER = 2
EXIT_WRITE = 3
EXIT_FENCED = 5

#: The default credential file (the one the analysis worker read — ``_ANALYZE_ENV``).
DEFAULT_ENV_FILE = "env/trade.env"


def bootstrap_paths() -> None:
    """``<repo>/python`` (stockbot_io) and ``<repo>`` (stockbot) first on ``sys.path``."""
    for entry in (str(REPO), str(REPO / "python")):
        if entry in sys.path:
            sys.path.remove(entry)
        sys.path.insert(0, entry)


bootstrap_paths()

from stockbot.shared.legacy_retirement import (  # noqa: E402
    RETIRED_MODULES,
    AuthorityProbeError,
    LegacyAuthorityRetired,
)
from stockbot.shared.utils.env_loader import Settings, load_env  # noqa: E402
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock  # noqa: E402

#: Names that belong to the trading side and never enter a producer process.
_TRADING_FLAGS = frozenset({"ENABLE_TRADING", "CONFIRM_LIVE_TRADING"})


def is_trading_name(name: str) -> bool:
    """True for a name a producer must not hold (the main KIS credential, Toss, trading flags)."""
    if name.startswith("KIS_QUOTE_"):
        # The account-less split. Its own firewall (``from_trader_quote_settings``) refuses an
        # account field in it loudly — keeping every KIS_QUOTE_* name lets that check fire.
        return False
    if name == "KIS_ENV":
        return False  # "paper"/"prod" mode token the surface export displays; no credential
    if name.startswith(("KIS_", "TOSS_")):
        return True
    return name in _TRADING_FLAGS


def producer_settings(env_file: str | Path | None) -> tuple[Settings, str | None]:
    """The env file's values minus every trading name, and why it is empty when it is.

    A missing file is not an error here: keyless axes still run and the credentialed ones fail
    with their own reason (the analysis worker's CR-3 behaviour). The caller decides whether a
    job needs the file.
    """
    if env_file is None:
        return Settings({}, source="<no env file>"), "env file not given"
    path = Path(env_file)
    if not path.is_file():
        return Settings({}, source="<no env file>"), f"env file not found: {path}"
    loaded = load_env(path)
    kept = {name: loaded.get(name) or "" for name in loaded if not is_trading_name(name)}
    return Settings(kept, source=f"{loaded.source} (producer view: trading names dropped)"), None


_URL = re.compile(r"(https?://[^\s?#'\"]+)[?#][^\s'\"]*")
_SECRET = re.compile(
    r"(?i)(?<![0-9A-Za-z_])(api[_-]?key|app[_-]?key|app[_-]?secret|secret|token|"
    r"crtfc[_-]?key|authorization|bearer|account_no)(?![0-9A-Za-z_])(\s*[:=]\s*)[^\s,;&]+"
)


def redact(text: str) -> str:
    """Drop URL query strings and ``key=value`` secrets from a message before it is logged."""
    return _SECRET.sub(r"\1\2<redacted>", _URL.sub(r"\1?<redacted>", text))[:400]


class JobLog:
    """One line per call, UTC-stamped, appended to the job's dated log and echoed to stdout."""

    def __init__(self, state_dir: Path, job: str) -> None:
        self.path = Path(state_dir) / "logs" / job / f"{datetime.now(UTC).date().isoformat()}.log"

    def __call__(self, message: str) -> None:
        stamp = datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
        lines = [f"{stamp} {part}" for part in message.rstrip("\n").splitlines() or [""]]
        text = "\n".join(lines)
        print(text, flush=True)
        try:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            with open(self.path, "a", encoding="utf-8") as handle:
                handle.write(text + "\n")
        except OSError as exc:  # the stdout copy stays; a log failure never fails the job
            print(f"{stamp} log write failed ({type(exc).__name__}) — {self.path}", flush=True)


@contextlib.contextmanager
def single_run(state_dir: Path, name: str, *, wait_s: float = 0.0) -> Iterator[bool]:
    """Yield True while this process holds ``<state>/data_jobs/<name>.lock``, False when busy.

    An OS lock (released by the kernel when the process dies), so a crashed run never leaves a
    stale lock behind. ``wait_s`` > 0 retries every 5 s until then (a once-a-day run waits for a
    five-minute run to finish instead of losing its day).
    """
    path = Path(state_dir) / "data_jobs" / f"{name}.lock"
    path.parent.mkdir(parents=True, exist_ok=True)
    handle: IO[str] = open(path, "a+", encoding="utf-8")  # noqa: SIM115 — held for the run
    try:
        deadline = time.monotonic() + max(wait_s, 0.0)
        while not try_lock_exclusive(handle, nonblocking=True):
            if time.monotonic() >= deadline:
                break
            time.sleep(min(5.0, max(deadline - time.monotonic(), 0.0)))
        else:
            try:
                yield True
            finally:
                unlock(handle)
            return
        yield False
    finally:
        handle.close()


#: How long one commit waits for its market's D1 lock (`market_d1_lock`) — the atlas pass holds
#: it for one chunk's commit (seconds), the daily ingest for its whole run (under a minute).
MARKET_D1_LOCK_WAIT_S = 900.0


def market_d1_lock(
    state_dir: Path,
    market: str,
    *,
    wait_s: float = MARKET_D1_LOCK_WAIT_S,
    sleep: Callable[[float], None] = time.sleep,
    now_s: Callable[[], float] = time.time,
):
    """The one writer lock of a market's ``bars/market=<M>/tf=D1`` partitions (``<state>/ingest_daily.<M>.lock``,
    ``scripts/ops/ingest_daily.py`` ``wait_lock``) — a job that commits there (the reference ETFs, the KR sector
    indexes) holds it around each commit, so its generation never races the daily ingest's or the atlas pass's
    CAS (2026-10-27 07:30 KST: the twelve ETF commits landed between the atlas chunk's read of CURRENT and its
    commit, ``generation conflict … single-writer violation``). Raises RuntimeError when not held by ``wait_s``.
    """
    ops = str(Path(__file__).resolve().parents[1])
    if ops not in sys.path:
        sys.path.insert(0, ops)
    import ingest_daily  # the lock's one implementation (scripts/ops)

    return ingest_daily.wait_lock(Path(state_dir) / f"ingest_daily.{market}.lock", now_s, wait_s, sleep)


#: Retired modules already loaded before the job and not its doing. Empty in a job process (its
#: own imports count); an in-process test that shares ``sys.modules`` with other tests sets it.
FENCE_BASELINE: frozenset[str] = frozenset()


def retired_modules_loaded() -> list[str]:
    """Retired (fenced) legacy modules present in this process — must stay empty."""
    return sorted(
        name for name in RETIRED_MODULES if name in sys.modules and name not in FENCE_BASELINE
    )


def run_job(
    job: str,
    state_dir: Path,
    body: Callable[[JobLog], int],
    *,
    lock_name: str | None = None,
    lock_wait_s: float = 0.0,
) -> int:
    """Run ``body`` once under the job lock and the fence check; return the exit code."""
    log = JobLog(state_dir, job)
    with single_run(state_dir, lock_name or job, wait_s=lock_wait_s) as acquired:
        if not acquired:
            log(f"[{job}] skip — another run holds the lock ({lock_name or job})")
            return EXIT_OK
        log(f"[{job}] start pid={os.getpid()} cwd={Path.cwd()}")
        removed = prune_dated_logs(log.path.parent, datetime.now(UTC).date())
        if removed:
            log(f"[{job}] dated logs older than {LOG_KEEP_DAYS} days removed: {len(removed)} ({removed[0]}..)")
        return guarded(job, log, body)


def guarded(job: str, log: JobLog, body: Callable[[JobLog], int]) -> int:
    """``body`` under the fence check and the exit-code mapping of :func:`run_job` (the caller
    already holds the job's lock)."""
    try:
        code = body(log)
    except (LegacyAuthorityRetired, AuthorityProbeError) as exc:
        log(f"[{job}] FENCED — {type(exc).__name__}: {redact(str(exc))}")
        return EXIT_FENCED
    except Exception as exc:
        log(f"[{job}] FAILED — {type(exc).__name__}: {redact(str(exc))}")
        return EXIT_PROVIDER
    retired = retired_modules_loaded()
    if retired:
        log(f"[{job}] FENCED — retired legacy modules were imported: {', '.join(retired)}")
        return EXIT_FENCED
    log(f"[{job}] done exit={code}")
    return code


#: Most lines of a collector's output the job log keeps per run (the rest is counted, not dropped
#: silently). A dry-run manifest carries every unresolved symbol, which can be thousands.
MAX_COLLECTOR_LINES = 40
#: ``skipped`` reasons and unresolved symbols shown per manifest line.
MAX_MANIFEST_ITEMS = 8
_MANIFEST_PATH = re.compile(r"\bmanifest=(\S+\.json)\s*$")


def _manifest_lines(doc: dict) -> list[str]:
    """One summary line (+ the first reasons) of an ``ingest_job.v1`` manifest."""
    unresolved = list(doc.get("unresolved_symbols") or [])
    missing = list(doc.get("missing_symbols") or [])
    head = (
        f"manifest partition={doc.get('partition') or '-'} rows={doc.get('rows')} "
        f"committed={doc.get('committed')} generation={doc.get('generation')} "
        f"exit={doc.get('exit_code')} degraded={doc.get('degraded_rows', 0)}"
    )
    if unresolved:
        head += f" unresolved={len(unresolved)} ({', '.join(unresolved[:MAX_MANIFEST_ITEMS])})"
    if missing:
        head += f" missing={len(missing)} ({', '.join(missing[:MAX_MANIFEST_ITEMS])})"
    if doc.get("error"):
        head += f" error={doc['error']}"
    lines = [head]
    skipped = list(doc.get("skipped") or [])
    lines += [f"  skipped: {reason}" for reason in skipped[:MAX_MANIFEST_ITEMS]]
    if len(skipped) > MAX_MANIFEST_ITEMS:
        lines.append(f"  skipped: … {len(skipped) - MAX_MANIFEST_ITEMS} more (job manifest)")
    return lines


def collector_summary(stdout: str, stderr: str) -> list[str]:
    """What a collector printed, reduced to the lines a job log needs: rows · skipped · exit reason.

    A dry-run prints its manifest as one JSON line; a commit prints a ``… manifest=<path>`` line, and
    the manifest it names is read back (it is the run's own record — rows, unresolved symbols,
    skipped reasons). Anything else (stderr errors, plain lines) is kept as it was printed. Every line
    goes through :func:`redact`.
    """
    lines: list[str] = []
    for raw in stdout.splitlines():
        text = raw.strip()
        if not text:
            continue
        doc = None
        if text.startswith("{"):
            with contextlib.suppress(ValueError):
                doc = json.loads(text)
        if isinstance(doc, dict):
            lines += _manifest_lines(doc)
            continue
        lines.append(text)
        found = _MANIFEST_PATH.search(text)
        if found:
            try:
                manifest = json.loads(Path(found.group(1)).read_text(encoding="utf-8"))
            except (OSError, ValueError) as exc:
                lines.append(f"  (manifest unreadable: {type(exc).__name__})")
            else:
                if isinstance(manifest, dict):
                    lines += [f"  {line}" for line in _manifest_lines(manifest)]
    lines += [f"stderr: {raw.strip()}" for raw in stderr.splitlines() if raw.strip()]
    if len(lines) > MAX_COLLECTOR_LINES:
        extra = len(lines) - MAX_COLLECTOR_LINES
        lines = [*lines[:MAX_COLLECTOR_LINES], f"… {extra} more collector lines"]
    return [redact(line) for line in lines]


def call_collector(
    log: JobLog, prefix: str, run: Callable[..., int], argv: list[str], **kwargs
) -> int:
    """Run an in-process collector with its stdout/stderr captured, then log its summary.

    The collector's own output (row counts, skipped reasons, the error that made it exit 2) used to
    reach only the scheduler's console, so the dated job log said ``collector exit=2`` and nothing
    else. The summary is logged even when the collector raises (the exception then reaches
    :func:`guarded` as before).
    """
    out, err = io.StringIO(), io.StringIO()
    code: int | None = None
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = int(run(argv, **kwargs))
    finally:
        for line in collector_summary(out.getvalue(), err.getvalue()):
            log(f"{prefix} {line}")
        log(f"{prefix} collector exit={code if code is not None else 'raised'}")
    return code


def call_collector_locked(
    log: JobLog,
    prefix: str,
    run: Callable[..., int],
    argv: list[str],
    *,
    state_dir: Path,
    market: str,
    sleep: Callable[[float], None] = time.sleep,
    **kwargs,
) -> int:
    """:func:`call_collector` of a collector that commits to ``market``'s D1 partitions, under
    :func:`market_d1_lock`. Not holding the lock in time is :data:`EXIT_USAGE` (logged, nothing
    called); a collector's own exception still reaches :func:`guarded`."""
    lock = market_d1_lock(state_dir, market, sleep=sleep)
    try:
        lock.__enter__()
    except RuntimeError as exc:
        log(f"{prefix} not called — {exc}")
        return EXIT_USAGE
    try:
        return call_collector(log, prefix, run, argv, **kwargs)
    finally:
        lock.__exit__(None, None, None)


def add_common_arguments(parser: argparse.ArgumentParser, *, env_file: bool = True) -> None:
    parser.add_argument(
        "--cwd",
        default=str(REPO),
        help="working directory the data/ defaults resolve against (default: the repository)",
    )
    if env_file:
        parser.add_argument(
            "--env-file",
            default=DEFAULT_ENV_FILE,
            help="credential file, read through the existing loader; trading names are dropped",
        )


def enter_cwd(path: str) -> None:
    os.chdir(path)


WORKER_PATH = REPO / "scripts" / "ops" / "data_jobs" / "_worker_slots.py"


def load_worker_slots():
    """The slot rules the jobs kept from the retired analysis worker (``_worker_slots.py``).

    The owner-request producers and the US scan slot table moved there verbatim when the worker
    was deleted (STR-25 S1); loading it starts no thread and opens no lock.
    """
    import importlib.util

    name = "stock_analysis_worker_slots"
    loaded = sys.modules.get(name)
    if loaded is not None:
        return loaded
    spec = importlib.util.spec_from_file_location(name, WORKER_PATH)
    if spec is None or spec.loader is None:
        raise ImportError(f"cannot load {WORKER_PATH}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    try:
        spec.loader.exec_module(module)
    except BaseException:
        sys.modules.pop(name, None)
        raise
    return module


__all__ = [
    "DEFAULT_ENV_FILE",
    "EXIT_FENCED",
    "EXIT_OK",
    "EXIT_PROVIDER",
    "EXIT_USAGE",
    "EXIT_WRITE",
    "FENCE_BASELINE",
    "REPO",
    "WORKER_PATH",
    "JobLog",
    "add_common_arguments",
    "bootstrap_paths",
    "call_collector",
    "collector_summary",
    "enter_cwd",
    "guarded",
    "is_trading_name",
    "load_worker_slots",
    "producer_settings",
    "redact",
    "retired_modules_loaded",
    "run_job",
    "single_run",
]
