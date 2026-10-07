"""DAT-23 — US tasks on the New York clock (`scripts/ops/us_task_clock.py`): placement across the DST switch,
the next-24-hours offset, and matching a task's triggers in either season (no PowerShell — the plan is pure)."""

from __future__ import annotations

import importlib.util
import sys
from datetime import datetime, time
from pathlib import Path
from zoneinfo import ZoneInfo

_PATH = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "us_task_clock.py"
_SPEC = importlib.util.spec_from_file_location("us_task_clock", _PATH)
clock = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = clock
_SPEC.loader.exec_module(clock)

KST = ZoneInfo("Asia/Seoul")


def test_placement_keeps_the_new_york_time_and_carries_the_weekday():
    final = clock._a("X", "07:20", clock.TUE_SAT, "")
    assert clock.place(final, 13) == clock.Placement(time(20, 20), clock.TUE_SAT)
    assert clock.place(final, 14) == clock.Placement(time(21, 20), clock.TUE_SAT)
    # ET 16:40 (after the close) is the next KST morning: 05:40 in summer, 06:40 in winter (the EST close is 06:00).
    after_close = clock._a("X", "16:40", None, "")
    assert clock.place(after_close, 14) == clock.Placement(time(6, 40), None)
    # ET 09:00 Mon-Fri stays on the same KST weekdays; ET 19:20 Friday is Saturday in KST.
    assert clock.place(clock._a("X", "09:00", clock.MON_FRI, ""), 14).days == clock.MON_FRI
    assert clock.place(clock._a("X", "19:20", ("Fri",), ""), 13) == clock.Placement(
        time(8, 20), ("Sat",)
    )


def test_the_offset_is_the_one_of_the_next_24_hours():
    # 2026-11-01 02:00 ET ends EDT. Saturday noon KST still plans EDT; Sunday noon KST plans EST for Monday's session.
    assert clock.offset_at(datetime(2026, 10, 31, 12, 0, tzinfo=KST)) == 13
    assert clock.offset_at(datetime(2026, 11, 1, 12, 0, tzinfo=KST)) == 14
    # 2027-03-14 02:00 ET starts EDT.
    assert clock.offset_at(datetime(2027, 3, 13, 12, 0, tzinfo=KST)) == 14
    assert clock.offset_at(datetime(2027, 3, 14, 12, 0, tzinfo=KST)) == 13


def trig(index: int, hhmm: str, days=clock.TUE_SAT) -> clock.TriggerNow:
    h, m = (int(x) for x in hhmm.split(":"))
    return clock.TriggerNow(index, time(h, m), days, f"2026-10-07T{hhmm}:00+09:00")


def test_triggers_are_recognised_in_either_season_and_unknown_ones_block_the_task():
    anchors = (
        clock._a("final", "07:20", clock.TUE_SAT, "f"),
        clock._a("ca", "08:40", None, "pre"),
        clock._a("ca", "16:40", None, "after"),
    )
    summer = {"final": [trig(0, "20:20")], "ca": [trig(0, "21:40", None), trig(1, "05:40", None)]}
    moves, problems = clock.plan(anchors, summer, 14)
    assert problems == []
    assert sorted((m.task, m.index, m.before, m.after) for m in moves) == [
        ("ca", 0, "21:40", "22:40"), ("ca", 1, "05:40", "06:40"), ("final", 0, "20:20", "21:20"),
    ]  # fmt: skip
    # Already in winter: nothing moves; back to summer: everything returns.
    winter = {"final": [trig(0, "21:20")], "ca": [trig(0, "22:40", None), trig(1, "06:40", None)]}
    assert clock.plan(anchors, winter, 14) == ([], [])
    assert len(clock.plan(anchors, winter, 13)[0]) == 3
    # A trigger someone moved by hand (or a missing task) is reported and that task is not touched.
    odd = {"final": [trig(0, "20:25")], "ca": summer["ca"]}
    moves, problems = clock.plan(anchors, odd, 14)
    assert {m.task for m in moves} == {"ca"}
    assert problems and problems[0].startswith("final: not matched")
    assert clock.plan(anchors, {"final": summer["final"]}, 14)[1] == ["ca: no such task"]


def test_every_anchor_names_a_real_weekday_set():
    for anchor in clock.ANCHORS:
        assert anchor.days is None or set(anchor.days) <= set(clock.WEEK), anchor
