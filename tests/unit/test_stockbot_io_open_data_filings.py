"""DAT-24 US 공시·관계 원천(관측 전용) — SEC FSDS(as-filed 재무) · SEC N-PORT(보유) · Hoberg-Phillips TNIC/VTNIC · Sampoq 공급망.

오프라인 모의 zip·CSV(칸 = SEC readme · HP readme · Sampoq 데이터 카드 표기). 보는 것:
① FSDS: ``accepted`` 를 미 동부로 읽은 정확한 가용 시각 · 자기 기간 사실만 · 연결 실체·표준 태그·차원 없음 · 정정판의 다른 값 =
  revision(원래 값 보존) · 같은 값 = 재관측 ② N-PORT: 같은 (시리즈, 보고일)의 정정판만 · 판정된 펀드의 보유 = STAKE 간선 ·
  발행 종목 집계 · 가용 = 데이터셋 Last-Modified ③ HP: 마지막 해만(기본) · 자기 줄 버림 · 크로스워크로만 판정 · 같은 릴리스
  재실행 = 행을 읽지 않는 재관측 · VTNIC 상위 K ④ Sampoq: 제출자 관점 방향 · 미해석 상대는 이름 노드 · DEGRADED.
``relations.v1`` 바인딩(``stockcore.relations_partition``)이 없는 stockcore 는 건너뛴다(통합 때 stock-py 재설치).
"""

from __future__ import annotations

import json
from datetime import UTC, datetime
from zoneinfo import ZoneInfo

import httpx
import pytest

from ._open_data_harness import (
    Router,
    generation,
    manifests,
    ns,
    require_relations_binding,
    rows,
    run,
    tsv,
    zip_bytes,
)
from ._open_data_harness import resolver as resolver

pytestmark = pytest.mark.usefixtures("resolver")
NY = ZoneInfo("America/New_York")
RUN = ns(datetime(2026, 10, 6, 3, 0, tzinfo=UTC))
SEC_ENV = {"SEC_USER_AGENT": "stockbot-test ops@example.invalid"}
TICKERS = {
    "0": {"cik_str": 320193, "ticker": "AAPL", "title": "Apple Inc."},
    "1": {"cik_str": 1045810, "ticker": "NVDA", "title": "NVIDIA"},
    "2": {"cik_str": 999, "ticker": "ZZZQ", "title": "Unknown"},
}


@pytest.fixture(autouse=True)
def _binding():
    require_relations_binding()


# ── SEC FSDS ─────────────────────────────────────────────────────────────

SUB_HEADER = ["adsh", "cik", "name", "form", "period", "fy", "fp", "filed", "accepted", "prevrpt"]
NUM_HEADER = [
    "adsh",
    "tag",
    "version",
    "coreg",
    "ddate",
    "qtrs",
    "uom",
    "segments",
    "value",
    "footnote",
]
ORIGINAL = "0000320193-26-000010"
AMENDED = "0000320193-26-000020"


def fsds_zip(*, amended: bool) -> bytes:
    subs = [
        [ORIGINAL, "320193", "Apple Inc.", "10-Q", "20260630", "2026", "Q3", "20260801", "2026-08-01 16:05:12.0", "1"],
        ["0001045810-26-000001", "1045810", "NVIDIA", "8-K", "20260630", "2026", "Q2", "20260801", "2026-08-01 08:00:00.0", "0"],
    ]  # fmt: skip
    nums = [
        [ORIGINAL, "Revenues", "us-gaap/2025", "", "20260630", "1", "USD", "", "94036000000.0000", ""],
        [ORIGINAL, "Revenues", "us-gaap/2025", "", "20250630", "1", "USD", "", "85000000000.0000", ""],
        [ORIGINAL, "Revenues", "us-gaap/2025", "", "20260630", "3", "USD", "", "290000000000.0000", ""],
        [ORIGINAL, "Assets", "us-gaap/2025", "", "20260630", "0", "USD", "", "350000000000.0000", ""],
        [ORIGINAL, "EarningsPerShareBasic", "us-gaap/2025", "", "20260630", "1", "USD/shares", "", "1.4000", ""],
        [ORIGINAL, "Revenues", "us-gaap/2025", "AppleSub", "20260630", "1", "USD", "", "1.0000", ""],
        [ORIGINAL, "CustomThing", ORIGINAL, "", "20260630", "1", "USD", "", "5.0000", ""],
        [ORIGINAL, "Revenues", "us-gaap/2025", "", "20260630", "1", "USD", "BusinessSegments=Services;", "2.0000", ""],
        [ORIGINAL, "GrossProfit", "us-gaap/2025", "", "20260630", "1", "USD", "", "", ""],
    ]  # fmt: skip
    if amended:
        subs.append([AMENDED, "320193", "Apple Inc.", "10-Q/A", "20260630", "2026", "Q3", "20260910", "2026-09-10 08:00:00.0", "0"])  # fmt: skip
        nums += [
            [AMENDED, "Revenues", "us-gaap/2025", "", "20260630", "1", "USD", "", "94100000000.0000", ""],
            [AMENDED, "Assets", "us-gaap/2025", "", "20260630", "0", "USD", "", "350000000000.0000", ""],
        ]  # fmt: skip
    return zip_bytes({"sub.txt": tsv(SUB_HEADER, subs), "num.txt": tsv(NUM_HEADER, nums)})


def fsds_router(*, amended: bool) -> Router:
    return Router({
        "www.sec.gov/files/company_tickers.json": TICKERS,
        "www.sec.gov/files/dera/data/financial-statement-data-sets/2026q3.zip": fsds_zip(amended=amended),
    })  # fmt: skip


def test_fsds_keeps_as_filed_values_with_the_acceptance_instant(tmp_path):
    args = ("--source", "sec_fsds", "--period", "2026q3")
    assert run(tmp_path, fsds_router(amended=False), *args, now=RUN, environ=SEC_ENV) == 0
    facts = rows(tmp_path, "fundamentals", "market=US/period=2026")
    by_metric = {(f["metric_id"], f["revision"]): f for f in facts}
    assert set(by_metric) == {
        ("us-gaap:Revenues", 0),
        ("us-gaap:Assets", 0),
        ("us-gaap:EarningsPerShareBasic", 0),
    }
    revenue = by_metric[("us-gaap:Revenues", 0)]
    accepted = ns(datetime(2026, 8, 1, 16, 5, 12, tzinfo=NY))  # 16:05:12 EDT = 20:05:12Z
    assert revenue["available_at_ns"] == accepted and revenue["availability_policy"] == "EXACT"
    assert (revenue["value_raw"], revenue["value_scale"], revenue["unit"], revenue["currency"]) == (
        94036000000,
        0,
        "USD",
        "USD",
    )
    assert (revenue["fiscal_kind"], revenue["fiscal_start"], revenue["fiscal_end"]) == (
        "Q",
        None,
        "2026-06-30",
    )
    assert (revenue["source_filing_id"], revenue["source_form"], revenue["source_fp"]) == (
        ORIGINAL,
        "10-Q",
        "Q3",
    )
    assert by_metric[("us-gaap:Assets", 0)]["fiscal_kind"] == "Q"  # 시점 사실 = 제출 fp(Q3)
    eps = by_metric[("us-gaap:EarningsPerShareBasic", 0)]
    assert (eps["value_raw"], eps["value_scale"], eps["currency"]) == (14, 1, None)
    lines = [line for m in manifests(tmp_path) for line in m["skipped"]]
    for label in ("공동 등록인 사실 1건", "회사 고유 태그 1건", "차원(세그먼트) 사실 1건", "비교 기간 1건",
                  "fundamentals 에 없는 기간(9개월 등) 1건", "값·기간 없음 1건", "정기 보고서"):  # fmt: skip
        assert any(label in line for line in lines), label
    assert not list((tmp_path / "state" / "open_data" / "sec_fsds").glob("*.zip"))  # 캐시 정리

    # 같은 데이터셋 재실행 = 재관측(새 generation 없음).
    assert run(tmp_path, fsds_router(amended=False), *args, now=RUN + 60, environ=SEC_ENV) == 0
    assert generation(tmp_path, "fundamentals", "market=US/period=2026") == 1
    # 정정판(10-Q/A)의 다른 매출 = revision 1(원래 값 남음), 같은 자산 = 재관측.
    assert run(tmp_path, fsds_router(amended=True), *args, now=RUN + 120, environ=SEC_ENV) == 0
    facts = rows(tmp_path, "fundamentals", "market=US/period=2026")
    revenues = sorted(
        (f["revision"], f["value_raw"], f["source_filing_id"])
        for f in facts
        if f["metric_id"] == "us-gaap:Revenues"
    )
    assert revenues == [(0, 94036000000, ORIGINAL), (1, 94100000000, AMENDED)]
    assert sum(f["metric_id"] == "us-gaap:Assets" for f in facts) == 1


def test_fsds_needs_the_sec_user_agent(tmp_path, capsys):
    assert (
        run(
            tmp_path,
            fsds_router(amended=False),
            "--source",
            "sec_fsds",
            "--period",
            "2026q3",
            now=RUN,
        )
        == 2
    )
    assert "User-Agent" in capsys.readouterr().err


FSDS_PAGE = "www.sec.gov/data-research/sec-markets-data/financial-statement-data-sets"


def fsds_listing(*quarters: str) -> str:
    """SEC 데이터셋 페이지 모양(2026-10-03 실독: ``<a href="/files/dera/data/financial-statement-data-sets/2026q2.zip"
    download>2026 Q2</a>``)."""
    return "<table>" + "".join(
        f'<tr><td><a href="/files/dera/data/financial-statement-data-sets/{q}.zip" download>{q}</a></td></tr>'
        for q in quarters
    ) + "</table>"


def quarter_ledger(tmp_path, source="sec_fsds"):
    path = tmp_path / "state" / "open_data" / "sec_quarters" / f"{source}.json"
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else None


def zip_calls(router: Router) -> list[str]:
    return [r.url.path.rsplit("/", 1)[1] for r in router.calls if r.url.path.endswith(".zip")]


def test_fsds_without_period_takes_published_quarters_and_resumes_from_the_ledger(tmp_path):
    """2026-10-03 두 번째 실행: 래퍼가 오늘의 앞 분기 ``2026q3`` 을 넘겨 HTTP 404(미게시) = 종료코드 2. 이제 ``--period`` 가
    없으면 SEC 목록의 최근 게시 분기 + 원장에 없는 앞 분기를 받고, 끝났지만 목록에 없는 분기는 사유 줄이다."""
    routes = {
        "www.sec.gov/files/company_tickers.json": TICKERS,
        FSDS_PAGE: fsds_listing("2025q4", "2026q1", "2026q2"),
        "www.sec.gov/files/dera/data/financial-statement-data-sets/2026q2.zip": fsds_zip(amended=False),
    }  # fmt: skip
    first = Router(dict(routes))  # 2026q1 zip 은 404 — 원장에 남지 않고 다음 실행이 다시
    args = ("--source", "sec_fsds", "--backfill-quarters", "1")
    assert run(tmp_path, first, *args, now=RUN, environ=SEC_ENV) == 2
    assert zip_calls(first) == ["2026q2.zip", "2026q1.zip"]  # 최근 것부터 · 2026q3 는 부르지 않는다
    assert set(quarter_ledger(tmp_path)["done"]) == {"2026q2"}
    lines = [line for m in manifests(tmp_path) for line in m["skipped"]]
    assert any("2026q3 은 분기가 끝났지만 SEC 목록에 아직 없다" in line for line in lines)
    assert any("대상 2026q1~2026q2 2분기" in line for line in lines)
    assert rows(tmp_path, "fundamentals", "market=US/period=2026")

    routes["www.sec.gov/files/dera/data/financial-statement-data-sets/2026q1.zip"] = fsds_zip(amended=False)
    second = Router(dict(routes))
    assert run(tmp_path, second, *args, now=RUN + 60, environ=SEC_ENV) == 0
    assert zip_calls(second) == ["2026q1.zip"]
    assert set(quarter_ledger(tmp_path)["done"]) == {"2026q1", "2026q2"}

    third = Router(dict(routes))
    before = len(manifests(tmp_path))
    assert run(tmp_path, third, *args, now=RUN + 120, environ=SEC_ENV) == 0
    assert zip_calls(third) == []  # 받을 분기 없음 — 목록 페이지만
    [noop] = manifests(tmp_path)[before:]
    assert noop["exit_code"] == 0 and any("이번 없음" in line for line in noop["skipped"])

    # 운영자가 분기를 지정한 실행도 원장에(자동 판정이 다시 받지 않게) · dry-run 은 원장을 바꾸지 않는다.
    routes["www.sec.gov/files/dera/data/financial-statement-data-sets/2025q4.zip"] = fsds_zip(amended=False)
    assert run(tmp_path, Router(dict(routes)), "--source", "sec_fsds", "--period", "2025q4", now=RUN + 180,
               environ=SEC_ENV, commit=False) == 0  # fmt: skip
    assert "2025q4" not in quarter_ledger(tmp_path)["done"]
    assert run(tmp_path, Router(dict(routes)), "--source", "sec_fsds", "--period", "2025q4", now=RUN + 240,
               environ=SEC_ENV) == 0  # fmt: skip
    assert "2025q4" in quarter_ledger(tmp_path)["done"]


def test_sec_listing_without_quarter_links_is_a_failure_not_an_empty_list(tmp_path):
    router = Router({"www.sec.gov/data-research/sec-markets-data/form-n-port-data-sets": "<html>maintenance</html>"})
    assert run(tmp_path, router, "--source", "sec_nport", now=RUN, environ=SEC_ENV) == 2
    [manifest] = manifests(tmp_path)
    assert "zip 링크가 없다" in manifest["error"]
    assert zip_calls(router) == []
    assert quarter_ledger(tmp_path, "sec_nport") is None


@pytest.mark.parametrize(
    ("today", "listed", "unpublished", "todo"),
    [
        ((2026, 10, 3), ["2026q1", "2026q2"], "2026q3", ["2026q2", "2026q1"]),
        ((2026, 10, 20), ["2026q2", "2026q3"], None, ["2026q3", "2026q2"]),
        ((2027, 1, 2), ["2026q2"], "2026q4, 2026q3", ["2026q2"]),
    ],
)
def test_plan_quarters(today, listed, unpublished, todo):
    from datetime import date

    from stockbot_io.providers.us.sec_quarters import plan_quarters

    plan = plan_quarters(
        "sec_fsds", listed, set(), today=date(*today), backfill=8, max_per_run=4
    )
    assert plan.todo == todo
    assert any(unpublished in n for n in plan.notes) if unpublished else len(plan.notes) == 1
    capped = plan_quarters("sec_fsds", listed, set(), today=date(*today), backfill=8, max_per_run=1)
    assert capped.todo == todo[:1]
    assert ("다음 실행" in capped.notes[-1]) == (len(todo) > 1)


# ── SEC N-PORT ───────────────────────────────────────────────────────────

LOSER, WINNER, MUTUAL = "0000000001-26-000001", "0000000001-26-000002", "0000000002-26-000001"
HOLD_HEADER = ["ACCESSION_NUMBER", "HOLDING_ID", "ISSUER_NAME", "ISSUER_LEI", "ISSUER_TITLE", "ISSUER_CUSIP",
               "BALANCE", "UNIT", "CURRENCY_CODE", "CURRENCY_VALUE", "PERCENTAGE", "PAYOFF_PROFILE", "ASSET_CAT",
               "ISSUER_TYPE", "INVESTMENT_COUNTRY"]  # fmt: skip


def nport_zip() -> bytes:
    # 날짜 = SEC 데이터셋 실표기 ``DD-MON-YYYY``(2026q2 zip 실측). 글자 순서로는 LOSER(30-JUL)가 WINNER(02-AUG)보다 뒤라
    # 날짜로 읽지 않으면 앞선 제출이 승자가 된다(DAT-24d 전: 보고일을 못 읽어 집계 0).
    return zip_bytes({
        "SUBMISSION.tsv": tsv(
            ["ACCESSION_NUMBER", "FILING_DATE", "SUB_TYPE", "REPORT_ENDING_PERIOD", "REPORT_DATE", "IS_LAST_FILING"],
            [[LOSER, "30-JUL-2026", "NPORT-P", "31-DEC-2026", "30-JUN-2026", "N"],
             [WINNER, "02-AUG-2026", "NPORT-P/A", "31-DEC-2026", "30-JUN-2026", "N"],
             [MUTUAL, "21-AUG-2026", "NPORT-P", "31-DEC-2026", "30-JUN-2026", "N"]],
        ),
        "REGISTRANT.tsv": tsv(["ACCESSION_NUMBER", "CIK", "REGISTRANT_NAME"],
                              [[LOSER, "1", "SPDR Trust"], [WINNER, "1", "SPDR Trust"], [MUTUAL, "2", "Vanguard"]]),
        "FUND_REPORTED_INFO.tsv": tsv(
            ["ACCESSION_NUMBER", "SERIES_NAME", "SERIES_ID", "NET_ASSETS"],
            [[LOSER, "SPDR S&P 500", "S000002277", "1"], [WINNER, "SPDR S&P 500", "S000002277", "1"],
             [MUTUAL, "500 Index", "S000009999", "1"]],
        ),
        "FUND_REPORTED_HOLDING.tsv": tsv(HOLD_HEADER, [
            [LOSER, "1", "Apple Inc", "", "Common", "037833100", "1000", "NS", "USD", "230000", "7.0", "Long", "EC", "CORP", "US"],
            [WINNER, "11", "Apple Inc", "", "Common", "037833100", "1100", "NS", "USD", "253000", "7.1", "Long", "EC", "CORP", "US"],
            [WINNER, "12", "US Treasury", "", "Note", "912828XX0", "1000000", "PA", "USD", "990000", "30.0", "Long", "DBT", "UST", "US"],
            [MUTUAL, "21", "Apple Inc", "", "Common", "037833100", "500", "NS", "USD", "115000", "0.5", "Long", "EC", "CORP", "US"],
        ]),
        "IDENTIFIERS.tsv": tsv(["HOLDING_ID", "IDENTIFIERS_ID", "IDENTIFIER_ISIN", "IDENTIFIER_TICKER"],
                               [["1", "1", "US0378331005", "AAPL"], ["11", "2", "US0378331005", "AAPL"],
                                ["21", "3", "US0378331005", "aapl "]]),
    })  # fmt: skip


def test_nport_edges_for_resolved_funds_and_issuer_aggregates(tmp_path):
    lm = "Wed, 30 Sep 2026 12:00:00 GMT"
    router = Router({
        "www.sec.gov/files/company_tickers_mf.json": {
            "fields": ["cik", "seriesId", "classId", "symbol"],
            "data": [[1, "S000002277", "C000006098", "SPY"], [2, "S000009999", "C000000001", "VFIAX"]],
        },
        "www.sec.gov/files/dera/data/form-n-port-data-sets/2026q3_nport.zip":
            httpx.Response(200, content=nport_zip(), headers={"Last-Modified": lm}),
    })  # fmt: skip
    assert (
        run(
            tmp_path,
            router,
            "--source",
            "sec_nport",
            "--period",
            "2026q3",
            now=RUN,
            environ=SEC_ENV,
        )
        == 0
    )
    published = ns(datetime(2026, 9, 30, 12, 0, tzinfo=UTC))
    edges = rows(tmp_path, "relations", "source=sec_nport/period=2026")
    got = {e["source_edge_id"]: e for e in edges}
    assert set(got) == {f"{WINNER}:11", f"{WINNER}:12"}  # 정정판만 · 판정된 펀드(SPY)만
    apple = got[f"{WINNER}:11"]
    assert (apple["relation_kind"], apple["src_node"], apple["src_instrument_id"]) == (
        "STAKE",
        "nport_series:S000002277",
        "US-000000018",
    )
    assert (apple["dst_node"], apple["dst_instrument_id"]) == ("cusip:037833100", "US-000000015")
    assert (apple["weight_raw"], apple["weight_scale"], apple["period"]) == (71, 1, "2026-06-30")
    assert apple["available_at_ns"] == published
    treasury = got[f"{WINNER}:12"]
    assert (treasury["dst_node"], treasury["dst_instrument_id"]) == ("cusip:912828XX0", None)
    agg = {
        r["feature_id"]: r
        for r in rows(
            tmp_path, "features", "market=US/scope=INSTRUMENT/set=us_nport/period=2026-06"
        )
    }
    assert agg["us_nport__fund_holders"]["value_raw"] == 2  # SPY 정정판 + VFIAX(앞선 제출은 빠짐)
    assert agg["us_nport__balance_shares_sum"]["value_raw"] == 1600
    assert agg["us_nport__value_sum"]["value_raw"] == 368000
    assert agg["us_nport__value_sum"]["ts_ns"] == ns(datetime(2026, 6, 30, 16, 0, tzinfo=NY))
    lines = [line for m in manifests(tmp_path) for line in m["skipped"]]
    assert any("앞선 제출 1건" in line for line in lines)
    assert not list((tmp_path / "state" / "open_data" / "sec_nport").iterdir())  # zip·SQLite 정리


# ── Hoberg-Phillips ──────────────────────────────────────────────────────

TNIC = (
    "year\tgvkey1\tgvkey2\tscore\n2022\t001690\t012141\t0.0812\n2023\t001690\t012141\t0.0900\n"
    "2023\t012141\t001690\t0.0900\n2023\t001690\t001690\t1.0\n2023\t001690\t099999\t0.0100\n"
)
LM = "Tue, 01 Sep 2026 00:00:00 GMT"


def hp_router(name: str, text: str) -> Router:
    host = {
        "tnic3_data.zip": "hobergphillips.tuck.dartmouth.edu/idata/tnic3_data.zip",
        "VertNetwork_10gran.zip": "faculty.marshall.usc.edu/Gerard-Hoberg/FresardHobergPhillipsDataSite/idata/VertNetwork_10gran.zip",
    }[name]  # fmt: skip
    return Router(
        {
            host: httpx.Response(
                200, content=zip_bytes({"data.txt": text}), headers={"Last-Modified": LM}
            )
        }
    )


def test_tnic3_latest_year_crosswalk_and_known_release(tmp_path):
    crosswalk = tmp_path / "gvkey.csv"
    crosswalk.write_text("gvkey,ticker\n1690,AAPL\n12141,MSFT\n", encoding="utf-8")
    args = ("--source", "hp_tnic3", "--gvkey-map", str(crosswalk))
    assert run(tmp_path, hp_router("tnic3_data.zip", TNIC), *args, now=RUN) == 0
    assert (
        generation(tmp_path, "relations", "source=hp_tnic3/period=2022") is None
    )  # 기본 = 마지막 해만
    edges = {
        e["source_edge_id"]: e for e in rows(tmp_path, "relations", "source=hp_tnic3/period=2023")
    }
    assert set(edges) == {
        "2023:001690:012141",
        "2023:012141:001690",
        "2023:001690:099999",
    }  # 자기 줄 없음
    first = edges["2023:001690:012141"]
    assert (first["relation_kind"], first["source_relation_kind"]) == ("COMPETITOR", "TNIC3")
    assert (first["src_instrument_id"], first["dst_instrument_id"]) == (
        "US-000000015",
        "US-000000017",
    )
    assert (first["weight_raw"], first["weight_scale"]) == (9, 2)
    assert edges["2023:001690:099999"]["dst_instrument_id"] is None
    assert first["available_at_ns"] == ns(datetime(2026, 9, 1, tzinfo=UTC))
    # 같은 릴리스 재실행 = 계보만 보고 재관측(행을 읽지 않는다).
    assert run(tmp_path, hp_router("tnic3_data.zip", TNIC), *args, now=RUN + 60) == 0
    assert generation(tmp_path, "relations", "source=hp_tnic3/period=2023") == 1
    assert any("같은 릴리스" in line for m in manifests(tmp_path) for line in m["skipped"])
    # 모든 해: --min-year.
    assert (
        run(tmp_path, hp_router("tnic3_data.zip", TNIC), *args, "--min-year", "2022", now=RUN + 120)
        == 0
    )
    assert generation(tmp_path, "relations", "source=hp_tnic3/period=2022") == 1


def test_vtnic_is_directional_other_and_cut_to_the_top_k(tmp_path):
    text = "gvkey1 gvkey2 vertscore year\n1690 12141 0.5 2021\n1690 99999 0.9 2021\n12141 1690 0.2 2021\n"
    assert run(tmp_path, hp_router("VertNetwork_10gran.zip", text), "--source", "hp_vtnic10", "--top-k", "1",
               now=RUN) == 0  # fmt: skip
    edges = {
        e["source_edge_id"]: e for e in rows(tmp_path, "relations", "source=hp_vtnic10/period=2021")
    }
    assert set(edges) == {"2021:001690:099999", "2021:012141:001690"}
    edge = edges["2021:001690:099999"]
    assert (edge["relation_kind"], edge["source_relation_kind"]) == (
        "OTHER",
        "VTNIC_UPSTREAM_POTENTIAL",
    )
    assert edge["src_instrument_id"] is None  # 크로스워크 없음 = 미판정 노드(간선은 남는다)
    assert any("상위 1 간선만" in line for m in manifests(tmp_path) for line in m["skipped"])


#: 실 릴리스 모양(2026-10 ``tnic3_data.zip``): readme 가 첫 항목, 자료는 해 순서 덩어리 두 개(1988~2023 이 두 번).
README = "*****************************************************\nTOP LEVEL NOTE: …\n"
TWO_RUNS = (
    "year\tgvkey1\tgvkey2\tscore\r\n2022\t1690\t12141\t0.0812\r\n2023\t1690\t12141\t0.0900\r\n"
    "2022\t12141\t1690\t0.0812\r\n2023\t12141\t1690\t0.0900\r\n"
)


def test_hp_skips_the_readme_member_and_reads_years_out_of_order(tmp_path):
    """2026-10-03 첫 실행: 첫 항목(readme)의 별표 줄을 머리로 읽어 실패 · 파일은 해 순서가 아니다."""
    release = zip_bytes({"Readme_tnic3.txt": README, "tnic3_data.txt": TWO_RUNS})
    host = "hobergphillips.tuck.dartmouth.edu/idata/tnic3_data.zip"
    router = Router({host: httpx.Response(200, content=release, headers={"Last-Modified": LM})})
    assert run(tmp_path, router, "--source", "hp_tnic3", now=RUN) == 0
    edges = {e["source_edge_id"] for e in rows(tmp_path, "relations", "source=hp_tnic3/period=2023")}
    assert edges == {"2023:001690:012141", "2023:012141:001690"}  # 두 덩어리 모두에서
    assert generation(tmp_path, "relations", "source=hp_tnic3/period=2022") is None
    # 여러 해 = 한 번 읽고 해마다 임시 파일 → 해 하나씩 커밋, 임시 파일은 지운다.
    router = Router({host: httpx.Response(200, content=release, headers={"Last-Modified": LM})})
    assert run(tmp_path, router, "--source", "hp_tnic3", "--min-year", "2022", now=RUN + 60) == 0
    edges = {e["source_edge_id"] for e in rows(tmp_path, "relations", "source=hp_tnic3/period=2022")}
    assert edges == {"2022:001690:012141", "2022:012141:001690"}
    assert not list((tmp_path / "state" / "open_data" / "hp_tnic3").iterdir())
    lines = [line for m in manifests(tmp_path) for line in m["skipped"]]
    assert any("자료 항목 tnic3_data.txt" in line for line in lines)
    assert any("hp_tnic3 2022: 간선 2" in line for line in lines)


def deflate64_zip(name: str, text: str, *, crc: int | None = None) -> bytes:
    """zip 압축 방식 9(Deflate64) 항목 하나 — VTNIC 릴리스와 같은 방식(표준 zipfile 은 쓰지도 읽지도 못한다)."""
    import struct
    import zlib

    inflate64 = pytest.importorskip("inflate64")
    data = text.encode("utf-8")
    deflater = inflate64.Deflater()
    packed = deflater.deflate(data) + deflater.flush()
    checksum = zlib.crc32(data) if crc is None else crc
    fname = name.encode("ascii")
    local = struct.pack(
        "<4sHHHHHLLLHH", b"PK\x03\x04", 20, 0, 9, 0, 0x21, checksum, len(packed), len(data), len(fname), 0
    )
    central = struct.pack(
        "<4sHHHHHHLLLHHHHHLL", b"PK\x01\x02", 20, 20, 0, 9, 0, 0x21, checksum, len(packed), len(data),
        len(fname), 0, 0, 0, 0, 0, 0,
    )  # fmt: skip
    head = local + fname + packed
    end = struct.pack("<4sHHHHLLH", b"PK\x05\x06", 0, 0, 1, 1, len(central) + len(fname), len(head), 0)
    return head + central + fname + end


VTNIC_HOST = "faculty.marshall.usc.edu/Gerard-Hoberg/FresardHobergPhillipsDataSite/idata/VertNetwork_10gran.zip"
VTNIC_TEXT = "year\tgvkey1\tgvkey2\tvertscore\r\n" + "".join(
    f"2023\t1690\t{g2}\t0.{g2:04d}\r\n" for g2 in range(2000, 2400)
)


def test_vtnic_deflate64_member_streams_through_inflate64(tmp_path):
    """2026-10-03 첫 실행: ``NotImplementedError: That compression method is not supported``(VTNIC 항목 = Deflate64)."""
    release = deflate64_zip("VertNetwork_10gran.txt", VTNIC_TEXT)
    router = Router({VTNIC_HOST: httpx.Response(200, content=release, headers={"Last-Modified": LM})})
    assert run(tmp_path, router, "--source", "hp_vtnic10", "--top-k", "3", now=RUN) == 0
    edges = {e["source_edge_id"] for e in rows(tmp_path, "relations", "source=hp_vtnic10/period=2023")}
    assert edges == {"2023:001690:002399", "2023:001690:002398", "2023:001690:002397"}  # 점수 상위 3
    assert any("뺀 간선 397개" in line for m in manifests(tmp_path) for line in m["skipped"])


def test_vtnic_deflate64_member_refuses_a_crc_mismatch(tmp_path):
    release = deflate64_zip("VertNetwork_10gran.txt", VTNIC_TEXT, crc=0x12345678)
    router = Router({VTNIC_HOST: httpx.Response(200, content=release, headers={"Last-Modified": LM})})
    assert run(tmp_path, router, "--source", "hp_vtnic10", now=RUN) == 2
    found = manifests(tmp_path)
    assert any("CRC" in (m.get("error") or "") for m in found)
    assert generation(tmp_path, "relations", "source=hp_vtnic10/period=2023") is None


def test_vtnic_without_inflate64_names_the_package(tmp_path, monkeypatch):
    import builtins

    release = deflate64_zip("VertNetwork_10gran.txt", VTNIC_TEXT)
    real_import = builtins.__import__

    def no_inflate64(name, *args, **kwargs):
        if name == "inflate64":
            raise ImportError("not installed")
        return real_import(name, *args, **kwargs)

    monkeypatch.setattr(builtins, "__import__", no_inflate64)
    router = Router({VTNIC_HOST: httpx.Response(200, content=release, headers={"Last-Modified": LM})})
    assert run(tmp_path, router, "--source", "hp_vtnic10", now=RUN) == 2
    assert any("inflate64" in (m.get("error") or "") for m in manifests(tmp_path))


# ── Sampoq ───────────────────────────────────────────────────────────────

SAMPOQ_CSV = (
    "source_ticker,source_cik,source_name,relation_type,related_name,related_ticker,filing_date,filing_accession,collected_at\n"
    "AAPL,0000320193,Apple Inc.,supplier,Hon Hai Precision,2317,2025-10-31,0000320193-25-000079,2026-08-15T10:00:00Z\n"
    "NVDA,0001045810,NVIDIA,customer,Microsoft,MSFT,2026-02-25,0001045810-26-000010,2026-08-20T10:00:00Z\n"
    ",0000000123,Private Co,customer,Someone,,2026-01-15,0000000123-26-000001,2026-09-02T10:00:00Z\n"
    "AAPL,0000320193,Apple Inc.,partner,X,,2025-10-31,0000320193-25-000079,2026-08-15T10:00:00Z\n"
)  # fmt: skip


def test_sampoq_supply_chain_edges(tmp_path):
    router = Router({
        "huggingface.co/api/datasets/SAMPOQ/supply-chain-10k": {"siblings": [
            {"rfilename": "README.md"}, {"rfilename": "sampoq-supply-chain-2026-07-31.csv"},
            {"rfilename": "sampoq-supply-chain-2026-08-31.csv"}]},
        "huggingface.co/datasets/SAMPOQ/supply-chain-10k/resolve/main/sampoq-supply-chain-2026-08-31.csv":
            httpx.Response(200, content=SAMPOQ_CSV.encode(), headers={"Last-Modified": "Mon, 31 Aug 2026 00:00:00 GMT"}),
    })  # fmt: skip
    assert run(tmp_path, router, "--source", "sampoq_sc", now=RUN) == 0
    old = rows(tmp_path, "relations", "source=sampoq_sc/period=2025")
    assert len(old) == 1
    hon_hai = old[0]
    assert (hon_hai["relation_kind"], hon_hai["src_node"], hon_hai["src_instrument_id"]) == (
        "SUPPLIER",
        "cik:0000320193",
        "US-000000015",
    )
    assert (hon_hai["dst_node"], hon_hai["dst_instrument_id"], hon_hai["quality"]) == (
        "sampoq_ticker:2317",
        None,
        "DEGRADED",
    )
    assert hon_hai["available_at_ns"] == ns(datetime(2026, 8, 31, tzinfo=UTC))
    assert "Sampoq" in json.loads(hon_hai["attrs_json"])["attribution"]
    new = {e["src_node"]: e for e in rows(tmp_path, "relations", "source=sampoq_sc/period=2026")}
    nvda = new["cik:0001045810"]
    assert (nvda["relation_kind"], nvda["dst_instrument_id"]) == ("CUSTOMER", "US-000000017")
    private = new["cik:0000000123"]
    assert private["src_instrument_id"] is None and private["dst_node"] == "name:Someone"
    assert private["available_at_ns"] == ns(
        datetime(2026, 9, 2, 10, 0, tzinfo=UTC)
    )  # collected_at 가 더 늦다
    assert any(
        "필수 칸" in line and "1개" in line for m in manifests(tmp_path) for line in m["skipped"]
    )


SAMPOQ_CSV_2 = (
    "source_ticker,source_cik,source_name,relation_type,related_name,related_ticker,filing_date,filing_accession,collected_at\n"
    "AAPL,0000320193,Apple Inc.,supplier,Hon Hai Precision,2317,2025-10-31,0000320193-25-000079,2026-08-15T10:00:00Z\n"
    "LUCYW,0001787518,Innovative Eyewear,customer,Berkshire,BRK-B,2026-03-02,0001787518-26-000001,2026-08-15T10:00:00Z\n"
    "AAPL,0000320193,Apple Inc.,customer,Microsoft,MSFT,2026-10-02,0000320193-26-000090,2026-10-05T10:00:00Z\n"
    "ZZZQ,0000000999,Pink Co,customer,Someone,,2026-01-15,0000000999-26-000001,2026-09-02T10:00:00Z\n"
)  # fmt: skip
#: US symbol master bootstrap — 매핑이 이 순간부터 유효(실 master valid_from 2026-10-02 와 같은 모양).
MASTER_FROM = ns(datetime(2026, 10, 1, tzinfo=UTC))
MASTER = {"AAPL": "US-000000015", "MSFT": "US-000000017", "LUCY": "US-000000031", "BRK.B": "US-000000881"}


def test_sampoq_nodes_by_cik_tickers_at_filing_then_receipt(tmp_path, monkeypatch):
    """2026-10-03 두 번째 실행 ``unresolved=501`` — 판정 방식이 아니라 대부분 master 밖 티커(OTC·ETP)였다. 그래도 Sampoq 가 준
    워런트 티커(``LUCYW``)는 그 CIK 의 SEC 티커(``LUCY``)로, 클래스 표기(``BRK-B``)는 master 표기(``BRK.B``)로 판정하고, 과거
    제출은 제출일에 유효한 매핑이 없어 받은 순간 기준으로(attrs 표기) 판정한다."""
    import stockcore

    calls: list[tuple[tuple[str, ...], int]] = []

    def resolve(root, market, symbols, *, provider, at_ns, venue=None):
        calls.append((tuple(symbols), at_ns))
        return [
            {"symbol": s, "status": "RESOLVED", "instrument_id": MASTER[s]}
            if s in MASTER and at_ns >= MASTER_FROM
            else {"symbol": s, "status": "UNKNOWN", "instrument_id": None}
            for s in symbols
        ]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    router = Router({
        "huggingface.co/api/datasets/SAMPOQ/supply-chain-10k": {"siblings": [
            {"rfilename": "sampoq-supply-chain-2026-09-30.csv"}]},
        "huggingface.co/datasets/SAMPOQ/supply-chain-10k/resolve/main/sampoq-supply-chain-2026-09-30.csv":
            SAMPOQ_CSV_2,
        "www.sec.gov/files/company_tickers_exchange.json": {
            "fields": ["cik", "name", "ticker", "exchange"],
            "data": [[320193, "Apple Inc.", "AAPL", "Nasdaq"], [1787518, "Innovative Eyewear", "LUCY", "Nasdaq"],
                     [1787518, "Innovative Eyewear", "LUCYW", "Nasdaq"], [999, "Pink Co", "ZZZQ", "OTC"]]},
    })  # fmt: skip
    assert run(tmp_path, router, "--source", "sampoq_sc", now=RUN, environ=SEC_ENV) == 0
    sent = {r.url.host: r.headers["User-Agent"] for r in router.calls}
    assert sent["www.sec.gov"] == SEC_ENV["SEC_USER_AGENT"]
    assert sent["huggingface.co"] != SEC_ENV["SEC_USER_AGENT"]  # 연락처는 SEC 에만
    edges = {
        e["source_edge_id"]: e
        for period in ("2025", "2026")
        for e in rows(tmp_path, "relations", f"source=sampoq_sc/period={period}")
    }

    def resolution(edge):
        attrs = json.loads(edge["attrs_json"])
        return attrs.get("src_resolution"), attrs.get("dst_resolution")

    hon_hai = edges["0000320193-25-000079:supplier:Hon Hai Precision"]
    assert hon_hai["src_instrument_id"] == "US-000000015" and hon_hai["dst_instrument_id"] is None
    assert resolution(hon_hai) == ("AAPL@RECEIPT", None)  # 2025 제출일엔 master 매핑이 없다
    lucy = edges["0001787518-26-000001:customer:Berkshire"]
    assert (lucy["src_instrument_id"], lucy["dst_instrument_id"]) == ("US-000000031", "US-000000881")
    assert lucy["dst_node"] == "sampoq_ticker:BRK-B"  # 노드 이름은 원천 표기 그대로
    assert resolution(lucy) == ("LUCY@RECEIPT", "BRK.B@RECEIPT")
    recent = edges["0000320193-26-000090:customer:Microsoft"]
    assert resolution(recent) == ("AAPL@FILING", "MSFT@FILING")  # 제출일(10-02 정오 ET)에 유효
    pink = edges["0000000999-26-000001:customer:Someone"]
    assert pink["src_instrument_id"] is None and pink["quality"] == "DEGRADED"
    assert all(e["quality"] == "DEGRADED" for e in edges.values())
    [manifest, *_] = manifests(tmp_path)
    assert manifest["unresolved_symbols"] == ["ZZZQ:UNKNOWN"]
    lines = [line for m in manifests(tmp_path) for line in m["skipped"]]
    assert any("제출자 노드 판정 3/4간선(제출일 기준 1 · 받은 순간 기준 2)" in line for line in lines)
    assert any("제출자 미판정 1개 · 1간선(OTC 1)" in line for line in lines)
    assert any("미국 티커 모양이 아닌 간선 1개" in line for line in lines)
    # 판정 호출 = 제출일마다 한 번 + 받은 순간 한 번(해외 코드 2317 은 묻지 않는다).
    assert all("2317" not in symbols for symbols, _at in calls)
    assert len(calls) == 4 + 1
