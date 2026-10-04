"""The first KR analysis of a process must not lose its completed-daily basis to a calendar race.

Field record (2026-10-01..10-02, v3 producer): 4 of 25 KR analyses were stored with every daily bar
``CALENDAR_UNKNOWN`` and the basis ``NOT_READY`` ("실제 세션 경계 미확인 — 완료 일봉 분석 보류") — each
the first KR analysis of its process (desk request included), never a later one, never US. Cause: the
producer loads its sections on a thread pool, several sections asked for the XKRX calendar at the same
moment, and two first XKRX builds race on the package's class-level lunar holiday cache.

The race only exists before the calendar is built, so each case runs in a fresh interpreter: the
section threads are released together on a barrier, as the producer's pool does.
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]

_FIRST_RUN = r"""
import json, sys, threading
from datetime import date
from stockbot.analysis.build_chart_series import _assemble
from stockbot.analysis.daily_analysis_basis import completed_daily_series
from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day
from stockbot.shared.contracts.chart_series import ChartBar

# 2026-09-01..09-25 KR sessions (Chuseok 09-24..09-26 falls after), cut 2026-09-25 16:00 KST.
dates = ["2026-09-%02d" % d for d in (1, 2, 3, 4, 7, 8, 9, 10, 11, 14, 15, 16, 17, 18, 21, 22, 23)]
bars = tuple(ChartBar(date=d, open=100, high=101, low=99, close=100, volume=1000) for d in dates)
raw = _assemble(symbol="005930", market="KR", interval="1d", adjusted=True, timezone="Asia/Seoul",
                session="KRX_AS_OF", source="fixture", as_of="2026-09-25T07:00:00Z", gap_count=0,
                chart_bars=bars)
threads = int(sys.argv[1])
barrier = threading.Barrier(threads)
out = []
lock = threading.Lock()

def section(i):
    barrier.wait()
    try:
        if i % 3 == 2:  # the integrity check of the market section asks the KR day predicate
            result = ("open_day", kr_is_open_day("20260923"))
        else:
            completed, basis = completed_daily_series(raw)
            result = ("basis", basis.status, basis.blank_reason, basis.completed_through)
    except Exception as exc:
        result = ("raised", type(exc).__name__)
    with lock:
        out.append(result)

workers = [threading.Thread(target=section, args=(i,)) for i in range(threads)]
for w in workers: w.start()
for w in workers: w.join()
print(json.dumps(out))
"""


def _first_run(threads: int) -> list[list]:
    env = dict(os.environ)
    env["PYTHONPATH"] = os.pathsep.join([str(_REPO), str(_REPO / "python")])
    env["PYTHONWARNINGS"] = "ignore"
    proc = subprocess.run(
        [sys.executable, "-c", _FIRST_RUN, str(threads)], cwd=_REPO, env=env,
        capture_output=True, text=True, timeout=300, check=False,
    )
    assert proc.returncode == 0, proc.stderr[-2000:]
    return json.loads(proc.stdout.strip().splitlines()[-1])


def test_concurrent_first_sections_all_get_the_completed_daily_basis() -> None:
    # Before the shared build lock: 3 of 3 fresh processes (4-6 threads) raised inside the XKRX
    # build, so the basis of every racing section came back NOT_READY / CALENDAR_UNKNOWN.
    for _attempt in range(2):
        results = _first_run(6)
        bases = [r for r in results if r[0] == "basis"]
        assert len(bases) == 4
        assert all(r == ["basis", "READY", None, "2026-09-23"] for r in bases), results
        assert all(r == ["open_day", True] for r in results if r[0] == "open_day"), results
