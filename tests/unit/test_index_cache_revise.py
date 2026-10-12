"""scripts/ops/data_jobs/index_cache_revise.py on a fixture cache and a fake KIS (no network, no key).

The 2026-10-12 case: the desk's KOSPI cache holds 10-08 at 6666.92 (taken at the 15:30 cursor flip,
before the closing auction) while the official close is 6625.93.
"""
from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path

import pytest

from stockbot.markets.kr.market_context.krx_index_history import (
    FetchFailed,
    load_cache,
    load_provenance,
    save_cache,
)
from stockbot.shared.paths import index_history_cache_path

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"
sys.path.insert(0, str(_JOBS))

_spec = importlib.util.spec_from_file_location("data_job_index_cache_revise", _JOBS / "index_cache_revise.py")
assert _spec is not None and _spec.loader is not None
job = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(job)

WRONG = [6808.68, 6810.83, 6650.29, 6666.92]
RIGHT = [6808.68, 6810.83, 6610.00, 6625.93]
SAME = [6864.25, 6977.77, 6800.00, 6803.90]


@pytest.fixture(autouse=True)
def _cwd_back(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    """The job enters ``--cwd``; monkeypatch puts the working directory back after the test (the
    conftest snapshot guard reads ``data/observe`` relative to it)."""
    monkeypatch.chdir(tmp_path)


def _state(tmp_path: Path) -> Path:
    state = tmp_path / "data" / "state"
    state.mkdir(parents=True)
    path = index_history_cache_path("KOSPI", state)
    save_cache(path, {"20261007": SAME, "20261008": WRONG, "20261009": None},
               idx_name="코스피", provenance={"20261007": "kis", "20261008": "kis"})
    return state


def _factory(answers: dict):
    def factory(market: str, max_date: str):
        assert market == "KOSPI"
        return lambda day: answers.get(day)  # unlisted dates = confirmed non-trading days

    return factory


def _args(tmp_path: Path, state: Path, *extra: str) -> list[str]:
    return ["--cwd", str(tmp_path), "--state-dir", str(state), "--lake-root", str(tmp_path / "no-lake"),
            "--markets", "KOSPI", "--until", "20261012", "--days", "10",
            "--report-dir", str(tmp_path / "reports"), *extra]


def _report(tmp_path: Path, mode: str) -> dict:
    [path] = sorted((tmp_path / "reports").glob(f"{mode}-*.json"))
    return json.loads(path.read_text(encoding="utf-8"))


def test_check_mode_lists_the_stuck_close_and_writes_nothing(tmp_path: Path) -> None:
    state = _state(tmp_path)
    cache_path = Path(index_history_cache_path("KOSPI", state))
    before = cache_path.read_bytes()
    code = job.main(_args(tmp_path, state), factory=_factory({"20261007": SAME, "20261008": RIGHT}))
    assert code == job.EXIT_OK
    assert cache_path.read_bytes() == before, "check writes nothing"
    verdict = _report(tmp_path, "check")["markets"]["KOSPI"]
    assert [e["date"] for e in verdict["differing"]] == ["20261008"]
    assert verdict["differing"][0]["cached"] == WRONG
    assert verdict["differing"][0]["reference"] == RIGHT
    assert verdict["differing"][0]["source"] == "kis"
    assert verdict["krx_checked"] is False
    assert verdict["failed"] == []
    assert not list(state.glob("*.bak-*")), "no backup in check mode"


def test_write_mode_replaces_only_the_differing_dates_with_a_backup_and_a_mark(tmp_path: Path) -> None:
    state = _state(tmp_path)
    cache_path = Path(index_history_cache_path("KOSPI", state))
    before = cache_path.read_bytes()
    answers = {"20261007": SAME, "20261008": RIGHT}
    code = job.main(_args(tmp_path, state, "--mode", "write", "--tag", "revised-20261012",
                          "--backup-suffix", "bak-20261012"), factory=_factory(answers))
    assert code == job.EXIT_OK
    backup = cache_path.with_name(cache_path.name + ".bak-20261012")
    assert backup.read_bytes() == before
    cache = load_cache(cache_path)
    assert cache["20261008"] == RIGHT
    assert cache["20261007"] == SAME
    assert cache["20261009"] is None
    provenance = load_provenance(cache_path)
    assert provenance["20261008"] == "kis-revised-20261012"
    assert provenance["20261007"] == "kis"
    # A second check finds nothing left to revise.
    (tmp_path / "reports").rename(tmp_path / "reports-first")
    assert job.main(_args(tmp_path, state), factory=_factory(answers)) == job.EXIT_OK
    assert _report(tmp_path, "check")["markets"]["KOSPI"]["differing"] == []


def test_a_failed_fetch_writes_nothing_and_says_so(tmp_path: Path) -> None:
    state = _state(tmp_path)
    cache_path = Path(index_history_cache_path("KOSPI", state))
    before = cache_path.read_bytes()
    answers = {"20261007": FetchFailed(reason="exception:Timeout"), "20261008": RIGHT}
    code = job.main(_args(tmp_path, state, "--mode", "write"), factory=_factory(answers))
    assert code == job.EXIT_PROVIDER
    assert cache_path.read_bytes() == before
    verdict = _report(tmp_path, "write")["markets"]["KOSPI"]
    assert verdict["failed"] == [{"date": "20261007", "reason": "exception:Timeout"}]


def test_no_credential_file_is_a_usage_error(tmp_path: Path) -> None:
    state = _state(tmp_path)
    code = job.main(_args(tmp_path, state, "--env-file", str(tmp_path / "missing.env")))
    assert code == job.EXIT_USAGE


def test_krx_is_the_reference_where_it_differs_from_kis(tmp_path: Path) -> None:
    """Lead 97: where KIS and KRX differ, follow KRX and say so in provenance; a day KRX does not
    give (not published) is reported and the KIS bar is the reference."""
    state = _state(tmp_path)
    cache_path = Path(index_history_cache_path("KOSPI", state))
    krx_bar = [6808.68, 6810.83, 6610.00, 6625.90]
    krx_answers = {"20261007": SAME, "20261008": krx_bar}  # 10-12 not published yet
    kis_answers = {"20261007": SAME, "20261008": RIGHT, "20261012": SAME}

    def krx(market: str, max_date: str):
        return lambda day: krx_answers.get(day, FetchFailed(reason="empty_response"))

    code = job.main(_args(tmp_path, state, "--mode", "write", "--tag", "revised-20261012"),
                    factory=_factory(kis_answers), krx=krx)
    assert code == job.EXIT_OK
    verdict = _report(tmp_path, "write")["markets"]["KOSPI"]
    assert verdict["krx_checked"] is True
    assert [e["date"] for e in verdict["kis_krx_disagree"]] == ["20261008"]
    assert verdict["krx_missing"] == [{"date": "20261012", "reason": "empty_response"}]
    cache = load_cache(cache_path)
    assert cache["20261008"] == krx_bar
    assert cache["20261012"] == SAME, "a day KRX lacks takes the KIS bar"
    provenance = load_provenance(cache_path)
    assert provenance["20261008"] == "krx-revised-20261012"
    assert provenance["20261012"] == "kis-revised-20261012"
    rows = {r["date"]: r for r in verdict["rows"]}
    assert rows["20261008"]["cache"] == 6666.92 and rows["20261008"]["krx"] == 6625.90
    assert rows["20261012"]["verdict"] == "missing"
