"""Offline: the ownership producer (`stockbot_io.jobs.ingest_ownership`) — DART 지분공시 and SEC
Form 4 / 13D·13G fixture filings through httpx.MockTransport, written as ownership_events.v1."""

from __future__ import annotations

import json
import sys
from datetime import UTC, datetime
from pathlib import Path
from urllib.parse import parse_qs, urlparse

import httpx
import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python"))

from stockbot_io.jobs import ingest_ownership
from stockbot_io.ownership import exact_decimal, kr_importance, us_importance
from stockbot_io.providers.us.sec_ownership import (
    parse_form4,
    parse_large_holder,
    raw_document,
)

KEY = "fixture-dart-key-0123456789"
AGENT = "Fictional test contact nobody@example.invalid"
#: 2026-09-26 20:00 KST (after DART's filing window) = 11:00 UTC.
NOW_KR = int(datetime(2026, 9, 26, 11, 0, tzinfo=UTC).timestamp() * 1e9)
#: 2026-09-26 23:30 ET = 03:30 UTC next day.
NOW_US = int(datetime(2026, 9, 27, 3, 30, tzinfo=UTC).timestamp() * 1e9)


def dart_list(page: int, total_page: int, rows: list[dict]) -> dict:
    return {
        "status": "000",
        "message": "정상",
        "page_no": page,
        "page_count": 100,
        "total_count": len(rows),
        "total_page": total_page,
        "list": rows,
    }


def filing(rcept: str, corp: str, stock: str, name: str, report: str, day: str, filer: str) -> dict:
    return {
        "corp_code": corp,
        "corp_name": name,
        "stock_code": stock,
        "corp_cls": "Y",
        "report_nm": report,
        "rcept_no": rcept,
        "flr_nm": filer,
        "rcept_dt": day,
        "rm": "",
    }


KR_FILINGS = [
    filing(
        "20260925000101",
        "00126380",
        "005930",
        "삼성전자",
        "임원ㆍ주요주주특정증권등소유상황보고서",
        "20260925",
        "홍길동",
    ),
    filing(
        "20260925000202",
        "00164779",
        "000660",
        "SK하이닉스",
        "주식등의대량보유상황보고서(일반)",
        "20260925",
        "국민연금공단",
    ),
    filing(
        "20260924000303",
        "00126380",
        "005930",
        "삼성전자",
        "[기재정정]임원ㆍ주요주주특정증권등소유상황보고서",
        "20260924",
        "김철수",
    ),
    filing(
        "20260924000404", "00999999", "123456", "가나다", "공개매수신고서", "20260924", "누군가"
    ),
]
ELESTOCK = {
    "status": "000",
    "list": [
        {
            "rcept_no": "20260925000101",
            "rcept_dt": "2026-09-25",
            "corp_code": "00126380",
            "corp_name": "삼성전자",
            "repror": "홍길동",
            "isu_exctv_rgist_at": "등기임원",
            "isu_exctv_ofcps": "대표이사",
            "isu_main_shrholdr": "-",
            "sp_stock_lmp_cnt": "1,200",
            "sp_stock_lmp_irds_cnt": "200",
            "sp_stock_lmp_rate": "0.01",
            "sp_stock_lmp_irds_rate": "0.00",
        },
    ],
}
MAJORSTOCK = {
    "status": "000",
    "list": [
        {
            "rcept_no": "20260925000202",
            "rcept_dt": "2026-09-25",
            "corp_code": "00164779",
            "corp_name": "SK하이닉스",
            "report_tp": "일반",
            "repror": "국민연금공단",
            "stkqy": "36,000,000",
            "stkqy_irds": "1,500,000",
            "stkrt": "5.20",
            "stkrt_irds": "0.40",
            "ctr_stkqy": "0",
            "ctr_stkrt": "0",
            "report_resn": "보유비율 변동",
        },
    ],
}


def kr_transport(seen: list[str], *, fail_list: bool = False) -> httpx.MockTransport:
    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(str(request.url))
        query = parse_qs(urlparse(str(request.url)).query)
        assert query["crtfc_key"] == [KEY]
        path = request.url.path
        if path.endswith("list.json"):
            if fail_list:
                return httpx.Response(200, json={"status": "020", "message": "한도 초과"})
            assert query["pblntf_ty"] == ["D"]
            return httpx.Response(200, json=dart_list(1, 1, KR_FILINGS))
        if path.endswith("elestock.json"):
            assert query["corp_code"] == ["00126380"]
            return httpx.Response(200, json=ELESTOCK)
        if path.endswith("majorstock.json"):
            assert query["corp_code"] == ["00164779"]
            return httpx.Response(200, json=MAJORSTOCK)
        raise AssertionError(f"unexpected {request.url}")

    return httpx.MockTransport(handler)


def read(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def test_kr_ownership_filings_become_fact_rows_with_the_declared_importance(tmp_path, capsys):
    seen: list[str] = []
    code = ingest_ownership.main(
        ["--market", "KR", "--state-dir", str(tmp_path), "--through", "2026-09-26"],
        client=httpx.Client(transport=kr_transport(seen)),
        now_ns=lambda: NOW_KR,
        environ={"DART_API_KEY": KEY},
    )
    assert code == 0
    doc = read(tmp_path / "ownership_events" / "KR.ownership_events.v1.json")
    assert doc["schema"] == "ownership_events.v1" and doc["market"] == "KR"
    assert doc["window"] == {"from": "2026-08-28", "through": "2026-09-26"}
    by_id = {row["event_id"]: row for row in doc["events"]}
    # Two ownership kinds only; the tender-offer filing is counted, not a row.
    assert set(by_id) == {"DART:20260925000101", "DART:20260925000202", "DART:20260924000303"}
    insider = by_id["DART:20260925000101"]
    assert insider["instrument_id"] == "005930" and insider["form"] == "ELESTOCK"
    assert insider["relation"] == "등기임원 · 대표이사"
    assert (insider["shares_after"], insider["shares_change"]) == ("1200", "200")
    assert insider["filed_date"] == "2026-09-25" and insider["filed_at"] is None
    assert insider["importance"] == "INFO"
    assert insider["url"] == "https://dart.fss.or.kr/dsaf001/main.do?rcpNo=20260925000101"
    # 4.80% → 5.20% crosses the 5% line.
    holder = by_id["DART:20260925000202"]
    assert holder["importance"] == "HIGH" and holder["importance_basis"] == "5% 선 통과"
    assert holder["reason"] == "보유비율 변동" and holder["pct_after"] == "5.2"
    # A correction whose detail the API does not carry yet stays, as the list says it.
    listed = by_id["DART:20260924000303"]
    assert listed["amendment"] is True and listed["detail_status"] == "LIST_ONLY"
    assert listed["filer"] == "김철수" and listed["importance"] is None
    assert listed["shares_change"] is None and listed["detail_reason"]
    # Newest filing date first.
    assert doc["events"][0]["filed_date"] == "2026-09-25"
    # After 19:00 KST the day is complete.
    assert doc["sources"][0]["complete_through"] == "2026-09-26"
    # The key is never written anywhere.
    assert KEY not in json.dumps(doc) and KEY not in capsys.readouterr().out
    log = next((tmp_path / "logs" / "ingest_ownership").glob("*.log")).read_text(encoding="utf-8")
    assert KEY not in log

    # Details are cached per receipt: a re-run asks DART for the list only.
    seen.clear()
    assert (
        ingest_ownership.main(
            ["--market", "KR", "--state-dir", str(tmp_path), "--through", "2026-09-26"],
            client=httpx.Client(transport=kr_transport(seen)),
            now_ns=lambda: NOW_KR,
            environ={"DART_API_KEY": KEY},
        )
        == 0
    )
    assert all("list.json" in url or "elestock" in url for url in seen)
    assert not any("majorstock" in url for url in seen)


def test_a_failed_list_keeps_the_previous_document(tmp_path):
    out = tmp_path / "ownership_events" / "KR.ownership_events.v1.json"
    out.parent.mkdir(parents=True)
    out.write_text('{"previous": true}', encoding="utf-8")
    code = ingest_ownership.main(
        ["--market", "KR", "--state-dir", str(tmp_path)],
        client=httpx.Client(transport=kr_transport([], fail_list=True)),
        now_ns=lambda: NOW_KR,
        environ={"DART_API_KEY": KEY},
    )
    assert code == 2
    assert read(out) == {"previous": True}
    # No key → usage error before any call.
    assert (
        ingest_ownership.main(
            ["--market", "KR", "--state-dir", str(tmp_path)], now_ns=lambda: NOW_KR, environ={}
        )
        == 1
    )


FORM4_XML = b"""<?xml version="1.0"?>
<ownershipDocument>
  <issuer><issuerCik>0000000001</issuerCik><issuerTradingSymbol>ZZA</issuerTradingSymbol></issuer>
  <reportingOwner>
    <reportingOwnerId><rptOwnerCik>0000000009</rptOwnerCik><rptOwnerName>DOE JANE</rptOwnerName></reportingOwnerId>
    <reportingOwnerRelationship><isDirector>1</isDirector><isOfficer>1</isOfficer>
      <officerTitle>Chief Executive Officer</officerTitle><isTenPercentOwner>0</isTenPercentOwner></reportingOwnerRelationship>
  </reportingOwner>
  <nonDerivativeTable>
    <nonDerivativeTransaction>
      <transactionCoding><transactionFormType>4</transactionFormType><transactionCode>P</transactionCode></transactionCoding>
      <transactionAmounts><transactionShares><value>1000</value></transactionShares>
        <transactionPricePerShare><value>12.50</value></transactionPricePerShare>
        <transactionAcquiredDisposedCode><value>A</value></transactionAcquiredDisposedCode></transactionAmounts>
      <postTransactionAmounts><sharesOwnedFollowingTransaction><value>5000</value></sharesOwnedFollowingTransaction></postTransactionAmounts>
    </nonDerivativeTransaction>
    <nonDerivativeTransaction>
      <transactionCoding><transactionFormType>4</transactionFormType><transactionCode>F</transactionCode></transactionCoding>
      <transactionAmounts><transactionShares><value>100.5</value></transactionShares>
        <transactionAcquiredDisposedCode><value>D</value></transactionAcquiredDisposedCode></transactionAmounts>
      <postTransactionAmounts><sharesOwnedFollowingTransaction><value>4899.5</value></sharesOwnedFollowingTransaction></postTransactionAmounts>
    </nonDerivativeTransaction>
  </nonDerivativeTable>
</ownershipDocument>"""

SC13G_XML = b"""<?xml version="1.0"?>
<edgarSubmission xmlns="http://www.sec.gov/edgar/schedule13g">
  <formData><coverPageHeaderReportingPersonDetails>
    <reportingPersonName>BIG FUND LP</reportingPersonName>
    <aggregateAmountOwned>2500000</aggregateAmountOwned>
    <classPercent>6.1</classPercent>
  </coverPageHeaderReportingPersonDetails></formData>
</edgarSubmission>"""


def submissions(rows: list[tuple[str, str, str, str]]) -> dict:
    return {
        "cik": "1",
        "filings": {
            "recent": {
                "accessionNumber": [r[0] for r in rows],
                "filingDate": [r[1] for r in rows],
                "acceptanceDateTime": [r[1] + "T16:05:12.000Z" for r in rows],
                "form": [r[2] for r in rows],
                "primaryDocument": [r[3] for r in rows],
                "items": ["" for _ in rows],
            }
        },
    }


def us_transport(seen: list[str]) -> httpx.MockTransport:
    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(str(request.url))
        assert request.headers["User-Agent"] == AGENT
        url = str(request.url)
        if url.endswith("company_tickers.json"):
            return httpx.Response(
                200,
                json={
                    "0": {"cik_str": 1, "ticker": "ZZA", "title": "Zeta A Corp"},
                    "1": {"cik_str": 2, "ticker": "ZZ-B", "title": "Zeta B Corp"},
                },
            )
        if url.endswith("CIK0000000001.json"):
            return httpx.Response(
                200,
                json=submissions(
                    [
                        ("0000000009-26-000001", "2026-09-25", "4", "xslF345X05/form4.xml"),
                        ("0000000009-26-000002", "2026-09-24", "10-Q", "q.htm"),
                        ("0000000009-26-000003", "2026-06-01", "4", "xslF345X05/old.xml"),
                    ]
                ),
            )
        if url.endswith("CIK0000000002.json"):
            return httpx.Response(
                200,
                json=submissions(
                    [
                        (
                            "0000000077-26-000010",
                            "2026-09-26",
                            "SCHEDULE 13G",
                            "xslSCHEDULE_13G_X01/primary_doc.xml",
                        ),
                        ("0000000077-26-000011", "2026-09-20", "SC 13D", "sc13d.htm"),
                    ]
                ),
            )
        if url.endswith("/000000000926000001/form4.xml"):
            return httpx.Response(200, content=FORM4_XML)
        if url.endswith("/000000007726000010/primary_doc.xml"):
            return httpx.Response(200, content=SC13G_XML)
        raise AssertionError(f"unexpected {url}")

    return httpx.MockTransport(handler)


def test_us_form4_and_large_holder_filings_for_the_universe(tmp_path):
    universe = tmp_path / "universe.json"
    universe.write_text(
        json.dumps(
            {
                "schema": "stockbot_universe.v1",
                "universe_id": "FIXTURE",
                "version": "1.0.0",
                "market": "US",
                "id_scheme": "raw",
                "members": [
                    {"instrument_id": "ZZA", "symbol": "ZZA", "kis_excd": "NAS"},
                    {"instrument_id": "ZZ.B", "symbol": "ZZ.B", "kis_excd": "NYS"},
                    {"instrument_id": "NOCIK", "symbol": "NOCIK", "kis_excd": "NYS"},
                ],
            }
        ),
        encoding="utf-8",
    )
    seen: list[str] = []
    code = ingest_ownership.main(
        [
            "--market",
            "US",
            "--state-dir",
            str(tmp_path),
            "--through",
            "2026-09-26",
            "--universe",
            str(universe),
        ],
        client=httpx.Client(transport=us_transport(seen)),
        now_ns=lambda: NOW_US,
        environ={"SEC_USER_AGENT": AGENT},
    )
    assert code == 0
    doc = read(tmp_path / "ownership_events" / "US.ownership_events.v1.json")
    by_id = {row["event_id"]: row for row in doc["events"]}
    assert set(by_id) == {
        "SEC:0000000009-26-000001",
        "SEC:0000000077-26-000010",
        "SEC:0000000077-26-000011",
    }, "the 10-Q and the June Form 4 are outside the kinds or the window"
    form4 = by_id["SEC:0000000009-26-000001"]
    assert form4["filer"] == "DOE JANE"
    assert form4["relation"] == "director, officer (Chief Executive Officer)"
    assert form4["transaction_codes"] == ["P", "F"]
    assert form4["shares_change"] == "899.5" and form4["shares_after"] == "4899.5"
    assert form4["transaction_price"] == "12.5"
    assert form4["importance"] == "HIGH" and form4["filed_at"] == "2026-09-25T16:05:12.000Z"
    assert form4["url"].endswith("/000000000926000001/0000000009-26-000001-index.htm")
    holder = by_id["SEC:0000000077-26-000010"]
    assert holder["instrument_id"] == "ZZ.B" and holder["form"] == "SC13G"
    assert (holder["filer"], holder["shares_after"], holder["pct_after"]) == (
        "BIG FUND LP",
        "2500000",
        "6.1",
    )
    assert holder["importance"] == "MEDIUM"
    old = by_id["SEC:0000000077-26-000011"]
    assert old["detail_status"] == "LIST_ONLY" and old["importance"] is None
    source = doc["sources"][0]
    assert source["status"] == "PARTIAL" and "NOCIK" in source["detail"]
    # 23:30 ET is after EDGAR's day: complete through the 26th.
    assert source["complete_through"] == "2026-09-26"


def test_parsers_and_rules():
    assert raw_document("xslF345X05/doc4.xml") == "doc4.xml"
    assert raw_document("doc4.xml") == "doc4.xml"
    assert exact_decimal("1,234") == "1234" and exact_decimal("-") is None
    assert exact_decimal("0.00") == "0" and exact_decimal("NaN") is None
    assert parse_form4(FORM4_XML)["transaction_codes"] == ["P", "F"]
    assert parse_large_holder(SC13G_XML)["pct_after"] == "6.1"
    with pytest.raises(ValueError):
        parse_form4(b"<notOwnership/>")
    with pytest.raises(ValueError):
        parse_large_holder(b"<x><y>1</y></x>")
    # KR: a change below 0.10%p is INFO, from 0.10 MEDIUM, from 1.00 HIGH; no change → none.
    assert kr_importance("ELESTOCK", "3", "0.05")[0] == "INFO"
    assert kr_importance("ELESTOCK", "3", "-0.10")[0] == "MEDIUM"
    assert kr_importance("ELESTOCK", "3", "1.00")[0] == "HIGH"
    assert kr_importance("ELESTOCK", "3", None)[0] is None
    assert kr_importance("MAJORSTOCK", "4.9", "-0.2")[0] == "HIGH", "crossed 5% downward"
    assert kr_importance("MAJORSTOCK", "7", "0.3")[0] == "MEDIUM"
    # US: P anywhere is HIGH, S MEDIUM, others INFO; 13D HIGH, 13G MEDIUM.
    assert us_importance("FORM4", ["M", "S"])[0] == "MEDIUM"
    assert us_importance("FORM4", ["A", "F"])[0] == "INFO"
    assert us_importance("FORM4", [])[0] is None
    assert us_importance("SC13D", [])[0] == "HIGH"


def test_env_file_value_drops_a_trailing_comment(tmp_path):
    # trade.env carried `DART_API_KEY=<key>  # 메모`; the key was sent with its comment and
    # DART answered status 100 (2026-09-27..28, ingest_ownership / ingest_acc_inputs KR).
    from stockbot_io.jobs._state_job import read_env_file

    env = tmp_path / "x.env"
    env.write_text(
        "A=abc123  # 메모\nB='q # kept' # note\nC=tok#en\nD=\"x\"\nE=plain\n", encoding="utf-8"
    )
    got = read_env_file(env, ["A", "B", "C", "D", "E"])
    assert got == {"A": "abc123", "B": "q # kept", "C": "tok#en", "D": "x", "E": "plain"}


def test_sec_client_waits_and_retries_a_throttled_answer():
    # 2026-09-29: 20 of the US ownership listings failed "SEC HTTP 429" while other SEC jobs ran.
    import httpx

    from stockbot_io.providers.us.sec_client import SecClient

    answers = iter([429, 429, 200])
    waits: list[float] = []

    def handler(request):
        status = next(answers)
        headers = {"Retry-After": "5"} if status == 429 and not waits else {}
        return httpx.Response(status, headers=headers, content=b"{}")

    client = SecClient("t t@example.com", httpx.Client(transport=httpx.MockTransport(handler)),
                       sleep=waits.append, min_interval_s=0.0)
    assert client.get_bytes("https://data.sec.gov/x") == b"{}"
    assert waits == [5.0, 2.0] and client.calls == 3
