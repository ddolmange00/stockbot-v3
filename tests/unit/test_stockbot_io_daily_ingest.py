"""US 일봉 provider(`kis_us`) · 커밋된 US 유니버스 · 매일 적재 진입점(`scripts/ops/ingest_daily.py`).

전부 오프라인이다: HTTP 는 `httpx.MockTransport`, lake·state 는 `tmp_path`, 시계와 거래일 표는 주입한다.
실 KIS·KRX 호출과 실제 `data/` 읽기·쓰기는 이 파일 어디에도 없다(커밋된 유니버스 파일은 저장소 소스다).

고정하는 계약:

* US 일봉 = 시세 전용 키 · 유니버스가 준 거래소(`EXCD`) · 원가(`MODP=0`) · 요청 날짜 행만 · 09:30 ET 라벨
* 종목별 결손은 값이다 — 체결 없음(`NO_TRADE`)·결손(`MISSING`)이 세대 계보 표지로 남고, 결손이
  `--max-missing` 을 넘으면 커밋 뒤 종료코드 4
* 진입점 = 마감된 거래일 중 lake 에 없는 날만 적재, 재실행은 호출 0, 부분 수집은 결손 종목만 다시
* 진입점(US) = 유니버스 중 종목 명부(아틀라스·확정 실행이 읽는 같은 파일)가 같은 거래소로 받는 종목만 쓴다 —
  명부 밖·거래소 미정·거래소가 다른 종목은 부르지도 표지를 남기지도 않고, 명부가 없으면 아무것도 쓰지 않는다
"""

from __future__ import annotations

import importlib.util
import json
import sys
from datetime import UTC, date, datetime
from pathlib import Path
from typing import Any

import httpx
import pytest

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import stockcore  # noqa: E402
from stockbot_io.jobs.ingest_bars import EXIT_PARTIAL, EXIT_PROVIDER, main  # noqa: E402
from stockbot_io.normalize.bars import bar_coverage_of, session_open_ns  # noqa: E402
from stockbot_io.universe import US_DEFAULT_UNIVERSE, UniverseError, load_universe  # noqa: E402

US_DATE = "2026-09-25"
US_XYMD = "20260925"
#: 2026-09-25 17:00 EDT — 마감(16:00) + 여유 30분 뒤.
US_NOW = int(datetime(2026, 9, 25, 21, 0, tzinfo=UTC).timestamp()) * 10**9
US_PARTITION = "market=US/tf=D1/period=2026-09"
QUOTE_ENV = {
    "KIS_QUOTE_APP_KEY": "fictional-app-key",
    "KIS_QUOTE_APP_SECRET": "fictional-app-secret",
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def universe_file(tmp_path: Path, members: list[tuple[str, str]]) -> Path:
    path = tmp_path / "universe.json"
    path.write_text(
        json.dumps(
            {
                "schema": "stockbot_universe.v1",
                "universe_id": "US_TEST",
                "version": "1.0.0",
                "market": "US",
                "id_scheme": "raw",
                "members": [{"instrument_id": s, "symbol": s, "kis_excd": x} for s, x in members],
            }
        ),
        encoding="utf-8",
    )
    return path


def master_roster(state_dir: Path, rows: list[tuple[str, str]]) -> Path:
    """`us_universe_master.v1` — 진입점의 기본 자리(`<state-dir>/us_universe_master.json`)."""
    state_dir.mkdir(parents=True, exist_ok=True)
    path = state_dir / "us_universe_master.json"
    path.write_text(
        json.dumps(
            {
                "schema_version": "us_universe_master.v1",
                "source_date": "20260924",
                "symbols": [{"symbol": s, "exchange": x, "name": s} for s, x in rows],
            }
        ),
        encoding="utf-8",
    )
    return path


def us_row(xymd: str = US_XYMD, **overrides: str) -> dict[str, str]:
    row = {
        "xymd": xymd,
        "clos": "228.4400",
        "sign": "2",
        "diff": "0.9200",
        "rate": "+0.40",
        "open": "227.5200",
        "high": "229.1000",
        "low": "226.8000",
        "tvol": "45000000",
        "tamt": "10280000000.5",
    }
    row.update(overrides)
    return row


def kis_client(
    responses: dict[str, list[dict[str, str]]], seen: list[httpx.Request] | None = None
) -> httpx.Client:
    """토큰 발급 + 종목별 일봉 응답. 응답 목록이 없는 심볼은 KIS 거부(rt_cd 1)다."""

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(
                200, json={"access_token": "fictional-token", "expires_in": 86_400}
            )
        if seen is not None:
            seen.append(request)
        symbol = request.url.params["SYMB"]
        if symbol not in responses:
            return httpx.Response(200, json={"rt_cd": "1", "msg_cd": "EGW00999", "msg1": "없음"})
        excd = request.url.params["EXCD"]
        return httpx.Response(
            200,
            json={
                "rt_cd": "0",
                "msg_cd": "MCA00000",
                "output1": {"rsym": f"D{excd}{symbol}", "zdiv": "4", "nrec": "100"},
                "output2": responses[symbol],
            },
        )

    return httpx.Client(transport=httpx.MockTransport(handler))


def us_argv(lake_root: Path, tmp_path: Path, universe: Path, *extra: str) -> list[str]:
    return [
        "--provider",
        "kis_us",
        "--market",
        "US",
        "--date",
        US_DATE,
        "--lake-root",
        str(lake_root),
        "--token-cache-dir",
        str(tmp_path / "state"),
        "--universe",
        str(universe),
        *extra,
    ]


def job_manifests(lake_root: Path) -> list[dict[str, Any]]:
    return [
        json.loads(p.read_text(encoding="utf-8"))
        for p in sorted((lake_root.parent / "jobs").glob("*.json"))
    ]


# ── 커밋된 US 유니버스 ──────────────────────────────────────────────────────


def test_committed_us_universe_names_a_kis_venue_for_every_member() -> None:
    universe = load_universe(US_DEFAULT_UNIVERSE)
    assert universe.market == "US" and universe.id_scheme == "raw"
    assert len(universe.members) == 135
    assert {m.kis_excd for m in universe.members} <= {"NAS", "NYS", "AMS"}
    # raw 표기 = provider 심볼이 곧 lake·러너의 instrument_id 다(stock-stream `NAS:AAPL` → `AAPL`).
    assert all(m.instrument_id == m.symbol for m in universe.members)
    assert universe.venues()["AAPL"] == "NAS" and universe.venues()["XOM"] == "NYS"
    assert universe.ref.startswith("US_LEGACY_CHART_SERIES@1.0.0#")


def test_a_universe_without_a_venue_is_refused(tmp_path: Path) -> None:
    with pytest.raises(UniverseError, match="kis_excd"):
        load_universe(universe_file(tmp_path, [("AAPL", "NASDAQ")]))


# ── US 일봉 job ─────────────────────────────────────────────────────────────


def test_us_daily_commits_traded_and_marks_no_trade_and_missing(tmp_path: Path) -> None:
    lake_root = tmp_path / "canonical"
    universe = universe_file(tmp_path, [("AAPL", "NAS"), ("XOM", "NYS"), ("IMO", "AMS")])
    responses = {
        # 요청일 행 + 그 전날 행(응답은 약 100일치다 — 요청일만 쓴다).
        "AAPL": [us_row(), us_row("20260924", clos="227.5200")],
        "XOM": [us_row(open="0", high="0", low="0", clos="0", tvol="0", tamt="0")],
        # 요청일 행이 없다 = 결손(미발행·정지·원천 누락은 여기서 구분하지 않는다).
        "IMO": [us_row("20260924")],
    }
    seen: list[httpx.Request] = []
    with kis_client(responses, seen) as client:
        code = main(
            us_argv(lake_root, tmp_path, universe),
            client=client,
            now_ns=Clock(US_NOW),
            environ=QUOTE_ENV,
            sleep=lambda _s: None,
        )
    assert code == EXIT_PARTIAL, "결손 1 > --max-missing 0 → 커밋 뒤 4"

    params = {r.url.params["SYMB"]: r for r in seen}
    assert {s: r.url.params["EXCD"] for s, r in params.items()} == {
        "AAPL": "NAS",
        "XOM": "NYS",
        "IMO": "AMS",
    }
    for request in seen:
        assert request.method == "GET"
        assert request.url.path == "/uapi/overseas-price/v1/quotations/dailyprice"
        assert request.headers["tr_id"] == "HHDFS76240000"
        assert request.url.params["MODP"] == "0", "원가 — KR 일봉(KRX)과 같은 뜻"
        assert request.url.params["BYMD"] == US_XYMD and request.url.params["GUBN"] == "0"

    outcome = stockcore.lake_read_bars(str(lake_root), "US", "D1", US_DATE)
    (row,) = outcome["rows"]
    assert row["instrument_id"] == "AAPL" and row["market"] == "US"
    assert row["ts_ns"] == session_open_ns("US", US_DATE)  # 09:30 America/New_York
    assert (row["close"], row["price_scale"]) == (2_284_400, 4)
    # 거래대금은 행의 price_scale 로 적힌다(reader 가 그 scale 로 읽는다).
    assert row["turnover"] == 102_800_000_005_000
    assert row["source_id"] == "kis_overseas_dailyprice" and row["revision"] == 0
    assert row["pit_available_at_ns"] > US_NOW

    coverage = bar_coverage_of(outcome["source_revisions"])
    ((source, scope),) = coverage.coverage[("D1", US_DATE)]
    assert source == "kis_overseas_dailyprice" and scope.startswith("LISTED:3:")
    assert coverage.statuses == {
        ("D1", US_DATE, "XOM"): "NO_TRADE",
        ("D1", US_DATE, "IMO"): "MISSING",
    }
    (manifest,) = job_manifests(lake_root)
    assert manifest["committed"] is True and manifest["exit_code"] == EXIT_PARTIAL
    assert manifest["no_trade_symbols"] == ["XOM"]
    assert [m.split(":")[0] for m in manifest["missing_symbols"]] == ["IMO"]
    assert manifest["token"] == {"issued": True, "cache_error": None}
    text = json.dumps(manifest)
    assert all(
        value not in text
        for value in ("fictional-app-key", "fictional-app-secret", "fictional-token")
    )


def test_us_daily_fetched_before_its_final_instant_is_provisional_and_the_final_fetch_is_a_revision(
    tmp_path: Path,
) -> None:
    """2026-10-27 lead: a US session's bar fetched mid after-hours (the 07:00 / 07:15 KST passes, 18:00 ET) still
    counts extended-session prints. It is written ``DEGRADED`` (provisional), never ``HEALTHY``; the final pass
    (07:20 ET the next day, close + 15 h passed) writes the same prices ``HEALTHY`` — a different value, so the
    next revision with its own receipt clock, which is the first row the runner reads as the session's bar."""
    lake_root = tmp_path / "canonical"
    universe = universe_file(tmp_path, [("AAPL", "NAS")])
    final_pass = int(datetime(2026, 9, 26, 11, 20, tzinfo=UTC).timestamp()) * 10**9  # 07:20 EDT
    for now in (US_NOW, final_pass):
        with kis_client({"AAPL": [us_row()]}) as client:
            code = main(
                us_argv(lake_root, tmp_path, universe),
                client=client,
                now_ns=Clock(now),
                environ=QUOTE_ENV,
                sleep=lambda _s: None,
            )
        assert code == 0
    rows = stockcore.lake_read_bars(str(lake_root), "US", "D1", US_DATE)["rows"]
    by_revision = {row["revision"]: row for row in rows}
    assert sorted(by_revision) == [0, 1], rows
    provisional, final = by_revision[0], by_revision[1]
    assert provisional["quality"] == "DEGRADED" and US_NOW < provisional["pit_available_at_ns"] < final_pass
    assert final["quality"] == "HEALTHY" and final["pit_available_at_ns"] > final_pass
    assert (final["close"], final["volume"]) == (provisional["close"], provisional["volume"])


def test_daily_quality_marks_by_receipt_against_close_plus_fifteen_hours() -> None:
    """The settle rule (`rust/stock-data/src/volume_basis.rs` ``DAILY_FINAL_AFTER_CLOSE_NS``): the calendar's
    close (an early close included) + 15 h; only ``kis_overseas_dailyprice`` US; KR and other sources unchanged."""
    from stockbot_io.normalize.bars import daily_final_ns, daily_quality

    kis = "kis_overseas_dailyprice"
    # 2026-10-26 (EDT): close 16:00 ET = 20:00 UTC → final 07:00 ET 10-27 = 11:00 UTC (20:00 KST).
    final = daily_final_ns("US", "2026-10-26")
    assert final == int(datetime(2026, 10, 27, 11, 0, tzinfo=UTC).timestamp()) * 10**9
    seven_fifteen_kst = int(datetime(2026, 10, 26, 22, 15, tzinfo=UTC).timestamp()) * 10**9
    assert daily_quality(kis, "US", "2026-10-26", seven_fifteen_kst, "HEALTHY") == "DEGRADED"
    assert daily_quality(kis, "US", "2026-10-26", final - 1, "HEALTHY") == "DEGRADED"
    assert daily_quality(kis, "US", "2026-10-26", final, "HEALTHY") == "HEALTHY"
    # Missing turnover stays DEGRADED either side of the rule.
    assert daily_quality(kis, "US", "2026-10-26", final, "DEGRADED") == "DEGRADED"
    # An early close (2026-11-27, 13:00 ET = 18:00 UTC) is final 15 h after it: 04:00 ET 11-28.
    assert daily_final_ns("US", "2026-11-27") == int(datetime(2026, 11, 28, 9, 0, tzinfo=UTC).timestamp()) * 10**9
    # 2026-11-02 is under EST: close 16:00 ET = 21:00 UTC → final 07:00 ET = 12:00 UTC (21:00 KST).
    assert daily_final_ns("US", "2026-11-02") == int(datetime(2026, 11, 3, 12, 0, tzinfo=UTC).timestamp()) * 10**9
    # KR (its own rule, SB-66) and another source are never re-labelled.
    assert daily_quality("kis_index_daily", "KR", "2026-10-26", 0, "HEALTHY") == "HEALTHY"
    assert daily_quality("tiingo_eod", "US", "2026-10-26", seven_fifteen_kst, "HEALTHY") == "HEALTHY"


def test_us_daily_calls_a_class_share_by_its_kis_symbol_and_writes_the_master_id(
    tmp_path: Path,
) -> None:
    # KIS writes share classes with "/" (2026-10-05 probe: BRK/B has rows, BRK.B is empty).
    lake_root = tmp_path / "canonical"
    universe = universe_file(tmp_path, [("BRK.B", "NYS")])
    seen: list[httpx.Request] = []
    with kis_client({"BRK/B": [us_row()]}, seen) as client:
        code = main(
            us_argv(lake_root, tmp_path, universe),
            client=client,
            now_ns=Clock(US_NOW),
            environ=QUOTE_ENV,
            sleep=lambda _s: None,
        )
    assert code == 0
    assert [r.url.params["SYMB"] for r in seen] == ["BRK/B"]
    (row,) = stockcore.lake_read_bars(str(lake_root), "US", "D1", US_DATE)["rows"]
    assert row["instrument_id"] == "BRK.B"
    (manifest,) = job_manifests(lake_root)
    assert any(":BRK/B:" in line for line in manifest["source_revisions"]), manifest[
        "source_revisions"
    ]


@pytest.mark.parametrize("after_close", [False, True])
def test_us_early_close_is_used_by_the_actual_ingest_job(tmp_path: Path, after_close: bool) -> None:
    lake_root = tmp_path / "canonical"
    universe = universe_file(tmp_path, [("AAPL", "NAS")])
    early = "2026-11-27"
    args = [early if item == US_DATE else item for item in us_argv(lake_root, tmp_path, universe)]
    at = datetime(2026, 11, 27, 18 if after_close else 17, 30 if after_close else 59, tzinfo=UTC)
    seen: list[httpx.Request] = []
    with kis_client({"AAPL": [us_row("20261127")]}, seen) as client:
        code = main(
            args,
            client=client,
            now_ns=Clock(int(at.timestamp()) * 10**9),
            environ=QUOTE_ENV,
            sleep=lambda _s: None,
        )
    if after_close:
        assert code == 0
        assert stockcore.lake_read_bars(str(lake_root), "US", "D1", early)["rows"]
    else:
        assert code == EXIT_PROVIDER and not seen and not lake_root.exists()


def test_us_daily_before_the_new_york_close_is_refused(tmp_path: Path) -> None:
    """KIS 는 장중에 그날의 부분 일봉을 준다 — 마감 전 요청은 호출 전에 거부한다."""
    lake_root = tmp_path / "canonical"
    universe = universe_file(tmp_path, [("AAPL", "NAS")])
    seen: list[httpx.Request] = []
    during = US_NOW - 2 * 3_600 * 10**9  # 15:00 EDT
    with kis_client({"AAPL": [us_row()]}, seen) as client:
        code = main(
            us_argv(lake_root, tmp_path, universe),
            client=client,
            now_ns=Clock(during),
            environ=QUOTE_ENV,
        )
    assert code == EXIT_PROVIDER
    assert seen == []


def test_us_daily_refuses_a_quote_namespace_with_an_account(tmp_path: Path) -> None:
    lake_root = tmp_path / "canonical"
    universe = universe_file(tmp_path, [("AAPL", "NAS")])
    with kis_client({"AAPL": [us_row()]}) as client:
        code = main(
            us_argv(lake_root, tmp_path, universe),
            client=client,
            now_ns=Clock(US_NOW),
            environ={**QUOTE_ENV, "KIS_QUOTE_ACCOUNT_NO": "00000000"},
        )
    assert code == EXIT_PROVIDER
    (manifest,) = job_manifests(lake_root)
    assert "KIS_QUOTE_ACCOUNT_NO" in manifest["error"] and "00000000" not in json.dumps(manifest)


def test_us_daily_refuses_a_symbol_outside_the_universe(tmp_path: Path) -> None:
    """거래소를 추측하지 않는다 — 유니버스에 없는 심볼은 부르지 않는다."""
    lake_root = tmp_path / "canonical"
    universe = universe_file(tmp_path, [("AAPL", "NAS")])
    seen: list[httpx.Request] = []
    with kis_client({"AAPL": [us_row()]}, seen) as client:
        code = main(
            us_argv(lake_root, tmp_path, universe, "--symbols", "MSFT"),
            client=client,
            now_ns=Clock(US_NOW),
            environ=QUOTE_ENV,
        )
    assert code == EXIT_PROVIDER and seen == []


# ── 매일 적재 진입점 ─────────────────────────────────────────────────────────


def _load_script():
    spec = importlib.util.spec_from_file_location(
        "ingest_daily_under_test", _REPO / "scripts" / "ops" / "ingest_daily.py"
    )
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


ingest_daily = _load_script()


def kr_close(day: date) -> int:
    return int(datetime(day.year, day.month, day.day, 6, 30, tzinfo=UTC).timestamp()) * 10**9


KR_DAYS = [date(2026, 9, 22), date(2026, 9, 23)]
#: 2026-09-23 19:00 KST.
KR_NOW = int(datetime(2026, 9, 23, 10, 0, tzinfo=UTC).timestamp()) * 10**9


def kr_sessions(market: str, start: date, end: date) -> list[tuple[date, int]]:
    assert market == "KR"
    return [(d, kr_close(d)) for d in KR_DAYS if start <= d <= end]


def krx_client(
    seen: list[str], *, empty: set[str] = frozenset(), empty_kosdaq: set[str] = frozenset()
) -> httpx.Client:
    """basDd 마다 KOSPI 두 종목·KOSDAQ 한 종목(두 보드가 함께 답한다 — 한 보드만 빈 날은 커버리지 없는 부분 적재,
    review E4-1). `empty` 에 든 날짜는 두 보드 모두 0행(미발행), `empty_kosdaq` 은 KOSDAQ 보드만 0행."""

    def handler(request: httpx.Request) -> httpx.Response:
        bas_dd = request.url.params["basDd"]
        seen.append(bas_dd)
        kosdaq = request.url.path.endswith("ksq_bydd_trd")
        if bas_dd in empty or (kosdaq and bas_dd in empty_kosdaq):
            return httpx.Response(200, json={"OutBlock_1": []})
        codes = ("005930", "000660") if request.url.path.endswith("stk_bydd_trd") else ("035720",)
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
            for code in codes
        ]
        return httpx.Response(200, json={"OutBlock_1": rows})

    return httpx.Client(transport=httpx.MockTransport(handler))


def kr_argv(tmp_path: Path, *extra: str) -> list[str]:
    return [
        "--market",
        "KR",
        "--lake-root",
        str(tmp_path / "canonical"),
        "--state-dir",
        str(tmp_path / "state"),
        "--api-key-env",
        "KRX_TEST_KEY",
        # 기준지수(KOSPI)는 `test_stockbot_io_benchmarks.py` 가 다룬다 — 여기는 종목 일봉만.
        "--no-benchmarks",
        *extra,
    ]


def test_daily_entry_point_fills_missing_sessions_once(tmp_path: Path) -> None:
    lake_root = tmp_path / "canonical"
    env = {"KRX_TEST_KEY": "fictional-krx-key"}
    seen: list[str] = []
    with krx_client(seen) as client:
        code = ingest_daily.main(
            kr_argv(tmp_path),
            client=client,
            now_ns=Clock(KR_NOW),
            environ=env,
            sessions=kr_sessions,
        )
    assert code == 0
    assert sorted(set(seen)) == ["20260922", "20260923"]
    outcome = stockcore.lake_read_bars(str(lake_root), "KR", "D1", "2026-09-23")
    assert {(r["instrument_id"], r["ts_ns"]) for r in outcome["rows"]} == {
        (code, session_open_ns("KR", d.isoformat()))
        for code in ("005930", "000660", "035720")
        for d in KR_DAYS
    }
    generation = stockcore.lake_current_generation(
        str(lake_root), "bars", "market=KR/tf=D1/period=2026-09"
    )

    # 다시 돌리면 원천을 부르지 않는다 — 세대도 그대로다.
    seen.clear()
    with krx_client(seen) as client:
        again = ingest_daily.main(
            kr_argv(tmp_path),
            client=client,
            now_ns=Clock(KR_NOW),
            environ=env,
            sessions=kr_sessions,
        )
    assert again == 0 and seen == []
    assert (
        stockcore.lake_current_generation(str(lake_root), "bars", "market=KR/tf=D1/period=2026-09")
        == generation
    )
    log = (tmp_path / "state" / "logs" / "ingest_daily" / "KR-2026-09-23.log").read_text(
        encoding="utf-8"
    )
    assert "이미 있다" in log and "fictional-krx-key" not in log


def test_a_session_one_board_left_empty_is_taken_again_by_the_next_run(tmp_path: Path) -> None:
    """Review E4-1: a KOSDAQ board that answered nothing leaves the KOSPI rows committed without the
    day's coverage marker (exit 4). The next run must read that day as not collected and take it
    again, whole — the rows alone used to make it "already there" for good."""
    lake_root = tmp_path / "canonical"
    env = {"KRX_TEST_KEY": "k"}
    seen: list[str] = []
    # One clock across the runs: time goes on between them, as it does between scheduled runs
    # (a fresh clock per run restarted at the same instant and gave the re-take the first run's job id).
    clock = Clock(KR_NOW)

    def run(**empty: set[str]) -> int:
        with krx_client(seen, **empty) as client:
            return ingest_daily.main(
                kr_argv(tmp_path), client=client, now_ns=clock, environ=env, sessions=kr_sessions
            )

    def held(day: str) -> set[str]:
        open_ns = session_open_ns("KR", day)
        rows = stockcore.lake_read_bars(str(lake_root), "KR", "D1", day)["rows"]
        return {r["instrument_id"] for r in rows if r["ts_ns"] == open_ns}

    assert run(empty_kosdaq={"20260922"}) == EXIT_PARTIAL
    assert held("2026-09-22") == {"005930", "000660"}
    seen.clear()
    assert run() == 0
    assert set(seen) == {"20260922"}, "only the partial day is taken again"
    assert held("2026-09-22") == {"005930", "000660", "035720"}
    seen.clear()
    assert run() == 0 and seen == [], "covered now"


def test_the_newest_session_not_yet_published_is_exit_5_until_the_next_morning(
    tmp_path: Path,
) -> None:
    """KRX 는 한 세션의 보드를 다음 날 아침에 낸다(2026-10-06 실측) — 최신 세션의 0행은 다음 달력일 09:00 까지
    실패가 아니라 미발행(5), 아무것도 쓰지 않고 다음 실행이 다시 부른다. 그 뒤의 0행은 2."""
    lake_root = tmp_path / "canonical"
    seen: list[str] = []
    with krx_client(seen, empty={"20260923"}) as client:
        code = ingest_daily.main(
            kr_argv(tmp_path),
            client=client,
            now_ns=Clock(KR_NOW),
            environ={"KRX_TEST_KEY": "k"},
            sessions=kr_sessions,
        )
    assert code == ingest_daily.EXIT_UNPUBLISHED
    days = {
        r["ts_ns"]
        for r in stockcore.lake_read_bars(str(lake_root), "KR", "D1", "2026-09-23")["rows"]
    }
    assert days == {session_open_ns("KR", "2026-09-22")}  # 09-23 은 쓰지 않았다
    log = (tmp_path / "state" / "logs" / "ingest_daily" / "KR-2026-09-23.log").read_text(
        encoding="utf-8"
    )
    assert "아직 미발행" in log

    # 다음 날 09:30(KST) 에도 0행이면 실패(2) — 재시도의 미발행은 조용히 지나가지 않는다.
    late = int(datetime(2026, 9, 24, 0, 30, tzinfo=UTC).timestamp()) * 10**9
    seen.clear()
    with krx_client(seen, empty={"20260923"}) as client:
        code = ingest_daily.main(
            kr_argv(tmp_path),
            client=client,
            now_ns=Clock(late),
            environ={"KRX_TEST_KEY": "k"},
            sessions=kr_sessions,
        )
    assert code == EXIT_PROVIDER and set(seen) == {"20260923"}

    # 나오면 그 날만 부른다.
    seen.clear()
    with krx_client(seen) as client:
        assert (
            ingest_daily.main(
                kr_argv(tmp_path),
                client=client,
                now_ns=Clock(late + 60 * 10**9),
                environ={"KRX_TEST_KEY": "k"},
                sessions=kr_sessions,
            )
            == 0
        )
    assert set(seen) == {"20260923"}


def test_an_older_session_with_no_rows_is_still_a_failure(tmp_path: Path) -> None:
    seen: list[str] = []
    with krx_client(seen, empty={"20260922"}) as client:
        code = ingest_daily.main(
            kr_argv(tmp_path),
            client=client,
            now_ns=Clock(KR_NOW),
            environ={"KRX_TEST_KEY": "k"},
            sessions=kr_sessions,
        )
    assert code == EXIT_PROVIDER


def test_env_file_trailing_comment_is_not_part_of_the_key(tmp_path: Path) -> None:
    # 2026-10-04: 이 사본이 주석을 떼지 않아 Tiingo 키 뒤에 한글 주석이 붙어 헤더 인코딩에서 죽었다.
    env_file = tmp_path / "trade.env"
    env_file.write_text("TIINGO_API_KEY=abc123   # 티잉고 무료 키\n", encoding="utf-8")
    assert ingest_daily.read_env_file(env_file, ["TIINGO_API_KEY"]) == {"TIINGO_API_KEY": "abc123"}


def test_env_file_supplies_only_the_markets_names(tmp_path: Path) -> None:
    env_file = tmp_path / "trade.env"
    env_file.write_text(
        "# comment\nKRX_TEST_KEY='from-file'\nKIS_APP_KEY=order-key-must-not-load\nexport OTHER=x\n",
        encoding="utf-8",
    )
    assert ingest_daily.read_env_file(env_file, ["KRX_TEST_KEY"]) == {"KRX_TEST_KEY": "from-file"}
    seen: list[str] = []
    with krx_client(seen) as client:
        code = ingest_daily.main(
            kr_argv(tmp_path, "--env-file", str(env_file)),
            client=client,
            now_ns=Clock(KR_NOW),
            environ={},
            sessions=kr_sessions,
        )
    assert code == 0 and seen


def test_daily_entry_point_refills_only_the_missing_us_symbols(tmp_path: Path) -> None:
    lake_root = tmp_path / "canonical"
    universe = universe_file(tmp_path, [("AAPL", "NAS"), ("IMO", "AMS")])
    master_roster(tmp_path / "state", [("AAPL", "NASDAQ"), ("IMO", "AMEX")])
    us_day = date(2026, 9, 25)

    def us_sessions(market: str, start: date, end: date) -> list[tuple[date, int]]:
        close = int(datetime(2026, 9, 25, 20, 0, tzinfo=UTC).timestamp()) * 10**9
        return [(us_day, close)] if start <= us_day <= end else []

    argv = [
        "--market",
        "US",
        "--lake-root",
        str(lake_root),
        "--state-dir",
        str(tmp_path / "state"),
        "--universe",
        str(universe),
        "--no-benchmarks",
    ]
    clock = Clock(US_NOW)
    run = {"now_ns": clock, "environ": QUOTE_ENV, "sessions": us_sessions, "sleep": lambda _s: None}
    seen: list[httpx.Request] = []
    with kis_client({"AAPL": [us_row()], "IMO": [us_row("20260924")]}, seen) as client:
        first = ingest_daily.main(argv, client=client, **run)
    assert first == EXIT_PARTIAL

    seen.clear()
    later = {
        "AAPL": [us_row()],
        "IMO": [us_row(clos="30.0000", open="29.5", high="30.5", low="29")],
    }
    with kis_client(later, seen) as client:
        second = ingest_daily.main(argv, client=client, **run)
    assert second == 0
    assert [r.url.params["SYMB"] for r in seen] == ["IMO"], "받은 종목은 다시 부르지 않는다"
    rows = stockcore.lake_read_bars(str(lake_root), "US", "D1", US_DATE)["rows"]
    assert sorted(r["instrument_id"] for r in rows) == ["AAPL", "IMO"]
    # 세 번째 실행 — 결손 표지가 남아 있어도 행이 있으니 할 일이 없다(유니버스 전원이 행을 가졌다).
    seen.clear()
    with kis_client({}, seen) as client:
        third = ingest_daily.main(argv, client=client, **run)
    assert third == 0 and seen == []


def test_a_migrated_day_with_some_symbols_gets_only_the_blanks(tmp_path: Path) -> None:
    """이관분(`stock-migrate`, 표지 없음)이 유니버스 일부만 가진 날 — 있는 종목은 다시 부르지 않는다
    (다른 원천의 행과 값을 겨루지 않는다), 빈 종목만 받는다."""
    lake_root = tmp_path / "canonical"
    universe = universe_file(tmp_path, [("AAPL", "NAS"), ("IMO", "AMS")])
    master_roster(tmp_path / "state", [("AAPL", "NASDAQ"), ("IMO", "AMEX")])
    stockcore.lake_commit_bars(
        str(lake_root),
        "US",
        "D1",
        US_DATE,
        [
            {
                "instrument_id": "AAPL",
                "market": "US",
                "ts_ns": session_open_ns("US", US_DATE),
                "open": 22_752,
                "high": 22_910,
                "low": 22_680,
                "close": 22_844,
                "price_scale": 2,
                "volume": 45_000_000,
                "turnover": None,
                "pit_available_at_ns": US_NOW - 10**9,
                "quality": "HEALTHY",
                "source_id": "kis_us_daily_history",
                "revision": 0,
            }
        ],
        writer_id="test.migrate",
        source_revisions=["legacy_chart_series:bars_x", "id-scheme:raw"],
        expected_prev=0,
    )
    us_day = date(2026, 9, 25)
    close = int(datetime(2026, 9, 25, 20, 0, tzinfo=UTC).timestamp()) * 10**9
    seen: list[httpx.Request] = []
    with kis_client({"AAPL": [us_row()], "IMO": [us_row()]}, seen) as client:
        code = ingest_daily.main(
            [
                "--market",
                "US",
                "--lake-root",
                str(lake_root),
                "--state-dir",
                str(tmp_path / "state"),
                "--universe",
                str(universe),
                "--no-benchmarks",
            ],
            client=client,
            now_ns=Clock(US_NOW),
            environ=QUOTE_ENV,
            sessions=lambda m, s, e: [(us_day, close)] if s <= us_day <= e else [],
            sleep=lambda _s: None,
        )
    assert code == 0
    assert [r.url.params["SYMB"] for r in seen] == ["IMO"]
    rows = stockcore.lake_read_bars(str(lake_root), "US", "D1", US_DATE)["rows"]
    assert {(r["instrument_id"], r["source_id"]) for r in rows} == {
        ("AAPL", "kis_us_daily_history"),
        ("IMO", "kis_overseas_dailyprice"),
    }


def test_us_daily_a_flat_zero_volume_row_is_no_trade_not_a_bar(tmp_path: Path) -> None:
    """KIS fills a session nothing traded in (halt · delisting · untraded thin name) with the previous close,
    O=H=L=C and tvol 0 (2026-10-07 lake: 12,045 such rows, QRVO 2026-10-05 halted before the open). Zero shares
    traded make no price: no row, a NO_TRADE marker (KR `krx_daily` rule, lead decision 2026-10-07)."""
    lake_root = tmp_path / "canonical"
    universe = universe_file(tmp_path, [("AAPL", "NAS"), ("QRVO", "NAS")])
    flat = {"open": "114.1700", "high": "114.1700", "low": "114.1700", "clos": "114.1700", "tvol": "0", "tamt": "0"}
    responses = {"AAPL": [us_row()], "QRVO": [us_row(**flat)]}
    with kis_client(responses, []) as client:
        code = main(
            us_argv(lake_root, tmp_path, universe),
            client=client,
            now_ns=Clock(US_NOW),
            environ=QUOTE_ENV,
            sleep=lambda _s: None,
        )
    assert code == 0
    outcome = stockcore.lake_read_bars(str(lake_root), "US", "D1", US_DATE)
    assert [r["instrument_id"] for r in outcome["rows"]] == ["AAPL"]
    assert bar_coverage_of(outcome["source_revisions"]).statuses == {("D1", US_DATE, "QRVO"): "NO_TRADE"}
    (manifest,) = job_manifests(lake_root)
    assert manifest["no_trade_symbols"] == ["QRVO"]


def _us_entry(tmp_path: Path, universe: Path) -> tuple[list[str], dict[str, Any]]:
    us_day = date(2026, 9, 25)
    close = int(datetime(2026, 9, 25, 20, 0, tzinfo=UTC).timestamp()) * 10**9
    argv = [
        "--market",
        "US",
        "--lake-root",
        str(tmp_path / "canonical"),
        "--state-dir",
        str(tmp_path / "state"),
        "--universe",
        str(universe),
        "--no-benchmarks",
    ]
    run = {
        "now_ns": Clock(US_NOW),
        "environ": QUOTE_ENV,
        "sessions": lambda m, s, e: [(us_day, close)] if s <= us_day <= e else [],
        "sleep": lambda _s: None,
    }
    return argv, run


def test_daily_us_writes_only_what_the_master_roster_passes_revisit(tmp_path: Path) -> None:
    """2026-10-08: the 07:00 run used the 135-name legacy universe while the 07:15 atlas and the 20:20 final pass
    read the master roster. BCAT (a fund the roster filter drops), WBD (gone from the directory), ET/SUN (listing
    code `F`, no KIS venue) were written at 07:00 only — after-hours running totals and KIS flat zero-volume cells no
    later pass ever looked at again. A universe member is written only when the roster carries it on the same venue."""
    lake_root = tmp_path / "canonical"
    universe = universe_file(
        tmp_path, [("AAPL", "NAS"), ("BCAT", "NYS"), ("ET", "NYS"), ("WBD", "NAS"), ("IMO", "AMS")]
    )
    # BCAT·WBD absent (fund filter · delisted), ET listed under an unmapped code, IMO on another venue.
    master_roster(tmp_path / "state", [("AAPL", "NASDAQ"), ("ET", "OTHER"), ("IMO", "NYSE")])
    flat = {"open": "20.4700", "high": "20.4700", "low": "20.4700", "clos": "20.4700", "tvol": "0", "tamt": "0"}
    responses = {
        "AAPL": [us_row()],
        "BCAT": [us_row(tvol="274828")],
        "ET": [us_row(**flat)],
        "WBD": [us_row(tvol="12")],
        "IMO": [us_row()],
    }
    argv, run = _us_entry(tmp_path, universe)
    seen: list[httpx.Request] = []
    with kis_client(responses, seen) as client:
        code = ingest_daily.main(argv, client=client, **run)
    assert code == 0
    assert [r.url.params["SYMB"] for r in seen] == ["AAPL"]
    outcome = stockcore.lake_read_bars(str(lake_root), "US", "D1", US_DATE)
    assert [r["instrument_id"] for r in outcome["rows"]] == ["AAPL"]
    statuses = bar_coverage_of(outcome["source_revisions"]).statuses
    assert not {key[2] for key in statuses} & {"BCAT", "ET", "WBD", "IMO"}, "no marker for a name nothing revisits"
    log = (tmp_path / "state" / "logs" / "ingest_daily" / "US-2026-09-25.log").read_text(encoding="utf-8")
    assert "뺌 BCAT: 명부에 없다" in log and "뺌 WBD: 명부에 없다" in log
    assert "뺌 ET: 명부가 거래소를 정하지 않았다" in log
    assert "뺌 IMO: 거래소 불일치 — 유니버스 AMS · 명부 NYS" in log

    # The excluded names are not "missing" either — a rerun has nothing to do and calls nothing.
    seen.clear()
    with kis_client(responses, seen) as client:
        assert ingest_daily.main(argv, client=client, **run) == 0
    assert seen == []


def test_daily_us_without_a_master_roster_writes_nothing(tmp_path: Path) -> None:
    universe = universe_file(tmp_path, [("AAPL", "NAS")])
    argv, run = _us_entry(tmp_path, universe)
    seen: list[httpx.Request] = []
    with kis_client({"AAPL": [us_row()]}, seen) as client:
        code = ingest_daily.main(argv, client=client, **run)
    assert code == 1
    assert seen == []
    assert not (tmp_path / "canonical").exists()


def test_master_roster_routes_texas_listings_to_kis_ams(tmp_path: Path) -> None:
    """TXSE(otherlisted `F`, 2026-10-05 NYSE→TXSE 이전 ET·SUN·SUNC·USAC·DDS) = KIS `AMS` — 2026-10-09 탐침에서 AMS 만
    실체결을 주고 NYS 칸은 10-02 가격·거래량 0 으로 멈췄다. 정하지 않은 상장소(ARCA)는 그대로 미정이다."""
    from stockbot_io.universe import load_us_master_roster

    path = master_roster(tmp_path / "state", [("ET", "TXSE"), ("DDS", "TXSE"), ("AAPL", "NASDAQ"), ("XYZ", "ARCA")])
    roster = load_us_master_roster(path)
    assert dict(roster.members) == {"AAPL": "NAS", "DDS": "AMS", "ET": "AMS"}
    assert [s for s, _ in roster.unsupported] == ["XYZ"]
