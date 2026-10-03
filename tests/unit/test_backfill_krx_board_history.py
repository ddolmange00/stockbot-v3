"""KRX 보드 이력 채움의 범위 모드(2010~ 과거 이력, DAT-6 · 생존편향 없는 유니버스).

`scripts/ops/backfill_krx_board.py --from` — 달력 범위의 모든 거래일, 실패한 날을 남기고 계속, 손상 행 = 결손 표지,
달력이 휴장이라 한 평일의 대조. 원천은 가짜(MockTransport), lake 는 격리 경로다.
"""

from __future__ import annotations

import importlib.util
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover - 미설치는 통과가 아니라 결함이다
    pytest.fail(f"stockcore 가 설치되어 있지 않다 ({exc})", pytrace=False)

from stockbot_io.normalize.bars import bar_coverage_of, session_open_ns

_REPO = Path(__file__).resolve().parents[2]
KST = timezone(timedelta(hours=9))


def _load_script():
    spec = importlib.util.spec_from_file_location(
        "backfill_krx_board_history_under_test", _REPO / "scripts" / "ops" / "backfill_krx_board.py"
    )
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


backfill = _load_script()

#: 2012-02-29(수) · 03-02(금) · 03-05(월) — 그 사이 03-01(목, 삼일절)은 평일 휴장.
DAYS = [date(2012, 2, 29), date(2012, 3, 2), date(2012, 3, 5)]
NOW = int(datetime(2026, 10, 4, 12, 0, tzinfo=KST).timestamp()) * 1_000_000_000


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def calendar(market: str, start: date, end: date) -> list[tuple[date, int]]:
    assert market == "KR"
    close = lambda d: int(datetime(d.year, d.month, d.day, 15, 0, tzinfo=KST).timestamp()) * 10**9  # noqa: E731
    return [(d, close(d)) for d in DAYS if start <= d <= end]


def row(code: str, bas_dd: str, close: int, **override: str) -> dict[str, str]:
    base = {
        "BAS_DD": bas_dd, "ISU_CD": code, "TDD_OPNPRC": str(close), "TDD_HGPRC": str(close + 10),
        "TDD_LWPRC": str(close - 10), "TDD_CLSPRC": str(close), "ACC_TRDVOL": "100",
        "ACC_TRDVAL": "10000",
    }  # fmt: skip
    return {**base, **override}


def client(
    seen: list[str],
    *,
    fail: frozenset[str] = frozenset(),
    malformed: frozenset[tuple[str, str]] = frozenset(),
    open_holidays: frozenset[str] = frozenset(),
) -> httpx.Client:
    """KOSPI 두 종목(005930 · 015760, 뒤의 것은 그 뒤 상장폐지된 종목이라 해도 그날 보드에 있다) + KOSDAQ 한 종목."""

    def handler(request: httpx.Request) -> httpx.Response:
        bas_dd = request.url.params["basDd"]
        seen.append(f"{request.url.path.rsplit('/', 1)[-1]}:{bas_dd}")
        if bas_dd in fail:
            return httpx.Response(503)
        if date(int(bas_dd[:4]), int(bas_dd[4:6]), int(bas_dd[6:])) not in DAYS:
            rows = [row("005930", bas_dd, 30_000)] if bas_dd in open_holidays else []
            return httpx.Response(200, json={"OutBlock_1": rows})
        if request.url.path.endswith("stk_bydd_trd"):
            rows = [
                row(
                    code,
                    bas_dd,
                    close,
                    **({"TDD_OPNPRC": "n/a"} if (code, bas_dd) in malformed else {}),
                )
                for code, close in (("005930", 30_000), ("015760", 12_000))
            ]
        else:
            rows = [row("035720", bas_dd, 40_000)]
        return httpx.Response(200, json={"OutBlock_1": rows})

    return httpx.Client(transport=httpx.MockTransport(handler))


def run(tmp_path: Path, seen: list[str], *extra: str, **client_kw: Any) -> int:
    argv = [
        "--lake-root", str(tmp_path / "lake" / "canonical"), "--state-dir", str(tmp_path / "state"),
        "--api-key-env", "KRX_TEST_KEY", "--no-gc", "--pause-seconds", "0", *extra,
    ]  # fmt: skip
    with client(seen, **client_kw) as http:
        return backfill.main(
            argv,
            client=http,
            now_ns=Clock(NOW),
            environ={"KRX_TEST_KEY": "fictional-krx-key"},
            sessions=calendar,
            sleep=lambda _s: None,
        )


def coverage(tmp_path: Path, day: str) -> Any:
    outcome = stockcore.lake_read_bars(str(tmp_path / "lake" / "canonical"), "KR", "D1", day)
    return outcome, bar_coverage_of(outcome["source_revisions"])


def test_range_mode_fills_every_session_of_the_range_one_commit_per_month(tmp_path: Path) -> None:
    seen: list[str] = []
    assert run(tmp_path, seen, "--from", "2012-02-01", "--to", "2012-03-31") == backfill.EXIT_OK
    assert len(seen) == 2 * len(DAYS)
    feb, feb_cov = coverage(tmp_path, "2012-02-29")
    mar, mar_cov = coverage(tmp_path, "2012-03-05")
    assert feb["generation"] == 1 and mar["generation"] == 1  # 월마다 한 커밋
    assert feb_cov.coverage[("D1", "2012-02-29")] == [("krx_openapi", "ALL")]
    assert set(mar_cov.coverage) == {("D1", "2012-03-02"), ("D1", "2012-03-05")}
    # 원가 그대로(조정은 DAT-13 계층), 그날 보드의 모든 종목.
    ids = {(r["instrument_id"], r["ts_ns"]): r for r in mar["rows"]}
    d5 = session_open_ns("KR", "2012-03-05")
    assert (
        ids[("015760", d5)]["close"] == 12_000 and ids[("015760", d5)]["source_id"] == "krx_openapi"
    )
    assert ids[("035720", d5)]["close"] == 40_000
    # 다시 돌리면 호출 0, 세대 그대로.
    seen.clear()
    assert run(tmp_path, seen, "--from", "2012-02-01", "--to", "2012-03-31") == backfill.EXIT_OK
    assert seen == []


def test_range_mode_refuses_a_start_before_the_krx_history(tmp_path: Path) -> None:
    seen: list[str] = []
    assert run(tmp_path, seen, "--from", "2009-12-30", "--to", "2010-01-29") == backfill.EXIT_USAGE
    assert seen == []


def test_continue_on_error_leaves_the_failed_day_and_the_rerun_takes_only_it(
    tmp_path: Path,
) -> None:
    seen: list[str] = []
    code = run(
        tmp_path, seen, "--from", "2012-02-01", "--to", "2012-03-31", "--continue-on-error",
        fail=frozenset({"20120302"}),
    )  # fmt: skip
    assert code == backfill.EXIT_PARTIAL
    _, mar_cov = coverage(tmp_path, "2012-03-05")
    assert set(mar_cov.coverage) == {("D1", "2012-03-05")}  # 실패한 03-02 는 표지 없음
    seen.clear()
    assert run(tmp_path, seen, "--from", "2012-02-01", "--to", "2012-03-31") == backfill.EXIT_OK
    assert sorted({s.split(":")[1] for s in seen}) == ["20120302"]


def test_without_continue_on_error_a_failed_day_stops_the_run(tmp_path: Path) -> None:
    seen: list[str] = []
    code = run(
        tmp_path, seen, "--from", "2012-02-01", "--to", "2012-03-31", fail=frozenset({"20120229"})
    )
    assert code == backfill.EXIT_PROVIDER
    assert not any("20120305" in s for s in seen)


def test_a_malformed_row_is_a_missing_marker_only_when_asked(tmp_path: Path) -> None:
    seen: list[str] = []
    bad = frozenset({("015760", "20120305")})
    strict = run(tmp_path, seen, "--from", "2012-03-05", "--to", "2012-03-05", malformed=bad)
    assert strict == backfill.EXIT_PROVIDER
    assert (
        stockcore.lake_current_generation(
            str(tmp_path / "lake" / "canonical"), "bars", "market=KR/tf=D1/period=2012-03"
        )
        is None
    )
    code = run(
        tmp_path, seen, "--from", "2012-03-05", "--to", "2012-03-05", "--malformed-as-missing",
        malformed=bad,
    )  # fmt: skip
    assert code == backfill.EXIT_OK
    outcome, cov = coverage(tmp_path, "2012-03-05")
    assert cov.statuses[("D1", "2012-03-05", "015760")] == "MISSING"
    assert {r["instrument_id"] for r in outcome["rows"]} == {"005930", "035720"}


def test_probe_holidays_reports_a_weekday_the_calendar_closed_but_krx_printed(
    tmp_path: Path,
) -> None:
    seen: list[str] = []
    code = run(
        tmp_path, seen, "--from", "2012-02-29", "--to", "2012-03-05", "--probe-holidays",
        open_holidays=frozenset({"20120301"}),
    )  # fmt: skip
    assert code == backfill.EXIT_PARTIAL
    assert "stk_bydd_trd:20120301" in seen
    log = (tmp_path / "state" / "logs" / "krx_board_backfill" / "KR-2026-10-04.log").read_text(
        encoding="utf-8"
    )
    assert "2012-03-01: 달력은 휴장인데 KOSPI 보드 1행" in log
    # 03-01 이 정말 휴장이면(빈 보드) 어긋남 없음.
    seen.clear()
    assert (
        run(tmp_path, seen, "--from", "2012-02-29", "--to", "2012-03-05", "--probe-holidays")
        == backfill.EXIT_OK
    )
    assert seen == ["stk_bydd_trd:20120301"]
