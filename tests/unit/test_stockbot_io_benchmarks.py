"""시장 방향 기준지수(KR `KOSPI` · US `SPY`) 일봉 — `jobs/ingest_benchmarks.py` · `scripts/ops/ingest_daily.py`.

전부 오프라인이다: KIS·KRX 는 `httpx.MockTransport`, lake·state 는 `tmp_path`, 시계와 거래일 표는 주입한다.

고정하는 계약:

* 기준지수는 커밋된 목록(`universe/benchmarks.v1.json`)의 한 종목 — 스캔 유니버스에 없다
* 이력 채움 = `--to` 이하 최근 N 거래일, 페이지를 거슬러(100행) 받고 월 파티션마다 커밋, 날짜마다 coverage 표지
* 재실행 = 새 세대 없음 · 끝 날짜 뒤 행·휴장일 채움(전부 0) 행은 봉이 아니다
* 매일 진입점 = 종목 일봉 뒤에 기준지수 창 전체를 매 실행 다시 받고(같은 값 = 재관측, 다른 값 = revision + 1 —
  애프터마켓 도중 받은 US 잠정값이 확정값으로 정정된다), 기준지수 행은 종목 "있는 날" 판정에 세지 않는다
"""

from __future__ import annotations

import importlib.util
import json
import sys
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

import httpx
import pytest

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import stockcore  # noqa: E402
from stockbot_io.jobs.ingest_benchmarks import main  # noqa: E402
from stockbot_io.normalize.bars import bar_coverage_of, session_open_ns  # noqa: E402
from stockbot_io.normalize.sessions import is_trading_session  # noqa: E402
from stockbot_io.universe import (  # noqa: E402
    UniverseError,
    load_benchmarks,
    load_reference_etfs,
    load_reference_indexes,
    load_universe,
)

QUOTE_ENV = {
    "KIS_QUOTE_APP_KEY": "fictional-app-key",
    "KIS_QUOTE_APP_SECRET": "fictional-app-secret",
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
INDEX_PATH = "/uapi/domestic-stock/v1/quotations/inquire-index-daily-price"
US_PATH = "/uapi/overseas-price/v1/quotations/dailyprice"
#: 2026-09-23 19:00 KST.
KR_NOW = int(datetime(2026, 9, 23, 10, 0, tzinfo=UTC).timestamp()) * 10**9
#: 2026-09-25 17:00 EDT.
US_NOW = int(datetime(2026, 9, 25, 21, 0, tzinfo=UTC).timestamp()) * 10**9


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def weekdays_until(end: date, count: int, *, market: str = "KR") -> list[date]:
    """실제 거래일의 가상 응답 표 — 휴장일에 정상 봉을 발명하지 않는다."""
    out: list[date] = []
    day = end
    while len(out) < count:
        if is_trading_session(market, day.isoformat()):
            out.append(day)
        day -= timedelta(days=1)
    return sorted(out)


def index_row(day: date, *, zero: bool = False) -> dict[str, str]:
    if zero:
        return {
            "stck_bsop_date": day.strftime("%Y%m%d"),
            "bstp_nmix_prpr": "0",
            "bstp_nmix_oprc": "0",
            "bstp_nmix_hgpr": "0",
            "bstp_nmix_lwpr": "0",
            "acml_vol": "0",
            "acml_tr_pbmn": "0",
        }
    base = 2600 + day.toordinal() % 50
    return {
        "stck_bsop_date": day.strftime("%Y%m%d"),
        "bstp_nmix_prpr": f"{base}.12",
        "bstp_nmix_oprc": f"{base - 5}.00",
        "bstp_nmix_hgpr": f"{base + 10}.50",
        "bstp_nmix_lwpr": f"{base - 10}.25",
        "acml_vol": "450123",
        "acml_tr_pbmn": "9000000",
    }


def spy_row(day: date) -> dict[str, str]:
    return {
        "xymd": day.strftime("%Y%m%d"),
        "clos": "658.2100",
        "open": "655.0000",
        "high": "660.0000",
        "low": "654.1000",
        "tvol": "61000000",
        "tamt": "40150000000",
    }


def kis_handler(
    index_days: list[date],
    *,
    zero_days: frozenset[date] = frozenset(),
    spy_days: list[date] | None = None,
    seen: list[httpx.Request] | None = None,
    krx: Any = None,
):
    """토큰 발급 · KIS 업종 일별(끝 날짜 이하 최근 100행, 최신순) · 해외 일봉 · (선택) KRX."""

    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            return httpx.Response(
                200, json={"access_token": "fictional-token", "expires_in": 86_400}
            )
        if seen is not None:
            seen.append(request)
        if path.startswith("/svc/apis/") and krx is not None:
            return krx(request)
        if path == INDEX_PATH:
            end = datetime.strptime(request.url.params["FID_INPUT_DATE_1"], "%Y%m%d").date()
            days = sorted((d for d in index_days if d <= end), reverse=True)[:100]
            rows = [index_row(d, zero=d in zero_days) for d in days]
            return httpx.Response(200, json={"rt_cd": "0", "output1": {}, "output2": rows})
        if path == US_PATH:
            end = datetime.strptime(request.url.params["BYMD"], "%Y%m%d").date()
            days = sorted((d for d in (spy_days or []) if d <= end), reverse=True)[:100]
            return httpx.Response(
                200,
                json={
                    "rt_cd": "0",
                    "output1": {"rsym": "DAMSSPY", "zdiv": "4", "nrec": str(len(days))},
                    "output2": [spy_row(d) for d in days],
                },
            )
        return httpx.Response(404, json={})

    return httpx.Client(transport=httpx.MockTransport(handler))


def kr_argv(tmp_path: Path, *extra: str, to: str = "2026-09-23") -> list[str]:
    return [
        "--market",
        "KR",
        "--to",
        to,
        "--lake-root",
        str(tmp_path / "canonical"),
        "--token-cache-dir",
        str(tmp_path / "state"),
        *extra,
    ]


def all_rows(lake_root: Path, market: str, months: list[str]) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    for month in months:
        rows += stockcore.lake_read_bars(str(lake_root), market, "D1", f"{month}-01")["rows"]
    return rows


# ── 목록 ────────────────────────────────────────────────────────────────────


def test_committed_benchmarks_are_kospi_and_spy_outside_the_scan_universe() -> None:
    benchmarks = load_benchmarks()
    kr, us = benchmarks["KR"], benchmarks["US"]
    assert (kr.instrument_id, kr.source, kr.kis_index_code) == ("KOSPI", "kis_index_daily", "0001")
    assert (us.instrument_id, us.source, us.kis_excd) == ("SPY", "kis_overseas_dailyprice", "AMS")
    # 종목 티커와 겹치지 않는다(KR 종목 = 6자리 숫자) · 기준지수는 스캔 유니버스 밖이다.
    assert not kr.instrument_id.isdigit()
    assert "SPY" not in load_universe().symbols()


# ── 이력 채움 ────────────────────────────────────────────────────────────────


def test_kospi_history_fills_the_requested_sessions_across_months(tmp_path: Path) -> None:
    end = date(2026, 9, 23)
    days = weekdays_until(end + timedelta(days=5), 260)  # 원천 표에는 끝 날짜 뒤 날도 있다
    holiday = date(2026, 9, 17)  # 휴장일 채움(전부 0) — 봉이 아니다
    seen: list[httpx.Request] = []
    with kis_handler(days, zero_days=frozenset({holiday}), seen=seen) as client:
        code = main(
            kr_argv(tmp_path, "--history-sessions", "210"),
            client=client,
            now_ns=Clock(KR_NOW),
            environ=QUOTE_ENV,
            sleep=lambda _s: None,
        )
    assert code == 0
    # 100행 페이지를 거슬러 세 장(100 + 100 + 10 이상), 커서 = 앞 페이지의 가장 오래된 날 - 1일.
    cursors = [r.url.params["FID_INPUT_DATE_1"] for r in seen]
    assert cursors[0] == "20260923" and len(cursors) == 3
    assert all(r.url.params["FID_INPUT_ISCD"] == "0001" for r in seen)
    assert all(r.headers["tr_id"] == "FHPUP02120000" for r in seen)

    lake_root = tmp_path / "canonical"
    expected_days = [d for d in days if d <= end and d != holiday][-210:]
    months = sorted({d.strftime("%Y-%m") for d in expected_days})
    rows = all_rows(lake_root, "KR", months)
    got = sorted(r["ts_ns"] for r in rows)
    assert got == [session_open_ns("KR", d.isoformat()) for d in expected_days]
    sample = rows[0]
    assert sample["instrument_id"] == "KOSPI" and sample["source_id"] == "kis_index_daily"
    assert sample["price_scale"] == 2 and sample["turnover"] is None
    assert sample["quality"] == "HEALTHY" and sample["volume"] == 450_123
    # 날짜마다 coverage 표지가 같은 커밋에 있다.
    september = stockcore.lake_read_bars(str(lake_root), "KR", "D1", "2026-09-01")
    covered = bar_coverage_of(september["source_revisions"]).coverage
    assert ("D1", "2026-09-23") in covered and ("D1", "2026-09-17") not in covered
    ((source, scope),) = covered[("D1", "2026-09-23")]
    assert source == "kis_index_daily" and scope.startswith("LISTED:1:")

    # 매일 갱신(작은 N)으로 다시 돌려도 새 세대는 없다.
    generations = {
        m: stockcore.lake_current_generation(str(lake_root), "bars", f"market=KR/tf=D1/period={m}")
        for m in months
    }
    with kis_handler(days, zero_days=frozenset({holiday})) as client:
        assert (
            main(
                kr_argv(tmp_path, "--history-sessions", "5"),
                client=client,
                now_ns=Clock(KR_NOW + 10**12),
                environ=QUOTE_ENV,
                sleep=lambda _s: None,
            )
            == 0
        )
    for month, generation in generations.items():
        partition = f"market=KR/tf=D1/period={month}"
        assert stockcore.lake_current_generation(str(lake_root), "bars", partition) == generation


def test_spy_history_uses_ams_and_raw_prices(tmp_path: Path) -> None:
    days = weekdays_until(date(2026, 9, 25), 30, market="US")
    seen: list[httpx.Request] = []
    with kis_handler([], spy_days=days, seen=seen) as client:
        code = main(
            [
                "--market",
                "US",
                "--to",
                "2026-09-25",
                "--lake-root",
                str(tmp_path / "canonical"),
                "--token-cache-dir",
                str(tmp_path / "state"),
                "--history-sessions",
                "260",
            ],
            client=client,
            now_ns=Clock(US_NOW),
            environ=QUOTE_ENV,
            sleep=lambda _s: None,
        )
    assert code == 0
    (request,) = seen  # 30행 < 100 — 이력의 끝이므로 한 장
    assert (request.url.params["EXCD"], request.url.params["SYMB"]) == ("AMS", "SPY")
    assert request.url.params["MODP"] == "0"
    rows = all_rows(tmp_path / "canonical", "US", ["2026-08", "2026-09"])
    assert len(rows) == 30 and {r["instrument_id"] for r in rows} == {"SPY"}
    assert rows[-1]["ts_ns"] == session_open_ns("US", "2026-09-25")  # 09:30 America/New_York
    assert rows[-1]["close"] == 6_582_100 and rows[-1]["price_scale"] == 4


def test_a_session_that_has_not_closed_is_not_fetched(tmp_path: Path) -> None:
    seen: list[httpx.Request] = []
    before_close = int(datetime(2026, 9, 23, 5, 0, tzinfo=UTC).timestamp()) * 10**9  # 14:00 KST
    with kis_handler(weekdays_until(date(2026, 9, 23), 10), seen=seen) as client:
        code = main(kr_argv(tmp_path), client=client, now_ns=Clock(before_close), environ=QUOTE_ENV)
    assert code == 2 and seen == []


def test_a_kr_index_day_is_not_fetched_before_its_1830_final_close(tmp_path: Path) -> None:
    """SB-66: KIS's KR index daily answers the pre-auction value until 18:30 KST — not taken before then."""
    seen: list[httpx.Request] = []
    at_17 = int(datetime(2026, 9, 23, 8, 0, tzinfo=UTC).timestamp()) * 10**9  # 17:00 KST
    with kis_handler(weekdays_until(date(2026, 9, 23), 10), seen=seen) as client:
        code = main(kr_argv(tmp_path), client=client, now_ns=Clock(at_17), environ=QUOTE_ENV)
    assert code == 2 and seen == []
    at_1830 = int(datetime(2026, 9, 23, 9, 30, tzinfo=UTC).timestamp()) * 10**9  # 18:30 KST
    with kis_handler(weekdays_until(date(2026, 9, 23), 10), seen=seen) as client:
        code = main(kr_argv(tmp_path), client=client, now_ns=Clock(at_1830), environ=QUOTE_ENV)
    assert code == 0 and seen


def test_a_wrong_venue_answering_empty_prices_fails_the_run(tmp_path: Path) -> None:
    """거래소 코드가 틀리면 KIS 는 성공 + 빈 문자열을 준다 — 0 이나 결손으로 접지 않고 실패한다."""

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86_400})
        empty = dict.fromkeys(("clos", "open", "high", "low", "tvol", "tamt"), "")
        return httpx.Response(
            200, json={"rt_cd": "0", "output1": {}, "output2": [{"xymd": "20260925", **empty}]}
        )

    with httpx.Client(transport=httpx.MockTransport(handler)) as client:
        code = main(
            [
                "--market",
                "US",
                "--to",
                "2026-09-25",
                "--lake-root",
                str(tmp_path / "canonical"),
                "--token-cache-dir",
                str(tmp_path / "state"),
            ],
            client=client,
            now_ns=Clock(US_NOW),
            environ=QUOTE_ENV,
        )
    assert code == 2
    assert not (tmp_path / "canonical").exists()


# ── 매일 진입점 ──────────────────────────────────────────────────────────────


def _load_script():
    spec = importlib.util.spec_from_file_location(
        "ingest_daily_bench_under_test", _REPO / "scripts" / "ops" / "ingest_daily.py"
    )
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


ingest_daily = _load_script()
KR_DAYS = [date(2026, 9, 22), date(2026, 9, 23)]


def index_calls(seen: list[httpx.Request], iscd: str = "0001") -> list[httpx.Request]:
    """The KIS index-daily calls of one index (``0001`` KOSPI, the direction benchmark; ``1001``
    KOSDAQ, SB-56's board index taken by the same daily run)."""
    return [
        r for r in seen if r.url.path == INDEX_PATH and r.url.params["FID_INPUT_ISCD"] == iscd
    ]


def kr_sessions(market: str, start: date, end: date) -> list[tuple[date, int]]:
    close = lambda d: int(datetime(d.year, d.month, d.day, 6, 30, tzinfo=UTC).timestamp()) * 10**9  # noqa: E731
    return [(d, close(d)) for d in KR_DAYS if start <= d <= end]


def krx_boards(request: httpx.Request) -> httpx.Response:
    """Both boards answer (one board empty is a partial day without coverage, review E4-1)."""
    bas_dd = request.url.params["basDd"]
    code = "005930" if request.url.path.endswith("stk_bydd_trd") else "035720"
    rows = [
        {
            "BAS_DD": bas_dd,
            "ISU_CD": code,
            "TDD_OPNPRC": "100",
            "TDD_HGPRC": "110",
            "TDD_LWPRC": "90",
            "TDD_CLSPRC": "105",
            "ACC_TRDVOL": "10",
            "ACC_TRDVAL": "1000",
        }
    ]
    return httpx.Response(200, json={"OutBlock_1": rows})


def test_daily_run_keeps_kospi_fresh_without_it_counting_as_a_stock_day(tmp_path: Path) -> None:
    index_days = weekdays_until(date(2026, 9, 23), 40)
    env = {**QUOTE_ENV, "KRX_TEST_KEY": "fictional-krx-key"}
    argv = [
        "--market",
        "KR",
        "--lake-root",
        str(tmp_path / "canonical"),
        "--state-dir",
        str(tmp_path / "state"),
        "--api-key-env",
        "KRX_TEST_KEY",
    ]
    clock = Clock(KR_NOW)
    run = {"now_ns": clock, "environ": env, "sessions": kr_sessions, "sleep": lambda _s: None}

    # 기준지수만 먼저 들어간 lake — 그 날들이 종목 일봉 "있는 날"이 되면 안 된다.
    with kis_handler(index_days) as client:
        assert (
            main(
                kr_argv(tmp_path, "--history-sessions", "30"),
                client=client,
                **{k: run[k] for k in ("now_ns", "environ", "sleep")},
            )
            == 0
        )

    seen: list[httpx.Request] = []
    with kis_handler(index_days, seen=seen, krx=krx_boards) as client:
        assert ingest_daily.main(argv, client=client, **run) == 0
    paths = [r.url.path for r in seen]
    assert any(p.startswith("/svc/apis/") for p in paths), "종목 일봉은 여전히 받는다"
    (window_call,) = index_calls(seen)
    assert window_call.url.params["FID_INPUT_DATE_1"] == "20260923", "있는 날도 창을 다시 받는다(정정 기록)"
    rows = stockcore.lake_read_bars(str(tmp_path / "canonical"), "KR", "D1", "2026-09-23")["rows"]
    day = session_open_ns("KR", "2026-09-23")
    # SB-56: the KOSDAQ board's own index comes with the same run.
    assert {r["instrument_id"] for r in rows if r["ts_ns"] == day} == {
        "005930",
        "035720",
        "KOSPI",
        "KOSDAQ",
    }
    assert {r["revision"] for r in rows if r["instrument_id"] == "KOSPI"} == {0}, "같은 값 = 재관측"

    # 새 거래일이 오면 기준지수도 그날만큼 받는다.
    KR_DAYS.append(date(2026, 9, 28))
    try:
        later = [*index_days, date(2026, 9, 28)]
        seen.clear()
        run["now_ns"] = Clock(KR_NOW + 5 * 86_400 * 10**9)
        with kis_handler(later, seen=seen, krx=krx_boards) as client:
            assert ingest_daily.main(argv, client=client, **run) == 0
        (index_call,) = index_calls(seen)
        assert index_call.url.params["FID_INPUT_DATE_1"] == "20260928"
        rows = stockcore.lake_read_bars(str(tmp_path / "canonical"), "KR", "D1", "2026-09-28")[
            "rows"
        ]
        assert session_open_ns("KR", "2026-09-28") in {
            r["ts_ns"] for r in rows if r["instrument_id"] == "KOSPI"
        }
    finally:
        KR_DAYS.pop()
    log = next((tmp_path / "state" / "logs" / "ingest_daily").glob("KR-*.log")).read_text(
        encoding="utf-8"
    )
    assert "fictional-app-secret" not in log and json.dumps(env) not in log


def test_daily_run_takes_a_kr_index_day_only_once_it_is_final(tmp_path: Path) -> None:
    """SB-66: a 17:00 KST run re-reads the KOSPI window only through the day before (the day's value is the
    pre-auction one); the 19:00 run takes the day."""
    index_days = weekdays_until(date(2026, 9, 23), 40)
    env = {**QUOTE_ENV, "KRX_TEST_KEY": "fictional-krx-key"}
    argv = [
        "--market",
        "KR",
        "--lake-root",
        str(tmp_path / "canonical"),
        "--state-dir",
        str(tmp_path / "state"),
        "--api-key-env",
        "KRX_TEST_KEY",
    ]
    at_17 = int(datetime(2026, 9, 23, 8, 0, tzinfo=UTC).timestamp()) * 10**9  # 17:00 KST
    run = {"now_ns": Clock(at_17), "environ": env, "sessions": kr_sessions, "sleep": lambda _s: None}
    with kis_handler(index_days) as client:
        assert (
            main(
                kr_argv(tmp_path, "--history-sessions", "30", to="2026-09-22"),
                client=client,
                **{k: run[k] for k in ("now_ns", "environ", "sleep")},
            )
            == 0
        )

    seen: list[httpx.Request] = []
    with kis_handler(index_days, seen=seen, krx=krx_boards) as client:
        assert ingest_daily.main(argv, client=client, **run) == 0
    (call,) = index_calls(seen)
    assert call.url.params["FID_INPUT_DATE_1"] == "20260922", "the day is not final at 17:00"
    assert [r.url.params["FID_INPUT_DATE_1"] for r in index_calls(seen, "1001")] in (
        [],
        ["20260922"],
    ), "SB-56's KOSDAQ board index follows the same 18:30 rule"
    day = session_open_ns("KR", "2026-09-23")
    rows = stockcore.lake_read_bars(str(tmp_path / "canonical"), "KR", "D1", "2026-09-23")["rows"]
    assert not [r for r in rows if r["instrument_id"] == "KOSPI" and r["ts_ns"] == day]

    seen.clear()
    run["now_ns"] = Clock(KR_NOW)  # 19:00 KST
    with kis_handler(index_days, seen=seen, krx=krx_boards) as client:
        assert ingest_daily.main(argv, client=client, **run) == 0
    (call,) = index_calls(seen)
    assert call.url.params["FID_INPUT_DATE_1"] == "20260923"
    rows = stockcore.lake_read_bars(str(tmp_path / "canonical"), "KR", "D1", "2026-09-23")["rows"]
    assert [r for r in rows if r["instrument_id"] == "KOSPI" and r["ts_ns"] == day]


def test_daily_run_backfills_benchmark_history_once_when_the_gate_window_is_short(
    tmp_path: Path,
) -> None:
    """첫 가동(기준지수 이력 없음)이면 창이 아니라 게이트 이력 전체를 한 번 받고, 다음 실행은 부르지 않는다."""
    table = weekdays_until(date(2026, 9, 23), 60)

    def weekday_sessions(market: str, start: date, end: date) -> list[tuple[date, int]]:
        close = lambda d: int(datetime(d.year, d.month, d.day, 6, 30, tzinfo=UTC).timestamp()) * 10**9  # noqa: E731
        return [(d, close(d)) for d in table if start <= d <= end]

    argv = [
        "--market",
        "KR",
        "--lake-root",
        str(tmp_path / "canonical"),
        "--state-dir",
        str(tmp_path / "state"),
        "--api-key-env",
        "KRX_TEST_KEY",
        "--benchmark-history-sessions",
        "30",
    ]
    env = {**QUOTE_ENV, "KRX_TEST_KEY": "fictional-krx-key"}
    run = {"now_ns": Clock(KR_NOW), "environ": env, "sessions": weekday_sessions, "sleep": lambda _s: None}
    seen: list[httpx.Request] = []
    with kis_handler(table, seen=seen, krx=krx_boards) as client:
        assert ingest_daily.main(argv, client=client, **run) == 0
    assert index_calls(seen), "이력이 짧으면 기준지수 이력을 받는다"
    first = weekday_sessions("KR", date(2026, 1, 1), date(2026, 9, 23))[-30][0]
    rows = stockcore.lake_read_bars(str(tmp_path / "canonical"), "KR", "D1", first.isoformat())["rows"]
    assert session_open_ns("KR", first.isoformat()) in {
        r["ts_ns"] for r in rows if r["instrument_id"] == "KOSPI"
    }

    partition = "market=KR/tf=D1/period=2026-09"
    before = stockcore.lake_current_generation(str(tmp_path / "canonical"), "bars", partition)
    seen.clear()
    run["now_ns"] = Clock(KR_NOW)
    with kis_handler(table, seen=seen, krx=krx_boards) as client:
        assert ingest_daily.main(argv, client=client, **run) == 0
    assert len(index_calls(seen)) == 1, "이력이 차면 창만 다시 받는다"
    log = next((tmp_path / "state" / "logs" / "ingest_daily").glob("KR-*.log")).read_text(encoding="utf-8")
    assert log.count("기준지수 KOSPI 이력이") == 1, "KOSPI's history is loaded once"
    assert stockcore.lake_current_generation(str(tmp_path / "canonical"), "bars", partition) == before


def test_reference_etfs_are_qqq_and_the_sector_spdrs_observe_only() -> None:
    etfs = load_reference_etfs()
    assert set(etfs) == {"QQQ", "XLK", "XLC", "XLY", "XLF", "XLV", "XLI", "XLE", "XLP", "XLU", "XLRE", "XLB"}
    assert etfs["QQQ"].kis_excd == "NAS" and {e.kis_excd for s, e in etfs.items() if s != "QQQ"} == {"AMS"}
    assert all(e.source == "kis_overseas_dailyprice" and e.market == "US" for e in etfs.values())
    # Context, never the market benchmark or the scan universe.
    assert load_benchmarks()["US"].instrument_id == "SPY"
    assert not set(etfs) & {m.instrument_id for m in load_universe().members}


def test_a_reference_list_with_an_unknown_role_or_venue_is_refused(tmp_path: Path) -> None:
    doc = {"schema": "stockbot_reference_etfs.v1", "market": "US", "source": "kis_overseas_dailyprice",
           "etfs": [{"instrument_id": "QQQ", "kis_excd": "NAS", "role": "TRADE_ME"}]}
    path = tmp_path / "etfs.json"
    path.write_text(json.dumps(doc), encoding="utf-8")
    with pytest.raises(UniverseError, match="role"):
        load_reference_etfs(path)
    doc["etfs"][0].update(role="SECTOR_OBSERVED", kis_excd="XNAS")
    path.write_text(json.dumps(doc), encoding="utf-8")
    with pytest.raises(UniverseError, match="kis_excd"):
        load_reference_etfs(path)


def test_kr_sector_indexes_are_the_46_kis_industry_indexes_of_both_boards() -> None:
    """정민님 결정 12(2026-10-13): KR 아틀라스 섹터 → 그 보드의 KIS 업종지수 — id 는 KRIDX + 업종 코드."""
    indexes = load_reference_indexes()
    assert len(indexes) == 46
    assert indexes["KRIDX0013"].kis_index_code == "0013" and indexes["KRIDX1028"].kis_index_code == "1028"
    assert all(i.market == "KR" and i.source == "kis_index_daily" and i.kis_excd is None for i in indexes.values())
    assert sum(1 for code in indexes if code[5] == "0") == 24  # 코스피 00xx · 코스닥 10xx 22
    # 맥락이지 기준지수·유니버스가 아니다.
    assert load_benchmarks()["KR"].instrument_id == "KOSPI"
    assert not set(indexes) & {m.instrument_id for m in load_universe().members}


def test_a_kr_index_list_whose_id_or_board_disagrees_with_its_code_is_refused(tmp_path: Path) -> None:
    doc = {"schema": "stockbot_reference_indexes.v1", "market": "KR", "source": "kis_index_daily",
           "indexes": [{"instrument_id": "KRIDX0013", "kis_index_code": "0013", "board": "KOSDAQ"}]}
    path = tmp_path / "indexes.json"
    path.write_text(json.dumps(doc), encoding="utf-8")
    with pytest.raises(UniverseError, match="board"):
        load_reference_indexes(path)
    doc["indexes"][0].update(board="KOSPI", instrument_id="KRIDX13")
    path.write_text(json.dumps(doc), encoding="utf-8")
    with pytest.raises(UniverseError, match="instrument_id"):
        load_reference_indexes(path)


def test_a_kr_sector_index_history_is_fetched_on_its_industry_code_like_kospi(tmp_path: Path) -> None:
    days = weekdays_until(date(2026, 9, 23), 30)
    seen: list[httpx.Request] = []
    with kis_handler(days, seen=seen) as client:
        code = main(
            kr_argv(tmp_path, "--reference-index", "KRIDX1028", "--history-sessions", "30"),
            client=client,
            now_ns=Clock(KR_NOW),
            environ=QUOTE_ENV,
            sleep=lambda _s: None,
        )
    assert code == 0
    assert seen and all(r.url.params["FID_INPUT_ISCD"] == "1028" for r in seen)
    rows = all_rows(tmp_path / "canonical", "KR", ["2026-08", "2026-09"])
    assert len(rows) == 30 and {r["instrument_id"] for r in rows} == {"KRIDX1028"}
    assert {r["source_id"] for r in rows} == {"kis_index_daily"}
    # --reference-index is KR only, and not with the KRX backfill source (KOSPI only).
    for argv in (
        ["--market", "US", "--reference-index", "KRIDX1028", "--to", "2026-09-23"],
        kr_argv(tmp_path, "--reference-index", "KRIDX1028", "--source", "krx_openapi"),
    ):
        if "--lake-root" not in argv:
            argv += ["--lake-root", str(tmp_path / "x"), "--token-cache-dir", str(tmp_path / "s")]
        assert main(argv, environ=QUOTE_ENV) == 2


def test_qqq_history_is_fetched_on_nas_like_spy(tmp_path: Path) -> None:
    days = weekdays_until(date(2026, 9, 25), 30, market="US")
    seen: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "fictional-token", "expires_in": 86_400})
        seen.append(request)
        end = datetime.strptime(request.url.params["BYMD"], "%Y%m%d").date()
        rows = sorted((d for d in days if d <= end), reverse=True)[:100]
        return httpx.Response(200, json={"rt_cd": "0", "output1": {"rsym": "DNASQQQ", "zdiv": "4", "nrec": str(len(rows))},
                                         "output2": [spy_row(d) for d in rows]})

    with httpx.Client(transport=httpx.MockTransport(handler)) as client:
        code = main(
            ["--market", "US", "--reference-etf", "QQQ", "--to", "2026-09-25", "--lake-root", str(tmp_path / "canonical"),
             "--token-cache-dir", str(tmp_path / "state"), "--history-sessions", "260"],
            client=client, now_ns=Clock(US_NOW), environ=QUOTE_ENV, sleep=lambda _s: None,
        )
    assert code == 0
    (request,) = seen
    assert (request.url.params["EXCD"], request.url.params["SYMB"]) == ("NAS", "QQQ")
    rows = all_rows(tmp_path / "canonical", "US", ["2026-08", "2026-09"])
    assert len(rows) == 30 and {r["instrument_id"] for r in rows} == {"QQQ"}
    # --reference-etf is US only.
    assert main(["--market", "KR", "--reference-etf", "QQQ", "--to", "2026-09-25", "--lake-root", str(tmp_path / "x"),
                 "--token-cache-dir", str(tmp_path / "s")], environ=QUOTE_ENV) == 2


def test_daily_us_run_records_the_final_spy_bar_as_a_revision_of_the_after_hours_one(tmp_path: Path) -> None:
    """07:00 KST = ET 18:00: the SPY bar of the last session is an after-hours running total (r0). Every run
    re-fetches the benchmark window, so the later final value lands as revision 1 (the first row stays); an
    unchanged re-fetch is a re-observation (no generation). The stock days already present are not called."""
    us_days = [date(2026, 9, 23), date(2026, 9, 24), date(2026, 9, 25)]

    def us_sessions(market: str, start: date, end: date) -> list[tuple[date, int]]:
        close = lambda d: int(datetime(d.year, d.month, d.day, 20, 0, tzinfo=UTC).timestamp()) * 10**9  # noqa: E731
        return [(d, close(d)) for d in us_days if start <= d <= end]

    universe = tmp_path / "universe.json"
    universe.write_text(json.dumps({
        "schema": "stockbot_universe.v1", "universe_id": "US_TEST", "version": "1.0.0", "market": "US",
        "id_scheme": "raw", "members": [{"instrument_id": "AAPL", "symbol": "AAPL", "kis_excd": "NAS"}],
    }), encoding="utf-8")
    # The stock step writes only what the master roster carries on the same venue (`ingest_daily` US).
    (tmp_path / "state").mkdir(parents=True, exist_ok=True)
    (tmp_path / "state" / "us_universe_master.json").write_text(json.dumps({
        "schema_version": "us_universe_master.v1", "source_date": "20260924",
        "symbols": [{"symbol": "AAPL", "exchange": "NASDAQ", "name": "AAPL"}],
    }), encoding="utf-8")
    provisional = {"clos": "657.0000", "tvol": "25900000", "tamt": "17000000000"}
    final = {"clos": "658.2100", "tvol": "61000000", "tamt": "40150000000"}

    def client_for(last: dict[str, str], seen: list[httpx.Request]) -> httpx.Client:
        def handler(request: httpx.Request) -> httpx.Response:
            if request.url.path == "/oauth2/tokenP":
                return httpx.Response(200, json={"access_token": "fictional-token", "expires_in": 86_400})
            seen.append(request)
            symbol = request.url.params["SYMB"]
            end = datetime.strptime(request.url.params["BYMD"], "%Y%m%d").date()
            days = sorted((d for d in us_days if d <= end), reverse=True)
            rows = [{**spy_row(d), **(last if d == us_days[-1] else {})} for d in days]
            if symbol == "AAPL":
                rows = [{**spy_row(d), "clos": "228.4400", "open": "227.5200", "high": "229.1000", "low": "226.8000"}
                        for d in days]
            excd = request.url.params["EXCD"]
            return httpx.Response(200, json={"rt_cd": "0", "msg_cd": "MCA00000",
                                             "output1": {"rsym": f"D{excd}{symbol}", "zdiv": "4", "nrec": str(len(rows))},
                                             "output2": rows})
        return httpx.Client(transport=httpx.MockTransport(handler))

    lake_root = tmp_path / "canonical"
    argv = ["--market", "US", "--lake-root", str(lake_root), "--state-dir", str(tmp_path / "state"),
            "--universe", str(universe), "--catch-up", "3", "--benchmark-history-sessions", "0"]
    partition = "market=US/tf=D1/period=2026-09"
    last_open = session_open_ns("US", "2026-09-25")

    def spy_last() -> list[tuple[int, int, int]]:
        rows = stockcore.lake_read_bars(str(lake_root), "US", "D1", "2026-09-25")["rows"]
        return sorted((r["revision"], r["close"], r["volume"]) for r in rows
                      if r["instrument_id"] == "SPY" and r["ts_ns"] == last_open)

    seen: list[httpx.Request] = []
    run = {"environ": QUOTE_ENV, "sessions": us_sessions, "sleep": lambda _s: None}
    with client_for(provisional, seen) as client:
        assert ingest_daily.main(argv, client=client, now_ns=Clock(US_NOW), **run) == 0
    assert spy_last() == [(0, 6_570_000, 25_900_000)]

    seen.clear()
    later = US_NOW + 15 * 3_600 * 10**9  # 20:20 KST = ET 07:20 the next morning
    with client_for(final, seen) as client:
        assert ingest_daily.main(argv, client=client, now_ns=Clock(later), **run) == 0
    assert [r.url.params["SYMB"] for r in seen] == ["SPY"], "stock days already present are not called"
    assert seen[0].url.params["BYMD"] == "20260925"
    assert spy_last() == [(0, 6_570_000, 25_900_000), (1, 6_582_100, 61_000_000)]
    # The after-hours row is provisional (DEGRADED, received before close + 15 h); the final one HEALTHY —
    # the runner reads the session from revision 1 on (`lake_daily.rs` "A provisional row").
    qualities = sorted(
        (r["revision"], r["quality"])
        for r in stockcore.lake_read_bars(str(lake_root), "US", "D1", "2026-09-25")["rows"]
        if r["instrument_id"] == "SPY" and r["ts_ns"] == last_open
    )
    assert qualities == [(0, "DEGRADED"), (1, "HEALTHY")]
    revised = stockcore.lake_current_generation(str(lake_root), "bars", partition)

    seen.clear()
    with client_for(final, seen) as client:
        assert ingest_daily.main(argv, client=client, now_ns=Clock(later + 60 * 10**9), **run) == 0
    assert [r.url.params["SYMB"] for r in seen] == ["SPY"]
    assert stockcore.lake_current_generation(str(lake_root), "bars", partition) == revised, "same value = no generation"
    assert len(spy_last()) == 2
