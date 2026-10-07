"""DAT-30 P4 input archive — fake sources, no network, no real env."""

from __future__ import annotations

import gzip
import json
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
    assert [s["name"] for s in manifest["sources"]] == [
        "nasdaqlisted.txt", "otherlisted.txt", "company_tickers.json", "us_universe_master.json",
    ]
    assert manifest["missing"] == ["us_etp_master.json: FileNotFoundError"], "a missing local doc is stated"
    assert gzip.decompress((folder / "otherlisted.txt.gz").read_bytes()) == OTHER
    # The SEC request carries the declared UA; the directory requests do not.
    assert [ua for url, ua in seen if "sec.gov" in url] == [UA]
    assert all(ua != UA for url, ua in seen if "nasdaqtrader" in url)
    # Again the same day: nothing fetched, nothing changed.
    again: list = []
    before = (folder / "manifest.json").read_bytes()
    assert run(tmp_path, client(again)) == 0
    assert again == [] and (folder / "manifest.json").read_bytes() == before


def test_a_cut_source_writes_nothing(tmp_path):
    assert run(tmp_path, client([], cut=True)) == 2
    assert not list((tmp_path / "archive").glob("date=*")), "no day folder (only the run lock)"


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
