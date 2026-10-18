#!/usr/bin/env python3
"""Corporate-action ledger (DAT-13) — commit the event sources into ``corporate_actions.v1``, and the
one-off history backfill of those sources.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\corporate_actions.py
        --phase commit --market KR|US [--lake-root data\\lake\\canonical] [--state-dir data\\state] [--dry-run]
    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\corporate_actions.py
        --phase backfill --source dart_ds005|kis_ksd|tiingo_actions [--from YYYY-MM-DD] [--to YYYY-MM-DD]
        [--symbols-file F (tiingo_actions)]
        [--env-file env\\trade.env] [--lake-root data\\lake\\canonical] [--symbol-master data\\lake\\canonical]
        [--state-dir data\\state] [--dry-run]

| phase | collector call | when |
|---|---|---|
| ``commit --market KR`` | ``stockbot_io.jobs.commit_corporate_actions --market KR --commit`` (events DART DS005 · 거래소공시 분할·병합 · 예탁원 → 원장, 증분) | 20:40 KST weekdays — after ``kr_events`` ``dart_ds005`` 19:40 and ``kis_ksd`` 20:00 |
| ``commit --market US`` | ``… --market US --commit`` (events KIS 해외 권리 · Tiingo · 저장된 Massive 행 → 원장) | 07:40 KST Tue-Sat — after ``kr_events`` ``kis_us_rights`` 07:10 |
| ``backfill --source …`` | ``stockbot_io.jobs.backfill_corporate_actions --source … --commit`` with the ledger ``<state>/ca_backfill/<source>.json`` | one-off task, run until it prints ``남은 단위 0`` (it stops at the ledger's daily cap and resumes) — then one ``commit`` per market |

``commit`` reads only the lake (no credential, no network). ``backfill`` loads exactly the names its
source needs from ``--env-file`` (``DART_API_KEY`` · ``KIS_QUOTE_*`` with the quote
namespace's forbidden names so the provider's own firewall still fires) through the existing
loader and hands them to the collector's ``environ`` (``tiingo_actions`` = ``TIINGO_API_KEY``) — nothing enters ``os.environ`` and no value is
printed. ``backfill`` writes the same ``events`` partitions as ``kr_events``, so it takes that job's
lock (``kr_events-KR`` / ``kr_events-US``); ``commit`` takes ``corporate_actions-<market>``.

No ``massive_ca`` backfill source (lead 2026-10-18): Massive (formerly Polygon) is a commercial source with
no explicit permission, so its collection stopped and ``--source massive_ca`` is an argparse refusal. The
commit is unchanged: it reads every stored corporate-action events family
(`normalize.corporate_actions.EVENT_SOURCES`, ``massive_ca`` included), so the stored Massive rows keep
their ledger rows (deleting them is the owner's decision).

Exit codes are the collector's (0 ok, also a budget stop · 2 provider/unit failed · 3 lake) plus 1 =
usage or missing credential file, 5 = fenced. No phase has trading authority.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import EXIT_USAGE, JobLog, add_common_arguments, call_collector, enter_cwd, run_job

JOB = "corporate_actions"
SOURCES = ("dart_ds005", "kis_ksd", "tiingo_actions")
SOURCE_MARKET = {"dart_ds005": "KR", "kis_ksd": "KR", "tiingo_actions": "US"}
KIS_QUOTE_NAMES = (
    "KIS_QUOTE_APP_KEY",
    "KIS_QUOTE_APP_SECRET",
    "KIS_QUOTE_ENV",
    "KIS_QUOTE_BASE_URL",
)
KEY_NAME = {
    "dart_ds005": "DART_API_KEY",
    "tiingo_actions": "TIINGO_API_KEY",
}
LOCK_WAIT_S = 900.0


def credential_names(source: str) -> tuple[str, ...]:
    if source in KEY_NAME:
        return (KEY_NAME[source],)
    from stockbot_io.providers.kis import FORBIDDEN_QUOTE_VARS

    return (*KIS_QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS)


def load_names(env_file: str | Path, names: tuple[str, ...]) -> dict[str, str]:
    from stockbot.shared.utils.env_loader import load_env

    settings = load_env(env_file)
    return {name: settings.get(name) or "" for name in names if name in settings}


def commit_argv(market: str, *, lake_root: str, dry_run: bool) -> list[str]:
    return ["--market", market, "--lake-root", lake_root, "--dry-run" if dry_run else "--commit"]


def backfill_argv(
    source: str,
    *,
    lake_root: str,
    symbol_master: str,
    state_dir: str,
    start: str | None,
    end: str | None,
    dry_run: bool,
    ledger_tag: str | None = None,
    symbols_file: str | None = None,
) -> list[str]:
    ledger = f"{source}.{ledger_tag}.json" if ledger_tag else f"{source}.json"
    argv = [
        "--source", source,
        "--lake-root", lake_root,
        "--symbol-master", symbol_master,
        "--ledger", str(Path(state_dir) / "ca_backfill" / ledger),
    ]  # fmt: skip
    if start:
        argv += ["--from", start]
    if end:
        argv += ["--to", end]
    if source == "kis_ksd":
        argv += ["--token-cache-dir", state_dir]
    if symbols_file:
        argv += ["--symbols-file", symbols_file]
    argv.append("--dry-run" if dry_run else "--commit")
    return argv


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--phase", required=True, choices=("commit", "backfill"))
    parser.add_argument("--market", choices=("KR", "US"), default=None, help="commit")
    parser.add_argument("--source", choices=SOURCES, default=None, help="backfill")
    parser.add_argument("--from", dest="start", default=None, help="backfill 시작 날짜")
    parser.add_argument("--to", dest="end", default=None, help="backfill 끝 날짜")
    parser.add_argument("--lake-root", default="data/lake/canonical")
    parser.add_argument("--symbol-master", default="data/lake/canonical")
    parser.add_argument("--state-dir", default="data/state", help="token cache · ledger · logs · lock")
    parser.add_argument("--dry-run", action="store_true", help="collector dry-run (no commit)")
    parser.add_argument(
        "--ledger-tag",
        default=None,
        help="backfill: 원장 = <state>/ca_backfill/<source>.<tag>.json — 판정·파싱 규칙이 바뀌어 같은 기간을 처음부터 다시 받을 때"
        "(예: DAT-13d 예탁원 행 = 행 날짜 기준 판정 → resolve-at-event). 기존 원장은 그대로 남는다",
    )
    parser.add_argument(
        "--symbols-file",
        default=None,
        help="backfill tiingo_actions: 종목 파일(한 줄에 하나) — 없으면 US 러너 유니버스 + SPY",
    )
    return parser


def main(argv: list[str] | None = None, *, collector=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    state_dir = Path(args.state_dir)
    if args.phase == "commit" and args.market is None:
        print(f"[{JOB}] commit needs --market", file=sys.stderr)
        return EXIT_USAGE
    if args.phase == "backfill" and args.source is None:
        print(f"[{JOB}] backfill needs --source", file=sys.stderr)
        return EXIT_USAGE

    if args.phase == "commit":

        def commit_body(log: JobLog) -> int:
            run = collector
            if run is None:
                from stockbot_io.jobs.commit_corporate_actions import main as run
            return call_collector(
                log,
                f"[{JOB}] commit {args.market}:",
                run,
                commit_argv(args.market, lake_root=args.lake_root, dry_run=args.dry_run),
            )

        return run_job(
            JOB, state_dir, commit_body, lock_name=f"{JOB}-{args.market}", lock_wait_s=LOCK_WAIT_S
        )

    def backfill_body(log: JobLog) -> int:
        if not Path(args.env_file).is_file():
            log(f"[{JOB}] backfill {args.source}: credential file not found — {args.env_file}")
            return EXIT_USAGE
        environ = load_names(args.env_file, credential_names(args.source))
        log(f"[{JOB}] backfill {args.source}: names loaded {sorted(environ)}")
        run = collector
        if run is None:
            from stockbot_io.jobs.backfill_corporate_actions import main as run
        return call_collector(
            log,
            f"[{JOB}] backfill {args.source}:",
            run,
            backfill_argv(
                args.source,
                lake_root=args.lake_root,
                symbol_master=args.symbol_master,
                state_dir=str(state_dir),
                start=args.start,
                end=args.end,
                dry_run=args.dry_run,
                ledger_tag=args.ledger_tag,
                symbols_file=args.symbols_file,
            ),
            environ=environ,
        )

    # The backfill writes the events partitions the kr_events collectors write: same lock.
    return run_job(
        JOB,
        state_dir,
        backfill_body,
        lock_name=f"kr_events-{SOURCE_MARKET[args.source]}",
        lock_wait_s=LOCK_WAIT_S,
    )


if __name__ == "__main__":
    raise SystemExit(main())
