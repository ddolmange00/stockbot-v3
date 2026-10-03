"""DAT-24 US 오픈 원천(관측 전용) — market-trackers 덤프 · CFTC COT · FINRA 공매도 잔고 · Cboe · Alpha Vantage 추정치.

오프라인(`httpx.MockTransport`, symbol master = `stockcore.symbol_resolve` 바꿔 끼우기). 모의 응답의 칸 이름은 각 원천의 공개
스키마(파이프라인 zod · CFTC 공개 행 · FINRA 메타데이터 · Cboe CSV 머리)를 따른다. 보는 것 = 원천별 ``available_at`` 규칙 ·
0 과 결측 구분 · 재수집 멱등(재관측) · 내용이 바뀌면 다음 revision · 판정 못 한 종목은 행 없음 + manifest.
"""

from __future__ import annotations

import json
from datetime import UTC, datetime
from zoneinfo import ZoneInfo

import httpx
import pytest
from stockbot_io.providers.us import market_trackers as mt

from ._open_data_harness import Router, generation, manifests, ns, rows, run
from ._open_data_harness import resolver as resolver

pytestmark = pytest.mark.usefixtures("resolver")
NY = ZoneInfo("America/New_York")
#: 2026-10-06(화) 03:00 UTC = 10-05(월) 23:00 ET — US 마감 뒤.
RUN = ns(datetime(2026, 10, 6, 3, 0, tzinfo=UTC))
RAW = "raw.githubusercontent.com/LuxAlgo/market-trackers-data/main/"
PROVENANCE = {
    "source": "edgar",
    "sourceUrl": "https://www.sec.gov/Archives/edgar/data/320193/000032019326000001/form4.xml",
    "retrievedAt": "2026-10-05T14:00:00Z",
    "parser": "form-ownership-xml@1",
    "confidence": 1,
    "needsReview": False,
}


def trackers_router(
    deltas: dict[str, list], *, commit_date: str | None = "2026-10-05T16:00:00Z"
) -> Router:
    def raw(request: httpx.Request) -> httpx.Response:
        path = request.url.path.split("/main/", 1)[1]
        if path == "manifest.json":
            return httpx.Response(200, json={
                "generatedAt": "2026-10-05T15:13:09Z", "schemaVersion": 2,
                "datasets": {
                    "insider-transactions": {"rows": 3, "stale": False},
                    "fed-communications": {"rows": 1, "stale": False},
                    "fda-approvals": {"rows": 1, "stale": False},
                    "short-volume": {"rows": 1, "stale": False},
                    "wiki-pageviews": {"rows": 1, "stale": False},
                    "cot-reports": {"rows": 0, "stale": True, "lastIngestedAt": None},
                },
            })  # fmt: skip
        if path in deltas:
            return httpx.Response(200, content=json.dumps(deltas[path]).encode("utf-8"))
        return httpx.Response(404)

    def commits(request: httpx.Request) -> httpx.Response:
        if commit_date is None:
            return httpx.Response(403, json={"message": "API rate limit exceeded"})
        return httpx.Response(200, json=[{"commit": {"committer": {"date": commit_date}}}])

    return Router(
        {
            "raw.githubusercontent.com": raw,
            "api.github.com/repos/LuxAlgo/market-trackers-data/commits": commits,
        }
    )


def insider(ticker, row_id="0000320193-26-000001:nd:0"):
    return {
        "id": row_id, "accessionNumber": row_id.split(":")[0], "formType": "4", "ticker": ticker,
        "issuerCik": "0000320193", "issuerName": "Apple Inc.",
        "insider": {"name": "X", "cik": "1", "title": "CEO", "isDirector": False, "isOfficer": True,
                    "isTenPctOwner": False},
        "transactedAt": "2026-10-01", "filedAt": "2026-10-03", "code": "S", "acquiredDisposed": "D",
        "securityTitle": "Common Stock", "shares": 1000, "pricePerShare": 230.15, "sharesOwnedAfter": 5000.5,
        "ownership": "direct", "isDerivative": False, "provenance": PROVENANCE,
    }  # fmt: skip


def fda(status="AP"):
    return {
        "id": "NDA021436:SUPPL:12", "applicationNumber": "NDA021436",
        "sponsor": {"name": "Acme", "tickers": ["NVDA", "AAPL"]}, "brandName": None,
        "submissionType": "SUPPL", "submissionNumber": "12", "submissionStatus": status,
        "statusDate": "2026-10-02", "provenance": PROVENANCE,
    }  # fmt: skip


DELTAS = {
    "insider/transactions/2026/2026-10-05.json": [
        insider("AAPL"), insider("ZZZZ", "0000000001-26-000001:nd:0"),
        insider(None, "0000000002-26-000001:nd:0"),
    ],
    "fed/communications/2026/2026-10-05.json": [{
        "id": "speech/cook20261005a", "type": "speech", "date": "2026-10-05", "title": "Outlook",
        "speaker": "Governor Lisa D. Cook", "venue": None,
        "url": "https://www.federalreserve.gov/newsevents/speech/cook20261005a.htm", "videoUrl": None,
        "note": None, "provenance": PROVENANCE,
    }],
    "fda/approvals/2026/2026-10-05.json": [fda()],
    "short-volume/daily/2026/2026-10-05.json": [{
        "id": "2026-10-02:AAPL:CNMS", "date": "2026-10-02", "ticker": "AAPL", "market": "CNMS",
        "shortVolume": 1234567.5, "shortExemptVolume": 0, "totalVolume": 3000000, "shortRatio": 0.41,
        "provenance": PROVENANCE,
    }],
    "wiki/pageviews/2026/2026-10-05.json": [{
        "id": "en.wikipedia:Nvidia:2026-10-04", "project": "en.wikipedia", "article": "Nvidia",
        "day": "2026-10-04", "views": 12345, "tickers": ["NVDA"], "provenance": PROVENANCE,
    }],
    "cot/legacy-futures/2026/2026-10-05.json": [{
        "id": "2026-09-29:13874A", "reportDate": "2026-09-29", "contractCode": "13874A",
        "marketName": "E-MINI S&P 500", "openInterest": 2000000, "commercialLong": 1000,
        "commercialShort": 2000, "nonCommercialLong": 3000, "nonCommercialShort": 4000,
        "nonReportableLong": 5000, "provenance": PROVENANCE,
    }],
}  # fmt: skip
PUBLISHED = ns(datetime(2026, 10, 5, 16, 15, tzinfo=UTC))  # 커밋 16:00Z + 15분 여유


def test_trackers_events_and_features_with_the_dump_publish_time(tmp_path):
    assert (
        run(tmp_path, trackers_router(DELTAS), "--source", "luxalgo_mt", "--days", "3", now=RUN)
        == 0
    )
    events = rows(tmp_path, "events", "market=US/period=2026")
    by_kind = {(e["source_event_kind"], e["instrument_id"]): e for e in events}
    assert set(by_kind) == {
        ("MT:insider:4:S", "US-000000015"),
        ("MT:fda:SUPPL:AP", "US-000000016"),
        ("MT:fda:SUPPL:AP", "US-000000015"),
    }
    first = by_kind[("MT:insider:4:S", "US-000000015")]
    # 가용 시각 = 덤프 커밋 + 여유(원 공시 filedAt 은 날짜뿐), 수신 이하 · 정확한 순간.
    assert first["available_at_ns"] == PUBLISHED and first["availability_policy"] == "EXACT"
    assert first["ingested_at_ns"] == RUN and first["occurred_at_ns"] is None
    payload = json.loads(first["payload_json"])
    assert (
        payload["pricePerShare"] == "230.15" and payload["shares"] == 1000
    )  # 소수 = 원문 표기 문자열
    assert payload["provenance"]["sourceUrl"].startswith("https://www.sec.gov/")
    assert {e["source_event_id"] for e in events if e["event_kind"] == "FDA_APPLICATION"} == {
        "NDA021436:SUPPL:12@AAPL", "NDA021436:SUPPL:12@NVDA",
    }  # fmt: skip
    fed = rows(tmp_path, "events", "market=GLOBAL/period=2026")
    assert [(e["event_kind"], e["instrument_id"]) for e in fed] == [("FED_COMMUNICATION", None)]

    shvol = {
        r["feature_id"]: r
        for r in rows(
            tmp_path, "features", "market=US/scope=INSTRUMENT/set=us_shvol/period=2026-10"
        )
    }
    assert (
        shvol["us_shvol__cnms_short_volume"]["value_raw"],
        shvol["us_shvol__cnms_short_volume"]["value_scale"],
    ) == (12345675, 1)
    zero = shvol["us_shvol__cnms_short_exempt_volume"]
    assert (zero["value_raw"], zero["quality"]) == (0, "HEALTHY")  # 0 은 값이다
    assert shvol["us_shvol__cnms_total_volume"]["ts_ns"] == ns(
        datetime(2026, 10, 2, 9, 30, tzinfo=NY)
    )
    wiki = rows(tmp_path, "features", "market=US/scope=INSTRUMENT/set=us_wiki/period=2026-10")
    assert [(r["instrument_id"], r["feature_id"], r["value_raw"], r["ts_ns"]) for r in wiki] == [
        (
            "US-000000016",
            "us_wiki__en_wikipedia_nvidia_views",
            12345,
            ns(datetime(2026, 10, 4, tzinfo=UTC)),
        )
    ]
    cot = {
        r["feature_id"]: r
        for r in rows(tmp_path, "features", "market=US/scope=MARKET/period=2026-09")
    }
    assert cot["cot_13874a_open_interest"]["value_raw"] == 2_000_000
    assert cot["cot_13874a_open_interest"]["ts_ns"] == ns(datetime(2026, 9, 29, 16, 0, tzinfo=NY))
    assert cot["cot_13874a_nonreportable_short"]["quality"] == "MISSING"  # 칸 없음 = 결측, 0 아님

    found = manifests(tmp_path)
    assert any("ZZZZ:UNKNOWN" in m["unresolved_symbols"] for m in found)
    lines = [line for m in found for line in m["skipped"]]
    assert any("티커 없는(미해석) 행 1개" in line for line in lines)
    assert any("cot: manifest stale=true" in line for line in lines)


def test_rerun_reobserves_and_a_changed_row_is_the_next_revision(tmp_path):
    assert (
        run(
            tmp_path,
            trackers_router(DELTAS),
            "--source",
            "luxalgo_mt",
            "--datasets",
            "fda",
            now=RUN,
        )
        == 0
    )
    assert generation(tmp_path, "events", "market=US/period=2026") == 1
    assert (
        run(
            tmp_path,
            trackers_router(DELTAS),
            "--source",
            "luxalgo_mt",
            "--datasets",
            "fda",
            now=RUN + 60,
        )
        == 0
    )
    assert (
        generation(tmp_path, "events", "market=US/period=2026") == 1
    )  # 재관측 — 새 generation 없음
    changed = {**DELTAS, "fda/approvals/2026/2026-10-05.json": [fda(status="TA")]}
    assert (
        run(
            tmp_path,
            trackers_router(changed),
            "--source",
            "luxalgo_mt",
            "--datasets",
            "fda",
            now=RUN + 120,
        )
        == 0
    )
    events = rows(tmp_path, "events", "market=US/period=2026")
    revised = [e for e in events if e["revision"] == 1]
    assert {e["source_event_id"] for e in revised} == {
        "NDA021436:SUPPL:12@AAPL",
        "NDA021436:SUPPL:12@NVDA",
    }
    assert all(e["supersedes"].endswith(":0") for e in revised)
    assert len(events) == 4  # 원래 판본은 그대로


def test_without_the_commit_time_availability_is_the_receipt(tmp_path):
    router = trackers_router(DELTAS, commit_date=None)
    assert run(tmp_path, router, "--source", "luxalgo_mt", "--datasets", "insider", now=RUN) == 0
    (event,) = rows(tmp_path, "events", "market=US/period=2026")
    assert event["available_at_ns"] == RUN
    assert any(
        "커밋 시각을 못 얻었다" in line for m in manifests(tmp_path) for line in m["skipped"]
    )


def test_available_at_never_exceeds_the_receipt():
    assert mt.available_of(published_ns=10, received_ns=5, primary_ns=None) == 5
    assert mt.available_of(published_ns=3, received_ns=9, primary_ns=7) == 7


# ── CFTC COT ─────────────────────────────────────────────────────────────


def test_cftc_cot_uses_the_row_update_time_and_keeps_blanks_missing(tmp_path):
    body = [
        {
            ":updated_at": "2026-10-03T19:31:02.000Z", "report_date_as_yyyy_mm_dd": "2026-09-29T00:00:00.000",
            "cftc_contract_market_code": "001602", "open_interest_all": "287046",
            "noncomm_postions_spread_all": "51534", "comm_positions_long_all": "", "traders_tot_all": "315",
        },
        {"report_date_as_yyyy_mm_dd": "2026-09-29T00:00:00.000", "cftc_contract_market_code": "067651",
         "open_interest_all": "100"},
    ]  # fmt: skip
    seen = []

    def socrata(request):
        seen.append(dict(request.url.params))
        return httpx.Response(200, json=body)

    assert run(tmp_path, Router({"publicreporting.cftc.gov/resource/6dca-aqww.json": socrata}),
               "--source", "cftc_cot", "--weeks", "2", now=RUN) == 0  # fmt: skip
    assert seen[0]["$select"] == ":*, *" and "2026-09-22" in seen[0]["$where"]
    cot = {
        r["feature_id"]: r
        for r in rows(tmp_path, "features", "market=US/scope=MARKET/period=2026-09")
    }
    assert cot["cot_001602_open_interest"]["available_at_ns"] == ns(
        datetime(2026, 10, 3, 19, 31, 2, tzinfo=UTC)
    )
    assert cot["cot_001602_noncommercial_spread"]["value_raw"] == 51534
    assert cot["cot_001602_commercial_long"]["quality"] == "MISSING"
    assert cot["cot_067651_open_interest"]["available_at_ns"] == RUN
    assert any(
        "시스템 갱신 시각 없는 행 1개" in line for m in manifests(tmp_path) for line in m["skipped"]
    )


# ── FINRA 공매도 잔고 ────────────────────────────────────────────────────


def test_finra_short_interest_marks_default_zero_and_uses_the_receipt(tmp_path):
    posted = []

    def api(request):
        body = json.loads(request.content)
        posted.append(body)
        data = [
            {"settlementDate": "2026-09-15", "symbolCode": "AAPL", "currentShortPositionQuantity": 120000000,
             "previousShortPositionQuantity": 110000000, "averageDailyVolumeQuantity": 0,
             "daysToCoverQuantity": 2.5, "changePercent": 9.09, "changePreviousNumber": 10000000,
             "stockSplitFlag": None, "revisionFlag": "R"},
            {"settlementDate": "2026-09-15", "symbolCode": "QQQQX", "currentShortPositionQuantity": 1},
        ]  # fmt: skip
        return httpx.Response(200, json=data if body["offset"] == 0 else [])

    router = Router({"api.finra.org/data/group/otcMarket/name/consolidatedShortInterest": api})
    assert run(tmp_path, router, "--source", "finra_shint", now=RUN) == 0
    assert posted[0]["dateRangeFilters"][0]["fieldName"] == "settlementDate"
    got = {
        r["feature_id"]: r
        for r in rows(
            tmp_path, "features", "market=US/scope=INSTRUMENT/set=us_shint/period=2026-09"
        )
    }
    assert got["us_shint__short_position"]["value_raw"] == 120_000_000
    assert (
        got["us_shint__avg_daily_volume"]["quality"] == "DEGRADED"
    )  # 원천 기본값 0 과 실제 0 을 구분 못 한다
    assert got["us_shint__days_to_cover"]["value"] == 2.5
    assert (
        got["us_shint__prior_revised"]["value"] == 1.0
        and got["us_shint__stock_split"]["value"] == 0.0
    )
    assert got["us_shint__short_position"]["available_at_ns"] == RUN
    assert got["us_shint__short_position"]["ts_ns"] == ns(datetime(2026, 9, 15, 16, 0, tzinfo=NY))
    assert any("QQQQX:UNKNOWN" in m["unresolved_symbols"] for m in manifests(tmp_path))


# ── Cboe ─────────────────────────────────────────────────────────────────


def test_cboe_history_and_put_call_archive(tmp_path):
    vix = "DATE,OPEN,HIGH,LOW,CLOSE\n09/01/2026,15.0,16.0,14.0,15.5\n10/01/2026,16.1,17,15.5,16.5\n10/02/2026,,17,15,16.0\n"
    pc = ("Cboe Volume and Put/Call Ratio data is provided for informational purposes only.,,,,\n"
          "Cboe PUT/CALL RATIO,,,,\nDATE,CALL,PUT,TOTAL,P/C Ratio\n10/01/2026,1000,900,1900,0.90\n")  # fmt: skip
    router = Router({
        "cdn.cboe.com/api/global/us_indices/daily_prices/VIX_History.csv": vix,
        "cdn.cboe.com/resources/options/volume_and_call_put_ratios/totalpc.csv": pc,
    })  # fmt: skip
    assert (
        run(
            tmp_path,
            router,
            "--source",
            "cboe",
            "--indices",
            "VIX,NOPE",
            "--pc-files",
            "totalpc",
            now=RUN,
        )
        == 0
    )
    got = {
        (r["feature_id"], r["ts_ns"]): r
        for r in rows(tmp_path, "features", "market=US/scope=MARKET/period=2026-10")
    }
    day1 = ns(datetime(2026, 10, 1, 9, 30, tzinfo=NY))
    assert got[("cboe_vix_close", day1)]["value"] == 16.5
    assert (
        got[("cboe_vix_open", ns(datetime(2026, 10, 2, 9, 30, tzinfo=NY)))]["quality"] == "MISSING"
    )
    assert got[("cboe_pc_totalpc_call", day1)]["value_raw"] == 1000
    assert got[("cboe_pc_totalpc_p_c_ratio", day1)]["value"] == 0.9
    assert all(r["available_at_ns"] == RUN for r in got.values())
    # 기본 창(10일) 밖의 9/1 은 행이 아니다(매일 수백 개 월 파티션을 다시 읽지 않게).
    assert generation(tmp_path, "features", "market=US/scope=MARKET/period=2026-09") is None
    assert any(
        "cboe_nope_" in line and "HTTP 404" in line
        for m in manifests(tmp_path)
        for line in m["skipped"]
    )


# ── Alpha Vantage ────────────────────────────────────────────────────────


class Ledger:
    def __init__(self, allow: int) -> None:
        self.allow = allow
        self.log: list[tuple[str, str]] = []

    def reserve(self, function):
        if self.allow <= 0:
            return False, "BUDGET_EXHAUSTED 20/20"
        self.allow -= 1
        self.log.append(("reserve", function))
        return True, None

    def settle(self, function, outcome):
        self.log.append(("settle", outcome))


def av_router(estimate: str, *, note_for: str | None = None):
    def query(request):
        params = dict(request.url.params)
        assert params["function"] == "EARNINGS_ESTIMATES" and params["apikey"] == "AVKEY123456"
        if params["symbol"] == note_for:
            return httpx.Response(
                200, json={"Information": "Our standard API rate limit is 25 requests per day."}
            )
        return httpx.Response(200, content=json.dumps({
            "symbol": params["symbol"],
            "estimates": [{"date": "2026-12-31", "horizon": "fiscal quarter", "eps_estimate_average": estimate,
                           "eps_estimate_average_30_days_ago": "2.00"}],
        }).encode())  # fmt: skip

    return Router({"www.alphavantage.co/query": query})


AV_ENV = {"ALPHA_VANTAGE_API_KEY": "AVKEY123456"}


def test_av_estimates_snapshots_become_revisions_and_respect_the_ledger(tmp_path, capsys):
    ledger = Ledger(allow=2)
    code = run(tmp_path, av_router("2.10"), "--source", "av_estimates", "--symbols", "AAPL,NVDA,MSFT",
               now=RUN, environ=AV_ENV, ledger=ledger)  # fmt: skip
    assert code == 0
    assert [entry for entry in ledger.log if entry[0] == "settle"] == [
        ("settle", "OK"),
        ("settle", "OK"),
    ]
    events = rows(tmp_path, "events", "market=US/period=2026")
    assert {e["source_event_id"] for e in events} == {
        "EARNINGS_ESTIMATES:AAPL",
        "EARNINGS_ESTIMATES:NVDA",
    }
    assert all(e["available_at_ns"] == RUN for e in events)
    lines = [line for m in manifests(tmp_path) for line in m["skipped"]]
    assert any("예산 거절" in line and "MSFT" in line for line in lines)
    # 다음 날: AAPL 추정치가 바뀌었다 → revision 1(앞 판본 유지), NVDA 같은 값 → 재관측.
    later = RUN + 86_400 * 10**9
    assert run(tmp_path, av_router("2.20"), "--source", "av_estimates", "--symbols", "AAPL", now=later,
               environ=AV_ENV, ledger=Ledger(allow=5)) == 0  # fmt: skip
    events = rows(tmp_path, "events", "market=US/period=2026")
    aapl = sorted(
        (e["revision"], e["available_at_ns"])
        for e in events
        if e["source_event_id"].endswith("AAPL")
    )
    assert aapl == [(0, RUN), (1, later)]
    assert "AVKEY123456" not in capsys.readouterr().out


def test_av_estimates_stops_on_the_rate_limit_text_and_refuses_without_a_ledger(tmp_path, capsys):
    ledger = Ledger(allow=5)
    assert run(tmp_path, av_router("2.1", note_for="AAPL"), "--source", "av_estimates", "--symbols", "AAPL,NVDA",
               now=RUN, environ=AV_ENV, ledger=ledger, commit=False) == 2  # fmt: skip
    assert ("settle", "UPSTREAM_LIMIT_OR_ERROR") in ledger.log
    assert sum(1 for kind, _ in ledger.log if kind == "reserve") == 1  # NVDA 는 부르지 않았다
    capsys.readouterr()
    assert run(tmp_path, av_router("2.1"), "--source", "av_estimates", "--symbols", "AAPL", now=RUN,
               environ=AV_ENV, ledger=None) == 2  # fmt: skip
    assert "예산 원장" in capsys.readouterr().err


def test_job_refusals(tmp_path, capsys):
    from stockbot_io.jobs import ingest_open_data as job

    assert job.main(["--source", "cboe", "--canonical-root", str(tmp_path / "x"), "--features-root",
                     str(tmp_path / "lake" / "features"), "--state-dir", str(tmp_path)]) == 3  # fmt: skip
    assert job.main(["--source", "cboe", "--canonical-root", str(tmp_path / "lake" / "canonical"),
                     "--features-root", str(tmp_path / "lake" / "features"), "--state-dir", str(tmp_path),
                     "--commit"]) == 2  # fmt: skip
    assert "--symbol-master" in capsys.readouterr().err


@pytest.mark.parametrize("today,expected", [((2026, 10, 3), "2026q3"), ((2026, 1, 9), "2025q4")])
def test_previous_quarter_for_the_wrapper(today, expected):
    import importlib.util
    from pathlib import Path

    path = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs" / "open_data.py"
    spec = importlib.util.spec_from_file_location("open_data_job", path)
    module = importlib.util.module_from_spec(spec)
    import sys

    sys.path.insert(0, str(path.parent))
    spec.loader.exec_module(module)
    from datetime import date

    assert module.previous_quarter(date(*today)) == expected
