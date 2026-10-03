#!/usr/bin/env python3
"""KR events (DAT-24, observe-only) — one source of ``stockbot_io.jobs.ingest_kr_events``.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\kr_events.py
        --phase dart_ds005|kis_ksd|kis_vi|kis_us_rights [--env-file env\\trade.env] [--lake-root data\\lake\\canonical]
        [--symbol-master data\\lake\\canonical] [--state-dir data\\state] [--days N] [--dry-run]

| phase | collector call | when |
|---|---|---|
| ``dart_ds005`` | ``--provider dart_ds005`` (OpenDART 주요사항보고서 36종, 최근 3일 재수집) | KR 19:40 KST weekdays (DART 접수 마감 뒤) |
| ``kis_ksd`` | ``--provider kis_ksd`` (예탁원 일정 12종, -7 ~ +90일) | KR 20:00 KST weekdays (outside both session windows) |
| ``kis_vi`` | ``--provider kis_vi`` (VI 현황, 최근 7일의 평일 — 재수집 = 재관측) | KR 16:10 KST weekdays (after the KR window, before the US one) |
| ``kis_us_rights`` | ``--provider kis_us_rights`` (해외 권리종합, 패키지 US 유니버스 135종목 · -7 ~ +90일) | 07:10 KST Tue-Sat (``market=US`` partition, its own lock) |

The collector writes ``data/lake/canonical/events/market=KR/period=<year>`` and keys every row by the
symbol-master id, so it commits nothing until the symbol master exists under ``--symbol-master``
(it then exits 2 with the unresolved count — a visible failure, not a silent empty day). No
decision reads these rows (observe-only; STR-26 will consume DS005 once wired).

Credentials: only the names the phase needs are loaded from ``--env-file`` through the existing
loader (``DART_API_KEY`` · ``KIS_QUOTE_*`` with the quote namespace's forbidden names so the
provider's own firewall still fires) and handed to the collector's ``environ`` — nothing enters
``os.environ`` and no value is printed. Both phases write the same partitions, so they share one
lock (``kr_events-KR``) and wait for each other.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import EXIT_USAGE, JobLog, add_common_arguments, call_collector, enter_cwd, run_job

JOB = "kr_events"
KIS_QUOTE_NAMES = (
    "KIS_QUOTE_APP_KEY",
    "KIS_QUOTE_APP_SECRET",
    "KIS_QUOTE_ENV",
    "KIS_QUOTE_BASE_URL",
)
PHASES = ("dart_ds005", "kis_ksd", "kis_vi", "kis_us_rights")
#: phase -> the events partition market (and the lock).
MARKET = {"dart_ds005": "KR", "kis_ksd": "KR", "kis_vi": "KR", "kis_us_rights": "US"}
LOCK_WAIT_S = 900.0


def credential_names(phase: str) -> tuple[str, ...]:
    if phase == "dart_ds005":
        return ("DART_API_KEY",)
    from stockbot_io.providers.kis import FORBIDDEN_QUOTE_VARS

    return (*KIS_QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS)


def load_names(env_file: str | Path, names: tuple[str, ...]) -> dict[str, str]:
    from stockbot.shared.utils.env_loader import load_env

    settings = load_env(env_file)
    return {name: settings.get(name) or "" for name in names if name in settings}


def collector_argv(
    phase: str,
    *,
    lake_root: str,
    symbol_master: str,
    state_dir: str,
    dry_run: bool,
    days: int | None = None,
) -> list[str]:
    argv = ["--provider", phase, "--lake-root", lake_root, "--symbol-master", symbol_master]
    if phase.startswith("kis_"):
        argv += ["--token-cache-dir", state_dir]
    if days is not None and phase == "dart_ds005":
        argv += ["--days", str(days)]
    argv.append("--dry-run" if dry_run else "--commit")
    return argv


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--phase", required=True, choices=PHASES)
    parser.add_argument("--lake-root", default="data/lake/canonical")
    parser.add_argument("--symbol-master", default="data/lake/canonical")
    parser.add_argument("--state-dir", default="data/state", help="token cache · logs · lock")
    parser.add_argument("--days", type=int, default=None, help="dart_ds005 one-off backfill window")
    parser.add_argument("--dry-run", action="store_true", help="collector dry-run (no commit)")
    return parser


def main(argv: list[str] | None = None, *, collector=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    state_dir = Path(args.state_dir)

    def body(log: JobLog) -> int:
        if not Path(args.env_file).is_file():
            log(f"[{JOB}] {args.phase}: credential file not found — {args.env_file}")
            return EXIT_USAGE
        environ = load_names(args.env_file, credential_names(args.phase))
        log(f"[{JOB}] {args.phase}: names loaded {sorted(environ)}")
        run = collector
        if run is None:
            from stockbot_io.jobs.ingest_kr_events import main as run
        return call_collector(
            log,
            f"[{JOB}] {args.phase}:",
            run,
            collector_argv(
                args.phase,
                lake_root=args.lake_root,
                symbol_master=args.symbol_master,
                state_dir=str(state_dir),
                dry_run=args.dry_run,
                days=args.days,
            ),
            environ=environ,
        )

    return run_job(
        JOB, state_dir, body, lock_name=f"{JOB}-{MARKET[args.phase]}", lock_wait_s=LOCK_WAIT_S
    )


if __name__ == "__main__":
    raise SystemExit(main())
