"""DAT-13 배당 — DART 거래소공시 ``현금ㆍ현물배당결정`` 원문 읽기 · 수집기 · 원장 1층(예탁원·DART 배당).

전부 오프라인(`httpx.MockTransport`, symbol master 는 `stockcore.symbol_resolve` 를 바꿔 끼운다). **원문 표는 거래소
서식(번호 붙은 항목)을 본떠 지은 것이다** — 실 ``document.xml`` 대조 전(키 필요, ``dart_dividend`` 모듈 설명). 보는 것:
① 항목 이름의 번호·괄호·공백 표기가 달라도 같은 칸 · 보통·종류 칸이 다음 행으로 이어짐 · ``-`` = 없음(0 아님) · 칸을 못
찾으면 이유(지어내지 않음) ② 수집기 — 거래소공시 목록의 배당결정만 사건으로, 원문은 접수번호마다 한 번(첨부정정은 부르지
않음), 원문 실패 = MISSING 사건 ③ 원장 — DART 보통주 행(현금배당만) · 예탁원 클래스별 행(금액 0 = 금액 없음, 주식배당 = 행
없음), 둘 다 ex_date 없음(읽는 쪽이 거래소 달력으로).
"""

from __future__ import annotations

import io
import json
import zipfile
from datetime import datetime, timedelta, timezone

import httpx
import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover
    pytest.fail(f"stockcore 가 설치되어 있지 않다 ({exc})", pytrace=False)

from stockbot_io.normalize.corporate_actions import raw_actions_from_events
from stockbot_io.providers.base import RawRequest
from stockbot_io.providers.kr import dart_dividend as dd
from stockbot_io.providers.kr import dart_major_reports as dart
from stockbot_io.providers.kr.dart_client import DartClient

KST = timezone(timedelta(hours=9))
DART_KEY = "dart-secret-key-000"
RUN = int(datetime(2026, 10, 2, 19, 30, tzinfo=KST).timestamp()) * 1_000_000_000
IDS = {"005930": "KR-000000001", "035720": "KR-000000002"}


@pytest.fixture(autouse=True)
def resolver(monkeypatch):
    def resolve(root, market, symbols, *, provider, at_ns):
        return [
            {"symbol": s, "status": "RESOLVED", "instrument_id": IDS[s]}
            if s in IDS
            else {"symbol": s, "status": "UNKNOWN"}
            for s in symbols
        ]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)


def form(
    *,
    kind="결산배당",
    dtype="현금배당",
    common="1,100",
    preferred="-",
    record="2026-12-31",
    pay="-",
    label_dps="3. 1주당 배당금(원)",
    label_record="6. 배당기준일",
) -> str:
    """거래소 서식을 본뜬 DART XML 표(실 원문 대조 전)."""
    return f"""<?xml version="1.0" encoding="utf-8"?>
<DOCUMENT><BODY><TABLE><TBODY>
<TR><TD>1. 배당구분</TD><TD COLSPAN="2"><P>{kind}</P></TD></TR>
<TR><TD>2. 배당종류</TD><TD COLSPAN="2">{dtype}</TD></TR>
<TR><TD>- 현물자산의 상세내역</TD><TD COLSPAN="2">-</TD></TR>
<TR><TD ROWSPAN="2">{label_dps}</TD><TD>보통주식</TD><TE ALIGN="RIGHT">{common}</TE></TR>
<TR><TD>종류주식</TD><TE ALIGN="RIGHT">{preferred}</TE></TR>
<TR><TD>- 차등배당 여부</TD><TD COLSPAN="2">미해당</TD></TR>
<TR><TD ROWSPAN="2">4. 시가배당율(%)</TD><TD>보통주식</TD><TE>2.1</TE></TR>
<TR><TD>종류주식</TD><TE>-</TE></TR>
<TR><TD>5. 배당금총액(원)</TD><TE COLSPAN="2">12,345,678,900</TE></TR>
<TR><TD>{label_record}</TD><TD COLSPAN="2">{record}</TD></TR>
<TR><TD>7. 배당금지급 예정일자</TD><TD COLSPAN="2">{pay}</TD></TR>
<TR><TD>8. 주주총회 개최여부</TD><TD COLSPAN="2">개최</TD></TR>
<TR><TD>9. 주주총회 예정일자</TD><TD COLSPAN="2">2027-03-20</TD></TR>
<TR><TD>10. 이사회결의일(결정일)</TD><TD COLSPAN="2">2027년 02월 05일</TD></TR>
<TR><TD COLSPAN="3">11. 기타 투자판단과 관련한 중요사항<BR/>- 상기 배당기준일은 변경될 수 있음</TD></TR>
</TBODY></TABLE></BODY></DOCUMENT>"""


# ── 원문 읽기 ────────────────────────────────────────────────────────────────


def test_the_form_reads_into_fields():
    got = dd.dividend_decision({"20270205000123.xml": form()})
    assert got["parse_status"] == "PARSED"
    assert (got["dividend_kind"], got["dividend_type"]) == ("결산배당", "현금배당")
    assert (got["dps_common"], got["dps_preferred"]) == ("1100", None)  # '-' = 없음, 0 이 아니다
    assert (got["yield_common"], got["yield_preferred"]) == ("2.1", None)
    assert (got["record_date"], got["pay_date"], got["board_date"]) == (
        "2026-12-31",
        None,
        "2027-02-05",
    )
    # 뒤의 비고 칸의 '배당기준일' 글자가 앞에서 읽은 칸을 덮지 않는다.
    assert got["parser"] == dd.PARSER_VERSION


def test_label_spelling_and_numbering_do_not_matter():
    got = dd.dividend_decision(
        {
            "a.xml": form(
                label_dps="1주당배당금 (원)",
                label_record="배당 기준일",
                preferred="1,150",
                pay="2027.04.18",
            )
        }
    )
    assert (got["dps_common"], got["dps_preferred"], got["record_date"], got["pay_date"]) == (
        "1100", "1150", "2026-12-31", "2027-04-18",
    )  # fmt: skip


def test_missing_fields_are_reported_not_invented():
    assert (
        dd.dividend_decision({"a.xml": "<DOCUMENT>본문 없음</DOCUMENT>"})["parse_status"]
        == "NO_TABLE"
    )
    assert dd.dividend_decision({"a.xml": form(record="미정")})["parse_status"] == "NO_RECORD_DATE"
    no_dps = form().replace("3. 1주당 배당금(원)", "3. 주당 금액")
    assert dd.dividend_decision({"a.xml": no_dps})["parse_status"] == "NO_DPS"
    assert (
        dd.parse_amount("0") == "0" and dd.parse_amount("-") is None and dd.parse_amount("") is None
    )


# ── 수집기 ──────────────────────────────────────────────────────────────────


def listing(rcept: str, name: str, code: str, corp: str) -> dict:
    return {
        "rcept_no": rcept, "rcept_dt": rcept[:8], "report_nm": name, "corp_code": corp,
        "corp_name": "가상", "corp_cls": "Y", "stock_code": code, "flr_nm": "가상", "rm": "유",
    }  # fmt: skip


EXCHANGE = [
    listing("20261001000301", "현금ㆍ현물배당결정", "005930", "00126380"),
    listing("20261002000302", "[기재정정]현금ㆍ현물배당결정", "005930", "00126380"),
    listing("20261002000303", "[첨부정정]현금ㆍ현물배당결정", "005930", "00126380"),
    listing("20261002000304", "현금ㆍ현물배당결정", "035720", "00258801"),  # 원문 호출 실패
    listing("20261002000305", "주식분할결정", "035720", "00258801"),
    listing("20261002000306", "현금ㆍ현물배당결정(자회사의 주요경영사항)", "035720", "00258801"),
    # 2026-10-07 실목록 표기: 이름 뒤 공백 + 배당구분 = 같은 공시.
    listing("20261002000308", "현금ㆍ현물배당결정              (분기배당)", "005930", "00126380"),
    listing("20261002000307", "조회공시요구(풍문또는보도)", "035720", "00258801"),
]


def zipped(files: dict[str, str]) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for name, text in files.items():
            archive.writestr(name, text.encode("utf-8"))
    return buffer.getvalue()


class Dart:
    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, str]]] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        params = dict(request.url.params)
        assert params.pop("crtfc_key") == DART_KEY
        endpoint = request.url.path.rsplit("/", 1)[-1]
        self.calls.append((endpoint, params))
        if endpoint == "list.json":
            rows = EXCHANGE if params["pblntf_ty"] == "I" else []
            return httpx.Response(200, json={"status": "000", "total_page": 1, "list": rows})
        if endpoint == "document.xml":
            rcept = params["rcept_no"]
            if rcept == "20261002000304":
                return httpx.Response(200, content=b"<result><status>014</status></result>")
            common = "361" if rcept.endswith("301") else "370"
            return httpx.Response(200, content=zipped({f"{rcept}.xml": form(common=common)}))
        raise AssertionError(endpoint)


def provider(*, dividend=True, split=False):
    client = DartClient(
        DART_KEY, httpx.Client(transport=httpx.MockTransport(handler := Dart())), sleep=lambda _s: None,
        now_ns=lambda: RUN,
    )  # fmt: skip
    source = dart.DartMajorReportsProvider(
        client, symbol_master="master", days=3, now_ns=lambda: RUN,
        split_filings=split, dividend_filings=dividend,
    )  # fmt: skip
    return handler, source, source.normalize_report(source.fetch(RawRequest("KR", "2026-10-02")))


def test_dividend_filings_become_events_with_their_document_read():
    handler, source, report = provider()
    by_id = {r["source_event_id"]: r for r in report.rows}
    assert sorted(by_id) == [
        "20261001000301",
        "20261002000302",
        "20261002000303",
        "20261002000304",
        "20261002000308",
    ]
    # 배당구분 꼬리가 붙은 실목록 표기도 같은 공시(종류 = 꼬리 없는 이름).
    assert by_id["20261002000308"]["source_event_kind"] == "DART_I:현금현물배당결정"
    first = by_id["20261001000301"]
    assert first["source_event_kind"] == "DART_I:현금현물배당결정"
    assert (first["available_date"], first["availability_policy"]) == ("2026-10-01", "NEXT_SESSION")
    payload = json.loads(first["payload_json"])
    assert payload["detail_status"] == "PRESENT" and first["quality"] == "HEALTHY"
    assert (
        payload["detail"][0]["dps_common"] == "361"
        and payload["detail"][0]["record_date"] == "2026-12-31"
    )
    assert ["3. 1주당 배당금(원)", "보통주식", "361"] in payload["cells"]  # 다시 읽을 재료
    status = {k: json.loads(r["payload_json"])["detail_status"] for k, r in by_id.items()}
    assert (
        status["20261002000302"] == "PRESENT" and by_id["20261002000302"]["quality"] == "DEGRADED"
    )
    assert status["20261002000303"] == "ATTACHMENT_ONLY"
    assert status["20261002000304"] == "MISSING"
    # 원문 = 첨부정정이 아닌 배당결정마다 한 번, 실패는 사유로.
    documents = sorted(p["rcept_no"] for e, p in handler.calls if e == "document.xml")
    assert documents == ["20261001000301", "20261002000302", "20261002000304", "20261002000308"]
    assert any("20261002000304" in failure for failure in source.failures)
    # 표와 다른 이름은 행 없이 이름별 건수 — 분할 결정은 그 옵션을 켜지 않았으니 싣지 않는다.
    assert report.split_name_variants == {"현금ㆍ현물배당결정(자회사의 주요경영사항)": 1}
    assert all(DART_KEY not in revision for revision in report.source_revisions)


def test_split_filings_alone_do_not_fetch_documents():
    handler, _source, report = provider(dividend=False, split=True)
    assert [r["source_event_kind"] for r in report.rows] == ["DART_I:주식분할결정"]
    assert not [c for c in handler.calls if c[0] == "document.xml"]


# ── 원장 1층 ─────────────────────────────────────────────────────────────────


def event(
    source: str, kind: str, payload: dict, *, rcept: str = "X", available_date=None, at=RUN
) -> dict:
    return {
        "event_id": f"{source}:{rcept}:{kind}:0",
        "instrument_id": "KR-000000001",
        "source_id": source,
        "source_event_id": rcept,
        "event_kind": "CORPORATE",
        "source_event_kind": kind,
        "available_at_ns": None if available_date else at,
        "available_date": available_date,
        "availability_policy": "NEXT_SESSION" if available_date else "EXACT",
        "ingested_at_ns": at,
        "revision": 0,
        "payload_json": json.dumps(payload, ensure_ascii=False),
        "quality": "HEALTHY",
    }


def ksd_row(**row) -> dict:
    base = {
        "divi_kind": "분기", "divi_pay_dt": "", "divi_rate": "0.00", "face_val": "100", "high_divi_gb": "",
        "isin_name": "삼성전자", "odd_pay_dt": "", "per_sto_divi_amt": "0", "record_date": "20260930",
        "sht_cd": "005930", "stk_div_pay_dt": "", "stk_divi_rate": "0.00", "stk_kind": "보통",
    }  # fmt: skip
    return {"type": "dividend", "type_ko": "배당", "row": {**base, **row}}


def test_ksd_dividends_are_class_rows_with_unknown_amounts_left_empty():
    """행 모양 = 2026-10-07 실 lake ``kis_ksd`` ``HHKDB669102C0:dividend`` payload."""
    out = raw_actions_from_events(
        [
            event(
                "kis_ksd",
                "HHKDB669102C0:dividend",
                ksd_row(per_sto_divi_amt="361", divi_pay_dt="2026/11/20"),
                rcept="a",
            ),
            event("kis_ksd", "HHKDB669102C0:dividend", ksd_row(), rcept="b"),
            event("kis_ksd", "HHKDB669102C0:dividend", ksd_row(stk_divi_rate="5.00"), rcept="c"),
            event("kis_ksd", "HHKDB669102C0:dividend", ksd_row(record_date=""), rcept="d"),
        ]
    )
    paid, unknown = out.rows
    assert paid["action_kind"] == "DIVIDEND" and paid["ex_date"] is None
    assert (paid["record_date"], paid["pay_date"]) == ("2026-09-30", "2026-11-20")
    assert (paid["cash_amount_raw"], paid["cash_amount_scale"], paid["currency"]) == (361, 0, "KRW")
    assert unknown["cash_amount_raw"] is None and unknown["currency"] is None  # '0' = 아직 모름
    assert out.counts["DIVIDEND"] == 2 and out.counts["DIVIDEND:amount_unknown"] == 1
    assert out.skipped["kis_ksd:dividend: 주식배당 — 주식수 비율 원천 미확정, 행 없음"] == 1
    assert out.skipped["kis_ksd:dividend: 기준일 없음"] == 1


def dart_payload(fields: dict, status: str = "PRESENT") -> dict:
    return {
        "detail": [fields],
        "detail_status": status,
        "type": None,
        "type_ko": "현금ㆍ현물배당결정",
    }


def test_dart_dividend_decisions_give_the_common_stock_row():
    parsed = dd.dividend_decision(
        {"a.xml": form(common="1,444", preferred="1,445", pay="2027-04-18")}
    )
    out = raw_actions_from_events(
        [
            event(
                "dart_ds005",
                "DART_I:현금현물배당결정",
                dart_payload(parsed),
                rcept="20270205000123",
                available_date="2027-02-05",
            ),
            event(
                "dart_ds005",
                "DART_I:현금현물배당결정",
                dart_payload({**parsed, "dividend_type": "현물배당"}),
                rcept="p",
                available_date="2027-02-05",
            ),
            event(
                "dart_ds005",
                "DART_I:현금현물배당결정",
                dart_payload({**parsed, "dps_common": None, "dps_preferred": None}),
                rcept="q",
                available_date="2027-02-05",
            ),
            event(
                "dart_ds005",
                "DART_I:현금현물배당결정",
                dart_payload(parsed, "MISSING"),
                rcept="r",
                available_date="2027-02-05",
            ),
        ]
    )
    (row,) = out.rows
    assert (row["action_kind"], row["ex_date"], row["record_date"], row["pay_date"]) == (
        "DIVIDEND", None, "2026-12-31", "2027-04-18",
    )  # fmt: skip
    assert (row["cash_amount_raw"], row["currency"]) == (1444, "KRW")
    assert (row["available_date"], row["availability_policy"]) == ("2027-02-05", "NEXT_SESSION")
    assert row["action_id"] == "dart_ds005:20270205000123:e0"
    assert out.skipped["dart_ds005:현금ㆍ현물배당결정: 배당종류 현물배당 — 현금배당 아님"] == 1
    assert (
        out.skipped["dart_ds005:현금ㆍ현물배당결정: 보통주식 1주당 배당금 없음(-) — 보통주 행 없음"]
        == 1
    )
    assert out.skipped["dart_ds005:현금ㆍ현물배당결정: 원문 MISSING — 조건 없음"] == 1
    assert (
        out.skipped[
            "dart_ds005:현금ㆍ현물배당결정: 종류주식 배당금 — 어느 클래스인지 공시가 말하지 않아 행 없음(예탁원 행)"
        ]
        == 1
    )  # 현물배당 행은 그 전에 빠진다
