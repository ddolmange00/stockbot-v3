#!/usr/bin/env python3
"""KR company news — the company_analysis KR port's daily Naver pass (lead 6e 2026-10-15). Python only runs the binaries.

    python scripts/ops/data_jobs/kr_company_news.py --producer-env-file <env> [--data-root data]
        [--runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json ...]
        [--surface-bin C:\\stock\\bin\\stock-surface.exe] [--max-calls N]

0. ``stock-analysis prune-news --market KR --mode commit`` **first, every run** (Naver Search API terms K1, lead
   2026-10-18; G2-T4 2026-10-19): every stored item that would be past 21 days from its publication before the next run
   (the clock one job interval ahead, ``company_news::KR_PRUNE_INTERVAL_NS`` = this job's day) is deleted from
   ``company_news.v1`` KR, whenever it was stored (정민님 approved deleting the earlier store, 2026-10-18) — before the
   scope and the pass, so neither a missing ``stock-surface`` nor a failed scope or pass leaves an item past its days.
   A missing compute binary is a partial run (logged), never a skipped step.
1. Scope: ``stock-surface interest-symbols --market KR`` (held, open candidates, analysis and report requests) writes
   ``<data>/state/kr_company_news/scope_KR.txt``; without the ``--runtime-state``/``--shadow-config`` pairs there is no
   such file and the pass reads the stored analyses alone (logged). ``stock-surface kr-company-news`` adds the stored KR
   analyses (``analysis_deep``) itself.
2. ``stock-surface kr-company-news`` — each covered ticker's Naver news search once a Seoul day (the stored OpenDART
   profile's name, 100 newest items kept raw) into ``company_news.v1`` ``market=KR``. The analysis lake takes no writes
   in the KR session: a run that starts inside it (08:25~15:40 KST) reads nothing, and a pass starts no request past
   the next 08:25 KST or the fetch limit less :data:`FETCH_MARGIN_S`, whichever comes first (``--deadline-ns``).


The Naver keys (``NAVER_CLIENT_ID`` · ``NAVER_CLIENT_SECRET``) are read by name from the producer env file by the binary —
this job never reads them. Recommended slot: daily 16:10 KST (the trading day's news, after the close).
"""

from __future__ import annotations

import argparse
import subprocess
import sys
import time
from datetime import UTC, datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd

JOB = "kr_company_news"
MARKET = "KR"
KST = timezone(timedelta(hours=9))
DEFAULT_SURFACE_BIN = r"C:\stock\bin\stock-surface.exe"
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
#: The KR session the analysis lake takes no writes in (KST, start inclusive, end exclusive).
SESSION = ((8, 25), (15, 40))
TIMEOUTS = {"scope": 300, "fetch": 3600, "prune": 900}
#: The pass's ``--deadline-ns`` is at most its start + the fetch limit less this — the next session is up to 16 h
#: away, the kill 1 h: the pass stops itself, commits and prints its summary instead of being killed.
FETCH_MARGIN_S = 300


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Naver KR company news → company_news.v1 (KR)")
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument(
        "--producer-env-file",
        required=True,
        help="NAVER_CLIENT_ID · NAVER_CLIENT_SECRET 가 든 env 파일(바이너리가 이름으로만 읽는다)",
    )
    parser.add_argument("--repo-root", default=str(rd.REPO))
    parser.add_argument("--runtime-state", action="append", default=[])
    parser.add_argument("--shadow-config", action="append", default=[])
    parser.add_argument("--surface-bin", default=DEFAULT_SURFACE_BIN)
    parser.add_argument("--compute-bin", default=DEFAULT_COMPUTE_BIN)
    parser.add_argument("--max-calls", type=int, default=None)
    return parser


def prune(args: argparse.Namespace, data_root: Path, step, log) -> int:
    """정리 단계(module doc 3) — 종료코드."""
    if not Path(args.compute_bin).is_file():
        log(f"실행 파일 없음(compute): {args.compute_bin} — 정리하지 않는다")
        return -1
    command = [args.compute_bin, "prune-news", "--market", MARKET, "--data-root", str(data_root),
               "--mode", "commit"]  # fmt: skip
    return step(command, "prune", log)


def outcome(pruned: int, fetched: int | None = None, early: int | None = None) -> int:
    """The job's exit from the prune's and the pass's (``early`` = the exit of a run that stopped before the pass): a
    usage or write failure of either first, then the early stop, then OK only when both ran clean."""
    if pruned == 1 or fetched == 1:
        return rd.EXIT_USAGE
    if pruned in {2, 3} or fetched == 3:
        return rd.EXIT_WRITE
    if early is not None:
        return early
    return rd.EXIT_OK if fetched == 0 and pruned == 0 else rd.EXIT_PARTIAL


def in_session(now: datetime) -> bool:
    """Whether ``now`` falls in the KR session the analysis lake takes no writes in."""
    local = now.astimezone(KST)
    clock = (local.hour, local.minute)
    return SESSION[0] <= clock < SESSION[1]


def next_session_ns(now: datetime) -> int:
    """The next session start (08:25 KST) after ``now``, as UTC ns."""
    local = now.astimezone(KST)
    start = local.replace(hour=SESSION[0][0], minute=SESSION[0][1], second=0, microsecond=0)
    if start <= local:
        start += timedelta(days=1)
    return int(start.timestamp()) * 1_000_000_000


def fetch_deadline_ns(started: datetime) -> int:
    """The pass's stop: the next session start or the fetch limit less the margin from ``started``, the earlier."""
    limit = int(started.timestamp()) * 1_000_000_000 + int((TIMEOUTS["fetch"] - FETCH_MARGIN_S) * 1_000_000_000)
    return min(next_session_ns(started), limit)


def run_step(command: list[str], step: str, log) -> int:
    """명령 한 번 — 출력은 job 로그로, 종료코드를 그대로 돌려준다(시간 초과·실행 실패 = -1)."""
    started = time.monotonic()
    try:
        proc = subprocess.run(
            command,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
            timeout=TIMEOUTS[step],
        )
    except subprocess.TimeoutExpired as exc:
        for line in rd.timed_out_lines(exc):
            log(line)
        log(f"{step}: 시간 초과({TIMEOUTS[step]}s)")
        return -1
    except OSError as exc:
        log(f"{step}: 실행 실패 — {exc}")
        return -1
    for line in (proc.stdout + proc.stderr).splitlines():
        log(line)
    took = time.monotonic() - started
    log(f"{step}: {Path(command[0]).name} {command[1]} exit={proc.returncode} ({took:.1f}s)")
    return proc.returncode


def main(argv: list[str] | None = None, *, clock=None, step=run_step) -> int:
    args = build_parser().parse_args(argv)
    if len(args.runtime_state) != len(args.shadow_config):
        print("--runtime-state and --shadow-config must be given in pairs", file=sys.stderr)
        return rd.EXIT_USAGE
    data_root = Path(args.data_root)
    clock = clock or (lambda: datetime.now(UTC))
    started = clock()
    log = rd.JobLog(data_root, JOB, MARKET, started)
    if in_session(started):
        log("KR 장중(08:25~15:40 KST) — 분석 lake 쓰기 금지, 정리·수집 없이 끝낸다")
        return rd.EXIT_OK
    pruned = prune(args, data_root, step, log)
    if not Path(args.surface_bin).is_file():
        log(f"실행 파일 없음(surface): {args.surface_bin} — 배포 전에는 받지 않는다")
        return outcome(pruned, early=rd.EXIT_SOURCE)
    symbols_file: Path | None = None
    if args.runtime_state:
        scope_dir = data_root / "state" / JOB
        scope_dir.mkdir(parents=True, exist_ok=True)
        symbols_file = scope_dir / f"scope_{MARKET}.txt"
        command = [args.surface_bin, "interest-symbols", "--repo-root", args.repo_root,
                   "--market", MARKET, "--out", str(symbols_file)]  # fmt: skip
        for state in args.runtime_state:
            command += ["--runtime-state", state]
        for config in args.shadow_config:
            command += ["--shadow-config", config]
        code = step(command, "scope", log)
        if code != 0:
            log("관심 종목 범위를 읽지 못했다 — 지난 범위 파일로 받지 않고 끝낸다")
            return outcome(pruned, early=rd.EXIT_USAGE if code == 64 else rd.EXIT_SOURCE)
    else:
        log(
            "관심 종목 범위 없음(--runtime-state/--shadow-config 미지정) — 저장된 KR 분석 종목만 읽는다"
        )
    command = [args.surface_bin, "kr-company-news", "--data-root", str(data_root),
               "--producer-env-file", args.producer_env_file,
               "--deadline-ns", str(fetch_deadline_ns(started))]  # fmt: skip
    if symbols_file is not None:
        command += ["--symbols-file", str(symbols_file)]
    if args.max_calls:
        command += ["--max-calls", str(args.max_calls)]
    fetched = step(command, "fetch", log)
    return outcome(pruned, fetched)


if __name__ == "__main__":
    raise SystemExit(main())
