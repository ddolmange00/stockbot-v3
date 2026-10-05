"""미장 세션 공식 거래대금 보충(`scripts/ops/backfill_us_values.py`) — 오프라인(KIS = MockTransport, lake = tmp_path).

고정하는 계약:

* 대상 = 체결이 있는데(거래량 > 0) 공식 거래대금이 없고 아직 값이 없는 봉의 종목 — 값이 있는 봉·체결 없는 봉·이미
  채운 세션은 대상이 아니다
* 한 대상의 창 안 **모든** 세션의 ``tamt`` 가 정확한 십진으로 행이 된다(티커 키 · CONSOLIDATED · permanent_id 비움 ·
  occurred = 세션 마감 · available = 받은 시각) — ``tamt`` 가 빈 세션은 행이 아니다
* 같은 값 = 재관측(첫 수신 유지), 다른 값 = 다음 revision(supersedes), 더 늦은 revision 뒤의 더 이른 관측 = 쓰지 않음
* KIS 표기(``BRK/B``)로 부르고 행은 마스터 표기(``BRK.B``) · KIS 거래소가 없는 종목은 부르지 않는다
* 봉은 한 글자도 바뀌지 않는다 · 다시 돌리면 새 대상만(호출 0 · 새 세대 0)

lake 를 끝까지 지나는 시험은 설치된 ``stockcore`` 가 ``daily_values`` 를 알아야 돈다(통합 뒤 휠 재빌드) — 모르면
사유를 달고 건너뛴다.
"""

from __future__ import annotations

import importlib.util
import json
import sys
from datetime import UTC, date, datetime, timedelta
from decimal import Decimal
from pathlib import Path

import httpx
import pytest

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import stockcore  # noqa: E402
from stockbot_io.jobs._open_commit import daily_value_id, merge_daily_value_rows  # noqa: E402
from stockbot_io.normalize.bars import bars_row, session_open_ns  # noqa: E402
from stockbot_io.normalize.sessions import is_trading_session  # noqa: E402
from stockbot_io.providers.kis_benchmark_daily import BenchmarkHistory  # noqa: E402

_SPEC = importlib.util.spec_from_file_location(
    "backfill_us_values_under_test", _REPO / "scripts" / "ops" / "backfill_us_values.py"
)
assert _SPEC is not None and _SPEC.loader is not None
writer = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = writer
_SPEC.loader.exec_module(writer)

QUOTE_ENV = {
    "KIS_QUOTE_APP_KEY": "fictional-app-key",
    "KIS_QUOTE_APP_SECRET": "fictional-app-secret",
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
US_PATH = "/uapi/overseas-price/v1/quotations/dailyprice"
#: 2026-09-25 17:00 EDT.
NOW = int(datetime(2026, 9, 25, 21, 0, tzinfo=UTC).timestamp()) * 10**9


def _wheel_knows_daily_values() -> bool:
    try:
        stockcore.canonical_partition("daily_values", "2026-09-14", market="US")
    except ValueError:
        return False
    return True


needs_wheel = pytest.mark.skipif(
    not _wheel_knows_daily_values(),
    reason="설치된 stockcore 가 daily_values 를 모른다 — 통합 뒤 휠을 다시 빌드하면 돈다",
)


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def sessions_until(end: date, count: int) -> list[date]:
    out: list[date] = []
    day = end
    while len(out) < count:
        if day.weekday() < 5 and is_trading_session("US", day.isoformat()):
            out.append(day)
        day -= timedelta(days=1)
    return sorted(out)


DAYS = sessions_until(date(2026, 9, 25), 60)
WINDOW = DAYS[-25:]


def close_ns(day: date) -> int:
    """16:00 EDT."""
    return int(datetime(day.year, day.month, day.day, 20, 0, tzinfo=UTC).timestamp()) * 10**9


def calendar(market: str, start: date, end: date) -> list[tuple[date, int]]:
    assert market == "US"
    return [(d, close_ns(d)) for d in DAYS if start <= d <= end]


def tamt_of(symbol: str, day: date) -> str:
    return f"{100_000_000 + (sum(map(ord, symbol)) * 1_000 + day.toordinal()) % 9_000_000}.5"


def price_row(symbol: str, day: date, *, tamt: str | None) -> dict[str, str]:
    return {
        "xymd": day.strftime("%Y%m%d"),
        "clos": "100.5000",
        "open": "100.0000",
        "high": "101.2500",
        "low": "99.1000",
        "tvol": "1200300",
        "tamt": tamt or "",
    }


def roster(tmp_path: Path, rows: list[tuple[str, str]]) -> Path:
    path = tmp_path / "us_universe_master.json"
    path.write_text(
        json.dumps(
            {
                "schema_version": "us_universe_master.v1",
                "source_date": "20260925",
                "symbols": [{"symbol": s, "exchange": x, "name": s} for s, x in rows],
            }
        ),
        encoding="utf-8",
    )
    return path


def handler_for(
    listing, seen: list[httpx.Request], *, fail: bool = False, blank: frozenset = frozenset()
):
    """``listing`` = KIS 표기 → 거래일. ``blank`` = ``tamt`` 를 비워 주는 (KIS 표기, 날)."""

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(
                200, json={"access_token": "fictional-token", "expires_in": 86_400}
            )
        seen.append(request)
        if fail:
            return httpx.Response(500, json={})
        if request.url.path != US_PATH:
            return httpx.Response(404, json={})
        symbol = request.url.params["SYMB"]
        excd = request.url.params["EXCD"]
        end = datetime.strptime(request.url.params["BYMD"], "%Y%m%d").date()
        days = sorted((d for d in listing.get(symbol, []) if d <= end), reverse=True)[:100]
        return httpx.Response(
            200,
            json={
                "rt_cd": "0",
                "output1": {"rsym": f"D{excd}{symbol}", "zdiv": "4", "nrec": str(len(days))},
                "output2": [
                    price_row(symbol, d, tamt=None if (symbol, d) in blank else tamt_of(symbol, d))
                    for d in days
                ],
            },
        )

    return handler


def commit_bars(tmp_path: Path, bars: dict[str, dict[date, tuple[int, Decimal | None]]]) -> None:
    """``bars`` = 종목 → 날 → (거래량, 거래대금 | None) — 이관 이력처럼 다른 원천의 봉."""
    lake = str(tmp_path / "lake")
    by_month: dict[str, list[dict]] = {}
    for symbol, days in bars.items():
        for day, (volume, turnover) in days.items():
            by_month.setdefault(day.strftime("%Y-%m"), []).append(
                bars_row(
                    instrument_id=symbol,
                    market="US",
                    ts_ns=session_open_ns("US", day.isoformat()),
                    prices={k: Decimal("10.00") for k in ("open", "high", "low", "close")},
                    volume=volume,
                    turnover=turnover,
                    pit_available_at_ns=close_ns(day) + 3_600 * 10**9,
                    quality="HEALTHY" if turnover is not None else "DEGRADED",
                    source_id="yfinance_adjusted_history",
                )
            )
    for month, rows in sorted(by_month.items()):
        rows.sort(key=lambda r: (r["instrument_id"], r["ts_ns"]))
        stockcore.lake_commit_bars(
            lake,
            "US",
            "D1",
            f"{month}-01",
            rows,
            writer_id="test.history",
            source_revisions=["id-scheme:raw", "history:fixture"],
            expected_prev=0,
        )


def run(
    tmp_path: Path, seen: list[httpx.Request], listing, *, extra=(), fail=False, blank=frozenset()
) -> int:
    client = httpx.Client(
        transport=httpx.MockTransport(handler_for(listing, seen, fail=fail, blank=blank))
    )
    argv = [
        "--lake-root",
        str(tmp_path / "lake"),
        "--state-dir",
        str(tmp_path / "state"),
        "--roster",
        str(tmp_path / "us_universe_master.json"),
        "--pause-seconds",
        "0",
        "--no-gc",
        *extra,
    ]
    return writer.main(
        argv,
        client=client,
        now_ns=Clock(NOW),
        environ=QUOTE_ENV,
        sessions=calendar,
        sleep=lambda _s: None,
    )


def full(volume: int = 1_000, usd: str = "10000.00") -> dict[date, tuple[int, Decimal | None]]:
    return {d: (volume, Decimal(usd)) for d in WINDOW}


# ── 값 ────────────────────────────────────────────────────────────────────


def test_a_traded_value_is_its_exact_decimal_at_the_fewest_places() -> None:
    # tamt "11081234567" on a cents grid, "10280000000.5" on a 4-place grid: no rounding, no float.
    assert writer.exact_value(1_108_123_456_700, 2) == (11_081_234_567, 0)
    assert writer.exact_value(102_800_000_005_000, 4) == (102_800_000_005, 1)
    assert writer.exact_value(0, 4) == (0, 0)
    assert writer.exact_value(123, 0) == (123, 0)


def _row(value_raw: int, scale: int, available: int, *, volume: int | None = 1_000) -> dict:
    return {
        "value_id": "",
        "market": "US",
        "instrument_id": "AAA",
        "id_scheme": "TICKER",
        "permanent_id": None,
        "session_date": "2026-09-14",
        "metric_id": "TRADED_VALUE",
        "source_metric_id": "tamt",
        "value_raw": value_raw,
        "value_scale": scale,
        "currency": "USD",
        "basis": "CONSOLIDATED",
        "volume": volume,
        "source_id": "kis_overseas_dailyprice",
        "source_revision": f"kis_overseas_dailyprice:fixture:{available}",
        "occurred_at_ns": 1,
        "available_at_ns": available,
        "ingested_at_ns": available,
        "quality": "HEALTHY",
        "revision": 0,
        "supersedes": None,
    }


def test_a_value_is_reobserved_restated_or_held_back_by_when_it_was_received() -> None:
    first, _added, _notes = merge_daily_value_rows([], [_row(105, 1, 100)])
    assert [(r["value_id"], r["revision"], r["supersedes"]) for r in first] == [
        ("kis_overseas_dailyprice:US:AAA:2026-09-14:TRADED_VALUE:0", 0, None)
    ]
    assert first[0]["value_id"] == daily_value_id(first[0])
    # The same number on another scale is the same value: a re-observation, the first kept.
    again, added, notes = merge_daily_value_rows(first, [_row(1050, 2, 200)])
    assert (again, added) == (first, [])
    assert notes and "재관측" in notes[0]
    # Another value received later is the next revision, superseding the first.
    restated, added, _notes = merge_daily_value_rows(first, [_row(106, 1, 300)])
    assert [(r["revision"], r["supersedes"]) for r in added] == [
        (1, "kis_overseas_dailyprice:US:AAA:2026-09-14:TRADED_VALUE:0")
    ]
    assert [r["revision"] for r in restated] == [0, 1]
    # An observation received before the latest revision is not written after it.
    late, added, notes = merge_daily_value_rows(restated, [_row(107, 1, 250)])
    assert (late, added) == (restated, [])
    assert "뒤늦게" in notes[0]
    # A share count is part of the value: a different one restates it.
    _, added, _ = merge_daily_value_rows(first, [_row(105, 1, 400, volume=999)])
    assert [r["revision"] for r in added] == [1]


def test_every_window_session_with_a_value_becomes_a_row_and_a_blank_one_does_not(
    monkeypatch,
) -> None:
    monkeypatch.setattr(writer, "partition_of", lambda day: f"market=US/period={day[:4]}")
    history = BenchmarkHistory()
    days = WINDOW[-3:]
    for day, turnover in zip(days, (Decimal("120030000.5"), None, Decimal("0")), strict=True):
        history.rows.append(
            bars_row(
                instrument_id="BRK.B",
                market="US",
                ts_ns=session_open_ns("US", day.isoformat()),
                prices={k: Decimal("100.25") for k in ("open", "high", "low", "close")},
                volume=0 if turnover == 0 else 1_200,
                turnover=turnover,
                pit_available_at_ns=NOW + 5,
                quality="HEALTHY" if turnover is not None else "DEGRADED",
                source_id="kis_overseas_dailyprice",
            )
        )
        history.lineage[day.isoformat()] = (
            f"kis_overseas_dailyprice:{days[-1]}:dailyprice:NYS:BRK/B:{day}"
        )
    values = writer.Values()
    made = writer.value_rows(
        "BRK.B",
        history,
        closes={d.isoformat(): close_ns(d) for d in days},
        ingested_at_ns=NOW + 9,
        values=values,
    )
    # The blank tamt is no value; a session stated with no share and no value traded is an official 0.
    assert made == {days[0].isoformat(), days[2].isoformat()}
    rows = values.rows["market=US/period=2026"]
    first = rows[0]
    assert (first["value_raw"], first["value_scale"], first["volume"]) == (1_200_300_005, 1, 1_200)
    assert (first["instrument_id"], first["id_scheme"], first["permanent_id"], first["basis"]) == (
        "BRK.B",
        "TICKER",
        None,
        "CONSOLIDATED",
    )
    assert (first["occurred_at_ns"], first["available_at_ns"], first["ingested_at_ns"]) == (
        close_ns(days[0]),
        NOW + 5,
        NOW + 9,
    )
    assert first["_rev"] == first["source_revision"]
    assert rows[1]["session_date"] == days[2].isoformat()
    assert (rows[1]["value_raw"], rows[1]["volume"]) == (0, 0)


# ── 대상 ──────────────────────────────────────────────────────────────────


def test_a_target_is_a_traded_bar_without_its_value_not_yet_filled(tmp_path: Path) -> None:
    aaa = full()
    aaa[WINDOW[3]] = (1_000, None)
    aaa[WINDOW[7]] = (1_000, None)
    quiet = full()
    quiet[WINDOW[5]] = (0, None)  # nothing traded: an official 0, not a gap
    commit_bars(tmp_path, {"AAA": aaa, "BBB": full(), "QUIET": quiet})
    lake = tmp_path / "lake"
    found = writer.targets(lake, WINDOW, ["AAA", "BBB", "QUIET"], set(), NOW)
    assert found == {"AAA": [WINDOW[3].isoformat(), WINDOW[7].isoformat()]}
    held = {("AAA", WINDOW[3].isoformat())}
    assert writer.targets(lake, WINDOW, ["AAA", "BBB", "QUIET"], held, NOW) == {
        "AAA": [WINDOW[7].isoformat()]
    }
    # A bar received after the reading instant is not read.
    assert writer.targets(lake, WINDOW, ["AAA"], set(), close_ns(WINDOW[2])) == {}


# ── 끝까지(설치된 휠이 daily_values 를 알 때) ─────────────────────────────


def read_values(tmp_path: Path, year: str = "2026") -> dict:
    return stockcore.lake_read_rows(
        str(tmp_path / "lake"), "daily_values", f"market=US/period={year}"
    )


@needs_wheel
def test_fills_the_targets_window_beside_untouched_bars_and_a_rerun_calls_nothing(
    tmp_path: Path,
) -> None:
    roster(tmp_path, [("AAA", "NASDAQ"), ("BBB", "NYSE"), ("BRK.B", "NYSE"), ("ETFX", "ARCA")])
    aaa, brk, etfx = full(), full(), full()
    aaa[WINDOW[3]] = (1_000, None)
    brk[WINDOW[-1]] = (1_000, None)
    etfx[WINDOW[0]] = (1_000, None)
    commit_bars(tmp_path, {"AAA": aaa, "BBB": full(), "BRK.B": brk, "ETFX": etfx})
    bars_before = {
        p.name: (p / "CURRENT").read_text()
        for p in (tmp_path / "lake" / "bars" / "market=US" / "tf=D1").iterdir()
    }
    listing = {"AAA": DAYS, "BBB": DAYS, "BRK/B": DAYS}
    seen: list[httpx.Request] = []
    assert run(tmp_path, seen, listing) == 0
    # Only the targets are called — BRK.B as KIS writes it; ETFX has no KIS venue.
    assert sorted({(r.url.params["SYMB"], r.url.params["EXCD"]) for r in seen}) == [
        ("AAA", "NAS"),
        ("BRK/B", "NYS"),
    ]

    read = read_values(tmp_path)
    rows = read["rows"]
    assert {r["instrument_id"] for r in rows} == {"AAA", "BRK.B"}
    # Staged once, holding the commit lock, after every fetch: the readers admit them a grace after it.
    staged = {r["ingested_at_ns"] for r in rows}
    assert len(staged) == 1
    assert max(r["available_at_ns"] for r in rows) < staged.pop()
    # Every window session of a target, the ones whose bar carries a value included.
    assert sum(1 for r in rows if r["instrument_id"] == "AAA") == len(WINDOW)
    target = next(
        r
        for r in rows
        if r["instrument_id"] == "AAA" and r["session_date"] == WINDOW[3].isoformat()
    )
    expected = Decimal(tamt_of("AAA", WINDOW[3]))
    assert Decimal(target["value_raw"]).scaleb(-target["value_scale"]) == expected
    assert (target["id_scheme"], target["permanent_id"], target["basis"], target["currency"]) == (
        "TICKER",
        None,
        "CONSOLIDATED",
        "USD",
    )
    assert target["occurred_at_ns"] == close_ns(WINDOW[3])
    assert target["available_at_ns"] > NOW and target["revision"] == 0
    assert (
        target["value_id"]
        == f"kis_overseas_dailyprice:US:AAA:{WINDOW[3].isoformat()}:TRADED_VALUE:0"
    )
    assert any(":dailyprice:NYS:BRK/B:" in line for line in read["source_revisions"])

    # The bars are untouched.
    assert {
        p.name: (p / "CURRENT").read_text()
        for p in (tmp_path / "lake" / "bars" / "market=US" / "tf=D1").iterdir()
    } == bars_before
    # Run again: every target session is held — no call, no new generation.
    generation = read["generation"]
    seen.clear()
    assert run(tmp_path, seen, listing) == 0
    assert seen == []
    assert read_values(tmp_path)["generation"] == generation


@needs_wheel
def test_a_target_session_kis_leaves_blank_stays_a_target(tmp_path: Path) -> None:
    roster(tmp_path, [("AAA", "NASDAQ")])
    aaa = full()
    aaa[WINDOW[3]] = (1_000, None)
    commit_bars(tmp_path, {"AAA": aaa})
    seen: list[httpx.Request] = []
    assert run(tmp_path, seen, {"AAA": DAYS}, blank=frozenset({("AAA", WINDOW[3])})) == 0
    rows = read_values(tmp_path)["rows"]
    assert WINDOW[3].isoformat() not in {r["session_date"] for r in rows}
    assert len(rows) == len(WINDOW) - 1
    log = next((tmp_path / "state" / "logs" / "backfill_us_values").iterdir()).read_text(
        encoding="utf-8"
    )
    assert "KIS 이력에 값이 없는 대상 세션" in log
    # Still a target: called again next time.
    seen.clear()
    assert run(tmp_path, seen, {"AAA": DAYS}) == 0
    assert [r.url.params["SYMB"] for r in seen] == ["AAA"]
    assert WINDOW[3].isoformat() in {r["session_date"] for r in read_values(tmp_path)["rows"]}


def test_a_dry_run_and_first_symbols_all_failing_commit_nothing(
    tmp_path: Path, monkeypatch
) -> None:
    monkeypatch.setattr(writer, "partition_of", lambda day: f"market=US/period={day[:4]}")
    monkeypatch.setattr(writer, "held_values", lambda _root, _days: set())
    roster(tmp_path, [(f"S{i}", "NASDAQ") for i in range(8)])
    commit_bars(tmp_path, {f"S{i}": {WINDOW[3]: (1_000, None)} for i in range(8)})
    seen: list[httpx.Request] = []
    assert run(tmp_path, seen, {}, fail=True) == 2
    assert not (tmp_path / "lake" / "daily_values").exists()
    seen.clear()
    assert run(tmp_path, seen, {f"S{i}": DAYS for i in range(8)}, extra=["--dry-run"]) == 0
    assert len(seen) == 8
    assert not (tmp_path / "lake" / "daily_values").exists()
