"""DAT-30 P2 — `stockbot_io.jobs.fetch_us_identity` against a fake Massive (no key, no network).

The fake serves the date-scoped ticker list (open from 2017-03, two pages per date), the current and
delisted lists, and ticker events (one FIGI with two tickers; one FIGI unknown → 404).
"""

from __future__ import annotations

from datetime import date
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

import httpx
import pyarrow.parquet as pq
from stockbot_io.jobs import fetch_us_identity as job

KEY = "fixture-key-never-written"
BASE = "https://api.massive.com"


def row(ticker: str, figi: str | None, *, active: bool = True, delisted: str | None = None) -> dict:
    return {"ticker": ticker, "name": f"{ticker} Inc", "market": "stocks", "locale": "us",
            "primary_exchange": "XNAS", "type": "CS", "active": active, "cik": "0000000001",
            "composite_figi": figi, "share_class_figi": figi and figi + "S", "delisted_utc": delisted}


class FakeMassive:
    def __init__(self) -> None:
        self.calls: list[str] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        assert request.headers["Authorization"] == f"Bearer {KEY}"
        url = urlsplit(str(request.url))
        q = {k: v[0] for k, v in parse_qs(url.query).items()}
        self.calls.append(url.path + ("?" + url.query if url.query else ""))
        if url.path.startswith("/vX/reference/tickers/"):
            figi = url.path.split("/")[4]
            if figi == "BBGBLOCK":
                return httpx.Response(200, json={"status": "OK", "results": {
                    "name": "Block", "cik": "0001512673", "composite_figi": figi, "events": [
                        {"type": "ticker_change", "date": "2025-01-21", "ticker_change": {"ticker": "XYZ"}},
                        {"type": "ticker_change", "date": "2015-11-18", "ticker_change": {"ticker": "SQ"}}]}})
            return httpx.Response(404, json={"status": "NOT_FOUND", "message": "No events found for given ID"})
        assert url.path == "/v3/reference/tickers"
        if q.get("cursor"):  # second page
            return httpx.Response(200, json={"status": "OK", "results": [row("ZZZ", "BBGZ")]})
        day = q.get("date")
        if day and day < "2017-03-01":
            return httpx.Response(200, json={"status": "OK", "results": []})
        if q.get("limit") == "1":
            return httpx.Response(200, json={"status": "OK", "results": [row("AAA", "BBGA")]})
        if q.get("active") == "false":
            rows = [row("SQ", "BBGBLOCK", active=False, delisted="2025-01-21T00:00:00Z")]
            return httpx.Response(200, json={"status": "OK", "results": rows})
        ticker = "SQ" if (day or "9999") < "2025-02-01" else "XYZ"
        rows = [row("AAA", "BBGA"), row(ticker, "BBGBLOCK"), row("AAPLw", "BBGA")]
        return httpx.Response(200, json={"status": "OK", "results": rows,
                                         "next_url": f"{BASE}/v3/reference/tickers?cursor=abc"})


def run(tmp_path: Path, fake: FakeMassive, *extra: str, sleeps: list[float] | None = None) -> int:
    env = tmp_path / "trade.env"
    env.write_text(f"POLYGON_API_KEY={KEY}\nOTHER=x\n", encoding="utf-8")
    clock = [0.0]

    def sleep(s: float) -> None:
        clock[0] += s
        if sleeps is not None:
            sleeps.append(s)

    return job.main(
        ["--out", str(tmp_path / "out"), "--env-file", str(env), "--from", "2016-01", "--to", "2017-05", *extra],
        http=httpx.Client(transport=httpx.MockTransport(fake)),
        today=lambda: date(2026, 10, 7),
        sleep=sleep,
        monotonic=lambda: clock[0],
    )


def test_a_full_run_checkpoints_every_unit_and_a_rerun_calls_nothing(tmp_path, capsys):
    fake = FakeMassive()
    sleeps: list[float] = []
    assert run(tmp_path, fake, sleeps=sleeps) == 0
    out = tmp_path / "out"
    assert (out / "lower_bound.json").read_text().find("2017-03") > 0
    months = sorted(p.name for p in (out / "snapshots").glob("*.parquet"))
    assert months == ["date=2017-03-01.parquet", "date=2017-04-01.parquet", "date=2017-05-01.parquet"]
    snap = pq.read_table(out / "snapshots" / "date=2017-03-01.parquet").to_pylist()
    assert [r["ticker"] for r in snap] == ["AAA", "SQ", "AAPLw", "ZZZ"]  # both pages
    assert {r["as_of"] for r in snap} == {"2017-03-01"}
    assert pq.read_table(out / "lists" / "inactive.parquet").to_pylist()[0]["delisted_utc"] == "2025-01-21T00:00:00Z"
    # Only the identity with two tickers is asked; AAPLw (when-issued) is not a second ticker.
    ev = pq.read_table(next((out / "events").glob("part-*.parquet"))).to_pylist()
    assert {r["query_id"] for r in ev} == {"BBGBLOCK"}
    assert sorted(r["event_date"] for r in ev) == ["2015-11-18", "2025-01-21"]
    # 13 s between calls, and the key is in no file.
    assert sleeps and all(13.0 <= s < 13.1 for s in sleeps)  # never closer than 13 s
    for f in out.rglob("*"):
        if f.is_file():
            assert KEY.encode() not in f.read_bytes(), f
    summary = capsys.readouterr().out.strip().splitlines()[-1]
    assert '"exit": 0' in summary and '"months_fetched": 3' in summary
    before = len(fake.calls)
    assert run(tmp_path, fake) == 0
    assert len(fake.calls) == before, "everything was checkpointed"


def test_a_spent_budget_stops_cleanly_and_the_next_run_resumes(tmp_path):
    fake = FakeMassive()
    assert run(tmp_path, fake, "--max-calls", "9") == 4  # 6 bisection + one month of 2 pages + 1
    done = sorted(p.name for p in (tmp_path / "out" / "snapshots").glob("*.parquet"))
    assert 0 < len(done) < 3
    assert not list((tmp_path / "out" / "snapshots").glob("*.tmp")), "no half-written month"
    assert run(tmp_path, fake) == 0
    assert len(list((tmp_path / "out" / "snapshots").glob("*.parquet"))) == 3


def test_an_unknown_figi_is_recorded_as_no_events(tmp_path):
    fake = FakeMassive()
    fetcher = job.Fetcher(
        job.MassiveClient(KEY, httpx.Client(transport=httpx.MockTransport(fake)), sleep=lambda s: None),
        tmp_path, print,
    )
    fetcher.events(["BBGNONE"])
    [r] = pq.read_table(next((tmp_path / "events").glob("part-*.parquet"))).to_pylist()
    assert r["status"] == "NOT_FOUND" and r["query_id"] == "BBGNONE"


def test_the_key_comes_only_from_the_env_file(tmp_path, monkeypatch):
    monkeypatch.setenv("POLYGON_API_KEY", "from-process-env")
    env = tmp_path / "e.env"
    env.write_text("OTHER=1\n", encoding="utf-8")
    assert job.main(["--out", str(tmp_path / "o"), "--env-file", str(env)]) == 1
    assert job.main(["--out", str(tmp_path / "o"), "--env-file", str(tmp_path / "missing.env")]) == 1
    assert not (tmp_path / "o").exists()


def test_a_second_run_while_one_holds_the_lock_does_nothing(tmp_path):
    """The scheduler's wrapper can die while python keeps running (10-07): a new start must not run beside it."""
    from stockbot_io.jobs._state_job import single_run

    fake = FakeMassive()
    with single_run(tmp_path / "out", job.JOB) as mine:
        assert mine
        assert run(tmp_path, fake) == 5
    assert fake.calls == [], "nothing fetched while the lock was held"
    assert run(tmp_path, fake) == 0, "free again once released"


def test_lists_only_writes_a_dated_copy_per_et_day_and_never_overwrites(tmp_path):
    # DAT-30 (4): us-daily judging archive day D reads D's copy, so a replay sees the same list.
    fake = FakeMassive()
    env = tmp_path / "trade.env"
    env.write_text(f"POLYGON_API_KEY={KEY}\n", encoding="utf-8")

    def lists_run(day: date) -> int:
        return job.main(
            ["--out", str(tmp_path / "out"), "--env-file", str(env), "--lists-only"],
            http=httpx.Client(transport=httpx.MockTransport(fake)),
            today_et=lambda: day,
            sleep=lambda s: None,
            monotonic=lambda: 0.0,
        )

    assert lists_run(date(2026, 10, 7)) == 0
    out = tmp_path / "out"
    first = out / "lists" / "date=2026-10-07"
    assert sorted(p.name for p in first.glob("*.parquet")) == ["active.parquet", "inactive.parquet"]
    assert not (out / "lists" / "inactive.parquet").exists() and not (out / "snapshots").exists()
    assert all("date=" not in c and "/vX/" not in c for c in fake.calls), "lists only: no snapshot, no events"
    assert {r["as_of"] for r in pq.read_table(first / "inactive.parquet").to_pylist()} == {"2026-10-07"}
    before, kept = len(fake.calls), (first / "inactive.parquet").read_bytes()
    assert lists_run(date(2026, 10, 7)) == 0 and len(fake.calls) == before, "the day's copy is never refetched"
    assert lists_run(date(2026, 10, 8)) == 0
    assert (out / "lists" / "date=2026-10-08" / "inactive.parquet").is_file()
    assert (first / "inactive.parquet").read_bytes() == kept, "an earlier day's copy is left as it was"
