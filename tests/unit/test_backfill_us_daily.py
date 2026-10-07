"""미장 일봉 이력 채움(`scripts/ops/backfill_us_daily.py`) — 오프라인(KIS = MockTransport, lake = tmp_path).

고정하는 계약:

* 명부의 상장소가 KIS 거래소 표에 없으면 부르지 않고 남긴다(추측 금지)
* 창의 월 파티션마다 행과 날짜별 coverage 표지가 들어가고, 같은 창의 재실행은 호출 0 · 새 세대 0
* 다른 원천(이관분)이 이미 쓴 종목은 그 원천의 마지막 날까지 쓰지 않는다 — 그 행은 한 글자도 안 바뀐다
* 처음 연속 호출 실패 = 자격·네트워크 → 멈춤(종료코드 2), 커밋 없음
* 확정 실행이 저장된 체결 봉(잠정)을 체결 없음이라 받으면 행은 두고 충돌로 드러낸다(종료코드 4) — 저장된 봉도
  거래량 0 이면 같은 말이라 조용하다
"""

from __future__ import annotations

import importlib.util
import json
import sys
from datetime import UTC, date, datetime, timedelta
from pathlib import Path

import httpx

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

from decimal import Decimal  # noqa: E402

import stockcore  # noqa: E402
from stockbot_io.normalize.bars import bar_coverage_of, bars_row, session_open_ns  # noqa: E402
from stockbot_io.normalize.sessions import is_trading_session  # noqa: E402

_SPEC = importlib.util.spec_from_file_location(
    "backfill_us_daily_under_test", _REPO / "scripts" / "ops" / "backfill_us_daily.py"
)
assert _SPEC is not None and _SPEC.loader is not None
backfill = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = backfill
_SPEC.loader.exec_module(backfill)

QUOTE_ENV = {
    "KIS_QUOTE_APP_KEY": "fictional-app-key",
    "KIS_QUOTE_APP_SECRET": "fictional-app-secret",
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
US_PATH = "/uapi/overseas-price/v1/quotations/dailyprice"
#: 2026-09-25 17:00 EDT.
NOW = int(datetime(2026, 9, 25, 21, 0, tzinfo=UTC).timestamp()) * 10**9


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def sessions_until(end: date, count: int) -> list[date]:
    """실제 XNYS 거래일 — 정규화가 휴장일(예: 2026-09-07 노동절) 봉을 거부하므로 평일로 대신하지 않는다."""
    out: list[date] = []
    day = end
    while len(out) < count:
        if day.weekday() < 5 and is_trading_session("US", day.isoformat()):
            out.append(day)
        day -= timedelta(days=1)
    return sorted(out)


DAYS = sessions_until(date(2026, 9, 25), 60)


def calendar(market: str, start: date, end: date) -> list[tuple[date, int]]:
    assert market == "US"
    close = lambda d: int(datetime(d.year, d.month, d.day, 20, 0, tzinfo=UTC).timestamp()) * 10**9  # noqa: E731
    return [(d, close(d)) for d in DAYS if start <= d <= end]


def price_row(symbol: str, day: date) -> dict[str, str]:
    base = 100 + (sum(map(ord, symbol)) + day.toordinal()) % 40
    return {
        "xymd": day.strftime("%Y%m%d"),
        "clos": f"{base}.5000",
        "open": f"{base}.0000",
        "high": f"{base + 1}.2500",
        "low": f"{base - 1}.1000",
        "tvol": "1200300",
        "tamt": "120030000",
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


def flat_row(symbol: str, day: date) -> dict[str, str]:
    """KIS 의 체결 없음 칸 — 직전 종가 평봉, 거래량 0."""
    close = price_row(symbol, day)["clos"]
    return {"xymd": day.strftime("%Y%m%d"), "clos": close, "open": close, "high": close, "low": close,
            "tvol": "0", "tamt": "0"}


def handler_for(
    listing: dict[str, list[date]],
    seen: list[httpx.Request],
    *,
    fail: bool = False,
    flat: frozenset[tuple[str, date]] = frozenset(),
):
    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "fictional-token", "expires_in": 86_400})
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
                    flat_row(symbol, d) if (symbol, d) in flat else price_row(symbol, d) for d in days
                ],
            },
        )

    return handler


def run(tmp_path: Path, seen: list[httpx.Request], listing, *, extra: list[str] = (), fail=False, flat=frozenset()):
    client = httpx.Client(transport=httpx.MockTransport(handler_for(listing, seen, fail=fail, flat=flat)))
    argv = [
        "--lake-root",
        str(tmp_path / "lake"),
        "--state-dir",
        str(tmp_path / "state"),
        "--roster",
        str(tmp_path / "us_universe_master.json"),
        "--screener",
        str(tmp_path / "no_screener.json"),
        "--sessions",
        "30",
        "--pause-seconds",
        "0",
        "--no-gc",
        *extra,
    ]
    return backfill.main(
        argv, client=client, now_ns=Clock(NOW), environ=QUOTE_ENV, sessions=calendar, sleep=lambda _s: None
    )


def read(tmp_path: Path, day: date) -> dict:
    return stockcore.lake_read_bars(str(tmp_path / "lake"), "US", "D1", day.isoformat())


def test_fills_the_window_marks_coverage_and_a_rerun_calls_nothing(tmp_path: Path) -> None:
    roster(tmp_path, [("AAA", "NASDAQ"), ("BBB", "NYSE"), ("CCC", "AMEX"), ("ETFX", "ARCA")])
    listing = {"AAA": DAYS, "BBB": DAYS, "CCC": DAYS[-10:]}  # CCC 는 창 안에서 상장
    seen: list[httpx.Request] = []
    assert run(tmp_path, seen, listing) == 0
    assert sorted({r.url.params["SYMB"] for r in seen}) == ["AAA", "BBB", "CCC"]  # ARCA 는 부르지 않는다

    window = DAYS[-30:]
    rows = {}
    lineage: list[str] = []
    for month in sorted({d.strftime("%Y-%m") for d in window}):
        out = read(tmp_path, date.fromisoformat(f"{month}-01"))
        rows.update({(r["instrument_id"], r["ts_ns"]): r for r in out["rows"]})
        lineage += out["source_revisions"]
    assert {k[0] for k in rows} == {"AAA", "BBB", "CCC"}
    assert sum(1 for k in rows if k[0] == "AAA") == 30
    assert sum(1 for k in rows if k[0] == "CCC") == 10
    aaa = rows[("AAA", session_open_ns("US", window[-1].isoformat()))]
    assert aaa["source_id"] == "kis_overseas_dailyprice" and aaa["price_scale"] == 4
    coverage = bar_coverage_of(lineage).coverage
    # 창 첫날엔 AAA·BBB 만, CCC 상장 뒤엔 셋 다 — 그날 이력이 덮은 종목이 scope 다.
    assert coverage[("D1", window[0].isoformat())][0][1].startswith("LISTED:2:")
    assert coverage[("D1", window[-1].isoformat())][0][1].startswith("LISTED:3:")

    generations = {
        p.name: (p / "CURRENT").read_text()
        for p in (tmp_path / "lake" / "bars" / "market=US" / "tf=D1").iterdir()
    }
    seen.clear()
    assert run(tmp_path, seen, listing) == 0
    assert seen == []  # 진행 파일 — 같은 창은 다시 부르지 않는다
    progress = tmp_path / "state" / "backfill_us_daily"
    (next(progress.iterdir())).unlink()
    assert run(tmp_path, seen, listing) == 0  # 진행이 없어져도 lake 는 멱등
    assert seen  # 호출은 다시 들지만
    assert {
        p.name: (p / "CURRENT").read_text()
        for p in (tmp_path / "lake" / "bars" / "market=US" / "tf=D1").iterdir()
    } == generations  # 새 세대는 없다


def test_a_symbol_with_another_sources_history_keeps_it_untouched(tmp_path: Path) -> None:
    roster(tmp_path, [("AAA", "NASDAQ")])
    window = DAYS[-30:]
    legacy_end = window[19]
    lake = str(tmp_path / "lake")
    # 이관분(수정주가, 다른 원천) — 창 앞 20일. 값은 KIS 원가와 다르다.
    by_month: dict[str, list[date]] = {}
    for d in window[:20]:
        by_month.setdefault(d.strftime("%Y-%m"), []).append(d)
    for days in by_month.values():
        legacy = [
            bars_row(
                instrument_id="AAA",
                market="US",
                ts_ns=session_open_ns("US", d.isoformat()),
                prices={k: Decimal("10.00") for k in ("open", "high", "low", "close")},
                volume=5,
                turnover=None,
                pit_available_at_ns=NOW - 10**15,
                quality="DEGRADED",
                source_id="kis_us_daily_history",
            )
            for d in days
        ]
        stockcore.lake_commit_bars(
            lake, "US", "D1", days[-1].isoformat(), legacy,
            writer_id="test.legacy", source_revisions=["id-scheme:raw", "legacy:fixture"], expected_prev=0,
        )
    seen: list[httpx.Request] = []
    assert run(tmp_path, seen, {"AAA": DAYS}) == 0
    rows = []
    for month in sorted({d.strftime("%Y-%m") for d in window}):
        rows += read(tmp_path, date.fromisoformat(f"{month}-01"))["rows"]
    legacy_rows = [r for r in rows if r["source_id"] == "kis_us_daily_history"]
    fresh = [r for r in rows if r["source_id"] == "kis_overseas_dailyprice"]
    assert len(legacy_rows) == 20 and all(r["close"] == 1000 and r["revision"] == 0 for r in legacy_rows)
    cut = session_open_ns("US", legacy_end.isoformat())
    assert len(fresh) == 10 and all(r["ts_ns"] > cut for r in fresh)


def test_a_class_share_goes_out_as_kis_writes_it_and_comes_back_under_the_master_id(tmp_path: Path) -> None:
    # The master writes BRK.B; KIS answers BRK/B only (2026-10-05 probe). BATS: CBOE is verified on AMS,
    # VXX is not and stays uncalled.
    roster(tmp_path, [("BRK.B", "NYSE"), ("CBOE", "BATS"), ("VXX", "BATS")])
    listing = {"BRK/B": DAYS, "CBOE": DAYS}  # what KIS knows them by
    seen: list[httpx.Request] = []
    assert run(tmp_path, seen, listing) == 0
    assert sorted({(r.url.params["SYMB"], r.url.params["EXCD"]) for r in seen}) == [
        ("BRK/B", "NYS"),
        ("CBOE", "AMS"),
    ]
    rows = []
    for month in sorted({d.strftime("%Y-%m") for d in DAYS[-30:]}):
        rows += read(tmp_path, date.fromisoformat(f"{month}-01"))["rows"]
    assert {r["instrument_id"] for r in rows} == {"BRK.B", "CBOE"}
    assert sum(1 for r in rows if r["instrument_id"] == "BRK.B") == 30
    # The lineage keeps what was sent.
    lineage = [
        line
        for path in (tmp_path / "jobs").glob("*.json")
        for line in json.loads(path.read_text(encoding="utf-8"))["source_revisions"]
    ]
    assert any(":dailyprice:NYS:BRK/B:" in line for line in lineage), lineage[:3]
    assert not any("BRK.B" in line for line in lineage)


def test_first_symbols_all_failing_stop_without_a_commit(tmp_path: Path) -> None:
    roster(tmp_path, [(f"S{i}", "NASDAQ") for i in range(8)])
    seen: list[httpx.Request] = []
    assert run(tmp_path, seen, {}, fail=True) == 2
    assert not (tmp_path / "lake" / "bars").exists()
    assert not (tmp_path / "state" / "backfill_us_daily").exists()


def test_a_provisional_traded_bar_the_final_pass_sees_as_no_trade_is_a_visible_conflict(tmp_path: Path) -> None:
    """The 07:15 pass writes after-hours rows (r0); the 20:20 final pass re-reads the session. When KIS now answers
    the session with its no-trade cell (flat, volume 0) the stored price is kept (`bars.v1` has no price-less
    revision, lead decision 2026-10-07) — but a traded r0 left unconfirmed must not pass as a clean run (it did,
    as `ok:0`, on 2026-10-07). A stored zero-volume row says the same as the source and stays quiet."""
    roster(tmp_path, [("AAA", "NASDAQ"), ("BBB", "NASDAQ")])
    day = DAYS[-1]
    lake = str(tmp_path / "lake")
    provisional = [
        bars_row(
            instrument_id=symbol,
            market="US",
            ts_ns=session_open_ns("US", day.isoformat()),
            prices={k: Decimal("120.5") for k in ("open", "high", "low", "close")},
            volume=volume,
            turnover=None,
            pit_available_at_ns=NOW - 3_600 * 10**9,
            quality="DEGRADED",
            source_id="kis_overseas_dailyprice",
        )
        for symbol, volume in (("AAA", 900), ("BBB", 0))
    ]
    stockcore.lake_commit_bars(
        lake, "US", "D1", day.isoformat(), provisional,
        writer_id="test.provisional", source_revisions=["id-scheme:raw", "provisional:fixture"], expected_prev=0,
    )
    seen: list[httpx.Request] = []
    flat = frozenset({("AAA", day), ("BBB", day)})
    code = run(tmp_path, seen, {"AAA": DAYS, "BBB": DAYS}, extra=["--sessions", "1"], flat=flat)
    assert code == backfill.EXIT_PARTIAL
    (manifest,) = [
        json.loads(p.read_text(encoding="utf-8")) for p in (tmp_path / "jobs").glob("us-daily-backfill-*.json")
    ]
    assert manifest["exit_code"] == backfill.EXIT_PARTIAL
    notes = " ".join(manifest["skipped"])
    assert "체결 없음 충돌 1봉" in notes and f"{day.isoformat()}:AAA" in notes
    assert f"{day.isoformat()}:BBB" not in notes
    after = read(tmp_path, day)
    assert sorted((r["instrument_id"], r["volume"], r["revision"]) for r in after["rows"]) == [
        ("AAA", 900, 0),
        ("BBB", 0, 0),
    ]
    assert bar_coverage_of(after["source_revisions"]).statuses == {}, "no NO_TRADE marker over a stored row"

    # Only the zero-volume row: the source agrees with it — a clean run.
    seen.clear()
    (tmp_path / "jobs").rename(tmp_path / "jobs-first")
    for progress in (tmp_path / "state" / "backfill_us_daily").iterdir():
        progress.unlink()
    assert run(tmp_path, seen, {"AAA": DAYS, "BBB": DAYS}, extra=["--sessions", "1", "--symbols", "BBB"], flat=flat) == 0
