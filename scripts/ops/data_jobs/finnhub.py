#!/usr/bin/env python3
"""Finnhub — the company_analysis US port's one daily pass (8f handover 2026-10-15). Python only runs the binaries.

    python scripts/ops/data_jobs/finnhub.py --env-file <env> [--data-root data]
        [--runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json ...]
        [--surface-bin C:\\stock\\bin\\stock-surface.exe] [--filings-bin C:\\stock\\bin\\stock-filings.exe]
        [--compute-bin C:\\stock\\bin\\stock-analysis.exe] [--deadline-kst 20:40] [--max-calls N]

1. Scope: ``stock-surface interest-symbols --market US`` (held, open candidates, analysis and report requests) writes
   ``<data>/state/finnhub/scope_US.txt`` and, ``--priority-out``, ``priority_US.txt`` (the held names, then the
   candidates at the scenario stage); without the ``--runtime-state``/``--shadow-config`` pairs there are no such
   files and the pass reads the stored analyses alone (logged). ``stock-filings finnhub-pass`` adds the stored US
   analyses (``analysis_deep``) itself.
2. ``stock-filings finnhub-earnings`` first, on its own budget (:data:`EARNINGS_BUDGET_S`; lead 2026-10-29 ①): the
   priority file's names first, then the oldest read; a name is read again after its earnings date (the calendar
   ``finnhub-pass`` stores; a week for a name without one). Then ``stock-filings finnhub-pass`` (company news daily
   into ``company_news.v1``, the earnings calendar daily within 14 days of the next event else weekly,
   recommendation every 7 days, profile every 30 days, a never-read ticker's recommendation and profile spread by its
   hash) with the rest of the window. Until 2026-10-29 the pass ran first (~3,000 calls, 78 min on 10-28) and the
   surprise fetch got what was left before the deadline: 0–360 reads a day against ~5,000 planned (141 of 5,355 on
   10-28). Both pace at one request
   per 1.25 s — the key's 60 a minute is shared with the desk's watchlist news and the US market brief — and start no
   request past the fetch deadline: ``--deadline-kst`` (default 20:40) of the run's Seoul day less
   :data:`PRODUCE_MARGIN_S` — the produce below must commit before it (the evening slot: before ``screen_inputs US``,
   20:45 KST under EDT · 21:45 under EST, reads ``consensus.v1``) — the next KR session's start (08:25 KST: the
   analysis lake takes no writes in the KR session), or the fetch limit less :data:`FETCH_MARGIN_S`, whichever comes
   first. A run that starts inside the KR session (08:25~15:40 KST, a caught-up start) reads nothing. A pass the
   deadline stopped exits 0; the next run reads the rest first.
3. Produce: ``stock-analysis consensus --market US --mode commit`` — the reads into ``consensus.v1`` (Alpha Vantage
   estimates, Finnhub surprises and recommendation counts), when the deadline has not passed. Before the margin
   (2026-10-28) both fetches ran to 08:25 itself and this step was skipped every day from 10-21 to 10-27 — the week's
   earnings reads never reached ``consensus.v1`` (the story's ``es_surprise_pct``: ``NO_SURPRISE_ROW`` for 317 of the
   372 US candidates of 10-27).

The key (``FINNHUB_API_KEY``) is read by name from the env file by the binaries — this job never reads it.
Slot: the registered task runs daily 07:00 KST with no ``--deadline-kst`` (정민님 2026-10-28 21:1x: the evening move
needs an elevated shell - not changed), so the deadline is the next KR session's start, 08:25 KST. Run at 18:00 with
``--deadline-kst 20:40`` it would end before the US story run with a 2h40 window for the earnings sweep.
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
from kr_company_news import in_session, next_session_ns

JOB = "finnhub"
MARKET = "US"
KST = timezone(timedelta(hours=9))
DEFAULT_SURFACE_BIN = r"C:\stock\bin\stock-surface.exe"
DEFAULT_FILINGS_BIN = r"C:\stock\bin\stock-filings.exe"
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
DEFAULT_DEADLINE_KST = "20:40"
#: the Finnhub reads in order (each a stock-filings command) — the surprise fetch first, on its own budget.
FETCH = ("finnhub-earnings", "finnhub-pass")
#: The surprise fetch's own budget (lead 2026-10-29 ①): 20 min ≈ 960 requests at 1.25 s. The 07:00 → 08:22 KST window
#: holds ~3,900 requests; the pass needs ~3,000 a day (10-28: 3,000 in 78 min — 1,828 names' news daily plus the
#: calendar, recommendation and profile reads) and keeps the remaining ~62 min (~2,950). The surprise fetch needs, a
#: day: the priority names due, the ~1,800 scheduled names after their earnings dates (two reads an event), the
#: ~4,400 without a schedule weekly (~630) and the never-read backlog (3,945 on 10-29, cleared in ~5–6 days).
EARNINGS_BUDGET_S = 1200
#: The budget's requests at the shared pace (1.25 s): the binary's own default (600) would stop it first.
EARNINGS_MAX_CALLS = EARNINGS_BUDGET_S * 4 // 5
TIMEOUTS = {"scope": 300, "fetch": 5400, "produce": 1800}
#: Each fetch's ``--deadline-ns`` is at most its start + the fetch limit less this: a run that starts early (its 08:25
#: deadline past the limit) still stops itself, commits and prints its summary instead of being killed.
FETCH_MARGIN_S = 300
#: The fetches stop this long before ``--deadline-kst``, so the produce step (7.3 s on 2026-10-20) commits before the
#: analysis lake closes for the KR session.
PRODUCE_MARGIN_S = 180


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Finnhub pass → provider_cache → consensus.v1 (US)"
    )
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument(
        "--env-file",
        required=True,
        help="FINNHUB_API_KEY 가 든 env 파일(바이너리가 이름으로만 읽는다)",
    )
    parser.add_argument("--repo-root", default=str(rd.REPO))
    parser.add_argument("--runtime-state", action="append", default=[])
    parser.add_argument("--shadow-config", action="append", default=[])
    parser.add_argument("--surface-bin", default=DEFAULT_SURFACE_BIN)
    parser.add_argument("--filings-bin", default=DEFAULT_FILINGS_BIN)
    parser.add_argument("--compute-bin", default=DEFAULT_COMPUTE_BIN)
    parser.add_argument(
        "--deadline-kst", default=DEFAULT_DEADLINE_KST, help="HH:MM of the run's Seoul day"
    )
    parser.add_argument("--max-calls", type=int, default=None)
    return parser


def deadline_ns(now: datetime, hhmm: str) -> int:
    """``hhmm`` (KST) of ``now``'s Seoul day as UTC ns."""
    hour, minute = (int(part) for part in hhmm.split(":"))
    day = now.astimezone(KST).date()
    return (
        int(datetime(day.year, day.month, day.day, hour, minute, tzinfo=KST).timestamp())
        * 1_000_000_000
    )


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
    log(
        f"{step}: {Path(command[0]).name} {command[1]} exit={proc.returncode} ({time.monotonic() - started:.1f}s)"
    )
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
    try:
        deadline = deadline_ns(started, args.deadline_kst)
    except ValueError:
        log(f"--deadline-kst {args.deadline_kst!r}: HH:MM 이어야 한다")
        return rd.EXIT_USAGE
    if in_session(started):
        log("KR 장중(08:25~15:40 KST) — 분석 lake 쓰기 금지, 받지 않고 끝낸다")
        return rd.EXIT_OK
    # The analysis lake closes again at the next KR session's start, whatever the argument says.
    deadline = min(deadline, next_session_ns(started))
    started_ns = int(started.timestamp() * 1_000_000_000)
    if started_ns >= deadline:
        log(f"마감({args.deadline_kst} KST)이 지났다 — 받지 않고 끝낸다")
        return rd.EXIT_OK
    binaries = [("filings", args.filings_bin), ("compute", args.compute_bin)]
    if args.runtime_state:
        binaries.append(("surface", args.surface_bin))
    for name, binary in binaries:
        if not Path(binary).is_file():
            log(f"실행 파일 없음({name}): {binary} — 배포 전에는 받지도 만들지도 않는다")
            return rd.EXIT_SOURCE
    scope_dir = data_root / "state" / JOB
    scope_dir.mkdir(parents=True, exist_ok=True)
    symbols_file: Path | None = None
    priority_file: Path | None = None
    if args.runtime_state:
        symbols_file = scope_dir / f"scope_{MARKET}.txt"
        priority_file = scope_dir / f"priority_{MARKET}.txt"
        command = [args.surface_bin, "interest-symbols", "--repo-root", args.repo_root,
                   "--market", MARKET, "--out", str(symbols_file),
                   "--priority-out", str(priority_file)]  # fmt: skip
        for state in args.runtime_state:
            command += ["--runtime-state", state]
        for config in args.shadow_config:
            command += ["--shadow-config", config]
        code = step(command, "scope", log)
        if code != 0:
            log("관심 종목 범위를 읽지 못했다 — 지난 범위 파일로 받지 않고 끝낸다")
            return rd.EXIT_USAGE if code == 64 else rd.EXIT_SOURCE
    else:
        log(
            "관심 종목 범위 없음(--runtime-state/--shadow-config 미지정) — 저장된 US 분석 종목만 읽는다"
        )
    partial = False
    fetch_deadline = deadline - PRODUCE_MARGIN_S * 1_000_000_000
    for verb in FETCH:
        now_ns = int(clock().timestamp() * 1_000_000_000)
        limit_ns = now_ns + int((TIMEOUTS["fetch"] - FETCH_MARGIN_S) * 1_000_000_000)
        stop_ns = min(fetch_deadline, limit_ns)
        if verb == "finnhub-earnings":
            stop_ns = min(stop_ns, now_ns + EARNINGS_BUDGET_S * 1_000_000_000)
        command = [args.filings_bin, verb, "--data-root", str(data_root), "--env-file", args.env_file,
                   "--deadline-ns", str(stop_ns)]  # fmt: skip
        if verb == "finnhub-pass" and symbols_file is not None:
            command += ["--symbols-file", str(symbols_file)]
        if verb == "finnhub-earnings" and priority_file is not None:
            command += ["--priority-file", str(priority_file)]
        if verb == "finnhub-earnings":
            command += ["--max-calls", str(args.max_calls or EARNINGS_MAX_CALLS)]
        elif args.max_calls:
            command += ["--max-calls", str(args.max_calls)]
        fetched = step(command, "fetch", log)
        if fetched == 1:
            return rd.EXIT_USAGE
        if fetched == 3:
            return rd.EXIT_WRITE
        partial = partial or fetched != 0
    if int(clock().timestamp() * 1_000_000_000) >= deadline:
        log(f"마감({args.deadline_kst} KST) 뒤 — consensus 생산은 다음 실행으로")
        return rd.EXIT_PARTIAL if partial else rd.EXIT_OK
    produced = step(
        [
            args.compute_bin,
            "consensus",
            "--market",
            MARKET,
            "--data-root",
            str(data_root),
            "--mode",
            "commit",
        ],
        "produce",
        log,
    )
    if produced != 0:
        return {1: rd.EXIT_USAGE, 3: rd.EXIT_WRITE}.get(produced, rd.EXIT_SOURCE)
    return rd.EXIT_PARTIAL if partial else rd.EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
