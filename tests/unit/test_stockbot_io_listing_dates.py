"""DAT-24 — KR 상장일 수집(``symbol_listing_dates.v1``): symbol master 상장일 revision 의 입력.

오프라인(`httpx.MockTransport`). KRX 종목기본정보·KIS ``CTPF1002R`` 의 칸 이름은 실호출 전(명세 표기)이라 모의
응답 칸은 그 표기를 따른다. 보는 것: ① KRX 두 보드 → 단축코드·상장일, 휴장 기준일은 거슬러 감 ② KIS 보드 이전
(폐지 7일 안 다른 보드 상장)은 앞 보드 상장일, 공백이 있으면 마지막 상장일, 모든 보드 폐지 = 행 없음 ③ 문서
모양이 Rust `symbols listing-dates` 계약과 같다(키 집합) ④ 키·토큰이 문서·출력에 없다.
"""

from __future__ import annotations

import json
from datetime import datetime, timedelta, timezone

import httpx
from stockbot_io.jobs import collect_listing_dates as job
from stockbot_io.providers.kr import listing_dates as ld

KST = timezone(timedelta(hours=9))
KRX_KEY = "krx-secret-000"
KIS_ENV = {
    "KIS_QUOTE_APP_KEY": "PSfakeappkey000000000000000000000000",
    "KIS_QUOTE_APP_SECRET": "fakesecret" * 18,
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
#: 2026-10-05(월) 20:00 KST — 두 러너 창 밖.
RUN = int(datetime(2026, 10, 5, 20, 0, tzinfo=KST).timestamp()) * 1_000_000_000
#: Rust `ListingDatesDoc` 의 키(deny_unknown_fields).
DOC_KEYS = {
    "schema_version", "market", "source_id", "source_revision", "fetched_at_utc", "rows",
    "skipped", "source_revisions",
}  # fmt: skip


def krx_handler(calls: list):
    def handle(request: httpx.Request) -> httpx.Response:
        assert request.headers["AUTH_KEY"] == KRX_KEY
        endpoint = request.url.path.split("/svc/apis/")[1]
        bas_dd = request.url.params["basDd"]
        calls.append((endpoint, bas_dd))
        if bas_dd == "20261002":  # 미발행·휴장: KRX 는 오류 응답
            return httpx.Response(200, json={"respCode": "404", "respMsg": "no data"})
        rows = {
            "sto/stk_isu_base_info": [
                {"ISU_CD": "KR7005930003", "ISU_SRT_CD": "005930", "LIST_DD": "19750611"},
                {"ISU_CD": "KR7000020008", "ISU_SRT_CD": "000020", "LIST_DD": "1976/03/24"},
                {"ISU_CD": "KR7999990000", "ISU_SRT_CD": "999990", "LIST_DD": ""},
            ],
            "sto/ksq_isu_base_info": [
                {"ISU_CD": "KR7000250001", "ISU_SRT_CD": "000250", "LIST_DD": "20000728"},
            ],
        }[endpoint]
        return httpx.Response(200, json={"OutBlock_1": rows})

    return handle


def test_krx_walks_back_to_a_published_base_date_and_writes_the_document(tmp_path, capsys):
    calls: list = []
    out = tmp_path / "listing_dates.KR.krx.json"
    code = job.main(
        ["--provider", "krx", "--out", str(out)],
        client=httpx.Client(transport=httpx.MockTransport(krx_handler(calls))),
        environ={"KRX_OPENAPI_KEY": KRX_KEY},
        now_ns=lambda: RUN,
    )
    assert code == job.EXIT_OK
    # 10-05(월) 의 직전 평일 10-02(금)는 미발행 → 10-01.
    assert calls[0] == ("sto/stk_isu_base_info", "20261002")
    assert {bas for _e, bas in calls[1:]} == {"20261001"}
    doc = json.loads(out.read_text(encoding="utf-8"))
    assert set(doc) == DOC_KEYS
    assert doc["schema_version"] == "symbol_listing_dates.v1" and doc["market"] == "KR"
    assert doc["source_id"] == "krx_openapi:isu_base_info"
    assert doc["rows"] == [
        {"symbol": "000020", "venue": "KRX", "listing_date": "1976-03-24"},
        {"symbol": "000250", "venue": "KRX", "listing_date": "2000-07-28"},
        {"symbol": "005930", "venue": "KRX", "listing_date": "1975-06-11"},
    ]
    reasons = {item["symbol"]: item["reason"] for item in doc["skipped"]}
    assert "LIST_DD" in reasons["999990"] and "20261002" in reasons["-"]
    assert doc["source_revision"].startswith("2026-10-05:")
    text = out.read_text(encoding="utf-8") + capsys.readouterr().out
    assert KRX_KEY not in text
    # 같은 상장일 집합 = 같은 revision(재반영 event id 가 같다).
    again = tmp_path / "again.json"
    job.main(
        ["--provider", "krx", "--out", str(again), "--bas-dd", "20261001"],
        client=httpx.Client(transport=httpx.MockTransport(krx_handler([]))),
        environ={"KRX_OPENAPI_KEY": KRX_KEY},
        now_ns=lambda: RUN + 5_000_000_000,
    )
    assert json.loads(again.read_text(encoding="utf-8"))["source_revision"] == doc["source_revision"]


def test_krx_without_any_publication_writes_nothing(tmp_path):
    def empty(request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, json={"respCode": "401", "respMsg": "unauthorized"})

    out = tmp_path / "doc.json"
    code = job.main(
        ["--provider", "krx", "--out", str(out)],
        client=httpx.Client(transport=httpx.MockTransport(empty)),
        environ={"KRX_OPENAPI_KEY": KRX_KEY},
        now_ns=lambda: RUN,
    )
    assert code == job.EXIT_PROVIDER and not out.exists()


def test_kis_board_transfer_is_one_krx_window_and_a_gap_is_not_covered():
    transfer = {"kosdaq_mket_lstg_dt": "20010515", "kosdaq_mket_lstg_abol_dt": "20180209",
                "scts_mket_lstg_dt": "20180212", "scts_mket_lstg_abol_dt": ""}  # fmt: skip
    assert ld.kis_listing_date(transfer) == (datetime(2001, 5, 15).date(), "")
    gap = {**transfer, "kosdaq_mket_lstg_abol_dt": "20120101"}
    assert ld.kis_listing_date(gap) == (datetime(2018, 2, 12).date(), "")
    gone = {**transfer, "scts_mket_lstg_abol_dt": "20250101"}
    assert ld.kis_listing_date(gone)[0] is None
    assert ld.kis_listing_date({"scts_mket_lstg_dt": "00000000"})[0] is None
    assert ld.kis_listing_date({"kosdaq_mket_lstg_dt": "20200102"}) == (
        datetime(2020, 1, 2).date(),
        "",
    )


def kis_handler(calls: list):
    rows = {
        "005930": {"pdno": "00000A005930", "scts_mket_lstg_dt": "19750611", "kosdaq_mket_lstg_dt": ""},
        "000250": {"kosdaq_mket_lstg_dt": "20000728", "scts_mket_lstg_dt": ""},
        "123456": {"scts_mket_lstg_dt": "", "kosdaq_mket_lstg_dt": ""},
    }  # fmt: skip

    def handle(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        assert request.headers["tr_id"] == "CTPF1002R"
        params = dict(request.url.params)
        calls.append(params)
        assert params["PRDT_TYPE_CD"] == "300"
        row = rows.get(params["PDNO"])
        if row is None:
            return httpx.Response(200, json={"rt_cd": "1", "msg_cd": "EGW99999"})
        return httpx.Response(200, json={"rt_cd": "0", "output": row})

    return handle


def test_kis_reads_the_bootstrap_universe_one_call_per_ordinary_share(tmp_path):
    universe = tmp_path / "kis_sector_master.json"
    universe.write_text(json.dumps({"version": 1, "markets": {
        "KOSPI": {"005930": ["삼성전자", "ST"], "005935": ["삼성전자우", "PS"], "777777": ["X", "ST"]},
        "KOSDAQ": {"000250": ["삼천당제약", "ST"], "123456": ["Y", "ST"]},
    }}, ensure_ascii=False), encoding="utf-8")  # fmt: skip
    calls: list = []
    out = tmp_path / "doc.json"
    code = job.main(
        ["--provider", "kis", "--universe", str(universe), "--token-cache-dir", str(tmp_path),
         "--out", str(out)],
        client=httpx.Client(transport=httpx.MockTransport(kis_handler(calls))),
        environ=KIS_ENV, now_ns=lambda: RUN, sleep=lambda _s: None,
    )  # fmt: skip
    assert code == job.EXIT_OK
    assert [c["PDNO"] for c in calls] == ["000250", "005930", "123456", "777777"]  # PS 제외
    doc = json.loads(out.read_text(encoding="utf-8"))
    assert set(doc) == DOC_KEYS and doc["source_id"] == "kis:CTPF1002R"
    assert [(r["symbol"], r["listing_date"]) for r in doc["rows"]] == [
        ("000250", "2000-07-28"),
        ("005930", "1975-06-11"),
    ]
    reasons = {item["symbol"]: item["reason"] for item in doc["skipped"]}
    assert "비었다" in reasons["123456"] and "EGW99999" in reasons["777777"]
    assert KIS_ENV["KIS_QUOTE_APP_SECRET"] not in out.read_text(encoding="utf-8")


def test_kis_refuses_the_runner_window(tmp_path, capsys):
    calls: list = []
    session = int(datetime(2026, 10, 5, 10, 0, tzinfo=KST).timestamp()) * 1_000_000_000
    code = job.main(
        ["--provider", "kis", "--symbols", "005930", "--token-cache-dir", str(tmp_path),
         "--out", str(tmp_path / "d.json")],
        client=httpx.Client(transport=httpx.MockTransport(kis_handler(calls))),
        environ=KIS_ENV, now_ns=lambda: session, sleep=lambda _s: None,
    )  # fmt: skip
    assert code == job.EXIT_PROVIDER and calls == []
    assert "러너와 같은 시세 키" in capsys.readouterr().err


def test_the_bootstrap_universe_rule_is_the_rust_rule() -> None:
    """부트스트랩(`symbols.rs::parse_kr`)은 KRX 보드(`Venue::from_universe_code` 가 KRX 로 읽는 이름)의 ``ST`` 만
    id 를 줬다 — 같은 집합을 묻는다."""
    doc = {"markets": {
        "KOSPI": {"1": ["a", "ST"], "2": ["b", "EF"]}, "KONEX": {"3": ["c", "ST"]},
        "NXT": {"4": ["d", "ST"]},
    }}  # fmt: skip
    assert ld.universe_symbols(doc) == ["1", "3"]


def test_status_symbols_cover_the_runner_kr_kinds_on_krx_boards() -> None:
    """kr_status 대상 = 러너 KR 유니버스의 KIS 종류(보통주·리츠·인프라/투자회사·외국주·KDR) — ETF·ETN 과 KRX 밖
    보드는 아니다. KR 절이 OK 가 아니면 빈 목록(목록을 짓지 않는다)."""
    rows = {
        "005930": ["삼성전자", None, "KOSPI", "STOCK"],
        "088260": ["이리츠코크렙", None, "KOSPI", "REIT"],
        "088980": ["맥쿼리인프라", None, "KOSPI", "INFRA_FUND"],
        "094800": ["맵스리얼티", None, "KOSPI", "FUND"],
        "900140": ["엘브이엠씨", None, "KOSDAQ", "FS"],
        "950130": ["엑세스바이오", None, "KOSDAQ", "DR"],
        "069500": ["KODEX 200", None, "KOSPI", "ETF"],
        "530001": ["어느 ETN", None, "KOSPI", "ETN"],
        "999999": ["다른 보드", None, "NXT", "STOCK"],
    }
    doc = {"markets": {"KR": {"status": "OK", "rows": rows}}}
    assert ld.status_symbols(doc) == ["005930", "088260", "088980", "094800", "900140", "950130"]
    assert ld.status_symbols({"markets": {"KR": {"status": "FAILED", "rows": rows}}}) == []
