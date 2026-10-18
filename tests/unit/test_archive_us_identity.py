"""DAT-30 P4 input archive — fake sources, no network, no real env."""

from __future__ import annotations

import gzip
import hashlib
import json
import shutil
from datetime import UTC, datetime

import httpx
from stockbot_io.jobs import archive_us_identity as job

UA = "fixture contact nobody@example.invalid"
NASDAQ = b"Symbol|Security Name|Market Category\nAAPL|Apple Inc.|Q\nFile Creation Time: 1007202621:00|||\n"
OTHER = b"ACT Symbol|Security Name|Exchange\nSKYD|Skydance Corp|N\nFile Creation Time: 1007202621:00|||\n"
TICKERS = json.dumps({"0": {"cik_str": 2041610, "ticker": "SKYD", "title": "Skydance Corp"}}).encode()


def client(seen: list, *, cut: bool = False) -> httpx.Client:
    def respond(request: httpx.Request) -> httpx.Response:
        seen.append((str(request.url), request.headers.get("User-Agent")))
        if request.url.path.endswith("nasdaqlisted.txt"):
            return httpx.Response(200, content=NASDAQ[:-20] if cut else NASDAQ)
        if request.url.path.endswith("otherlisted.txt"):
            return httpx.Response(200, content=OTHER)
        return httpx.Response(200, content=TICKERS)

    return httpx.Client(transport=httpx.MockTransport(respond))


def run(tmp_path, http, when=datetime(2026, 10, 8, 1, 40, tzinfo=UTC)):
    env = tmp_path / "trade.env"
    env.write_text(f"SEC_USER_AGENT={UA}\nOTHER=x\n", encoding="utf-8")
    (tmp_path / "us_universe_master.json").write_text('{"schema_version": "us_universe_master.v1"}', encoding="utf-8")
    return job.main(
        ["--out", str(tmp_path / "archive"), "--env-file", str(env), "--state-dir", str(tmp_path)],
        http=http,
        now=lambda: when,
    )


def test_a_day_is_archived_once_with_its_bytes_and_hashes(tmp_path):
    seen: list = []
    assert run(tmp_path, client(seen)) == 0
    folder = tmp_path / "archive" / "date=2026-10-07"  # 01:40 UTC 10-08 = 21:40 ET 10-07
    manifest = json.loads((folder / "manifest.json").read_text(encoding="utf-8"))
    assert manifest["schema"] == "us_identity_archive.v2"
    assert [s["name"] for s in manifest["sources"]] == [
        "nasdaqlisted.txt", "otherlisted.txt", "company_tickers.json", "us_universe_master.json",
    ]
    assert manifest["missing"] == ["us_etp_master.json: FileNotFoundError"], "a missing local doc is stated"
    assert gzip.decompress((folder / "company_tickers.json.gz").read_bytes()) == TICKERS
    # The SEC request carries the declared UA; the directory requests do not.
    assert [ua for url, ua in seen if "sec.gov" in url] == [UA]
    assert all(ua != UA for url, ua in seen if "nasdaqtrader" in url)
    # Again the same day: nothing fetched, nothing changed.
    again: list = []
    before = (folder / "manifest.json").read_bytes()
    assert run(tmp_path, client(again)) == 0
    assert again == [] and (folder / "manifest.json").read_bytes() == before


def test_the_directory_files_are_one_latest_copy_and_the_day_keeps_their_metadata(tmp_path):
    assert run(tmp_path, client([])) == 0
    archive = tmp_path / "archive"
    folder = archive / "date=2026-10-07"
    # The day folder holds no nasdaqtrader bytes, only what we observed of them.
    assert not (folder / "nasdaqlisted.txt.gz").exists() and not (folder / "otherlisted.txt.gz").exists()
    day = {s["name"]: s for s in json.loads((folder / "manifest.json").read_text(encoding="utf-8"))["sources"]}
    assert day["otherlisted.txt"] == {
        "name": "otherlisted.txt", "url": "https://www.nasdaqtrader.com/dynamic/symdir/otherlisted.txt",
        "received_at_ns": day["otherlisted.txt"]["received_at_ns"], "bytes": len(OTHER),
        "sha256": hashlib.sha256(OTHER).hexdigest(), "symbols": 1, "kept": "LATEST_ONLY",
    }
    assert "kept" not in day["company_tickers.json"]
    latest = archive / "nasdaqtrader"
    kept = json.loads((latest / "manifest.json").read_text(encoding="utf-8"))
    assert (kept["schema"], kept["date_et"]) == ("nasdaqtrader_latest.v1", "2026-10-07")
    files = {f["name"]: f for f in kept["files"]}
    assert set(files) == {"nasdaqlisted.txt", "otherlisted.txt"}
    for name, body in (("nasdaqlisted.txt", NASDAQ), ("otherlisted.txt", OTHER)):
        raw = (latest / f"{name}.gz").read_bytes()
        assert gzip.decompress(raw) == body, "unaltered bytes"
        assert raw == gzip.compress(body, mtime=0)
        assert {k: files[name][k] for k in ("bytes", "sha256", "symbols")} == {
            k: day[name][k] for k in ("bytes", "sha256", "symbols")
        }
    # The next day replaces the copy: still one, now of 10-08; the 10-07 folder is untouched.
    before = (folder / "manifest.json").read_bytes()
    assert run(tmp_path, client([]), when=datetime(2026, 10, 9, 1, 40, tzinfo=UTC)) == 0
    assert json.loads((latest / "manifest.json").read_text(encoding="utf-8"))["date_et"] == "2026-10-08"
    assert sorted(p.name for p in archive.iterdir() if p.name != "data_jobs") == [
        "date=2026-10-07", "date=2026-10-08", "nasdaqtrader",
    ], "no .tmp / .old beside the copy"
    assert (folder / "manifest.json").read_bytes() == before


def test_a_failed_swap_keeps_the_previous_copy_and_writes_no_day(tmp_path, monkeypatch):
    assert run(tmp_path, client([])) == 0
    latest = tmp_path / "archive" / "nasdaqtrader"
    kept = (latest / "manifest.json").read_bytes()
    real = job.os.replace

    def refuse_new_copy(src, dst):
        if str(src).endswith("nasdaqtrader.tmp"):
            raise PermissionError("fixture: the new copy cannot go in")
        return real(src, dst)

    monkeypatch.setattr(job.os, "replace", refuse_new_copy)
    assert run(tmp_path, client([]), when=datetime(2026, 10, 9, 1, 40, tzinfo=UTC)) == 3
    assert (latest / "manifest.json").read_bytes() == kept, "the old copy came back"
    assert not (tmp_path / "archive" / "date=2026-10-08").exists(), "no day without its copy"
    assert not (tmp_path / "archive" / "nasdaqtrader.tmp").exists()
    assert not (tmp_path / "archive" / "nasdaqtrader.old").exists()
    monkeypatch.undo()
    # A run that died with the old copy aside: the next run puts it back before anything else.
    latest.rename(tmp_path / "archive" / "nasdaqtrader.old")
    monkeypatch.setattr(job.os, "replace", refuse_new_copy)
    assert run(tmp_path, client([]), when=datetime(2026, 10, 9, 1, 40, tzinfo=UTC)) == 3
    assert (latest / "manifest.json").read_bytes() == kept
    monkeypatch.undo()
    assert run(tmp_path, client([]), when=datetime(2026, 10, 9, 1, 40, tzinfo=UTC)) == 0
    assert json.loads((latest / "manifest.json").read_text(encoding="utf-8"))["date_et"] == "2026-10-08"


def test_symbol_lines_count_as_p4_reads_them():
    body = b"Symbol|Security Name\r\nAAPL|Apple\r\n|blank\r\nBRK.B|Berkshire\r\nFile Creation Time: 1007202621:00|||\r\n"
    assert job._symbol_lines(body) == 2


def test_a_cut_source_writes_nothing(tmp_path):
    assert run(tmp_path, client([], cut=True)) == 2
    assert not list((tmp_path / "archive").glob("date=*")), "no day folder (only the run lock)"
    assert not list((tmp_path / "archive").glob("nasdaqtrader*")), "no directory copy"


def test_the_ua_comes_from_the_environment_and_the_env_file_overrides_it(tmp_path):
    # 10-07: the contact UA lives in the user environment, trade.env does not carry it (the run lost a day).
    (tmp_path / "us_universe_master.json").write_text("{}", encoding="utf-8")
    env = tmp_path / "e.env"
    env.write_text("OTHER=1\n", encoding="utf-8")
    seen: list = []
    args = ["--out", str(tmp_path / "a"), "--env-file", str(env), "--state-dir", str(tmp_path)]
    assert job.main(args, http=client(seen), environ={"SEC_USER_AGENT": UA}) == 0
    assert [ua for url, ua in seen if "sec.gov" in url] == [UA]
    # The file's name wins over the environment's.
    env.write_text("SEC_USER_AGENT=file contact file@example.invalid\n", encoding="utf-8")
    seen = []
    args[1] = str(tmp_path / "b")
    assert job.main(args, http=client(seen), environ={"SEC_USER_AGENT": UA}) == 0
    assert [ua for url, ua in seen if "sec.gov" in url] == ["file contact file@example.invalid"]
    # Neither -> refused before any request.
    seen = []
    assert job.main(["--out", str(tmp_path / "c")], http=client(seen), environ={}) == 1
    assert seen == []


def test_a_second_archive_run_while_one_holds_the_lock_does_nothing(tmp_path):
    from stockbot_io.jobs._state_job import single_run

    seen: list = []
    with single_run(tmp_path / "archive", job.JOB) as mine:
        assert mine
        assert run(tmp_path, client(seen)) == 5
    assert seen == []


def _marker(tmp_path, text: str) -> None:
    (tmp_path / "archive" / job.HOLD_MARKER).write_text(text, encoding="utf-8")


def test_a_hold_marker_keeps_the_held_days_copy_and_release_resumes_the_replacement(tmp_path):
    """Lead 2026-10-18 (b): while P4 holds a day, its copy stays; new days keep metadata only (HELD)."""
    assert run(tmp_path, client([])) == 0  # 10-07 is the kept copy
    archive = tmp_path / "archive"
    latest = archive / "nasdaqtrader"
    kept = {p.name: p.read_bytes() for p in latest.iterdir()}
    _marker(tmp_path, json.dumps({
        "schema": "nasdaqtrader_hold.v1", "date_et": "2026-10-07",
        "failed_gates": "gate 5 runner universe: IBM RENAMED (CikPair)",
    }))
    assert run(tmp_path, client([]), when=datetime(2026, 10, 9, 1, 40, tzinfo=UTC)) == 0
    assert {p.name: p.read_bytes() for p in latest.iterdir()} == kept, "the held day's copy is untouched"
    folder = archive / "date=2026-10-08"
    day = {s["name"]: s for s in json.loads((folder / "manifest.json").read_text(encoding="utf-8"))["sources"]}
    for name, body in (("nasdaqlisted.txt", NASDAQ), ("otherlisted.txt", OTHER)):
        assert not (folder / f"{name}.gz").exists()
        assert {k: day[name][k] for k in ("kept", "held_day", "held_gates", "sha256", "symbols")} == {
            "kept": "HELD", "held_day": "2026-10-07", "held_gates": "gate 5 runner universe: IBM RENAMED (CikPair)",
            "sha256": hashlib.sha256(body).hexdigest(), "symbols": 1,
        }
    assert (folder / "company_tickers.json.gz").is_file(), "the other sources are archived as always"
    # Released (P4 removed the marker): the next day replaces the copy again.
    (archive / job.HOLD_MARKER).unlink()
    assert run(tmp_path, client([]), when=datetime(2026, 10, 10, 1, 40, tzinfo=UTC)) == 0
    assert json.loads((latest / "manifest.json").read_text(encoding="utf-8"))["date_et"] == "2026-10-09"
    later = json.loads((archive / "date=2026-10-09" / "manifest.json").read_text(encoding="utf-8"))
    assert {s["name"]: s.get("kept") for s in later["sources"]}["nasdaqlisted.txt"] == "LATEST_ONLY"


def test_an_unreadable_hold_marker_keeps_the_copy_and_exits_4(tmp_path):
    assert run(tmp_path, client([])) == 0
    latest = tmp_path / "archive" / "nasdaqtrader"
    before = (latest / "manifest.json").read_bytes()
    for text in ("{", json.dumps({"schema": "nasdaqtrader_hold.v1", "date_et": "10/07"})):
        _marker(tmp_path, text)
        folder = tmp_path / "archive" / "date=2026-10-08"
        if folder.exists():
            shutil.rmtree(folder)
        assert run(tmp_path, client([]), when=datetime(2026, 10, 9, 1, 40, tzinfo=UTC)) == job.EXIT_HOLD_UNREADABLE
        assert (latest / "manifest.json").read_bytes() == before, "the safe side: the copy stays"
        day = {s["name"]: s for s in json.loads((folder / "manifest.json").read_text(encoding="utf-8"))["sources"]}
        assert (day["otherlisted.txt"]["kept"], day["otherlisted.txt"]["held_day"]) == ("HELD", None)
        assert day["otherlisted.txt"]["hold_error"]


def test_a_died_swap_is_recovered_while_a_day_is_held(tmp_path):
    assert run(tmp_path, client([])) == 0
    archive = tmp_path / "archive"
    (archive / "nasdaqtrader").rename(archive / "nasdaqtrader.old")
    _marker(tmp_path, json.dumps({"schema": "nasdaqtrader_hold.v1", "date_et": "2026-10-07"}))
    assert run(tmp_path, client([]), when=datetime(2026, 10, 9, 1, 40, tzinfo=UTC)) == 0
    assert json.loads((archive / "nasdaqtrader" / "manifest.json").read_text(encoding="utf-8"))["date_et"] == "2026-10-07"
    assert not (archive / "nasdaqtrader.old").exists()
