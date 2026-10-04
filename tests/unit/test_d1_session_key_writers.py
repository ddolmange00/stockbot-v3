"""일봉 writer 의 '이미 있음' = (종목, 세션 날짜) — 라벨(``ts_ns``)이 아니다(DAT-6 · 2026-10-04 리드 결정).

2024-01-02(연초 첫 거래일, KRX 10:00 개장): 이관분은 09:00 으로, 달력은 10:00 으로 라벨을 붙인다. 라벨로 있음을 찾던 KRX 보드
백필은 이관분이 있는 912 종목에 둘째 봉을 썼다. 원천은 가짜(MockTransport), lake 는 격리 경로다.
"""

from __future__ import annotations

import importlib.util
import sys
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover - 미설치는 통과가 아니라 결함이다
    pytest.fail(f"stockcore 가 설치되어 있지 않다 ({exc})", pytrace=False)

from stockbot_io.normalize.bars import session_open_ns

_REPO = Path(__file__).resolve().parents[2]
KST = timezone(timedelta(hours=9))
DAY = date(2024, 1, 2)
NOW = int(datetime(2026, 10, 4, 12, 0, tzinfo=KST).timestamp()) * 1_000_000_000
HOUR_NS = 3_600 * 1_000_000_000


def _load(name: str, file: str):
    spec = importlib.util.spec_from_file_location(name, _REPO / "scripts" / "ops" / file)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module  # dataclasses 가 모듈을 이름으로 찾는다
    spec.loader.exec_module(module)
    return module


krx_board = _load("backfill_krx_board_session_key_under_test", "backfill_krx_board.py")
us_daily = _load("backfill_us_daily_session_key_under_test", "backfill_us_daily.py")


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def board_row(code: str, close: int) -> dict[str, str]:
    return {
        "BAS_DD": DAY.strftime("%Y%m%d"), "ISU_CD": code, "TDD_OPNPRC": str(close),
        "TDD_HGPRC": str(close + 10), "TDD_LWPRC": str(close - 10), "TDD_CLSPRC": str(close),
        "ACC_TRDVOL": "100", "ACC_TRDVAL": "10000",
    }  # fmt: skip


def board_client() -> httpx.Client:
    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path.endswith("stk_bydd_trd"):
            rows = [board_row("005930", 30_000), board_row("015760", 12_000)]
        else:
            rows = [board_row("035720", 40_000)]
        return httpx.Response(200, json={"OutBlock_1": rows})

    return httpx.Client(transport=httpx.MockTransport(handler))


def test_the_year_first_session_opens_at_ten_on_the_calendar() -> None:
    # 전제: 달력의 그날 개장 = 10:00 KST. 아니면 아래 시험은 라벨이 갈리는 경우를 재현하지 못한다.
    assert datetime.fromtimestamp(session_open_ns("KR", DAY.isoformat()) / 1e9, KST).hour == 10


def test_krx_board_backfill_keeps_a_session_held_under_the_migration_label(tmp_path: Path) -> None:
    lake = tmp_path / "lake" / "canonical"
    open_10 = session_open_ns("KR", DAY.isoformat())
    migrated = {
        "instrument_id": "005930", "market": "KR", "ts_ns": open_10 - HOUR_NS,  # 이관분의 09:00 라벨
        "open": 29_000, "high": 29_000, "low": 29_000, "close": 29_000, "price_scale": 0,
        "volume": 5, "turnover": None, "pit_available_at_ns": NOW - 10**15,
        "quality": "HEALTHY", "source_id": "krx_daily_history", "revision": 0,
    }  # fmt: skip
    stockcore.lake_commit_bars(
        str(lake), "KR", "D1", DAY.isoformat(), [migrated],
        writer_id="test.legacy", source_revisions=["id-scheme:raw", "legacy-chart-series:fixture"],
        expected_prev=0,
    )  # fmt: skip
    argv = [
        "--lake-root", str(lake), "--state-dir", str(tmp_path / "state"), "--api-key-env", "KRX_TEST_KEY",
        "--no-gc", "--pause-seconds", "0", "--from", DAY.isoformat(), "--to", DAY.isoformat(),
    ]  # fmt: skip
    close_ns = int(datetime(2024, 1, 2, 15, 30, tzinfo=KST).timestamp()) * 1_000_000_000

    def calendar(market: str, start: date, end: date) -> list[tuple[date, int]]:
        return [(DAY, close_ns)] if start <= DAY <= end else []

    with board_client() as http:
        code = krx_board.main(
            argv,
            client=http,
            now_ns=Clock(NOW),
            environ={"KRX_TEST_KEY": "fictional-krx-key"},
            sessions=calendar,
            sleep=lambda _s: None,
        )
    assert code == krx_board.EXIT_OK
    rows = stockcore.lake_read_bars(str(lake), "KR", "D1", DAY.isoformat())["rows"]
    by_instrument: dict[str, list[dict[str, Any]]] = {}
    for r in rows:
        by_instrument.setdefault(str(r["instrument_id"]), []).append(r)
    # 이미 있던 세션 = 한 봉(이관분 09:00 그대로) — 10:00 둘째 봉을 쓰지 않는다.
    assert [(r["ts_ns"], r["source_id"]) for r in by_instrument["005930"]] == [
        (open_10 - HOUR_NS, "krx_daily_history")
    ]
    # 없던 종목은 보드 행이 그날 개장(10:00)으로 들어간다.
    assert [(r["ts_ns"], r["source_id"]) for r in by_instrument["015760"]] == [
        (open_10, "krx_openapi")
    ]
    assert [(r["ts_ns"], r["source_id"]) for r in by_instrument["035720"]] == [
        (open_10, "krx_openapi")
    ]


def test_krx_held_map_is_keyed_by_the_session_date() -> None:
    open_10 = session_open_ns("KR", DAY.isoformat())
    held = {open_10 - HOUR_NS: {"005930": {"close": 1}}, open_10: {"015760": {"close": 2}}}
    assert krx_board.held_by_session(held) == {
        "2024-01-02": {"005930": {"close": 1}, "015760": {"close": 2}}
    }


def test_us_held_map_is_keyed_by_the_new_york_session_date() -> None:
    open_us = session_open_ns("US", "2025-01-02")
    held = {("AAA", open_us): "kis_us_daily_history", ("AAA", open_us - HOUR_NS): "tiingo_eod"}
    days = us_daily.held_by_session(held)
    assert sorted(days[("AAA", "2025-01-02")]) == [
        (open_us - HOUR_NS, "tiingo_eod"),
        (open_us, "kis_us_daily_history"),
    ]
    assert us_daily.session_of(open_us) == "2025-01-02"
