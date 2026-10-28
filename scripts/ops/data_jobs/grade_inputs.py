#!/usr/bin/env python3
"""Stock grade input fill — the names that need a stock grade, only what they lack. Python only runs the binaries.

    python scripts/ops/data_jobs/grade_inputs.py --market KR|US
        (--runtime-state C:/stock/state [--runtime-state ...] | --symbol <ticker>)
        [--env-file env\\trade.env] [--data-root data] [--restate] [--deadline-kst HH:MM] [--max-calls N]
        [--compute-bin ...] [--filings-bin ...] [--surface-bin ...]

정민님 2026-10-28 15:4x "없으면 호출을 해. 그 위 필터에서 거르고 걸러서 나온 애들 등급 정하면 되잖아", 16:0x "모든 종목 전부를
한 번에 하라는 게 아니라 종목분석할 때 나오는 종목만 가지고 그때그때 필요한 거만 호출해서 … 자동매매에 필요한 종목은 미리 해두고".
Two triggers, one job:

* batch (``--runtime-state``): the funnel's survivors — the A/B rows of the market's newest ``candidate_day`` session that did not
  fall to C/D — and the market's held names (a held lot's grade decides its profile), read by ``stock-analysis grade-inputs`` from
  ``runtime.sqlite`` read-only. Scheduled before the market's whole story run, so that run — the stored result the runner and the
  desk read — holds what arrived; ``--restate`` writes the names' story rows at once instead (a slot after the whole run).
* request (``--symbol``, run by ``analysis_requests.py`` after it answers a 종목분석 request): that one name, ``--restate`` — its
  ``scrin_story`` / ``scrin_honey`` rows rewritten from what arrived.

1. plan — ``stock-analysis grade-inputs`` (``rust/stock-analysis/src/grade_inputs.rs``): each name's grade items known now or their
   cause, and per producer the names it can read (``FINNHUB_EARNINGS`` · ``FINNHUB_NEWS`` in the US, ``NAVER_NEWS`` in KR; no other
   item has a one-name producer — the record says why per item).
2. fetch — each producer with its names alone (``--grade-fill``), on its own pace and due rule, none started past the deadline:
   ``stock-filings finnhub-earnings`` / ``finnhub-pass`` (``FINNHUB_API_KEY`` read by name from ``--env-file`` by the binary) and
   ``stock-surface kr-company-news`` (``NAVER_CLIENT_ID`` · ``NAVER_CLIENT_SECRET`` from the same file). The analysis lake takes no
   writes in the KR session (08:25~15:40 KST, :func:`kr_company_news.in_session`): a run inside it asks nothing
   (``KR_SESSION_NO_LAKE_WRITES``); the fetch deadline is the earliest of ``--deadline-kst``, the next 08:25 KST less
   :data:`PRODUCE_MARGIN_S` (the consensus commit must land before it) and the fetch limit less :data:`FETCH_MARGIN_S`.
   A KR run that may fetch first runs the KR news's 21-day prune (Naver Search API terms K1, ``kr_company_news.prune`` — the
   same step that job runs first, every run): the items this job stores are pruned on the same rule.
3. produce — ``stock-analysis consensus --market US --mode commit`` after an earnings read (the reads into ``consensus.v1``).
4. after — ``stock-analysis grade-inputs`` again on the same names (``--mode commit`` with ``--restate``), only when a
   producer ran (no new input: the before judgement stands, no story generation written for nothing).
5. record — one JSON line per run in ``<data>/state/grade_inputs/<M>-<market date>.jsonl`` (:data:`KEEP_DAYS`): per name and grade
   item ``before`` (``KNOWN`` or the cause), ``asked`` (the producer, or why none) with the producer's ``outcome`` (its exit and summary
   line), ``after`` (``KNOWN`` or the cause) — a cause is never 0 or blank.

The env file is never read here (its path is passed). No trading authority: no order, no account; the runtime database is read
only, by the plan's binary.

Exit: 0 done · 1 usage · 2 the plan did not run · 3 a fetch or the produce failed or stopped short (the record says which).
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import time
from datetime import UTC, datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd
from _common import single_run
from _logkeep import prune_dated_logs
from kr_company_news import in_session, next_session_ns
from kr_company_news import prune as prune_kr_news

JOB = "grade_inputs"
KST = timezone(timedelta(hours=9))
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
DEFAULT_FILINGS_BIN = r"C:\stock\bin\stock-filings.exe"
DEFAULT_SURFACE_BIN = r"C:\stock\bin\stock-surface.exe"
#: producer code (``grade_inputs::Fetch``) -> its market.
PRODUCERS = {"FINNHUB_EARNINGS": "US", "FINNHUB_NEWS": "US", "NAVER_NEWS": "KR"}
TIMEOUTS = {"plan": 900, "prune": 900, "fetch": 2400, "produce": 900, "after": 900}
#: The fetches stop this long before the analysis lake closes (08:25 KST): the consensus commit lands before it.
PRODUCE_MARGIN_S = 180
#: A fetch's ``--deadline-ns`` is at most its start + the fetch limit less this — it stops itself and prints its summary.
FETCH_MARGIN_S = 120
#: Days of records kept.
KEEP_DAYS = 90
NS = 1_000_000_000


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="stock grade input fill (the names that need a grade, only what they lack)"
    )
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--runtime-state", action="append", default=[])
    parser.add_argument(
        "--symbol", default=None, help="one name (a 종목분석 request) instead of the runner's names"
    )
    parser.add_argument(
        "--env-file",
        default="env/trade.env",
        help="FINNHUB_API_KEY · NAVER_CLIENT_ID · NAVER_CLIENT_SECRET 가 든 env 파일(바이너리가 이름으로만 읽는다)",
    )
    parser.add_argument(
        "--restate", action="store_true", help="write the names' story rows after the fetch"
    )
    parser.add_argument(
        "--deadline-kst",
        default=None,
        help="HH:MM of the run's Seoul day: no fetch started past it",
    )
    parser.add_argument("--max-calls", type=int, default=None)
    parser.add_argument("--compute-bin", default=DEFAULT_COMPUTE_BIN)
    parser.add_argument("--filings-bin", default=DEFAULT_FILINGS_BIN)
    parser.add_argument("--surface-bin", default=DEFAULT_SURFACE_BIN)
    return parser


def kst_ns(now: datetime, hhmm: str) -> int:
    """``hhmm`` (KST) of ``now``'s Seoul day as UTC ns."""
    hour, minute = (int(part) for part in hhmm.split(":"))
    day = now.astimezone(KST).date()
    return int(datetime(day.year, day.month, day.day, hour, minute, tzinfo=KST).timestamp()) * NS


def run_step(command: list[str], step: str, log) -> tuple[int, list[str]]:
    """One binary run — its lines into the job log; (exit, lines) back (timeout or launch failure = -1)."""
    started = time.monotonic()
    try:
        proc = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", errors="replace",
                              check=False, timeout=TIMEOUTS[step])  # fmt: skip
    except subprocess.TimeoutExpired as exc:
        lines = rd.timed_out_lines(exc)
        for line in lines:
            log(line)
        log(f"{step}: 시간 초과({TIMEOUTS[step]}s)")
        return -1, lines
    except OSError as exc:
        log(f"{step}: 실행 실패 — {exc}")
        return -1, []
    lines = (proc.stdout + proc.stderr).splitlines()
    for line in lines:
        log(line)
    log(
        f"{step}: {Path(command[0]).name} {command[1]} exit={proc.returncode} ({time.monotonic() - started:.1f}s)"
    )
    return proc.returncode, lines


def summary_of(lines: list[str]) -> dict | None:
    """The binary's summary: its last JSON object line naming a ``producer``."""
    for line in reversed(lines):
        text = line.strip()
        if text.startswith("{"):
            try:
                doc = json.loads(text)
            except ValueError:
                continue
            if isinstance(doc, dict) and "producer" in doc:
                return doc
    return None


def fetch_command(
    code: str, args: argparse.Namespace, data_root: Path, names: Path, deadline_ns: int
) -> list[str]:
    """The producer ``code``'s one-name-set read (module doc, step 2)."""
    if code == "NAVER_NEWS":
        command = [args.surface_bin, "kr-company-news", "--data-root", str(data_root),
                   "--producer-env-file", args.env_file]  # fmt: skip
    else:
        verb = "finnhub-earnings" if code == "FINNHUB_EARNINGS" else "finnhub-pass"
        command = [
            args.filings_bin,
            verb,
            "--data-root",
            str(data_root),
            "--env-file",
            args.env_file,
        ]
    command += ["--grade-fill", str(names), "--deadline-ns", str(deadline_ns)]
    if args.max_calls:
        command += ["--max-calls", str(args.max_calls)]
    return command


def state_of(item: dict) -> str:
    """An item's state as the record states it: ``KNOWN`` or its cause."""
    return "KNOWN" if item.get("known") else (item.get("cause") or "CAUSE_NOT_STATED")


def outcome_text(outcome: dict) -> str:
    """One producer's outcome in a word: why it was not run, or its exit and how it stopped."""
    if "skipped" in outcome:
        return f"NOT_RUN:{outcome['skipped']}"
    summary = outcome.get("summary") or {}
    stopped = summary.get("stopped") or summary.get("error") or summary.get("lake_error")
    return f"EXIT_{outcome.get('exit')}" + (f":{stopped}" if stopped else "")


def merge(before: dict, after: dict | None, outcomes: dict[str, dict]) -> list[dict]:
    """Per name and grade item: before · asked (with the producer's outcome) · after (module doc, step 5)."""
    after_by = {name["symbol"]: name for name in (after or {}).get("names", [])}
    out = []
    for name in before.get("names", []):
        later = after_by.get(name["symbol"])
        later_items = {item["item"]: item for item in (later or {}).get("items", [])}
        items = []
        for item in name.get("items", []):
            asked = item.get("fetch")
            row = {"item": item["item"], "before": state_of(item),
                   "asked": asked, "not_fetched": item.get("not_fetched")}  # fmt: skip
            if asked:
                row["outcome"] = outcome_text(outcomes.get(asked, {"skipped": "NOT_PLANNED"}))
            row["after"] = (
                state_of(later_items[item["item"]])
                if item["item"] in later_items
                else "NOT_JUDGED_AFTER"
            )
            items.append(row)
        out.append({
            "symbol": name["symbol"], "sources": name.get("sources"),
            "grade_before": name.get("grade") or f"UNGRADED:{name.get('ungraded')}",
            "grade_after": (later.get("grade") or f"UNGRADED:{later.get('ungraded')}") if later else "NOT_JUDGED_AFTER",
            "coverage_before_ppm": name.get("coverage_ppm"),
            "coverage_after_ppm": later.get("coverage_ppm") if later else None,
            "fetched_now": [r["item"] for r in items if r["before"] != "KNOWN" and r["after"] == "KNOWN"],
            "still_missing": [r["item"] for r in items if r["after"] != "KNOWN"],
            "items": items,
        })  # fmt: skip
    return out


def main(argv: list[str] | None = None, *, clock=None, step=run_step) -> int:
    args = build_parser().parse_args(argv)
    if bool(args.symbol) == bool(args.runtime_state):
        print("one of --symbol or --runtime-state", file=sys.stderr)
        return rd.EXIT_USAGE
    data_root = Path(args.data_root)
    clock = clock or (lambda: datetime.now(UTC))
    started = clock()
    log = rd.JobLog(data_root, JOB, args.market, started)
    trigger = "request" if args.symbol else "batch"
    state = data_root / "state"
    with single_run(state, f"{JOB}-{args.market}-{trigger}") as acquired:
        if not acquired:
            log(f"다른 {trigger} 실행이 잠금을 쥐고 있다 — 건너뜀")
            return rd.EXIT_OK
        return _run(args, data_root, started, clock, step, log, trigger)


def _run(args, data_root: Path, started: datetime, clock, step, log, trigger: str) -> int:
    for name, binary in (("compute", args.compute_bin),):
        if not Path(binary).is_file():
            log(f"실행 파일 없음({name}): {binary} — 배포 전에는 계획하지 않는다")
            return rd.EXIT_SOURCE
    work = data_root / "state" / JOB / "work" / f"{args.market}-{trigger}"
    work.mkdir(parents=True, exist_ok=True)
    before_path, after_path = work / "before.json", work / "after.json"
    for stale in (before_path, after_path):
        stale.unlink(missing_ok=True)
    plan = [args.compute_bin, "grade-inputs", "--market", args.market, "--data-root", str(data_root),
            "--json", str(before_path), "--out", str(work)]  # fmt: skip
    if args.symbol:
        requested = work / "requested.txt"
        requested.write_text(args.symbol.strip() + "\n", encoding="utf-8")
        plan += ["--symbols-file", str(requested)]
    else:
        for path in args.runtime_state:
            plan += ["--runtime-state", path]
    code, _ = step(plan, "plan", log)
    before = rd.read_json(before_path) if code == 0 else None
    if not isinstance(before, dict):
        log(f"계획 실패(exit={code}) — 받지 않고 끝낸다")
        return rd.EXIT_SOURCE

    # 2. fetch — each producer with its names alone, inside the analysis lake's write window.
    now = clock()
    now_ns = int(now.timestamp() * NS)
    lake_close = next_session_ns(now) - PRODUCE_MARGIN_S * NS
    deadline = min(lake_close, now_ns + (TIMEOUTS["fetch"] - FETCH_MARGIN_S) * NS)
    blocked = None
    if in_session(now):
        blocked = "KR_SESSION_NO_LAKE_WRITES"
    elif args.deadline_kst:
        try:
            deadline = min(deadline, kst_ns(started, args.deadline_kst))
        except ValueError:
            log(f"--deadline-kst {args.deadline_kst!r}: HH:MM 이어야 한다")
            return rd.EXIT_USAGE
        if now_ns >= deadline:
            blocked = "DEADLINE_PASSED"
    pruned = None
    if args.market == "KR" and not blocked:
        pruned = prune_kr_news(
            args, data_root, lambda command, kind, log: step(command, kind, log)[0], log
        )
    outcomes: dict[str, dict] = {}
    for code_name, market in PRODUCERS.items():
        names = work / f"{code_name}.txt"
        symbols = (
            [s for s in names.read_text(encoding="utf-8").splitlines() if s.strip()]
            if names.is_file()
            else []
        )
        if market != args.market or not symbols:
            continue
        if blocked:
            outcomes[code_name] = {"asked": len(symbols), "skipped": blocked}
            log(f"{code_name}: {len(symbols)} 종목 — 받지 않음({blocked})")
            continue
        binary = args.surface_bin if code_name == "NAVER_NEWS" else args.filings_bin
        if not Path(binary).is_file():
            outcomes[code_name] = {"asked": len(symbols), "skipped": "PRODUCER_NOT_DEPLOYED"}
            log(f"{code_name}: 실행 파일 없음 {binary}")
            continue
        fetched, lines = step(
            fetch_command(code_name, args, data_root, names, deadline), "fetch", log
        )
        outcomes[code_name] = {"asked": len(symbols), "exit": fetched, "summary": summary_of(lines)}

    # 3. produce — the earnings reads into consensus.v1, before the analysis lake closes.
    produce = None
    earnings = outcomes.get("FINNHUB_EARNINGS")
    if earnings and earnings.get("exit") in (0, 2):
        if in_session(clock()):
            produce = {"skipped": "KR_SESSION_NO_LAKE_WRITES"}
        else:
            produced, lines = step([args.compute_bin, "consensus", "--market", "US", "--data-root", str(data_root),
                                    "--mode", "commit"], "produce", log)  # fmt: skip
            produce = {"exit": produced}

    # 4. after — the same names again (their story rows written with --restate), only when a producer ran: with no new
    # input the stores are what the plan read — the before judgement stands and no generation is written for nothing
    # (each story commit rewrites the month partition: ~13 MB KR on 2026-10-28).
    names_file = work / "names.txt"
    names_file.write_text(
        "".join(f"{n['symbol']}\n" for n in before.get("names", [])), encoding="utf-8"
    )
    ran = any("exit" in outcome for outcome in outcomes.values())
    after = None if ran else before
    after_exit = None
    if ran and before.get("names"):
        command = [args.compute_bin, "grade-inputs", "--market", args.market, "--data-root", str(data_root),
                   "--symbols-file", str(names_file), "--json", str(after_path)]  # fmt: skip
        if args.restate:
            command += ["--mode", "commit"]
        after_exit, _ = step(command, "after", log)
        after = rd.read_json(after_path) if after_exit == 0 else None

    # 5. record.
    names = merge(before, after, outcomes)
    record = {
        "schema": "grade_inputs_run.v1", "job": JOB, "market": args.market, "trigger": trigger,
        "started_at": rd.utc_iso(started), "finished_at": rd.utc_iso(clock()),
        "candidate_session": before.get("candidate_session"), "names_from": before.get("names_from"),
        "runtime_status": before.get("runtime_status"),
        "fetch_deadline": rd.utc_iso(datetime.fromtimestamp(deadline / NS, tz=UTC)), "fetch_blocked": blocked,
        "kr_news_prune_exit": pruned, "fetch": outcomes, "produce": produce, "after_exit": after_exit,
        "after_basis": ("NO_PRODUCER_RAN — the before judgement stands" if not ran else
                        "RESTATED" if (after or {}).get("restated") else
                        f"NOT_RESTATED:{(after or {}).get('restate_refused')}" if args.restate else
                        "JUDGED_NOT_WRITTEN — the market's whole story run at its slot writes it"),
        "names": names,
        "summary": {
            "names": len(names),
            "fetched_now": sum(len(n["fetched_now"]) for n in names),
            "graded_before": sum(1 for n in names if not str(n["grade_before"]).startswith("UNGRADED")),
            "graded_after": sum(1 for n in names if n["grade_after"] not in (None, "NOT_JUDGED_AFTER")
                                and not str(n["grade_after"]).startswith("UNGRADED")),
        },
    }  # fmt: skip
    out_dir = data_root / "state" / JOB
    out_dir.mkdir(parents=True, exist_ok=True)
    record_path = out_dir / f"{args.market}-{rd.local_date(args.market, started)}.jsonl"
    with open(record_path, "a", encoding="utf-8") as handle:
        handle.write(json.dumps(record, ensure_ascii=False, sort_keys=True) + "\n")
    prune_dated_logs(out_dir, started.astimezone(UTC).date(), KEEP_DAYS, suffix=".jsonl")
    log(f"기록 {record_path.name}: 종목 {record['summary']['names']} · 이번에 채움 {record['summary']['fetched_now']} · "
        f"등급 {record['summary']['graded_before']} → {record['summary']['graded_after']}")  # fmt: skip
    failed = any(o.get("exit") not in (None, 0) for o in outcomes.values())
    failed = failed or (produce is not None and produce.get("exit") not in (None, 0))
    failed = failed or (after_exit not in (None, 0)) or (pruned not in (None, 0))
    return rd.EXIT_PARTIAL if failed else rd.EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
