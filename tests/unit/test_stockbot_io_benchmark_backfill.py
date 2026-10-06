"""기준지수 일봉 백필(`jobs/ingest_benchmarks.py --from`) — KR KOSPI 는 KRX 지수 일별시세, US SPY 는 KIS.

전부 오프라인이다: KIS·KRX 는 `httpx.MockTransport`, lake 는 `tmp_path`, 시계는 주입한다.

고정하는 계약:

* 범위 = 거래소 달력의 ``--from``..``--to`` 거래일. 다른 원천이 이미 커밋한 날은 요청하지 않는다
  (두 원천 중 하나를 고르지 않는다) · 같은 원천의 날은 다시 받아 revision 규칙에 맡긴다
* 재실행 = 새 세대 없음(멱등) · 범위의 거래일을 원천이 하나라도 안 주면 커밋 0, 종료코드 2
* 세션 표지 = 커밋된 세대의 그날 봉 라벨을 따른다(특수 개장일의 이관 이력 09:00). 갈렸으면 거래소 달력 개장이
  그중 하나일 때 그 라벨(이력은 그대로), 아니면 거부
* KRX 원천은 KR KOSPI 만, 키는 이름으로만(``--env-file`` 에서 그 이름 하나)
"""

from __future__ import annotations

import sys
from datetime import UTC, date, datetime
from decimal import Decimal
from pathlib import Path
from typing import Any

import httpx

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import stockcore  # noqa: E402
from stockbot_io.jobs.ingest_benchmarks import main  # noqa: E402
from stockbot_io.normalize.bars import bar_coverage_of, bars_row, session_open_ns  # noqa: E402
from stockbot_io.normalize.sessions import exchange_sessions  # noqa: E402

QUOTE_ENV = {
    "KIS_QUOTE_APP_KEY": "fictional-app-key",
    "KIS_QUOTE_APP_SECRET": "fictional-app-secret",
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
KRX_ENV = {"KRX_OPENAPI_KEY": "fictional-krx-key"}
INDEX_PATH = "/uapi/domestic-stock/v1/quotations/inquire-index-daily-price"
US_PATH = "/uapi/overseas-price/v1/quotations/dailyprice"
KRX_PATH = "/svc/apis/idx/kospi_dd_trd"
#: 2025-01-10 19:00 KST — the KR range below has closed.
KR_NOW = int(datetime(2025, 1, 10, 10, 0, tzinfo=UTC).timestamp()) * 10**9
#: 2025-01-10 17:00 EST.
US_NOW = int(datetime(2025, 1, 10, 22, 0, tzinfo=UTC).timestamp()) * 10**9
HOUR_NS = 3_600 * 10**9


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def sessions(market: str, first: str, last: str) -> list[date]:
    return [
        d for d, _ in exchange_sessions(market, date.fromisoformat(first), date.fromisoformat(last))
    ]


def kospi(day: date) -> str:
    return f"{2500 + day.toordinal() % 40}.17"


def kis_index_row(day: date) -> dict[str, str]:
    close = kospi(day)
    return {
        "stck_bsop_date": day.strftime("%Y%m%d"),
        "bstp_nmix_prpr": close,
        "bstp_nmix_oprc": close,
        "bstp_nmix_hgpr": f"{Decimal(close) + 10}",
        "bstp_nmix_lwpr": f"{Decimal(close) - 10}",
        "acml_vol": "450123",
        "acml_tr_pbmn": "9000000",
    }


def krx_rows(day: date, *, drop: bool = False) -> list[dict[str, str]]:
    close = kospi(day)
    other = {
        "IDX_NM": "코스피 200",
        "BAS_DD": day.strftime("%Y%m%d"),
        "OPNPRC_IDX": "340.10",
        "HGPRC_IDX": "341.00",
        "LWPRC_IDX": "339.00",
        "CLSPRC_IDX": "340.50",
        "ACC_TRDVOL": "100",
        "ACC_TRDVAL": "1000",
    }
    if drop:
        return [other]
    return [
        other,
        {
            "IDX_NM": "코스피",
            "BAS_DD": day.strftime("%Y%m%d"),
            "OPNPRC_IDX": close,
            "HGPRC_IDX": f"{Decimal(close) + 10}",
            "LWPRC_IDX": f"{Decimal(close) - 10}",
            "CLSPRC_IDX": close,
            "ACC_TRDVOL": "512,345,678",
            "ACC_TRDVAL": "9,876,543,210,000",
        },
    ]


def spy_row(day: date, close: str = "590.2500") -> dict[str, str]:
    return {
        "xymd": day.strftime("%Y%m%d"),
        "clos": close,
        "open": "588.0000",
        "high": "595.0000",
        "low": "585.0000",
        "tvol": "61000000",
        "tamt": "40150000000",
    }


def handler(
    *,
    index_days: list[date] = (),  # type: ignore[assignment]
    krx_days: set[date] | None = None,
    krx_drop: frozenset[date] = frozenset(),
    spy_days: list[date] = (),  # type: ignore[assignment]
    spy_close: dict[date, str] | None = None,
    seen: list[httpx.Request] | None = None,
) -> httpx.Client:
    def respond(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            return httpx.Response(
                200, json={"access_token": "fictional-token", "expires_in": 86_400}
            )
        if seen is not None:
            seen.append(request)
        if path == KRX_PATH:
            assert request.headers["AUTH_KEY"] == KRX_ENV["KRX_OPENAPI_KEY"]
            day = datetime.strptime(request.url.params["basDd"], "%Y%m%d").date()
            if krx_days is not None and day not in krx_days:
                return httpx.Response(200, json={"OutBlock_1": []})
            return httpx.Response(200, json={"OutBlock_1": krx_rows(day, drop=day in krx_drop)})
        if path == INDEX_PATH:
            end = datetime.strptime(request.url.params["FID_INPUT_DATE_1"], "%Y%m%d").date()
            days = sorted((d for d in index_days if d <= end), reverse=True)[:100]
            return httpx.Response(
                200, json={"rt_cd": "0", "output1": {}, "output2": [kis_index_row(d) for d in days]}
            )
        if path == US_PATH:
            end = datetime.strptime(request.url.params["BYMD"], "%Y%m%d").date()
            days = sorted((d for d in spy_days if d <= end), reverse=True)[:100]
            closes = spy_close or {}
            return httpx.Response(
                200,
                json={
                    "rt_cd": "0",
                    "output1": {"rsym": "DAMSSPY", "zdiv": "4", "nrec": str(len(days))},
                    "output2": [spy_row(d, closes.get(d, "590.2500")) for d in days],
                },
            )
        return httpx.Response(404, json={})

    return httpx.Client(transport=httpx.MockTransport(respond))


def argv(tmp_path: Path, market: str, to: str, *extra: str) -> list[str]:
    return [
        "--market",
        market,
        "--to",
        to,
        "--lake-root",
        str(tmp_path / "canonical"),
        "--token-cache-dir",
        str(tmp_path / "state"),
        "--no-gc",
        *extra,
    ]


def rows_of(
    lake_root: Path, market: str, months: list[str], instrument: str
) -> list[dict[str, Any]]:
    out: list[dict[str, Any]] = []
    for month in months:
        partition = f"market={market}/tf=D1/period={month}"
        if stockcore.lake_current_generation(str(lake_root), "bars", partition) is None:
            continue
        out += [
            r
            for r in stockcore.lake_read_bars(str(lake_root), market, "D1", f"{month}-01")["rows"]
            if r["instrument_id"] == instrument
        ]
    return sorted(out, key=lambda r: (r["ts_ns"], r["revision"]))


def generations(lake_root: Path, market: str, months: list[str]) -> dict[str, int | None]:
    return {
        m: stockcore.lake_current_generation(
            str(lake_root), "bars", f"market={market}/tf=D1/period={m}"
        )
        for m in months
    }


def seed_stock(lake_root: Path, day: str, ts_ns: int, symbol: str = "005930") -> None:
    """한 종목의 봉 하나를 그 달 파티션에 커밋한다(이관 이력처럼 라벨을 정해서)."""
    row = bars_row(
        instrument_id=symbol,
        market="KR",
        ts_ns=ts_ns,
        prices={k: Decimal("50000") for k in ("open", "high", "low", "close")},
        volume=1000,
        turnover=50_000_000,
        pit_available_at_ns=ts_ns + 10 * HOUR_NS,
        quality="HEALTHY",
        source_id="kis_daily_history",
    )
    partition = f"market=KR/tf=D1/period={day[:7]}"
    current = stockcore.lake_current_generation(str(lake_root), "bars", partition)
    rows = [row]
    lineage = {"id-scheme:raw", f"seed:{day}:{symbol}"}
    if current is not None:
        committed = stockcore.lake_read_bars(str(lake_root), "KR", "D1", day)
        rows = committed["rows"] + rows
        lineage |= set(committed["source_revisions"])
    stockcore.lake_commit_bars(
        str(lake_root),
        "KR",
        "D1",
        day,
        rows,
        writer_id="test.seed",
        source_revisions=sorted(lineage),
        expected_prev=current or 0,
    )


# ── KR: KRX 원천으로 KIS 앞의 이력을 채운다 ─────────────────────────────────


def test_kospi_backfill_from_krx_fills_only_what_no_other_source_holds(tmp_path: Path) -> None:
    lake_root = tmp_path / "canonical"
    kr_days = sessions("KR", "2024-12-26", "2025-01-10")
    assert date(2024, 12, 31) not in kr_days  # KRX 연말 휴장 — 달력이 정한다
    # 매일 갱신이 이미 KIS 로 최근 세 거래일을 커밋했다.
    with handler(index_days=kr_days) as client:
        code = main(
            argv(tmp_path, "KR", "2025-01-10", "--history-sessions", "3"),
            client=client,
            now_ns=Clock(KR_NOW),
            environ=QUOTE_ENV,
            sleep=lambda _s: None,
        )
    assert code == 0
    kis_held = kr_days[-3:]
    # 이관 이력: 2025-01-02(거래소 달력 10:00 개장)의 종목 봉은 표준 09:00 라벨이다.
    special = session_open_ns("KR", "2025-01-02")
    seed_stock(lake_root, "2025-01-02", special - HOUR_NS)
    seed_stock(lake_root, "2025-01-03", session_open_ns("KR", "2025-01-03"))

    seen: list[httpx.Request] = []
    with handler(seen=seen) as client:
        code = main(
            argv(tmp_path, "KR", "2025-01-10", "--from", "2024-12-26", "--source", "krx_openapi"),
            client=client,
            now_ns=Clock(KR_NOW + 10**12),
            environ={**QUOTE_ENV, **KRX_ENV},
        )
    assert code == 0
    asked = sorted(r.url.params["basDd"] for r in seen)
    targets = [d for d in kr_days if d not in kis_held]
    assert asked == [d.strftime("%Y%m%d") for d in targets]

    months = ["2024-12", "2025-01"]
    rows = rows_of(lake_root, "KR", months, "KOSPI")
    by_source: dict[str, list[dict[str, Any]]] = {}
    for row in rows:
        by_source.setdefault(row["source_id"], []).append(row)
    assert len(by_source["krx_openapi"]) == len(targets)
    assert len(by_source["kis_index_daily"]) == 3
    assert all(r["revision"] == 0 for r in rows)
    krx = {r["ts_ns"]: r for r in by_source["krx_openapi"]}
    # 세션 표지: 2025-01-02 는 커밋된 그날 봉의 09:00 라벨을 따른다, 2025-01-03 은 거래소 개장 그대로.
    assert special - HOUR_NS in krx and special not in krx
    assert session_open_ns("KR", "2025-01-03") in krx
    first = krx[session_open_ns("KR", "2024-12-26")]
    assert first["close"] == int(Decimal(kospi(date(2024, 12, 26))) * 100)
    assert first["price_scale"] == 2 and first["turnover"] is None
    assert first["volume"] == 512_345_678 and first["quality"] == "HEALTHY"
    # 날짜마다 KRX 원천의 coverage 표지.
    december = stockcore.lake_read_bars(str(lake_root), "KR", "D1", "2024-12-01")
    covered = bar_coverage_of(december["source_revisions"]).coverage
    ((source, scope),) = covered[("D1", "2024-12-26")]
    assert source == "krx_openapi" and scope.startswith("LISTED:1:")

    # 같은 명령을 다시 돌려도 새 세대가 없다(같은 원천 = 재관측).
    before = generations(lake_root, "KR", months)
    with handler() as client:
        assert (
            main(
                argv(
                    tmp_path, "KR", "2025-01-10", "--from", "2024-12-26", "--source", "krx_openapi"
                ),
                client=client,
                now_ns=Clock(KR_NOW + 2 * 10**12),
                environ=KRX_ENV,
            )
            == 0
        )
    assert generations(lake_root, "KR", months) == before


def test_a_session_the_source_does_not_give_commits_nothing(tmp_path: Path) -> None:
    lake_root = tmp_path / "canonical"
    kr_days = sessions("KR", "2025-01-02", "2025-01-10")
    missing = date(2025, 1, 7)
    with handler(krx_drop=frozenset({missing})) as client:
        code = main(
            argv(tmp_path, "KR", "2025-01-10", "--from", "2025-01-02", "--source", "krx_openapi"),
            client=client,
            now_ns=Clock(KR_NOW),
            environ=KRX_ENV,
        )
    assert code == 2
    assert rows_of(lake_root, "KR", ["2025-01"], "KOSPI") == []
    # 빈 응답(거래일 요청에 0행)도 같다.
    with handler(krx_days=set(kr_days) - {missing}) as client:
        code = main(
            argv(tmp_path, "KR", "2025-01-10", "--from", "2025-01-02", "--source", "krx_openapi"),
            client=client,
            now_ns=Clock(KR_NOW + 10**12),
            environ=KRX_ENV,
        )
    assert code == 2
    assert rows_of(lake_root, "KR", ["2025-01"], "KOSPI") == []


def test_a_split_session_is_written_at_the_calendar_open_it_holds(tmp_path: Path) -> None:
    """2024-01-02 shape: migrated history at 09:00 beside the KRX board at the calendar's 10:00."""
    lake_root = tmp_path / "canonical"
    special = session_open_ns("KR", "2025-01-02")
    seed_stock(lake_root, "2025-01-02", special - HOUR_NS, "005930")
    seed_stock(lake_root, "2025-01-02", special, "000660")
    before = {
        (r["instrument_id"], r["ts_ns"])
        for r in stockcore.lake_read_bars(str(lake_root), "KR", "D1", "2025-01-01")["rows"]
    }
    with handler() as client:
        code = main(
            argv(tmp_path, "KR", "2025-01-03", "--from", "2025-01-02", "--source", "krx_openapi"),
            client=client,
            now_ns=Clock(KR_NOW),
            environ=KRX_ENV,
        )
    assert code == 0
    kospi_labels = {r["ts_ns"] for r in rows_of(lake_root, "KR", ["2025-01"], "KOSPI")}
    assert special in kospi_labels and special - HOUR_NS not in kospi_labels
    after = {
        (r["instrument_id"], r["ts_ns"])
        for r in stockcore.lake_read_bars(str(lake_root), "KR", "D1", "2025-01-01")["rows"]
        if r["instrument_id"] != "KOSPI"
    }
    assert after == before  # the history is not rewritten


def test_a_split_session_without_the_calendar_open_is_refused(tmp_path: Path) -> None:
    lake_root = tmp_path / "canonical"
    special = session_open_ns("KR", "2025-01-02")
    seed_stock(lake_root, "2025-01-02", special - HOUR_NS, "005930")
    seed_stock(lake_root, "2025-01-02", special + HOUR_NS, "000660")
    with handler() as client:
        code = main(
            argv(tmp_path, "KR", "2025-01-03", "--from", "2025-01-02", "--source", "krx_openapi"),
            client=client,
            now_ns=Clock(KR_NOW),
            environ=KRX_ENV,
        )
    assert code == 3
    assert rows_of(lake_root, "KR", ["2025-01"], "KOSPI") == []


def test_krx_key_comes_from_the_env_file_by_name_only(tmp_path: Path) -> None:
    env_file = tmp_path / "trade.env"
    env_file.write_text(
        "KIS_APP_KEY=order-key-never-read\nKRX_OPENAPI_KEY='fictional-krx-key'  # comment\n",
        encoding="utf-8",
    )
    with handler() as client:
        code = main(
            argv(
                tmp_path,
                "KR",
                "2025-01-03",
                "--from",
                "2025-01-02",
                "--source",
                "krx_openapi",
                "--env-file",
                str(env_file),
            ),
            client=client,
            now_ns=Clock(KR_NOW),
            environ={},
        )
    assert code == 0
    assert len(rows_of(tmp_path / "canonical", "KR", ["2025-01"], "KOSPI")) == 2


def test_krx_source_is_kr_kospi_only(tmp_path: Path) -> None:
    seen: list[httpx.Request] = []
    with handler(seen=seen) as client:
        code = main(
            argv(tmp_path, "US", "2025-01-10", "--from", "2025-01-02", "--source", "krx_openapi"),
            client=client,
            now_ns=Clock(US_NOW),
            environ=KRX_ENV,
        )
    assert code == 2 and seen == []


# ── US: KIS 로 같은 원천의 이력을 앞으로 늘린다 ──────────────────────────────


def test_spy_backfill_reaches_back_and_a_changed_overlap_is_a_revision(tmp_path: Path) -> None:
    lake_root = tmp_path / "canonical"
    us_days = sessions("US", "2024-12-02", "2025-01-10")
    recent = us_days[-5:]
    with handler(spy_days=us_days) as client:
        assert (
            main(
                argv(tmp_path, "US", "2025-01-10", "--history-sessions", "5"),
                client=client,
                now_ns=Clock(US_NOW),
                environ=QUOTE_ENV,
                sleep=lambda _s: None,
            )
            == 0
        )
    # 백필: 같은 원천 — 겹치는 날도 다시 받고, 그중 하루는 값이 바뀌었다(원천 정정).
    corrected = recent[-2]
    seen: list[httpx.Request] = []
    with handler(spy_days=us_days, spy_close={corrected: "591.0000"}, seen=seen) as client:
        code = main(
            argv(tmp_path, "US", "2025-01-10", "--from", "2024-12-02"),
            client=client,
            now_ns=Clock(US_NOW + 10**12),
            environ=QUOTE_ENV,
            sleep=lambda _s: None,
        )
    assert code == 0
    assert all(r.url.params["SYMB"] == "SPY" for r in seen)
    rows = rows_of(lake_root, "US", ["2024-12", "2025-01"], "SPY")
    latest: dict[int, dict[str, Any]] = {}
    for row in rows:
        latest[row["ts_ns"]] = row
    assert sorted(latest) == [session_open_ns("US", d.isoformat()) for d in us_days]
    fixed = latest[session_open_ns("US", corrected.isoformat())]
    assert fixed["revision"] == 1 and fixed["close"] == 5_910_000
    assert {r["source_id"] for r in rows} == {"kis_overseas_dailyprice"}

    # 멱등.
    before = generations(lake_root, "US", ["2024-12", "2025-01"])
    with handler(spy_days=us_days, spy_close={corrected: "591.0000"}) as client:
        assert (
            main(
                argv(tmp_path, "US", "2025-01-10", "--from", "2024-12-02"),
                client=client,
                now_ns=Clock(US_NOW + 2 * 10**12),
                environ=QUOTE_ENV,
                sleep=lambda _s: None,
            )
            == 0
        )
    assert generations(lake_root, "US", ["2024-12", "2025-01"]) == before


def test_kis_cannot_reach_the_range_and_says_so(tmp_path: Path) -> None:
    """KIS 가 범위 앞쪽을 주지 않으면(이력이 짧다) 커밋 0, KR 은 KRX 원천을 가리킨다."""
    lake_root = tmp_path / "canonical"
    kr_days = sessions("KR", "2025-01-06", "2025-01-10")
    with handler(index_days=kr_days) as client:
        code = main(
            argv(tmp_path, "KR", "2025-01-10", "--from", "2024-12-26"),
            client=client,
            now_ns=Clock(KR_NOW),
            environ=QUOTE_ENV,
            sleep=lambda _s: None,
        )
    assert code == 2
    assert rows_of(lake_root, "KR", ["2024-12", "2025-01"], "KOSPI") == []
