"""US D1 과거 깊이 채움(`scripts/ops/backfill_us_history.py`, Tiingo 원가) — 있는 이력의 앞만 · 파리티 게이트 · 이어 하기.

원천은 가짜(MockTransport), lake 는 격리 경로, 달력은 실제 XNYS(`session_open_ns` 와 같은 원천)다.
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

from stockbot_io.normalize.bars import bar_coverage_of, session_open_ns

_REPO = Path(__file__).resolve().parents[2]
KST = timezone(timedelta(hours=9))
NOW = int(datetime(2026, 10, 4, 12, 0, tzinfo=KST).timestamp()) * 1_000_000_000


def _load_script():
    spec = importlib.util.spec_from_file_location(
        "backfill_us_history_under_test", _REPO / "scripts" / "ops" / "backfill_us_history.py"
    )
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module  # dataclass 는 자기 모듈을 sys.modules 에서 찾는다
    spec.loader.exec_module(module)
    return module


backfill = _load_script()
#: 2025-01 의 XNYS 거래일 앞 열둘 — 파리티 달.
PARITY_DAYS = [
    date(2025, 1, d) for d in (2, 3, 6, 7, 8, 10, 13, 14, 15, 16, 17, 21)
]  # 01-09 = 카터 국장 휴장


def row(symbol: str, day: date, close: int, source: str) -> dict[str, Any]:
    return {
        "instrument_id": symbol, "market": "US", "ts_ns": session_open_ns("US", day.isoformat()),
        "open": close, "high": close, "low": close, "close": close, "price_scale": 0,
        "volume": 1, "turnover": None, "pit_available_at_ns": NOW - 10**12,
        "quality": "DEGRADED", "source_id": source, "revision": 0,
    }  # fmt: skip


def seed(lake: Path) -> None:
    # 이관분(수정주가): AAPL 은 2022-08-01 부터.
    stockcore.lake_commit_bars(
        str(lake), "US", "D1", "2022-08-01",
        [row("AAPL", date(2022, 8, 1), 160, "kis_us_daily_history")],
        writer_id="test", source_revisions=["legacy:bars", "id-scheme:raw"], expected_prev=0,
    )  # fmt: skip
    # KIS 원가: 파리티 달.
    rows = [
        row(sym, d, 100 + i, "kis_overseas_dailyprice")
        for sym in ("AAPL", "SPY", "BAD")
        for i, d in enumerate(PARITY_DAYS)
    ]
    stockcore.lake_commit_bars(
        str(lake), "US", "D1", "2025-01-02", rows,
        writer_id="test", source_revisions=["kis:test", "id-scheme:raw"], expected_prev=0,
    )  # fmt: skip


def tiingo_rows(symbol: str) -> list[dict[str, Any]]:
    early = [date(2022, 7, 27), date(2022, 7, 29), date(2022, 8, 1)]  # 07-28 이 빠졌다
    out = [
        {"date": f"{d.isoformat()}T00:00:00.000Z", "open": 150.5, "high": 151.0, "low": 150.0,
         "close": 150.75, "volume": 1000, "adjClose": 1.0, "divCash": 0.0, "splitFactor": 1.0}
        for d in early
    ]  # fmt: skip
    for i, d in enumerate(PARITY_DAYS):
        close = 100 + i if symbol != "BAD" else 200 + i
        out.append(
            {"date": f"{d.isoformat()}T00:00:00.000Z", "open": close, "high": close, "low": close,
             "close": close, "volume": 1, "adjClose": close, "divCash": 0.0,
             "splitFactor": 4.0 if i == 3 else 1.0}
        )  # fmt: skip
    return out


def client(seen: list[str], *, unknown: frozenset[str] = frozenset()) -> httpx.Client:
    def handler(request: httpx.Request) -> httpx.Response:
        assert request.headers["Authorization"] == "Token fictional-tiingo"
        ticker = request.url.path.split("/")[-2].upper()
        seen.append(ticker)
        if ticker in unknown:
            return httpx.Response(404, json={"detail": "Not found."})
        return httpx.Response(200, json=tiingo_rows(ticker))

    return httpx.Client(transport=httpx.MockTransport(handler))


def run(tmp_path: Path, seen: list[str], *extra: str, **kw: Any) -> int:
    argv = [
        "--lake-root", str(tmp_path / "lake" / "canonical"), "--state-dir", str(tmp_path / "state"),
        "--api-key-env", "TIINGO_TEST_KEY", "--from", "2022-07-25", "--no-gc", "--parity-period", "2025-01",
        "--pause-seconds", "0", *extra,
    ]  # fmt: skip
    with client(seen, **kw) as http:
        return backfill.main(
            argv, client=http, now_ns=lambda: NOW, environ={"TIINGO_TEST_KEY": "fictional-tiingo"},
            sleep=lambda _s: None,
        )  # fmt: skip


def test_fills_only_before_the_first_lake_bar_after_parity(tmp_path: Path) -> None:
    lake = tmp_path / "lake" / "canonical"
    seed(lake)
    seen: list[str] = []
    code = run(tmp_path, seen, "--symbols", "AAPL,SPY,BAD,NEWCO")
    # NEWCO 는 KIS 원가가 없어 미검증(안 씀), BAD 는 파리티 실패(안 씀) — 둘 다 결론 난 종목이라 0.
    assert code == backfill.EXIT_OK
    assert sorted(seen) == ["AAPL", "BAD", "NEWCO", "SPY"]
    july = stockcore.lake_read_bars(str(lake), "US", "D1", "2022-07-01")
    keys = {(r["instrument_id"], r["ts_ns"]) for r in july["rows"]}
    d27, d29 = (session_open_ns("US", d) for d in ("2022-07-27", "2022-07-29"))
    # AAPL: 이관분 첫 봉(08-01) 앞만. SPY: lake 첫 봉이 2025-01-02 라 2022 년 행도 쓴다.
    assert keys == {("AAPL", d27), ("AAPL", d29), ("SPY", d27), ("SPY", d29)}
    one = next(r for r in july["rows"] if r["instrument_id"] == "AAPL")
    assert one["source_id"] == "tiingo_eod" and one["quality"] == "DEGRADED"
    assert (one["close"], one["price_scale"]) == (
        15075,
        2,
    )  # 원가 그대로(조정값 adjClose 를 쓰지 않는다)
    cov = bar_coverage_of(july["source_revisions"])
    assert cov.statuses[("D1", "2022-07-28", "AAPL")] == "MISSING"
    assert cov.coverage[("D1", "2022-07-27")][0][0] == "tiingo_eod"
    aug = stockcore.lake_read_bars(str(lake), "US", "D1", "2022-08-01")
    aapl_aug = [r for r in aug["rows"] if r["instrument_id"] == "AAPL"]
    assert [r["source_id"] for r in aapl_aug] == ["kis_us_daily_history"]  # 이관분 그대로
    # SPY 의 08-01 은 lake 첫 봉(2025) 앞이라 썼다.
    assert any(r["instrument_id"] == "SPY" and r["source_id"] == "tiingo_eod" for r in aug["rows"])
    # 파리티 달(KIS 원가가 있는 자리)에는 아무것도 덧붙이지 않았다.
    jan = stockcore.lake_read_bars(str(lake), "US", "D1", "2025-01-02")
    assert {r["source_id"] for r in jan["rows"]} == {"kis_overseas_dailyprice"}
    assert all(r["instrument_id"] not in ("BAD", "NEWCO") for r in july["rows"])
    # 다시 돌리면 호출 0(진행 기록 — 월 고유 종목 한도를 두 번 쓰지 않는다).
    seen.clear()
    assert run(tmp_path, seen, "--symbols", "AAPL,SPY,BAD,NEWCO") == backfill.EXIT_OK
    assert seen == []


def test_allow_unverified_writes_a_symbol_without_kis_overlap_but_never_a_parity_failure(
    tmp_path: Path,
) -> None:
    lake = tmp_path / "lake" / "canonical"
    seed(lake)
    seen: list[str] = []
    assert run(tmp_path, seen, "--symbols", "BAD,NEWCO", "--allow-unverified") == backfill.EXIT_OK
    july = stockcore.lake_read_bars(str(lake), "US", "D1", "2022-07-01")
    assert {r["instrument_id"] for r in july["rows"]} == {"NEWCO"}


def test_unknown_tickers_and_budget_leave_work_for_the_next_run(tmp_path: Path) -> None:
    lake = tmp_path / "lake" / "canonical"
    seed(lake)
    seen: list[str] = []
    code = run(
        tmp_path, seen, "--symbols", "AAPL,SPY", "--max-symbols", "1", unknown=frozenset({"AAPL"})
    )
    assert code == backfill.EXIT_PARTIAL  # AAPL 404 · SPY 는 상한 밖
    seen.clear()
    assert run(tmp_path, seen, "--symbols", "AAPL,SPY") == backfill.EXIT_OK
    assert sorted(seen) == ["AAPL", "SPY"]


def test_a_non_tiingo_key_name_is_refused(tmp_path: Path) -> None:
    seen: list[str] = []
    assert run(tmp_path, seen, "--api-key-env", "KIS_QUOTE_APP_SECRET") == backfill.EXIT_USAGE
    assert seen == []


FEB_DAYS = [date(2025, 2, d) for d in (3, 4, 5, 6, 7, 10)]


def test_parity_reads_from_the_parity_month_to_now_and_a_short_overlap_is_retried(
    tmp_path: Path,
) -> None:
    # 2026-10-04 첫 실행: 러너 종목은 이관 수정주가가 09-21 무렵까지라 9월 원가 세션이 4~9 — 34종목이
    # "parity-failed"(끝남)로 남았다. 대조는 대조 달부터 이번 달까지 읽고, 공유 세션 부족은 다시 시도한다.
    lake = tmp_path / "lake" / "canonical"
    jan = PARITY_DAYS[:6]
    stockcore.lake_commit_bars(
        str(lake), "US", "D1", "2025-01-02",
        [row(s, d, 100 + i, "kis_overseas_dailyprice") for s in ("SPLIT", "FEW") for i, d in enumerate(jan)],
        writer_id="test", source_revisions=["kis:test", "id-scheme:raw"], expected_prev=0,
    )  # fmt: skip
    stockcore.lake_commit_bars(
        str(lake), "US", "D1", "2025-02-03",
        [row("SPLIT", d, 200 + i, "kis_overseas_dailyprice") for i, d in enumerate(FEB_DAYS)],
        writer_id="test", source_revisions=["kis:test", "id-scheme:raw"], expected_prev=0,
    )  # fmt: skip
    closes = {**{d: 100 + i for i, d in enumerate(jan)}, **{d: 200 + i for i, d in enumerate(FEB_DAYS)}}

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request.url.path.split("/")[-2].upper())
        body = [{"date": "2022-07-27T00:00:00.000Z", "open": 9, "high": 9, "low": 9, "close": 9,
                 "volume": 1, "adjClose": 9, "divCash": 0.0, "splitFactor": 1.0}]  # fmt: skip
        body += [
            {"date": f"{d.isoformat()}T00:00:00.000Z", "open": c, "high": c, "low": c, "close": c,
             "volume": 1, "adjClose": c, "divCash": 0.0, "splitFactor": 1.0}
            for d, c in sorted(closes.items())
        ]  # fmt: skip
        return httpx.Response(200, json=body)

    def go() -> int:
        argv = [
            "--lake-root", str(lake), "--state-dir", str(tmp_path / "state"), "--api-key-env", "TIINGO_TEST_KEY",
            "--from", "2022-07-25", "--no-gc", "--parity-period", "2025-01", "--pause-seconds", "0",
            "--symbols", "SPLIT,FEW",
        ]  # fmt: skip
        with httpx.Client(transport=httpx.MockTransport(handler)) as http:
            return backfill.main(argv, client=http, now_ns=lambda: NOW,
                                 environ={"TIINGO_TEST_KEY": "fictional-tiingo"}, sleep=lambda _s: None)  # fmt: skip

    seen: list[str] = []
    assert go() == backfill.EXIT_OK
    july = stockcore.lake_read_bars(str(lake), "US", "D1", "2022-07-01")
    # SPLIT: 1월 6 + 2월 6 = 12 공유 세션 → 통과해 씀. FEW: 6 공유 → 부족, 쓰지 않음.
    assert {r["instrument_id"] for r in july["rows"]} == {"SPLIT"}
    seen.clear()
    assert go() == backfill.EXIT_OK
    assert seen == ["FEW"]  # 부족은 끝난 것이 아니다 — 다음 실행이 다시 대조한다


def test_replace_migrated_writes_over_the_migrated_history_up_to_the_first_raw_bar(
    tmp_path: Path,
) -> None:
    """F2 C: ``--replace-migrated`` — the boundary is the lake's first raw bar (2025-01, KIS), so the
    sessions only the migrated history holds (AAPL 2022-08-01) get the raw print too; the parity month's
    raw rows are untouched, and its progress is its own (a fill-before run's conclusion does not skip it)."""
    lake = tmp_path / "lake" / "canonical"
    seed(lake)
    seen: list[str] = []
    assert run(tmp_path, seen, "--symbols", "AAPL") == backfill.EXIT_OK
    seen.clear()
    assert run(tmp_path, seen, "--symbols", "AAPL", "--replace-migrated") == backfill.EXIT_OK
    assert seen == ["AAPL"], "a separate progress: the fill-before run's status does not skip it"
    aug = stockcore.lake_read_bars(str(lake), "US", "D1", "2022-08-01")
    sources = sorted(r["source_id"] for r in aug["rows"] if r["instrument_id"] == "AAPL")
    assert sources == ["kis_us_daily_history", "tiingo_eod"], "the migrated row stays beside the print"
    jan = stockcore.lake_read_bars(str(lake), "US", "D1", "2025-01-02")
    assert {r["source_id"] for r in jan["rows"]} == {"kis_overseas_dailyprice"}
    seen.clear()
    assert run(tmp_path, seen, "--symbols", "AAPL", "--replace-migrated") == backfill.EXIT_OK
    assert seen == [], "done once"
