"""DAT-24 KR 오픈 원천(관측 전용) — 금융투자협회 종합통계(data.go.kr 15094809) · 예탁결제원 증권대차(15157426).

오프라인 모의 게이트웨이(칸 = 포털 swagger 표기). 보는 것: 포털 키의 인코딩 형태 정규화 · 게이트웨이 오류 봉투 = 종료코드 2
(키는 문구에 없다) · 키 부재 = 신청 방법을 말하는 사유 · 빈 날 = 사유(0 행을 값으로 만들지 않는다) · 빈 칸 = MISSING ·
ISIN → 단축코드는 원천이 준 것만(추측 없음) · 가용 시각 = 수신 · 기준일 라벨 15:30 KST.
"""

from __future__ import annotations

from datetime import datetime, timedelta, timezone

import httpx
import pytest

from ._open_data_harness import Router, manifests, ns, rows, run
from ._open_data_harness import resolver as resolver

pytestmark = pytest.mark.usefixtures("resolver")
KST = timezone(timedelta(hours=9))
RUN = ns(datetime(2026, 10, 6, 20, 0, tzinfo=KST))  # 화요일 저녁
KEY_ENV = {"DATA_GO_KR_API_KEY": "abc%2Bdef%3D%3D"}


def kofia_router(seen: list) -> Router:
    def handler(request: httpx.Request) -> httpx.Response:
        params = dict(request.url.params)
        seen.append(params)
        items = []
        if params.get("basDt") == "20261002":
            items = [{"basDt": "20261002", "crdTrFingWhl": "19234567", "crdTrFingScrs": "",
                      "crdTrFingKosdaq": "8000000", "sbscCapLn": "0"}]  # fmt: skip
        return httpx.Response(200, json={"response": {
            "header": {"resultCode": "00", "resultMsg": "NORMAL SERVICE."},
            "body": {"numOfRows": 10, "pageNo": 1, "totalCount": len(items), "items": {"item": items}},
        }})  # fmt: skip

    return Router(
        {
            "apis.data.go.kr/1160100/service/GetKofiaStatisticsInfoService/getGrantingOfCreditBalanceInfo": handler
        }
    )


def test_kofia_credit_balance_rows_and_empty_days(tmp_path, capsys):
    seen: list = []
    assert (
        run(
            tmp_path,
            kofia_router(seen),
            "--source",
            "kofia",
            "--sets",
            "credit",
            now=RUN,
            environ=KEY_ENV,
        )
        == 0
    )
    assert (
        seen[0]["serviceKey"] == "abc+def==" and seen[0]["resultType"] == "json"
    )  # 인코딩 키 → 한 번 풀림
    assert {p["basDt"] for p in seen} == {
        "20261006",
        "20261005",
        "20261002",
        "20261001",
        "20260930",
    }  # 평일만
    got = {
        r["feature_id"]: r
        for r in rows(tmp_path, "features", "market=KR/scope=MARKET/period=2026-10")
    }
    whole = got["kofia_credit_crdtrfingwhl"]
    assert whole["value"] == 19234567.0 and whole["instrument_id"] == "MKT:KR"
    assert (
        whole["ts_ns"] == ns(datetime(2026, 10, 2, 15, 30, tzinfo=KST))
        and whole["available_at_ns"] == RUN
    )
    assert got["kofia_credit_crdtrfingscrs"]["quality"] == "MISSING"
    assert (
        got["kofia_credit_sbsccapln"]["value"] == 0.0
        and got["kofia_credit_sbsccapln"]["quality"] == "HEALTHY"
    )
    assert got["kofia_credit_crdtrlndrwhl"]["quality"] == "MISSING"  # 응답에 없는 칸 = 결측
    assert any("행 없는 기준일" in line for m in manifests(tmp_path) for line in m["skipped"])
    assert "abc" not in capsys.readouterr().out


def test_kofia_gateway_errors_and_a_missing_key(tmp_path, capsys):
    error = (
        "<OpenAPI_ServiceResponse><cmmMsgHeader><errMsg>SERVICE ERROR</errMsg>"
        "<returnAuthMsg>SERVICE_KEY_IS_NOT_REGISTERED_ERROR</returnAuthMsg><returnReasonCode>30</returnReasonCode>"
        "</cmmMsgHeader></OpenAPI_ServiceResponse>"
    )
    router = Router(
        {
            "apis.data.go.kr/1160100/service/GetKofiaStatisticsInfoService/getGrantingOfCreditBalanceInfo": error
        }
    )
    assert (
        run(tmp_path, router, "--source", "kofia", "--sets", "credit", now=RUN, environ=KEY_ENV)
        == 2
    )
    err = capsys.readouterr().err
    assert "SERVICE_KEY_IS_NOT_REGISTERED_ERROR" in err and "활용신청" in err and "abc" not in err
    assert run(tmp_path, router, "--source", "kofia", now=RUN, environ={}) == 2
    assert "15094809" in capsys.readouterr().err


@pytest.mark.parametrize(
    ("source", "path", "dataset"),
    [
        ("kofia", "apis.data.go.kr/1160100/service/GetKofiaStatisticsInfoService/getGrantingOfCreditBalanceInfo", "15094809"),
        ("ksd_slb", "apis.data.go.kr/B552481/SlbSvc/getSlbStockRank", "15157426"),
    ],
)  # fmt: skip
def test_gateway_403_says_which_dataset_to_apply_for(tmp_path, capsys, source, path, dataset):
    """2026-10-03 첫 실행: 두 서비스 모두 활용신청 전 — 게이트웨이가 본문 없이 HTTP 403 을 줬고 사유가 경로뿐이었다."""
    router = Router({path: httpx.Response(403, text="Forbidden")})
    assert run(tmp_path, router, "--source", source, now=RUN, environ=KEY_ENV, commit=False) == 2
    err = capsys.readouterr().err
    assert f"HTTP 403 — data.go.kr 활용신청 필요(데이터셋 {dataset})" in err
    assert "abc" not in err  # 키 없음
    assert len(router.calls) == 1  # 403 은 재시도하지 않는다


def ksd_router() -> Router:
    def rank(request):
        code = request.url.params["rankTpcd"]
        rnum = {"1": "1", "2": "3", "3": "2", "4": "7"}[code]
        return httpx.Response(200, text=(
            "<response><header><resultCode>00</resultCode><resultMsg>NORMAL SERVICE.</resultMsg></header><body><items>"
            f"<item><rnum>{rnum}</rnum><isin>KR7005930003</isin><shotnIsin>005930</shotnIsin><korSecnNm>삼성전자</korSecnNm>"
            "<slbTrRemQty>1000</slbTrRemQty><matcQty>10</matcQty><redQty>5</redQty><recallRedQty>0</recallRedQty>"
            "<remAmt>70000000</remAmt></item>"
            "<item><rnum>9</rnum><isin>KR7999990009</isin><shotnIsin>KSD0001X</shotnIsin><korSecnNm>모름</korSecnNm>"
            "<slbTrRemQty>1</slbTrRemQty></item>"
            "</items><totalCount>2</totalCount></body></response>"
        ))  # fmt: skip

    def history(request):
        assert request.url.params["isin"] == "KR7005930003"
        return httpx.Response(200, text=(
            "<response><header><resultCode>00</resultCode></header><body><items>"
            "<item><stdDt>20261002</stdDt><slbTrRemQty>990</slbTrRemQty><matcQty>12</matcQty><redQty></redQty></item>"
            "<item><stdDt>20261001</stdDt><slbTrRemQty>980</slbTrRemQty><matcQty>11</matcQty><redQty>3</redQty></item>"
            "</items></body></response>"
        ))  # fmt: skip

    return Router({
        "apis.data.go.kr/B552481/SlbSvc/getSlbStockRank": rank,
        "apis.data.go.kr/B552481/SlbSvc/getSlbDealingByIsin": history,
    })  # fmt: skip


def test_ksd_lending_rank_and_history(tmp_path):
    assert (
        run(tmp_path, ksd_router(), "--source", "ksd_slb", "--days", "1", now=RUN, environ=KEY_ENV)
        == 0
    )
    rank = {
        r["feature_id"]: r
        for r in rows(
            tmp_path, "features", "market=KR/scope=INSTRUMENT/set=kr_slb_rank/period=2026-10"
        )
    }
    assert rank["kr_slb_rank__rem_qty"]["instrument_id"] == "KR-000000335"
    assert rank["kr_slb_rank__rem_amt"]["value_raw"] == 70_000_000
    assert rank["kr_slb_rank__recall_red_qty"]["value_raw"] == 0  # 0 은 값
    assert {k: rank[f"kr_slb_rank__rank_{k}"]["value_raw"] for k in ("rem_amt", "matc_amt", "red_amt", "rem_chg")} == {
        "rem_amt": 1, "matc_amt": 3, "red_amt": 2, "rem_chg": 7,
    }  # fmt: skip
    assert rank["kr_slb_rank__rem_qty"]["ts_ns"] == ns(datetime(2026, 10, 6, 15, 30, tzinfo=KST))
    history = rows(tmp_path, "features", "market=KR/scope=INSTRUMENT/set=kr_slb/period=2026-10")
    got = {(r["feature_id"], r["ts_ns"]): r for r in history}
    oct2 = ns(datetime(2026, 10, 2, 15, 30, tzinfo=KST))
    assert got[("kr_slb__rem_qty", oct2)]["value_raw"] == 990
    assert got[("kr_slb__red_qty", oct2)]["quality"] == "MISSING"
    assert all(r["available_at_ns"] == RUN for r in history)
    lines = [line for m in manifests(tmp_path) for line in m["skipped"]]
    assert any(
        "KR7999990009 단축코드 불명" in line for line in lines
    )  # ISIN 가운데로 추측하지 않는다


@pytest.mark.parametrize(
    "body",
    [
        b"<response><header><resultCode>3</resultCode><resultMsg>NODATA_ERROR</resultMsg></header></response>",
        b'{"response": {"header": {"resultCode": "03", "resultMsg": "NODATA_ERROR"}, "body": {}}}',
    ],
)
def test_nodata_result_is_an_empty_answer_not_an_error(body):
    # data.go.kr 03 = NODATA (holiday / not yet published); the KSD gateway sends it as "3" (2026-10-04 first run).
    from stockbot_io.providers.kr import datagokr
    from stockbot_io.providers.public_http import Fetched

    fetched = Fetched(url_label="apis.data.go.kr/B552481/SlbSvc/getSlbStockRank", status=200,
                      received_ns=0, sha256="0" * 64, size=len(body),
                      last_modified_ns=None, headers={}, body=body)
    assert datagokr.parse(fetched, "ksd:getSlbStockRank") == ([], 0)


def test_ksd_quota_429_stops_the_history_and_keeps_the_rank(tmp_path):
    # 2026-10-04: 이력 99종목 뒤 228종목이 전부 429 — 종목마다 4번씩 다시 불러 그날 한도를 계속 태웠다.
    def rank(request):
        return httpx.Response(200, text=(
            "<response><header><resultCode>00</resultCode></header><body><items>"
            "<item><rnum>1</rnum><isin>KR7005930003</isin><shotnIsin>005930</shotnIsin><slbTrRemQty>1000</slbTrRemQty></item>"
            "<item><rnum>2</rnum><isin>KR7000660001</isin><shotnIsin>000660</shotnIsin><slbTrRemQty>500</slbTrRemQty></item>"
            "</items></body></response>"
        ))  # fmt: skip

    router = Router({
        "apis.data.go.kr/B552481/SlbSvc/getSlbStockRank": rank,
        "apis.data.go.kr/B552481/SlbSvc/getSlbDealingByIsin": httpx.Response(429, text="LIMITED"),
    })  # fmt: skip
    assert (
        run(tmp_path, router, "--source", "ksd_slb", "--days", "1", now=RUN, environ=KEY_ENV) == 0
    )
    history_calls = [c for c in router.calls if "getSlbDealingByIsin" in str(c)]
    assert len(history_calls) == 4  # 첫 종목 1 + 재시도 3, 둘째 종목은 부르지 않는다
    rank_rows = rows(tmp_path, "features", "market=KR/scope=INSTRUMENT/set=kr_slb_rank/period=2026-10")
    assert {r["instrument_id"] for r in rank_rows} == {"KR-000000335", "KR-000000044"}
    lines = [line for m in manifests(tmp_path) for line in m["skipped"]]
    assert any("일일 트래픽 한도" in line and "남은 ISIN 2개 미수집" in line for line in lines)
