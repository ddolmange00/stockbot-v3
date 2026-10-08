"""국장 일별 시총 소급 채움(`scripts/ops/data_jobs/krx_cap_backfill.py`, plan/UI.md §21.3 C).

매일 작업(`analysis_universe.py`)과 같은 쓰기 함수로 과거 KRX 보드를 스테이징 ``krx_daily`` 에 넣고, 범위의 모든 날을
``instrument_reference`` (원천 ``krx_openapi_daily``) 참조 행으로 스테이징한 뒤 적재기를 부른다. 원천은 가짜(MockTransport),
데이터 루트는 격리 경로, 적재기는 기록만 하는 가짜다.
"""

from __future__ import annotations

import importlib.util
import sqlite3
import sys
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"
sys.path.insert(0, str(_JOBS))
KST = timezone(timedelta(hours=9))


def _load():
    spec = importlib.util.spec_from_file_location("krx_cap_backfill_under_test", _JOBS / "krx_cap_backfill.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


backfill = _load()

#: 2025-06-02(월) · 06-03(화, 대통령 선거일 — 달력이 거래일이라 했다고 치고 0행을 준다) · 06-04(수).
DAYS = [date(2025, 6, 2), date(2025, 6, 3), date(2025, 6, 4)]
EMPTY = "20250603"
NOW = int(datetime(2026, 10, 9, 12, 0, tzinfo=KST).timestamp()) * 1_000_000_000
KEY = "fictional-krx-key-0123"


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def calendar(market: str, start: date, end: date) -> list[tuple[date, int]]:
    assert market == "KR"
    close = lambda d: int(datetime(d.year, d.month, d.day, 15, 30, tzinfo=KST).timestamp()) * 10**9  # noqa: E731
    return [(d, close(d)) for d in DAYS if start <= d <= end]


def client(seen: list[str], *, fail: frozenset[str] = frozenset()) -> httpx.Client:
    """KOSPI 005930(시총 있음) · 000020(시총 0 = 없음) + KOSDAQ 035720."""

    def handler(request: httpx.Request) -> httpx.Response:
        assert request.headers["AUTH_KEY"] == KEY
        bas_dd = request.url.params["basDd"]
        board = request.url.path.rsplit("/", 1)[-1]
        seen.append(f"{board}:{bas_dd}")
        if bas_dd in fail:
            return httpx.Response(503)
        if bas_dd == EMPTY:
            return httpx.Response(200, json={"OutBlock_1": []})
        day = int(bas_dd[-2:])
        if board == "stk_bydd_trd":
            rows = [
                {"ISU_CD": "005930", "ISU_NM": "삼성전자", "MKT_NM": "KOSPI", "MKTCAP": str(400_000_000_000_000 + day),
                 "LIST_SHRS": "5969782550", "TDD_CLSPRC": "70000"},
                {"ISU_CD": "000020", "ISU_NM": "동화약품", "MKT_NM": "KOSPI", "MKTCAP": "0", "LIST_SHRS": "0",
                 "TDD_CLSPRC": "8000"},
            ]
        else:
            rows = [{"ISU_CD": "035720", "ISU_NM": "카카오", "MKT_NM": "KOSDAQ", "MKTCAP": "20000000000000",
                     "LIST_SHRS": "440000000", "TDD_CLSPRC": "45000"}]
        return httpx.Response(200, json={"OutBlock_1": rows})

    return httpx.Client(transport=httpx.MockTransport(handler))


def run(tmp_path: Path, seen: list[str], ingests: list[tuple[str, Path]], *extra: str, **client_kw: Any) -> int:
    env = tmp_path / "trade.env"
    env.write_text(f"KRX_OPENAPI_KEY={KEY}\n", encoding="utf-8")

    def ingest(binary: str, data_root: Path, log: Any) -> int:
        ingests.append((binary, data_root))
        return 0

    argv = ["--data-root", str(tmp_path / "data"), "--env-file", str(env), "--from", "2025-06-02", "--to", "2025-06-04",
            "--pause-seconds", "0", "--ingest-bin", "fake-stock-analysis", *extra]
    with client(seen, **client_kw) as http:
        return backfill.main(argv, client=http, now_ns=Clock(NOW), sessions=calendar, sleep=lambda _s: None, ingest=ingest)


def staged(tmp_path: Path) -> list[tuple]:
    conn = sqlite3.connect(tmp_path / "data" / "state" / "analysis_universe" / "KR.sqlite")
    try:
        return conn.execute(
            "SELECT instrument_id, as_of_date, source_id, market_cap, listed_shares, available_at_ns "
            "FROM reference_rows WHERE market = 'KR' ORDER BY as_of_date, instrument_id"
        ).fetchall()
    finally:
        conn.close()


def log_text(tmp_path: Path) -> str:
    return "".join(p.read_text(encoding="utf-8") for p in (tmp_path / "data" / "state" / "logs" / "krx_cap_backfill").glob("*.log"))


def test_past_boards_are_staged_as_krx_reference_rows_with_their_receipt_and_ingested(tmp_path):
    seen: list[str] = []
    ingests: list[tuple[str, Path]] = []
    code = run(tmp_path, seen, ingests)
    # 0-row day (a calendar session KRX did not publish): logged, not written, exit 4.
    assert code == backfill.EXIT_PARTIAL
    assert seen == [f"{b}:{d}" for d in ("20250602", "20250603", "20250604") for b in ("stk_bydd_trd", "ksq_bydd_trd")]
    rows = staged(tmp_path)
    assert {r[2] for r in rows} == {"krx_openapi_daily"}
    assert {(r[0], r[1]) for r in rows} == {(c, d) for c in ("005930", "000020", "035720") for d in ("2025-06-02", "2025-06-04")}
    samsung = {r[1]: r for r in rows if r[0] == "005930"}
    # The board date's own value, and a non-positive cap is no cap (null, not 0).
    assert samsung["2025-06-02"][3] == 400_000_000_000_002
    assert samsung["2025-06-04"][3] == 400_000_000_000_004
    assert all(r[3] is None and r[4] is None for r in rows if r[0] == "000020")
    # available_at = the receipt of that day's boards (the backfill instant), not the board date.
    assert all(r[5] is not None and r[5] > NOW for r in rows)
    assert len({r[5] for r in rows if r[1] == "2025-06-02"}) == 1
    assert ingests == [("fake-stock-analysis", tmp_path / "data")]
    text = log_text(tmp_path)
    assert "2025-06-03" in text and "0행" in text
    assert KEY not in text


def test_a_second_run_resumes_without_calling_the_days_it_already_has(tmp_path):
    seen: list[str] = []
    ingests: list[tuple[str, Path]] = []
    run(tmp_path, seen, ingests)
    first = staged(tmp_path)
    again: list[str] = []
    code = run(tmp_path, again, ingests)
    # Only the empty day is asked again; the staged facts and their receipt are unchanged.
    assert again == ["stk_bydd_trd:20250603", "ksq_bydd_trd:20250603"]
    assert code == backfill.EXIT_PARTIAL
    assert [r[:5] for r in staged(tmp_path)] == [r[:5] for r in first]
    assert [r[5] for r in staged(tmp_path)] == [r[5] for r in first]


def test_a_failing_day_stops_after_its_retries_and_keeps_what_came_before(tmp_path):
    seen: list[str] = []
    ingests: list[tuple[str, Path]] = []
    code = run(tmp_path, seen, ingests, fail=frozenset({"20250604"}))
    assert code == backfill.EXIT_PROVIDER
    assert seen.count("stk_bydd_trd:20250604") == backfill.RETRIES + 1
    assert {r[1] for r in staged(tmp_path)} == {"2025-06-02"}
    # What was fetched is still ingested (the next run resumes from the failed day).
    assert len(ingests) == 1


def test_dry_run_and_max_fetch_days_bound_the_calls(tmp_path):
    seen: list[str] = []
    ingests: list[tuple[str, Path]] = []
    assert run(tmp_path, seen, ingests, "--dry-run") == 0
    assert seen == [] and ingests == []
    assert run(tmp_path, seen, ingests, "--max-fetch-days", "1") == backfill.EXIT_PARTIAL
    assert seen == ["stk_bydd_trd:20250602", "ksq_bydd_trd:20250602"]


def test_the_daily_job_stages_its_latest_board_through_the_same_functions(tmp_path):
    """The refactor keeps the daily job's output: the latest board day only, with that row's receipt."""
    import analysis_universe as au
    from stockbot.analysis import universe_inputs as ui

    conn = ui.open_staging(tmp_path / "KR.sqlite")
    rows = [{"ISU_CD": "005930", "ISU_NM": "삼성전자", "MKT_NM": "KOSPI", "MKTCAP": "1000", "LIST_SHRS": "10",
             "TDD_CLSPRC": "100"}]
    assert au.store_krx_board(conn, "20261007", rows, 111) == 1
    assert au.store_krx_board(conn, "20261008", rows, 222) == 1
    # Same values again: the first receipt stays (no new revision in the lake).
    assert au.store_krx_board(conn, "20261008", rows, 333) == 1
    latest = conn.execute("SELECT MAX(bas_dd) FROM krx_daily").fetchone()[0]
    refs = au.krx_reference_rows(conn, [latest], 999)
    assert [(r["instrument_id"], r["as_of_date"], r["available_at_ns"], r["market_cap"]) for r in refs] == [("005930", "2026-10-08", 222, 1000.0)]
    conn.close()
