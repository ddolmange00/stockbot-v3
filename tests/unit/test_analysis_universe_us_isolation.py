"""1단 분석 US(`scripts/ops/data_jobs/analysis_universe.py`) — 한 종목의 재무 계약 위반은 그 종목만 실패시킨다.

2026-10-04 12:42Z: Aurora Cannabis(ACB)의 회계연도 변경이 흐름 영수증 계약 위반을 냈고, 예외가 종목 루프를
뚫고 나가 US 전체 실행이 exit 2 로 멈췄다(뒤 종목·계산 전부 미실행). 이제는 그 종목만 ``sec_status`` FAILED
(사유 포함)·``run_counts.sec_contract_failed`` 로 남고, 나머지는 스테이징되며, 종료 코드는 부분 실패(2)다.
계약 위반 행은 다음 실행에서 다시 읽는다 — 통과하면 OK·종료 0. 무네트워크(SEC 클라이언트·스크리너 주입).
"""
from __future__ import annotations

import importlib.util
import json
import sqlite3
import sys
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.markets.us.sources import sec_edgar_client as sec
from stockbot.markets.us.sources import us_sector_provider
from stockbot.shared.contracts.company_analysis import CompanyAnalysisContractError

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"
_FIXTURE = _REPO / "tests" / "fixtures" / "sec_companyfacts_ifrs_fye_change_acb.json"
_NOW = datetime(2026, 10, 4, 12, 40, tzinfo=UTC)
_GOOD, _BAD = 1683541, 1000001


def _load_job():
    if str(_JOBS) not in sys.path:
        sys.path.insert(0, str(_JOBS))
    spec = importlib.util.spec_from_file_location("analysis_universe_job_under_test", _JOBS / "analysis_universe.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


job = _load_job()


@pytest.fixture
def us_root(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> tuple[Path, dict[str, bool]]:
    state = tmp_path / "state"
    state.mkdir()
    (state / "us_universe_master.json").write_text(json.dumps(
        {"source_date": "20261004", "symbols": [{"symbol": "ACB"}, {"symbol": "BADX"}]}), encoding="utf-8")
    (state / "us_cik_map.json").write_text(json.dumps(
        {"source_date": "20261004", "map": {"ACB": _GOOD, "BADX": _BAD}}), encoding="utf-8")
    payload = json.loads(_FIXTURE.read_text(encoding="utf-8"))

    class FakeClient:
        def __init__(self, **_: object) -> None:
            pass

        def fetch_companyfacts(self, cik: int, *, filed_before=None):
            return sec.parse_company_facts({**payload, "cik": cik}, filed_before=filed_before)

    def no_screener(**_: object):
        raise RuntimeError("no screener in tests")

    def no_document(url: str) -> bytes:
        raise AssertionError(f"unexpected SEC document fetch {url}")

    broken = {"on": True}
    real = sec.normalize_sec_financials_counted

    def normalize(facts, **kwargs):
        # A contract violation of one instrument, as the receipt raised it on 2026-10-04.
        if broken["on"] and facts.cik == _BAD:
            raise CompanyAnalysisContractError("invalid financial flow receipt: flow basis contradicts duration")
        return real(facts, **kwargs)

    monkeypatch.setattr(sec, "SecEdgarClient", FakeClient)
    monkeypatch.setattr(sec, "fetch_sec_document", no_document)
    monkeypatch.setattr(sec, "normalize_sec_financials_counted", normalize)
    monkeypatch.setattr(us_sector_provider, "load_us_sectors", no_screener)
    return tmp_path, broken


def _run(root: Path) -> int:
    return job.main(["--market", "US", "--data-root", str(root), "--no-compute", "--sec-limit", "10"], now=_NOW)


def _staging(root: Path) -> sqlite3.Connection:
    return sqlite3.connect(root / "state" / "analysis_universe" / "US.sqlite")


def test_one_contract_violation_fails_only_that_instrument_and_the_exit_says_partial(us_root) -> None:
    root, broken = us_root
    assert _run(root) == job.EXIT_PROVIDER  # partial: never 0, never a whole-run abort
    conn = _staging(root)
    status = {row[0]: row[1:] for row in conn.execute("SELECT symbol, status, reason, periods FROM sec_status")}
    assert status["ACB"][0] == "OK" and status["ACB"][2] == 9  # the other instrument went on (9 = seven annual years, 745c6c6f)
    assert status["BADX"] == ("FAILED", job.SEC_CONTRACT_FAILED_PREFIX
                              + "invalid financial flow receipt: flow basis contradicts duration", 0)
    staged = {row[0] for row in conn.execute("SELECT DISTINCT instrument_id FROM period_rows WHERE market = 'US'")}
    assert staged == {"ACB"}
    counts = dict(conn.execute("SELECT key, value FROM run_counts WHERE market = 'US' AND run_id LIKE 'US-%'"))
    assert counts["sec_contract_failed"] == 1 and counts["sec_calls"] == 2
    assert counts["sec_flow_facts_skipped_ytd_end_contradicts_fiscal_calendar"] == 6
    conn.close()
    log = next((root / "state" / "logs" / "analysis_universe").glob("*.log")).read_text(encoding="utf-8")
    assert "SEC BADX(CIK 1000001) 실패" in log and "done exit=2" in log

    # The violation is the reader's, so the next run reads that instrument again; once it passes,
    # the run is clean again (the fresh instrument is not fetched twice).
    broken["on"] = False
    assert _run(root) == job.EXIT_OK
    conn = _staging(root)
    status = {row[0]: row[1:] for row in conn.execute("SELECT symbol, status, reason, periods FROM sec_status")}
    assert status["BADX"] == ("OK", None, 9)  # seven annual years (745c6c6f)
    counts = dict(conn.execute(
        "SELECT key, value FROM run_counts WHERE run_id = (SELECT MAX(run_id) FROM run_counts WHERE run_id LIKE 'US-%')"))
    assert counts["sec_contract_failed"] == 0 and counts["sec_calls"] == 1
    conn.close()
