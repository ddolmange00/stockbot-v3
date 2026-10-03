"""DAT-24 — KIS 사건형 관측: VI 현황(KR, ``FHPST01390000``) · 해외 권리종합(US, ``HHDFS78330900``) → lake ``events.v1``.

오프라인(`httpx.MockTransport`, symbol master 는 `stockcore.symbol_resolve` 를 바꿔 끼운다). 응답 칸은 실호출 전이라
지어낸 것이다 — 수집기는 행을 원문 그대로 payload 에 싣는다. 보는 것: ① VI = 영업일마다 연속조회, 주말은 묻지 않음,
같은 행 다른 날짜 = 다른 사건 ② 권리 = 유니버스 종목마다, 거래소 venue 로 판정, US 파티션 ③ 시각 = 첫 수신(EXACT),
재수집 = 재관측 ④ 판정 실패 = 행 없음 + manifest ⑤ 러너 창 거부, 키가 출력에 없음.
"""

from __future__ import annotations

import json
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
import pytest
import stockcore
from stockbot_io.jobs import ingest_kr_events as job

KST = timezone(timedelta(hours=9))
KIS_ENV = {
    "KIS_QUOTE_APP_KEY": "PSfakeappkey000000000000000000000000",
    "KIS_QUOTE_APP_SECRET": "fakesecret" * 18,
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
#: 2026-10-06(화) 17:00 KST — 두 러너 창 밖.
RUN = int(datetime(2026, 10, 6, 17, 0, tzinfo=KST).timestamp()) * 1_000_000_000


@pytest.fixture(autouse=True)
def resolver(monkeypatch):
    calls: list = []
    ids = {("005930", None): "KR-000000335", ("AAPL", "NAS"): "US-000000015",
           ("IBM", "NYS"): "US-000000020"}  # fmt: skip

    def resolve(root, market, symbols, *, provider, at_ns, venue=None):
        calls.append((market, tuple(symbols), venue))
        return [
            {"symbol": s, "status": "RESOLVED", "instrument_id": ids[(s, venue)]}
            if (s, venue) in ids
            else {"symbol": s, "status": "UNKNOWN", "instrument_id": None}
            for s in symbols
        ]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    return calls


class Kis:
    def __init__(self) -> None:
        self.calls: list[tuple[str, str, dict[str, str]]] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        tr = request.headers["tr_id"]
        cont = request.headers.get("tr_cont", "")
        params = dict(request.url.params)
        self.calls.append((tr, cont, params))
        if tr == "FHPST01390000":
            vi = {"mksc_shrn_iscd": "005930", "vi_kind": "1", "cntg_vi_hour": "100512"}
            if params["FID_INPUT_DATE_1"] == "20261006" and cont != "N":
                return httpx.Response(200, headers={"tr_cont": "M"}, json={
                    "rt_cd": "0", "output": [vi, {"mksc_shrn_iscd": "", "x": "1"}]})  # fmt: skip
            if params["FID_INPUT_DATE_1"] == "20261006":
                return httpx.Response(200, json={"rt_cd": "0", "output": [
                    {"mksc_shrn_iscd": "999999", "vi_kind": "2"}]})  # fmt: skip
            return httpx.Response(200, json={"rt_cd": "0", "output": [vi]})  # 다른 날 같은 행
        if tr == "HHDFS78330900":
            rows = {"AAPL": [{"bass_dt": "20261110", "ca_title": "dividend"}],
                    "IBM": [{"bass_dt": "20261108", "ca_title": "dividend"}], "XOM": []}  # fmt: skip
            return httpx.Response(200, json={"rt_cd": "0", "output1": rows[params["SYMB"]]})
        raise AssertionError(tr)


def run(tmp_path: Path, handler: Kis, provider: str, *extra: str, now: int = RUN) -> int:
    argv = ["--provider", provider, "--lake-root", str(tmp_path / "lake" / "canonical"),
            "--token-cache-dir", str(tmp_path / "state"), "--symbol-master", "m", *extra]  # fmt: skip
    return job.main(
        argv,
        client=httpx.Client(transport=httpx.MockTransport(handler)),
        environ=KIS_ENV,
        now_ns=lambda: now,
        sleep=lambda _s: None,
    )


def read(tmp_path: Path, partition: str) -> dict[str, Any]:
    return stockcore.lake_read_rows(str(tmp_path / "lake" / "canonical"), "events", partition)


def test_vi_pages_each_weekday_and_keeps_the_row_verbatim(tmp_path, capsys, resolver):
    handler = Kis()
    assert run(tmp_path, handler, "kis_vi", "--back-days", "4", "--commit", "--no-gc") == 0
    asked = [(p["FID_INPUT_DATE_1"], cont) for tr, cont, p in handler.calls]
    # 10-02(금) · 10-05(월) · 10-06(화, 두 쪽) — 10-03·10-04 주말은 묻지 않는다.
    assert asked == [("20261002", ""), ("20261005", ""), ("20261006", ""), ("20261006", "N")]
    rows = read(tmp_path, "market=KR/source=kis_vi/period=2026")["rows"]
    assert len(rows) == 3  # 같은 원문 행이라도 날짜가 다르면 다른 사건
    assert {r["event_kind"] for r in rows} == {"VI_TRIGGER"}
    assert {r["instrument_id"] for r in rows} == {"KR-000000335"}
    assert {(r["availability_policy"], r["available_at_ns"]) for r in rows} == {("EXACT", RUN)}
    payload = json.loads(rows[0]["payload_json"])
    assert payload["row"]["cntg_vi_hour"] == "100512" and payload["date"] in {"2026-10-02", "2026-10-05", "2026-10-06"}
    [manifest] = [json.loads(p.read_text(encoding="utf-8")) for p in (tmp_path / "lake" / "jobs").glob("*.json")]
    assert manifest["unresolved_symbols"] == ["999999:UNKNOWN"]
    assert any("6자리가 아닌 VI 행 1개" in line for line in manifest["skipped"])
    # 재수집 = 재관측(새 generation 없음, 첫 수신 시각 유지).
    assert run(tmp_path, Kis(), "kis_vi", "--back-days", "4", "--commit", now=RUN + 3_600 * 10**9) == 0
    again = read(tmp_path, "market=KR/source=kis_vi/period=2026")
    assert again["generation"] == 1 and {r["available_at_ns"] for r in again["rows"]} == {RUN}
    out = capsys.readouterr()
    assert KIS_ENV["KIS_QUOTE_APP_SECRET"] not in out.out + out.err


def test_us_rights_resolve_by_exchange_into_the_us_partition(tmp_path, resolver):
    universe = tmp_path / "u.json"
    universe.write_text(json.dumps({
        "schema": "stockbot_universe.v1", "universe_id": "T", "version": "1.0.0", "market": "US",
        "id_scheme": "raw", "valid_from": "2026-10-01", "construction_rule": "test",
        "members": [{"instrument_id": s, "symbol": s, "kis_excd": x}
                    for s, x in (("AAPL", "NAS"), ("IBM", "NYS"), ("XOM", "NYS"))],
    }), encoding="utf-8")  # fmt: skip
    handler = Kis()
    now = int(datetime(2026, 10, 7, 7, 0, tzinfo=KST).timestamp()) * 1_000_000_000
    code = run(tmp_path, handler, "kis_us_rights", "--universe", str(universe), "--commit", now=now)
    assert code == 0
    params = [p for _tr, _c, p in handler.calls]
    assert [p["SYMB"] for p in params] == ["AAPL", "IBM", "XOM"]
    # 뉴욕 날짜 10-06 기준 앞 7일 ~ 뒤 90일.
    assert (params[0]["ST_YMD"], params[0]["ED_YMD"], params[0]["NCOD"]) == ("20260929", "20270104", "US")
    rows = read(tmp_path, "market=US/source=kis_us_rights/period=2026")["rows"]
    assert {(r["instrument_id"], r["event_kind"]) for r in rows} == {
        ("US-000000015", "CORPORATE_RIGHT"), ("US-000000020", "CORPORATE_RIGHT"),
    }  # fmt: skip
    assert {v for _m, _s, v in resolver} == {"NAS", "NYS"}


def test_kis_events_refuse_the_runner_window(tmp_path, capsys):
    busy = Kis()
    session = int(datetime(2026, 10, 6, 10, 0, tzinfo=KST).timestamp()) * 1_000_000_000
    assert run(tmp_path, busy, "kis_vi", "--commit", now=session) == job.EXIT_PROVIDER
    assert busy.calls == [] and "러너와 같은 시세 키" in capsys.readouterr().err
