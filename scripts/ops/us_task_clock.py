#!/usr/bin/env python3
"""US scheduled tasks on the New York clock (`plan/DAT.md` DAT-23 "11-01 서머타임 종료 뒤 시각 재조정").

    <python> scripts/ops/us_task_clock.py [--apply] [--at <ISO instant>]

Windows triggers fire at fixed KST times; the US session does not: the close is 05:00 KST under EDT and 06:00 KST under
EST. Every US task whose work follows the US session is anchored here in **America/New_York** (:data:`ANCHORS`, the ET
time and ET weekdays — derived from the EDT-season KST times the tasks were registered at, KST = ET + 13 h), and this
script re-places each trigger at the KST time that ET time falls on **for the next 24 hours** (the New York offset of
``at + 24 h``): run daily, a change takes effect the day before the first session on the new offset. Idempotent — a
trigger already at its place is left alone. Default = dry run (the plan, nothing written); ``--apply`` rewrites only
the triggers that move (``Set-ScheduledTask`` with the task's triggers, start date kept, time and weekdays replaced).

Matching: a task's triggers are matched to its anchors by the KST time each anchor gives under **either** offset (EDT
+13 h or EST +14 h), so a trigger is recognised whichever season it was last placed in; an anchor no trigger matches,
or a trigger no anchor matches, is reported and nothing of that task is written.

Which tasks are anchored (2026-10-07):

* **Anchored** — the ET-morning chain before the next open (ACC inputs, the final D1 pass ≈15 h after the close and
  its screen_inputs / setup_facts / core_screen; the Rust runner's US scan is not a clock slot — it reacts to the new
  US D1 generation, `composition/runner.rs` daily probe 60 s — so it follows the final pass), and the session-relative
  jobs (company_analysis premarket / midday / **after close** — at a fixed 05:40 KST it would run before the 06:00 KST
  EST close — and completeness before the open).
* **Kept on KST** — the after-close morning batch (KST 07:00-10:05: rank, rights, D1 atlas, reference ETFs,
  corporate actions, short volume, breadth, KIS observations, COT, analysis universe, edge, tag edge, M1): after
  the close in both seasons (EDT 05:00 · EST 06:00 KST), while +1 h in winter would push the KIS-quote jobs among
  them (shared with the runner) past 09:00 KST into the KR session. Their ET distance from the close shrinks by an
  hour in winter; the atlas pass is provisional either way (the final pass corrects it). Also kept: jobs timed by
  their source's publication, not the session (SEC/FINRA/CFTC files, Tiingo/Alpha Vantage quotas, the monthly
  universe, the Sunday setup events), and the market briefs (one KST time for both seasons, `market_brief.py`).

Exit: 0 = plan/applied · 2 = a task did not match its anchors (nothing written for it) · 3 = PowerShell failed.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from collections.abc import Sequence
from dataclasses import dataclass
from datetime import UTC, datetime, time, timedelta
from zoneinfo import ZoneInfo

NY = ZoneInfo("America/New_York")
KST = ZoneInfo("Asia/Seoul")
TASK_PATH = "\\STOCK\\"
MON_FRI = ("Mon", "Tue", "Wed", "Thu", "Fri")
TUE_SAT = ("Tue", "Wed", "Thu", "Fri", "Sat")
WEEK = ("Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat")
#: Windows `DaysOfWeek` bits (Sunday = 1).
DAY_BITS = {day: 1 << i for i, day in enumerate(WEEK)}


@dataclass(frozen=True)
class Anchor:
    """One trigger of a task on the New York clock: ET time, and ET weekdays (``None`` = a daily trigger)."""

    task: str
    et: time
    days: tuple[str, ...] | None
    why: str


def _a(task: str, hhmm: str, days: tuple[str, ...] | None, why: str) -> Anchor:
    h, m = (int(x) for x in hhmm.split(":"))
    return Anchor(task, time(h, m), days, why)


#: ET anchors = the EDT-season registrations (KST - 13 h) of the anchored tasks (module doc).
ANCHORS: tuple[Anchor, ...] = (
    # ET morning before the next open, Tue-Sat (KST same evening): the final pass and its chain.
    _a("STOCK ACC inputs US", "06:30", TUE_SAT, "before premarket"),
    _a("STOCK Ingest D1 US final", "07:20", TUE_SAT, "final D1 pass ≈15 h after close"),
    _a("STOCK Data screen_inputs US", "07:45", TUE_SAT, "after the final pass"),
    _a("STOCK Data setup_facts US", "07:50", TUE_SAT, "after the final pass"),
    _a("STOCK Ref core_screen US", "07:55", TUE_SAT, "after the final pass"),
    # The session's own morning, Mon-Fri ET (DESK-1101-RUN P1-6, 11-03): Tue-Sat ran on the ET mornings after the
    # sessions — the Monday session had no grade fill and no AI run, and a Saturday run served no session. The final
    # pass and its chain above stay Tue-Sat: they settle the session before (Friday's on Saturday).
    _a(
        "STOCK Data grade_inputs US",
        "08:00",
        MON_FRI,
        "the session's survivors' grade records after the story run is readable, before the order pass",
    ),
    # Session-relative, every day.
    _a("STOCK Data company_analysis US", "08:40", None, "premarket"),
    _a("STOCK Data company_analysis US", "12:30", None, "midday"),
    _a(
        "STOCK Data company_analysis US",
        "16:40",
        None,
        "after the 16:00 ET close (fixed 05:40 KST runs before the EST close)",
    ),
    _a("STOCK Data completeness US", "09:00", MON_FRI, "before the open"),
    # DESK-1101-RUN P1-6 (owner 2026-11-01): the AI final selection after the grade fill (08:00 ET, done by 08:04 -
    # at 07:58 it saw a third to a half of the S/A the runner judges, audit 11-01) and
    # before the runner's US batch (65 min before the open = 08:25 ET, one judgement a candidate), the session's own
    # morning Mon-Fri ET (11-03, as grade_inputs above); register-g4-tasks.ps1 ai_select_us places it for the season.
    _a("STOCK AI select US", "08:06", MON_FRI, "before the runner's US batch (08:25 ET)"),
)


@dataclass(frozen=True)
class Placement:
    """Where an anchor's trigger goes in KST: time and KST weekdays (``None`` = daily)."""

    kst: time
    days: tuple[str, ...] | None


def place(anchor: Anchor, offset_hours: int) -> Placement:
    """The KST time and weekdays of ``anchor`` when New York is ``offset_hours`` behind KST (13 EDT · 14 EST)."""
    base = datetime(
        2026, 1, 4, anchor.et.hour, anchor.et.minute
    )  # a Sunday; only the day carry matters
    moved = base + timedelta(hours=offset_hours)
    carry = (moved.date() - base.date()).days
    days = None
    if anchor.days is not None:
        days = tuple(
            sorted({WEEK[(WEEK.index(d) + carry) % 7] for d in anchor.days}, key=WEEK.index)
        )
    return Placement(moved.time(), days)


def offset_at(at: datetime) -> int:
    """KST - New York, in hours, for the next 24 hours after ``at``."""
    when = (at + timedelta(hours=24)).astimezone(NY)
    return int((9 * 3600 - when.utcoffset().total_seconds()) // 3600)


def days_of_bits(bits: int) -> tuple[str, ...]:
    return tuple(d for d in WEEK if bits & DAY_BITS[d])


@dataclass
class TriggerNow:
    index: int
    kst: time
    days: tuple[str, ...] | None
    start: str


@dataclass
class Move:
    task: str
    index: int
    before: str
    after: str
    days_before: tuple[str, ...] | None
    days_after: tuple[str, ...] | None
    why: str


def plan(
    anchors: Sequence[Anchor], triggers: dict[str, list[TriggerNow]], offset_hours: int
) -> tuple[list[Move], list[str]]:
    """Moves for the triggers off their place, and per task what did not match (that task is not moved)."""
    moves: list[Move] = []
    problems: list[str] = []
    by_task: dict[str, list[Anchor]] = {}
    for anchor in anchors:
        by_task.setdefault(anchor.task, []).append(anchor)
    for task, task_anchors in by_task.items():
        found = triggers.get(task)
        if found is None:
            problems.append(f"{task}: no such task")
            continue
        left = list(found)
        task_moves: list[Move] = []
        unmatched: list[str] = []
        for anchor in task_anchors:
            seasons = {place(anchor, 13), place(anchor, 14)}
            match = next(
                (t for t in left if any(t.kst == p.kst and t.days == p.days for p in seasons)), None
            )
            if match is None:
                unmatched.append(f"anchor ET {anchor.et:%H:%M}")
                continue
            left.remove(match)
            target = place(anchor, offset_hours)
            if (match.kst, match.days) != (target.kst, target.days):
                task_moves.append(
                    Move(
                        task,
                        match.index,
                        f"{match.kst:%H:%M}",
                        f"{target.kst:%H:%M}",
                        match.days,
                        target.days,
                        anchor.why,
                    )
                )
        unmatched += [f"trigger {t.index} at {t.kst:%H:%M} {t.days}" for t in left]
        if unmatched:
            problems.append(f"{task}: not matched — {'; '.join(unmatched)} (nothing moved)")
            continue
        moves += task_moves
    return moves, problems


_READ = r"""
$out = @()
foreach ($t in Get-ScheduledTask -TaskPath '\STOCK\') {
  $i = 0
  foreach ($tr in $t.Triggers) {
    $out += [pscustomobject]@{ task = $t.TaskName; index = $i; start = $tr.StartBoundary;
      days = [int]($tr.DaysOfWeek); kind = $tr.CimClass.CimClassName }
    $i++
  }
}
$out | ConvertTo-Json -Depth 3
"""


def powershell(script: str) -> str:
    done = subprocess.run(
        ["powershell", "-NoProfile", "-NonInteractive", "-Command", script],
        capture_output=True, text=True, encoding="utf-8", errors="replace", check=False,
    )  # fmt: skip
    if done.returncode != 0:
        raise RuntimeError(done.stderr.strip() or f"powershell exit {done.returncode}")
    return done.stdout


def read_triggers() -> dict[str, list[TriggerNow]]:
    rows = json.loads(powershell(_READ) or "[]")
    if isinstance(rows, dict):
        rows = [rows]
    out: dict[str, list[TriggerNow]] = {}
    for row in rows:
        if not row.get("start"):
            continue  # logon / boot triggers have no clock time
        start = datetime.fromisoformat(row["start"])
        kind = row["kind"]
        days = days_of_bits(int(row["days"])) if kind == "MSFT_TaskWeeklyTrigger" else None
        if kind not in ("MSFT_TaskWeeklyTrigger", "MSFT_TaskDailyTrigger"):
            continue
        out.setdefault(row["task"], []).append(
            TriggerNow(int(row["index"]), start.time(), days, row["start"])
        )
    return out


def apply(moves: Sequence[Move], triggers: dict[str, list[TriggerNow]]) -> None:
    for task in sorted({m.task for m in moves}):
        lines = [f"$t = Get-ScheduledTask -TaskPath '{TASK_PATH}' -TaskName '{task}'"]
        for m in (m for m in moves if m.task == task):
            now = next(t for t in triggers[task] if t.index == m.index)
            start = datetime.fromisoformat(now.start)
            h, mi = (int(x) for x in m.after.split(":"))
            new_start = start.replace(hour=h, minute=mi).isoformat()
            lines.append(f"$t.Triggers[{m.index}].StartBoundary = '{new_start}'")
            if m.days_after is not None:
                lines.append(
                    f"$t.Triggers[{m.index}].DaysOfWeek = {sum(DAY_BITS[d] for d in m.days_after)}"
                )
        lines.append(
            f"Set-ScheduledTask -TaskPath '{TASK_PATH}' -TaskName '{task}' -Trigger $t.Triggers | Out-Null"
        )
        powershell("\n".join(lines))


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "--apply", action="store_true", help="rewrite the triggers that move (default: plan only)"
    )
    parser.add_argument("--at", default=None, help="plan as at this ISO instant (default: now)")
    args = parser.parse_args(argv)
    at = datetime.fromisoformat(args.at) if args.at else datetime.now(UTC)
    if at.tzinfo is None:
        at = at.replace(tzinfo=KST)
    offset = offset_at(at)
    try:
        triggers = read_triggers()
    except RuntimeError as exc:
        print(f"[us_task_clock] PowerShell: {exc}", file=sys.stderr)
        return 3
    moves, problems = plan(ANCHORS, triggers, offset)
    report = {
        "at": at.isoformat(),
        "kst_minus_new_york_hours": offset,
        "season": "EDT" if offset == 13 else "EST",
        "moves": [
            {
                "task": m.task,
                "trigger": m.index,
                "kst_before": m.before,
                "kst_after": m.after,
                "days_before": m.days_before,
                "days_after": m.days_after,
                "why": m.why,
            }
            for m in moves
        ],
        "unmatched": problems,
        "applied": False,
    }
    if args.apply and moves:
        try:
            apply(moves, triggers)
        except RuntimeError as exc:
            print(json.dumps(report, ensure_ascii=False, indent=1))
            print(f"[us_task_clock] PowerShell: {exc}", file=sys.stderr)
            return 3
        report["applied"] = True
    print(json.dumps(report, ensure_ascii=False, indent=1))
    return 2 if problems else 0


if __name__ == "__main__":  # pragma: no cover
    raise SystemExit(main())
