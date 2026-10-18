#!/usr/bin/env python3
"""Market-context features (DAT-22) — one phase of ``stockbot_io.jobs.ingest_market_context``.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\market_context.py
        --phase daily|krx|kr_breadth|ecos|preopen|intraday|session|kis_obs_kr|kis_obs_us
        [--env-file env\\trade.env]
        [--lake-root data\\lake\\features] [--bars-root data\\lake\\canonical]
        [--analysis-root data\\lake\\analysis] [--state-dir data\\state] [--dry-run]

The collector itself is ``python/stockbot_io/jobs/ingest_market_context.py`` (it commits to
``data/lake/features/features/market=<KR|US>/scope=MARKET``, which ``stock-surface``'s
``/api/v1/market-context`` reads). ``plan/DAT.md`` DAT-22 fixed the order but its schedule was never
registered; this entry is what the Windows tasks call, one phase per task:

| phase | collector call | when (plan/DAT.md DAT-22 ②) |
|---|---|---|
| ``daily`` | ``--provider kis --set daily`` | KR 07:30 KST, trading days |
| ``krx`` | ``--provider krx --derive kr_fear_greed``, then the KR market breadth (below) | KR after the KRX daily publication |
| ``kr_breadth`` | the KR market breadth only (keyless — a catch-up run) | on demand |
| ``ecos`` | ``--provider ecos --derive kr_fear_greed`` | KR after the ECOS daily publication |
| ``preopen`` | ``--provider kis --set preopen`` | 08:30-09:00 KST every 5 min |
| ``intraday`` | ``--provider kis --set intraday --derive kr_fear_greed`` | 09:01-15:40 KST every 5 min |
| ``session`` | ``preopen`` or ``intraday`` by the KST clock, nothing outside both | one 5-minute task |
| ``kis_obs_kr`` | ``--provider kis_obs`` program trading · market funds · USD/KRW (observe-only, DAT-24) | KR 19:20 KST, weekdays |
| ``kis_obs_us`` | ``--provider kis_obs --set overseas_index`` (observe-only, DAT-24) | 08:10 KST Tue-Sat (US close + 2h settle margin in both EDT and EST, before the KR pre-open window) |

The ``cnn`` phase (``--provider cnn``, the CNN Fear & Greed index, hourly) was removed on 2026-10-18: CNN's
terms (https://www.cnn.com/terms §3) allow downloads "for your personal use only" with "no copying" of
downloaded material — no explicit permission for our automated use (lead decision, source-terms addendum
C5). The ``us_mkt_fear_greed_cnn*`` rows already in the lake stay (owner decision); ``stock-surface`` leaves
them out of ``ui.market_context.v1``. The scheduled task ``STOCK Data market_context US cnn`` must be
disabled: while it is still registered, each hourly run stops in ``build_parser().parse_args`` with
"argument --phase: invalid choice: 'cnn'" on stderr and exit 2 — before ``enter_cwd``, the lock and the
job log, so no ``market_context`` log line is written, only ``data-job.cmd``'s exit line; and 2 is also the
collector's provider-failure code, so the task history alone cannot tell the two apart.

The collector reads its keys from the environment only; this wrapper loads exactly the names a
phase needs from ``--env-file`` (``KIS_QUOTE_*`` and the quote namespace's forbidden names so the
provider's own firewall still fires · ``KRX_OPENAPI_KEY`` · ``BOK_API_KEY``) and hands them to the
collector's ``environ`` argument — no name enters ``os.environ`` and no value is printed. The KIS
token cache is ``--state-dir`` (the one the other KIS quote jobs share, so the issuance limit is
not doubled). Every KR phase takes one lock (``market_context-KR``): two commits to the same month
partition would race on its generation (DAT-22 ②). A five-minute phase that finds the lock busy
skips; a once-a-day phase waits up to ten minutes for it.

The KR market breadth (``krx`` after the collector, or ``kr_breadth`` alone) derives
``features`` ``MKT:KR`` ``kr_breadth_<kospi|kosdaq|all>_<field>_close`` from the lakes
(``stockbot.markets.kr.market_context.kr_breadth_daily``: the KR ``D1`` board of ``--bars-root``, the
boards and caps of ``--analysis-root``) for every recent completed session the board ingest collected and
the features do not hold yet — the replacement of the per-date JSON ledger
``data/state/market_ohlcv_history/KR_<date>.json`` the desk used to rebuild breadth from. It runs under the
same ``market_context-KR`` lock (same month partitions) and whatever the collector returned; the job's
exit code is the worse of the two (3 = the lake refused the breadth read or commit).

Exit codes are the collector's (0 ok · 2 provider · 3 lake) plus 1 = missing credential file for a
credentialed phase, 5 = fenced. Special session days (수능 · first trading day of the year) are not
known to the collector's window (DAT-22 ⑤): leave those days out of the task triggers.
"""
from __future__ import annotations

import argparse
import sys
from datetime import datetime, time, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_USAGE,
    EXIT_WRITE,
    JobLog,
    add_common_arguments,
    call_collector,
    enter_cwd,
    run_job,
)

JOB = "market_context"
KST = timezone(timedelta(hours=9))
KIS_QUOTE_NAMES = (
    "KIS_QUOTE_APP_KEY",
    "KIS_QUOTE_APP_SECRET",
    "KIS_QUOTE_ENV",
    "KIS_QUOTE_BASE_URL",
)
#: phase -> (collector arguments, market, lock wait seconds)
PHASES: dict[str, tuple[tuple[str, ...], str, float]] = {
    "daily": (("--provider", "kis", "--set", "daily"), "KR", 600.0),
    # --bars-root: the 52-week highs/lows (price strength) read the canonical D1 lake (DAT-22 3.0.0).
    "krx": (
        ("--provider", "krx", "--derive", "kr_fear_greed", "--bars-root", "data/lake/canonical"),
        "KR",
        600.0,
    ),
    "ecos": (("--provider", "ecos", "--derive", "kr_fear_greed"), "KR", 600.0),
    "preopen": (("--provider", "kis", "--set", "preopen"), "KR", 0.0),
    "intraday": (
        ("--provider", "kis", "--set", "intraday", "--derive", "kr_fear_greed"),
        "KR",
        0.0,
    ),
    # Observe-only series the bot did not collect (plan/DAT.md DAT-24) — no decision reads them.
    # The collector refuses to run inside the KR or US regular-session window (shared quote key).
    "kis_obs_kr": (
        (
            "--provider",
            "kis_obs",
            "--set",
            "program_daily",
            "--set",
            "market_funds",
            "--set",
            "fx_daily",
        ),
        "KR",
        600.0,
    ),
    "kis_obs_us": (("--provider", "kis_obs", "--set", "overseas_index"), "US", 600.0),
}
#: Phases that end with the KR market breadth (``kr_breadth`` = the breadth alone, no collector).
BREADTH_PHASES = frozenset({"krx", "kr_breadth"})
#: The collection windows of DAT-22 (KST): pre-open expectations, then the continuous session.
PREOPEN_WINDOW = (time(8, 30), time(9, 0))
INTRADAY_WINDOW = (time(9, 1), time(15, 40))


def session_phase(now: datetime) -> str | None:
    """``preopen`` / ``intraday`` by the KST wall clock; ``None`` outside both or on a weekend.

    Whether the day is a KRX session is the collector's own call (KIS ``CTCA0903R`` before any
    quote TR); this only keeps a five-minute trigger from asking at night.
    """
    kst = now.astimezone(KST)
    if kst.weekday() >= 5:
        return None
    clock = kst.time()
    if PREOPEN_WINDOW[0] <= clock < PREOPEN_WINDOW[1]:
        return "preopen"
    if INTRADAY_WINDOW[0] <= clock <= INTRADAY_WINDOW[1]:
        return "intraday"
    return None


def credential_names(phase: str) -> tuple[str, ...]:
    """The environment names one phase's provider reads — nothing else is loaded."""
    provider = PHASES[phase][0][1]
    if provider in ("kis", "kis_obs"):
        from stockbot_io.providers.kis import FORBIDDEN_QUOTE_VARS

        return (*KIS_QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS)
    if provider == "krx":
        return ("KRX_OPENAPI_KEY",)
    if provider == "ecos":
        return ("BOK_API_KEY",)
    return ()


def load_names(env_file: str | Path, names: tuple[str, ...]) -> dict[str, str]:
    """Only ``names`` from the credential file (through the existing loader)."""
    from stockbot.shared.utils.env_loader import load_env

    settings = load_env(env_file)
    return {name: settings.get(name) or "" for name in names if name in settings}


def collector_argv(
    phase: str,
    *,
    lake_root: str,
    state_dir: str,
    dry_run: bool,
    history_sessions: int | None = None,
) -> list[str]:
    argv = [*PHASES[phase][0], "--lake-root", lake_root]
    if history_sessions is not None:
        argv += ["--history-sessions", str(history_sessions)]
    if PHASES[phase][0][1] in ("kis", "kis_obs"):
        argv += ["--token-cache-dir", state_dir]
    argv.append("--dry-run" if dry_run else "--commit")
    return argv


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--phase", required=True, choices=[*PHASES, "kr_breadth", "session"])
    parser.add_argument("--lake-root", default="data/lake/features")
    parser.add_argument("--bars-root", default="data/lake/canonical", help="KR D1 (market breadth)")
    parser.add_argument(
        "--analysis-root", default="data/lake/analysis", help="instrument_reference (boards, caps)"
    )
    parser.add_argument("--state-dir", default="data/state", help="token cache · logs · lock")
    parser.add_argument("--dry-run", action="store_true", help="collector dry-run (no commit)")
    parser.add_argument(
        "--history-sessions",
        type=int,
        default=None,
        help="one-off history rebuild: passed through to the collector (e.g. 270 after the KRX board backfill)",
    )
    return parser


def run_breadth(args: argparse.Namespace, log: JobLog, now: datetime | None) -> int:
    """KR market breadth into ``features`` ``MKT:KR`` (module docstring). Exit 0 or 3 (lake)."""
    from stockbot.markets.kr.market_context.kr_breadth_daily import collect_kr_breadth

    moment = now or datetime.now(KST)
    try:
        summary = collect_kr_breadth(
            now=moment,
            bars_root=Path(args.bars_root),
            analysis_root=Path(args.analysis_root),
            features_root=Path(args.lake_root),
            dry_run=args.dry_run,
        )
    except (RuntimeError, ValueError, OSError) as exc:
        log(f"[{JOB}] kr_breadth: lake 실패 {type(exc).__name__}: {str(exc)[:300]}")
        return EXIT_WRITE
    log(
        f"[{JOB}] kr_breadth: session={summary.session} available={summary.available} "
        f"already={summary.already} computed={summary.computed} rows_added={summary.rows_added} "
        f"generations={summary.generations} dry_run={args.dry_run} drops={dict(summary.drop_reasons)}"
    )
    for note in summary.notes[:20]:
        log(f"[{JOB}]   {note}")
    if len(summary.notes) > 20:
        log(f"[{JOB}]   … {len(summary.notes) - 20} more")
    return EXIT_OK


def main(
    argv: list[str] | None = None, *, now: datetime | None = None, collector=None, breadth=None
) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    phase = args.phase
    state_dir = Path(args.state_dir)
    if phase == "session":
        resolved = session_phase(now or datetime.now(KST))
        if resolved is None:
            JobLog(state_dir, JOB)(f"[{JOB}] session: outside the KR pre-open and session windows")
            return EXIT_OK
        phase = resolved
    market = PHASES[phase][1] if phase in PHASES else "KR"
    breadth_run = breadth or run_breadth

    def body(log: JobLog) -> int:
        if phase == "kr_breadth":
            return breadth_run(args, log, now)
        names = credential_names(phase)
        environ: dict[str, str] = {}
        if names:
            if not Path(args.env_file).is_file():
                log(f"[{JOB}] {phase}: credential file not found — {args.env_file}")
                return EXIT_USAGE
            environ = load_names(args.env_file, names)
            log(f"[{JOB}] {phase}: names loaded {sorted(environ)}")
        run = collector
        if run is None:
            from stockbot_io.jobs.ingest_market_context import main as run
        code = call_collector(
            log,
            f"[{JOB}] {phase}:",
            run,
            collector_argv(
                phase,
                lake_root=args.lake_root,
                state_dir=str(state_dir),
                dry_run=args.dry_run,
                history_sessions=args.history_sessions,
            ),
            environ=environ,
        )
        if phase in BREADTH_PHASES:
            code = max(code, breadth_run(args, log, now))
        return code

    wait = PHASES[phase][2] if phase in PHASES else 600.0
    return run_job(f"{JOB}", state_dir, body, lock_name=f"{JOB}-{market}", lock_wait_s=wait)


if __name__ == "__main__":
    raise SystemExit(main())
