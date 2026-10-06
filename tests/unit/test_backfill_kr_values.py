"""국장 세션 공식 거래대금 보충(`scripts/ops/backfill_kr_values.py`) — 오프라인(KRX 보드 = MockTransport).

고정하는 계약:

* 대상 = 체결이 있는데(거래량 > 0) 거래대금이 없고 아직 값이 없는 (6자 티커, 세션) — 값이 있는 봉·체결 없는 봉·이미
  채운 세션·지수 행은 대상이 아니다. 봉은 달마다 한 번 읽는다
* 대상이 있는 날만 보드 둘(호출 둘)을 부른다 · 값 = 그 날 보드가 봉으로 친 행의 ``ACC_TRDVAL`` 정확한 십진(티커 키 ·
  ``KRX_ONLY`` · ``KRW`` · occurred = 세션 마감 · available = 받은 시각 · 계보 = 그 행이 실린 보드 응답)
* 보드가 봉으로 치지 않는 대상(무거래)·보드에 없는 대상은 값이 아니다(센다) · 대상 아닌 종목은 쓰지 않는다
* 다시 돌리면 남은 날만(호출 0) · ``--max-fetch-days`` 의 나머지는 종료코드 4

lake 를 끝까지 지나는 시험은 설치된 ``stockcore`` 가 KR ``KRX_ONLY`` 값을 받아야 돈다(f6cee7fe 뒤 휠) — 아니면 건너뛴다.
"""

from __future__ import annotations

import importlib.util
import sys
from datetime import UTC, date, datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path
from types import SimpleNamespace

import httpx
import pytest

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import stockcore  # noqa: E402
from stockbot_io.normalize.bars import bars_row, session_open_ns  # noqa: E402
from stockbot_io.providers.base import RawRequest  # noqa: E402
from stockbot_io.providers.kr.krx_daily import KrxDailyProvider  # noqa: E402

_SPEC = importlib.util.spec_from_file_location(
    "backfill_kr_values_under_test", _REPO / "scripts" / "ops" / "backfill_kr_values.py"
)
assert _SPEC is not None and _SPEC.loader is not None
writer = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = writer
_SPEC.loader.exec_module(writer)

KST = timezone(timedelta(hours=9))
KEY_ENV = {"KRX_OPENAPI_KEY": "fictional-krx-key"}
#: 2026-09-25 18:00 KST.
NOW = int(datetime(2026, 9, 25, 18, 0, tzinfo=KST).timestamp()) * 10**9
DAYS = [date(2026, 8, 27), date(2026, 8, 28), date(2026, 8, 31), date(2026, 9, 1), date(2026, 9, 2)]


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def close_ns(day: date) -> int:
    """15:30 KST."""
    return int(datetime(day.year, day.month, day.day, 6, 30, tzinfo=UTC).timestamp()) * 10**9


def calendar(market: str, start: date, end: date) -> list[tuple[date, int]]:
    assert market == "KR"
    return [(d, close_ns(d)) for d in DAYS if start <= d <= end]


def panel_of(bars: dict[str, dict[date, tuple[int, int | None]]]):
    """``bars`` = 티커 → 날 → (거래량, 거래대금 | None) — `stockcore.bars_daily_panel` 의 모양."""
    calls: list[tuple[str, str]] = []

    def panel(root, market, start, end, *, symbols=None, known_at_ns=None):
        assert market == "KR" and symbols is None
        calls.append((start, end))
        lo, hi = date.fromisoformat(start), date.fromisoformat(end)
        out = {}
        for ticker, by_day in bars.items():
            days = sorted(d for d in by_day if lo <= d <= hi)
            if days:
                out[ticker] = {
                    "days": [d.strftime("%Y%m%d") for d in days],
                    "volume": [by_day[d][0] for d in days],
                    "turnover": [by_day[d][1] for d in days],
                }
        return {"bars": out}

    return panel, calls


def board_row(code: str, day: date, *, volume: int, value: str, close: str = "71500") -> dict:
    prices = ("0", "0", "0", "0") if volume == 0 else ("70000", "72000", "69500", close)
    return {
        "ISU_CD": code, "BAS_DD": day.strftime("%Y%m%d"), "TDD_OPNPRC": prices[0],
        "TDD_HGPRC": prices[1], "TDD_LWPRC": prices[2], "TDD_CLSPRC": prices[3],
        "ACC_TRDVOL": str(volume), "ACC_TRDVAL": value,
    }  # fmt: skip


def board(seen: list[str], *, fail: bool = False) -> httpx.Client:
    """KOSPI: 005930 · 000660, KOSDAQ: 247540 · 무거래 950210. 값 = 날마다 다르게."""

    def handler(request: httpx.Request) -> httpx.Response:
        bas_dd = request.url.params["basDd"]
        seen.append(f"{request.url.path.rsplit('/', 1)[-1]}:{bas_dd}")
        if fail:
            return httpx.Response(503)
        day = datetime.strptime(bas_dd, "%Y%m%d").date()
        n = day.toordinal() % 1000
        if request.url.path.endswith("stk_bydd_trd"):
            rows = [
                board_row("005930", day, volume=15_000_000, value=f"1{n:03d}000000000"),
                board_row("000660", day, volume=3_000_000, value=f"6{n:03d}00000000"),
            ]
        else:
            rows = [
                board_row("247540", day, volume=400_000, value=f"8{n:03d}000000"),
                board_row("950210", day, volume=0, value="0"),
            ]
        return httpx.Response(200, json={"OutBlock_1": rows})

    return httpx.Client(transport=httpx.MockTransport(handler))


def run(tmp_path: Path, seen: list[str], *extra: str, fail: bool = False) -> int:
    argv = [
        "--lake-root",
        str(tmp_path / "lake"),
        "--state-dir",
        str(tmp_path / "state"),
        "--pause-seconds",
        "0",
        "--to",
        "2026-09-02",
        "--sessions",
        "5",
        "--no-gc",
        *extra,
    ]
    with board(seen, fail=fail) as client:
        return writer.main(
            argv,
            client=client,
            now_ns=Clock(NOW),
            environ=KEY_ENV,
            sessions=calendar,
            sleep=lambda _s: None,
        )


#: 005930 · 247540 = 08-28 · 08-31 거래대금 없음(이관 이력), 000660 = 값 있음, 950210 = 08-31 체결 있는 봉인데
#: 보드는 무거래, 0001(지수) = 값 없음.
BARS = {
    "005930": {d: (15_000_000, None if d in (DAYS[1], DAYS[2]) else 10**12) for d in DAYS},
    "247540": {d: (400_000, None if d == DAYS[2] else 10**9) for d in DAYS},
    "000660": dict.fromkeys(DAYS, (3000000, 10**11)),
    "950210": {DAYS[2]: (1_200, None), DAYS[3]: (0, None)},
    "0001": dict.fromkeys(DAYS, (10**8, None)),
}


@pytest.fixture
def lake(monkeypatch):
    """봉 읽기·값 읽기·커밋을 바꿔 끼운다 — 휠의 daily_values KR 지원과 무관하게."""
    panel, panel_calls = panel_of(BARS)
    monkeypatch.setattr(stockcore, "bars_daily_panel", panel)
    monkeypatch.setattr(writer, "partition_of", lambda day: f"market=KR/period={day[:4]}")
    held: set[tuple[str, str]] = set()
    monkeypatch.setattr(writer, "held_values", lambda _root, _days: set(held))
    committed: dict[str, list[dict]] = {}

    def commit(lake_root, dataset, partition, rows, **kw):
        assert dataset == "daily_values"
        committed.setdefault(partition, []).extend(rows)
        held.update((r["instrument_id"], r["session_date"]) for r in rows)
        return writer.PartitionOutcome(
            dataset=dataset, partition=partition, rows=len(rows), added=list(rows), generation=1
        )

    monkeypatch.setattr(writer, "commit_partition", commit)
    monkeypatch.setattr(writer, "write_manifest", lambda _root, _m: Path("manifest.json"))
    return {"panel_calls": panel_calls, "committed": committed, "held": held}


def test_a_target_is_a_traded_ticker_session_without_its_value(monkeypatch) -> None:
    panel, calls = panel_of(BARS)
    monkeypatch.setattr(stockcore, "bars_daily_panel", panel)
    held = {("247540", "2026-08-31")}
    got = writer.targets(Path("lake"), DAYS, held, NOW)
    assert got == {
        "2026-08-28": {"005930"},
        "2026-08-31": {"005930", "950210"},  # 247540 은 이미 값이 있다 · 0001 은 지수
    }
    assert calls == [("2026-08-27", "2026-08-31"), ("2026-09-01", "2026-09-02")]  # 달마다 한 번


def test_value_rows_are_the_boards_exact_values_on_the_krx_venue_basis(monkeypatch) -> None:
    monkeypatch.setattr(writer, "partition_of", lambda day: f"market=KR/period={day[:4]}")
    day = DAYS[2]
    with board([]) as client:
        provider = KrxDailyProvider("fictional-krx-key", client, now_ns=lambda: NOW)
        raw = provider.fetch(RawRequest(market="KR", date_iso=day.isoformat()))
        report = provider.normalize_report(raw, malformed_as_missing=True)
    values = writer.Values()
    made = writer.value_rows(
        day.isoformat(),
        raw,
        report.rows,
        {"005930", "950210", "123456"},
        close_ns=close_ns(day),
        ingested_at_ns=NOW + 5,
        values=values,
    )
    assert made == {"005930"}
    assert (values.not_on_board, values.no_value) == (2, 0)  # 950210 무거래 · 123456 보드에 없음
    (row,) = values.rows["market=KR/period=2026"]
    n = day.toordinal() % 1000
    assert (row["value_raw"], row["value_scale"]) == (int(f"1{n:03d}000000000"), 0)
    assert (row["basis"], row["currency"], row["id_scheme"], row["permanent_id"]) == (
        "KRX_ONLY",
        "KRW",
        "TICKER",
        None,
    )
    assert (row["metric_id"], row["source_metric_id"], row["source_id"]) == (
        "TRADED_VALUE",
        "ACC_TRDVAL",
        "krx_openapi",
    )
    assert row["occurred_at_ns"] == close_ns(day) and row["available_at_ns"] == NOW
    assert row["volume"] == 15_000_000 and row["session_date"] == "2026-08-31"
    assert row["source_revision"].startswith("krx_openapi:20260831:sto/stk_bydd_trd:")
    assert row[writer.REV_KEY] == row["source_revision"]


def test_calls_only_target_days_and_a_rerun_calls_nothing(tmp_path: Path, lake) -> None:
    seen: list[str] = []
    assert run(tmp_path, seen) == writer.EXIT_OK
    assert sorted(seen) == [
        "ksq_bydd_trd:20260828",
        "ksq_bydd_trd:20260831",
        "stk_bydd_trd:20260828",
        "stk_bydd_trd:20260831",
    ]
    rows = lake["committed"]["market=KR/period=2026"]
    assert sorted((r["instrument_id"], r["session_date"]) for r in rows) == [
        ("005930", "2026-08-28"),
        ("005930", "2026-08-31"),
        ("247540", "2026-08-31"),
    ]
    assert all(r["ingested_at_ns"] >= r["available_at_ns"] for r in rows)
    seen.clear()
    assert run(tmp_path, seen) == writer.EXIT_OK
    # 채운 쌍은 다시 부르지 않는다 — 08-28 은 끝, 08-31 은 950210(보드 무거래 → 값 없음)이 남아 다시 부른다.
    assert sorted(seen) == ["ksq_bydd_trd:20260831", "stk_bydd_trd:20260831"]
    assert len(lake["committed"]["market=KR/period=2026"]) == 3  # 같은 값을 다시 쓰지 않는다


def test_a_board_no_trade_target_stays_a_target(tmp_path: Path, lake, monkeypatch) -> None:
    bars = {"950210": {DAYS[2]: (1_200, None)}}
    panel, _ = panel_of(bars)
    monkeypatch.setattr(stockcore, "bars_daily_panel", panel)
    seen: list[str] = []
    assert run(tmp_path, seen) == writer.EXIT_OK
    assert lake["committed"] == {} and len(seen) == 2
    seen.clear()
    assert run(tmp_path, seen) == writer.EXIT_OK and len(seen) == 2


def test_the_day_budget_leaves_the_rest_for_the_next_run(tmp_path: Path, lake) -> None:
    seen: list[str] = []
    assert run(tmp_path, seen, "--max-fetch-days", "1") == writer.EXIT_PARTIAL
    assert sorted(seen) == ["ksq_bydd_trd:20260828", "stk_bydd_trd:20260828"]
    seen.clear()
    assert run(tmp_path, seen) == writer.EXIT_OK
    assert sorted(seen) == ["ksq_bydd_trd:20260831", "stk_bydd_trd:20260831"]


def test_failing_calls_commit_nothing_and_leave_the_days(tmp_path: Path, lake) -> None:
    seen: list[str] = []
    assert run(tmp_path, seen, fail=True) == writer.EXIT_PARTIAL
    assert lake["committed"] == {}


def test_a_non_krx_key_name_is_refused(tmp_path: Path, lake) -> None:
    seen: list[str] = []
    assert run(tmp_path, seen, "--api-key-env", "KIS_APP_SECRET") == writer.EXIT_USAGE
    assert seen == []


# ── lake 끝까지(휠이 KR KRX_ONLY 를 받을 때) ─────────────────────────────────


def _wheel_takes_kr_values(tmp: Path) -> bool:
    try:
        stockcore.canonical_partition("daily_values", "2026-08-31", market="KR")
    except ValueError:
        return False
    from stockbot_io.jobs._open_commit import commit_partition

    row = {"value_id": "", "market": "KR", "instrument_id": "005930", "id_scheme": "TICKER",
           "permanent_id": None, "session_date": "2026-08-31", "metric_id": "TRADED_VALUE",
           "source_metric_id": "ACC_TRDVAL", "value_raw": 1, "value_scale": 0, "currency": "KRW",
           "basis": "KRX_ONLY", "volume": 1, "source_id": "krx_openapi", "source_revision": "probe:1",
           "occurred_at_ns": close_ns(DAYS[2]), "available_at_ns": NOW, "ingested_at_ns": NOW,
           "quality": "HEALTHY", "revision": 0, "supersedes": None, "_rev": "probe:1"}  # fmt: skip
    try:  # dry-run 은 Rust 검증을 지나지 않는다 — 시험 전용 빈 lake 에 실제로 커밋해 본다
        commit_partition(
            tmp,
            "daily_values",
            "market=KR/period=2026",
            [row],
            writer_id="probe",
            dry_run=False,
            gc_args=SimpleNamespace(no_gc=True),
            now_ns=lambda: NOW,
            label="probe",
        )
    except (RuntimeError, ValueError):
        return False
    return True


def test_through_the_lake_beside_untouched_bars(tmp_path: Path) -> None:
    if not _wheel_takes_kr_values(tmp_path / "probe"):
        pytest.skip("설치된 stockcore 가 KR KRX_ONLY 값을 받지 않는다 — f6cee7fe 뒤 휠에서 돈다")
    lake = str(tmp_path / "lake")
    rows = []
    for ticker, by_day in BARS.items():
        if ticker == "0001":
            continue
        for day, (volume, turnover) in by_day.items():
            if volume == 0:
                continue
            rows.append(bars_row(
                instrument_id=ticker, market="KR", ts_ns=session_open_ns("KR", day.isoformat()),
                prices={k: Decimal("70000") for k in ("open", "high", "low", "close")},
                volume=volume, turnover=turnover, pit_available_at_ns=close_ns(day) + 3_600 * 10**9,
                quality="HEALTHY" if turnover is not None else "DEGRADED", source_id="kis_daily",
            ))  # fmt: skip
    for month in ("2026-08", "2026-09"):
        part = sorted(
            (
                r
                for r in rows
                if datetime.fromtimestamp(r["ts_ns"] / 1e9, KST).strftime("%Y-%m") == month
            ),
            key=lambda r: (r["instrument_id"], r["ts_ns"]),
        )
        stockcore.lake_commit_bars(
            lake,
            "KR",
            "D1",
            f"{month}-01",
            part,
            writer_id="test.history",
            source_revisions=["id-scheme:raw", "history:fixture"],
            expected_prev=0,
        )
    before = {
        p.name: p.read_bytes() for p in (tmp_path / "lake").rglob("*.parquet") if "bars" in p.parts
    }
    seen: list[str] = []
    assert run(tmp_path, seen) == writer.EXIT_OK
    assert len(seen) == 4
    got = writer.held_values(tmp_path / "lake", ["2026-08-31"])
    assert {("005930", "2026-08-28"), ("005930", "2026-08-31"), ("247540", "2026-08-31")} <= got
    after = {
        p.name: p.read_bytes() for p in (tmp_path / "lake").rglob("*.parquet") if "bars" in p.parts
    }
    assert after == before
    seen.clear()
    assert run(tmp_path, seen) == writer.EXIT_OK and len(seen) == 2  # 950210 무거래 날만 다시


def test_a_finished_partition_is_committed_before_the_next_ones_first_call(
    tmp_path: Path, lake, monkeypatch
) -> None:
    """Memory = one partition's rows: the window moving past a partition commits it there and then."""
    monkeypatch.setattr(writer, "partition_of", lambda day: f"market=KR/period={day[:7]}")
    bars = {"005930": {DAYS[1]: (15_000_000, None), DAYS[3]: (15_000_000, None)}}
    panel, _ = panel_of(bars)
    monkeypatch.setattr(stockcore, "bars_daily_panel", panel)
    order: list[str] = []
    inner = writer.commit_partition

    def commit(lake_root, dataset, partition, rows, **kw):
        order.append(f"commit {partition}")
        return inner(lake_root, dataset, partition, rows, **kw)

    monkeypatch.setattr(writer, "commit_partition", commit)

    class Seen(list):
        def append(self, item):  # the board's calls, in the same order list
            order.append(f"call {item}")
            super().append(item)

    seen = Seen()
    assert run(tmp_path, seen) == writer.EXIT_OK
    assert order == [
        "call stk_bydd_trd:20260828",
        "call ksq_bydd_trd:20260828",
        "commit market=KR/period=2026-08",
        "call stk_bydd_trd:20260901",
        "call ksq_bydd_trd:20260901",
        "commit market=KR/period=2026-09",
    ]
