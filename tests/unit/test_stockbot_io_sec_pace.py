"""The shared SEC request pace (`stockbot_io.providers.us.sec_pace`) and `SecClient`'s use of it.

Offline: every pace lives in the test's own folder (never the user's shared one), the HTTP is an
`httpx.MockTransport`. The cross-process tests start real processes (this interpreter, the worktree's sources on
PYTHONPATH) that wait on one folder at once, and read back the starts each wait recorded.
"""

from __future__ import annotations

import itertools
import json
import math
import os
import subprocess
import sys
import textwrap
import time
from pathlib import Path

import httpx
import pytest
from stockbot_io.providers.us.sec_client import SecClient
from stockbot_io.providers.us.sec_pace import (
    SHARED_INTERVAL_S,
    THROTTLE_SCHEMA,
    SharedSecPace,
    shared_root,
    wall_clock,
)

REPO = Path(__file__).resolve().parents[2]


#: A recorded start is a wall-clock read after a sleep on another timer: with the pace's precise clock it lands
#: at most timer skew short of the interval.
PRECISE_SLACK_S = 0.002
#: The legacy reader records ``time.time()``, which on Windows before Python 3.13 steps up to 15.6 ms (its stated
#: resolution; steps of 2 and 15.8 ms measured on the desk PC): a start may land one step short.
COARSE_SLACK_S = max(PRECISE_SLACK_S, time.get_clock_info("time").resolution + 0.001)


class FakeTime:
    def __init__(self, now: float) -> None:
        self.now = now
        self.slept: list[float] = []

    def clock(self) -> float:
        return self.now

    def sleep(self, seconds: float) -> None:
        self.slept.append(seconds)
        self.now += seconds


def _pace(root: Path, fake: FakeTime) -> SharedSecPace:
    return SharedSecPace(root, clock=fake.clock, sleep=fake.sleep)


def _record(root: Path) -> dict:
    return json.loads((root / "request-rate.json").read_text(encoding="utf-8"))


def test_the_place_is_the_rust_readers_folder_on_windows() -> None:
    # rust/stock-filings/src/sec_facts.rs Throttle::shared: <temp>/stockbot-sec-edgar-user/request-rate.{lock,json}.
    pace = SharedSecPace(shared_root())
    assert pace.lock_path.name == "request-rate.lock"
    assert pace.state_path.name == "request-rate.json"
    if sys.platform == "win32":
        assert shared_root().name == "stockbot-sec-edgar-user"
    assert math.isclose(SHARED_INTERVAL_S, 0.1)


def test_the_pace_reads_the_precise_wall_clock(tmp_path) -> None:
    # Python 3.12's time.time on Windows steps up to 15.6 ms; the pace (as the Rust SystemTime::now) reads the
    # precise system clock, which agrees with time.time and moves in microseconds.
    assert SharedSecPace(tmp_path)._clock is wall_clock
    assert abs(wall_clock() - time.time()) < 0.05
    steps, last = [], wall_clock()
    while len(steps) < 20:
        now = wall_clock()
        if now != last:
            steps.append(now - last)
            last = now
    assert (
        min(steps) < 0.001
    )  # the smallest of 20 steps: a preempted read only makes one step longer


def test_no_record_starts_at_once_and_writes_the_record(tmp_path) -> None:
    fake = FakeTime(1000.0)
    stamp = _pace(tmp_path, fake).wait()
    assert fake.slept == [] and stamp == 1000.0
    assert _record(tmp_path) == {"last_request_epoch": 1000.0, "schema": THROTTLE_SCHEMA}
    # The record is written compact, as the Rust reader writes it, and no temporary file stays.
    assert (tmp_path / "request-rate.json").read_text(encoding="utf-8") == (
        '{"last_request_epoch":1000.0,"schema":"sec_request_throttle.v1"}\n'
    )
    assert sorted(p.name for p in tmp_path.iterdir()) == ["request-rate.json", "request-rate.lock"]
    if sys.platform == "win32":
        assert (
            tmp_path / "request-rate.lock"
        ).stat().st_size == 1  # the first byte the lock covers


def test_a_recent_start_is_waited_out_and_an_old_one_is_not(tmp_path) -> None:
    fake = FakeTime(2000.0)
    (tmp_path / "request-rate.json").write_text(
        json.dumps({"schema": THROTTLE_SCHEMA, "last_request_epoch": 1999.97}), encoding="utf-8"
    )
    stamp = _pace(tmp_path, fake).wait()
    assert fake.slept == [pytest.approx(0.07)] and stamp == pytest.approx(2000.07)
    fake.now += 5.0
    _pace(tmp_path, fake).wait()
    assert len(fake.slept) == 1  # five seconds after: no wait
    # Another instance (another process's handle on the same folder) continues from the record.
    _pace(tmp_path, fake).wait()
    assert fake.slept[-1] == pytest.approx(0.1)


@pytest.mark.parametrize(
    "text",
    [
        "{broken",
        json.dumps({"schema": "another.v1", "last_request_epoch": 1.0}),
        json.dumps({"schema": THROTTLE_SCHEMA, "last_request_epoch": True}),
        json.dumps({"schema": THROTTLE_SCHEMA, "last_request_epoch": "1.0"}),
        json.dumps({"schema": THROTTLE_SCHEMA}),
        json.dumps([THROTTLE_SCHEMA, 1.0]),
        json.dumps({"schema": THROTTLE_SCHEMA, "last_request_epoch": 9999.0}),  # ahead of the clock
    ],
)
def test_an_unknown_last_start_waits_one_whole_interval(tmp_path, text) -> None:
    (tmp_path / "request-rate.json").write_text(text, encoding="utf-8")
    fake = FakeTime(3000.0)
    stamp = _pace(tmp_path, fake).wait()
    assert fake.slept == [pytest.approx(0.1)]
    assert _record(tmp_path) == {
        "last_request_epoch": pytest.approx(3000.1),
        "schema": THROTTLE_SCHEMA,
    }
    assert stamp == pytest.approx(3000.1)


def test_a_record_that_is_not_utf8_waits_one_whole_interval(tmp_path) -> None:
    (tmp_path / "request-rate.json").write_bytes(b"\xff\xfe{")
    fake = FakeTime(10.0)
    _pace(tmp_path, fake).wait()
    assert fake.slept == [pytest.approx(0.1)]


def test_the_legacy_python_record_is_read(tmp_path) -> None:
    # stockbot.markets.us.sources.sec_edgar_client writes the record indented (write_json): same fields.
    (tmp_path / "request-rate.json").write_text(
        json.dumps({"schema": THROTTLE_SCHEMA, "last_request_epoch": 99.95}, indent=2) + "\n",
        encoding="utf-8",
    )
    fake = FakeTime(100.0)
    _pace(tmp_path, fake).wait()
    assert fake.slept == [pytest.approx(0.05)]


class _RecordingPace:
    def __init__(self, order: list[str]) -> None:
        self.order = order

    def wait(self) -> float:
        self.order.append("shared")
        return 0.0


def test_the_client_waits_its_own_interval_then_the_shared_one_before_every_attempt() -> None:
    order: list[str] = []
    answers = iter([429, 200, 200])
    clock = {"t": 0.0}

    def handler(request):
        order.append("get")
        return httpx.Response(next(answers), content=b"{}")

    def sleep(seconds: float) -> None:
        order.append(f"sleep {seconds:g}")
        clock["t"] += seconds

    client = SecClient(
        "t t@example.com",
        httpx.Client(transport=httpx.MockTransport(handler)),
        sleep=sleep,
        monotonic=lambda: clock["t"],
        min_interval_s=0.5,
        shared_pace=_RecordingPace(order),
    )
    assert client.get_bytes("https://data.sec.gov/x") == b"{}"  # 429 then 200
    assert client.get_bytes("https://data.sec.gov/y") == b"{}"
    # The 429's backoff (1 s) already covers the own 0.5 s interval; the second call waits its own 0.5 s.
    assert order == ["shared", "get", "sleep 1", "shared", "get", "sleep 0.5", "shared", "get"]
    assert client.calls == 3


def test_the_client_shares_the_users_pace_unless_told_otherwise(tmp_path) -> None:
    from stockbot_io.providers.us.sec_pace import default_shared_pace

    http = httpx.Client(transport=httpx.MockTransport(lambda r: httpx.Response(200)))
    shared = SecClient("t t@example.com", http)._shared
    assert shared is default_shared_pace() and shared.state_path.parent == shared_root()
    assert SecClient("t t@example.com", http, shared_pace=None)._shared is None
    own = SharedSecPace(tmp_path)
    assert SecClient("t t@example.com", http, shared_pace=own)._shared is own


# --- across processes ------------------------------------------------------------------------------------------

CHILD = textwrap.dedent(
    """
    import json, sys, time
    from pathlib import Path

    kind, root, out, ready, go, n = sys.argv[1:7]
    root, out, ready, go, n = Path(root), Path(out), Path(ready), Path(go), int(n)
    stamps, starts = [], []
    if kind == "client":
        import httpx
        from stockbot_io.providers.us.sec_client import SecClient
        from stockbot_io.providers.us.sec_pace import SharedSecPace, wall_clock

        class Recorded(SharedSecPace):
            def wait(self):
                stamp = super().wait()
                stamps.append(stamp)
                return stamp

        def handler(request):
            starts.append(wall_clock())  # the clock the pace records starts with
            return httpx.Response(200, content=b"{}")

        # Its own limiter at 0.15 s: two such processes ask ~13 a second together - over the shared 10.
        client = SecClient(
            "t t@example.com",
            httpx.Client(transport=httpx.MockTransport(handler)),
            min_interval_s=0.15,
            shared_pace=Recorded(root),
        )

        def ask():
            client.get_bytes("https://data.sec.gov/x")
    else:  # the legacy Python reader (the protocol the Rust reader was written against)
        from stockbot.markets.us.sources.sec_edgar_client import _SecRequestThrottle

        seen = []

        def clock():
            seen.append(time.time())
            return seen[-1]

        throttle = _SecRequestThrottle(root / "request-rate.lock", root / "request-rate.json", clock=clock)

        def ask():
            del seen[:]
            throttle.wait()
            stamps.append(seen[-1])  # its second clock read is the start it recorded
            starts.append(time.time())
            time.sleep(0.15)  # as the client's own limiter, outside the lock

    ready.write_text("ready", encoding="utf-8")
    deadline = time.time() + 60
    while not go.exists():
        if time.time() > deadline:
            raise SystemExit("no go")
        time.sleep(0.005)
    for _ in range(n):
        ask()
    out.write_text(json.dumps({"stamps": stamps, "starts": starts}), encoding="utf-8")
    """
)


def _run_together(tmp_path: Path, kinds: list[str], n: int) -> list[tuple[float, int, float]]:
    """Each kind in its own process, all released at once; (stamp, process, request start) in stamp order."""
    script = tmp_path / "child.py"
    script.write_text(CHILD, encoding="utf-8")
    root = tmp_path / "pace"
    go = tmp_path / "go"
    env = dict(os.environ)
    paths = [str(REPO / "python"), str(REPO), *env.get("PYTHONPATH", "").split(os.pathsep)]
    env["PYTHONPATH"] = os.pathsep.join(p for p in paths if p)
    procs = []
    for index, kind in enumerate(kinds):
        args = [kind, root, tmp_path / f"out{index}.json", tmp_path / f"ready{index}", go, n]
        procs.append(
            subprocess.Popen(
                [sys.executable, "-X", "utf8", str(script), *map(str, args)],
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
            )
        )
    try:
        deadline = time.time() + 60
        while not all((tmp_path / f"ready{i}").exists() for i in range(len(kinds))):
            dead = [p for p in procs if p.poll() is not None]
            assert not dead, [p.communicate()[1].decode("utf-8", "replace") for p in dead]
            assert time.time() < deadline, "the children did not start"
            time.sleep(0.01)
        go.write_text("go", encoding="utf-8")
        for p in procs:
            _, err = p.communicate(timeout=60)
            assert p.returncode == 0, err.decode("utf-8", "replace")
    finally:
        for p in procs:
            if p.poll() is None:
                p.kill()
    rows = []
    for index in range(len(kinds)):
        got = json.loads((tmp_path / f"out{index}.json").read_text(encoding="utf-8"))
        assert len(got["stamps"]) == len(got["starts"]) == n
        rows += [
            (stamp, index, start) for stamp, start in zip(got["stamps"], got["starts"], strict=True)
        ]
    return sorted(rows)


def _assert_spaced(rows: list[tuple[float, int, float]], slack: float) -> None:
    gaps = [b[0] - a[0] for a, b in itertools.pairwise(rows)]
    assert min(gaps) >= SHARED_INTERVAL_S - slack, gaps
    # Every request started after the start its process recorded.
    assert all(start >= stamp for stamp, _, start in rows)
    # The processes ran at once: their requests interleave (not one after the other).
    owners = [owner for _, owner, _ in rows]
    switches = sum(1 for a, b in itertools.pairwise(owners) if a != b)
    assert switches >= 2, owners


def test_two_clients_in_two_processes_start_their_requests_an_interval_apart(tmp_path) -> None:
    rows = _run_together(tmp_path, ["client", "client"], n=8)
    _assert_spaced(rows, PRECISE_SLACK_S)
    assert _record(tmp_path / "pace")["schema"] == THROTTLE_SCHEMA


def test_the_client_and_the_legacy_reader_share_one_pace(tmp_path) -> None:
    rows = _run_together(tmp_path, ["client", "legacy"], n=8)
    _assert_spaced(rows, COARSE_SLACK_S)
