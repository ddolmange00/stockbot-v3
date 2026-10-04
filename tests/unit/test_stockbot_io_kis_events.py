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


# ── 2026-10-04: VI 쪽 나누기 · 뜻 칸 · 재개 원장 ─────────────────────────────────────────────────────────
# 행 모양 = 2026-10-03 실수집(lake events source=kis_vi)의 13칸 그대로. 아래 셋은 그 실수집 행을 옮긴 것이다.
REAL_DYNAMIC_UP = {"bsop_date": "20260928", "cntg_vi_hour": "194453", "hts_kor_isnm": "한일화학", "mksc_shrn_iscd": "007770", "vi_cls_code": "N", "vi_cncl_hour": "194714", "vi_count": "1", "vi_dmc_dprt": "9.44", "vi_dmc_stnd_prc": "7520", "vi_dprt": "0.00", "vi_kind_code": "2", "vi_prc": "8230", "vi_stnd_prc": "0"}  # fmt: skip
REAL_BOTH_DOWN = {"bsop_date": "20260928", "cntg_vi_hour": "190958", "hts_kor_isnm": "파인디지털", "mksc_shrn_iscd": "038950", "vi_cls_code": "N", "vi_cncl_hour": "191208", "vi_count": "3", "vi_dmc_dprt": "-11.81", "vi_dmc_stnd_prc": "3260", "vi_dprt": "-11.81", "vi_kind_code": "3", "vi_prc": "2875", "vi_stnd_prc": "3260"}  # fmt: skip
REAL_BOTH_TWO_BASES = {"bsop_date": "20260928", "cntg_vi_hour": "195935", "hts_kor_isnm": "세종텔레콤", "mksc_shrn_iscd": "036630", "vi_cls_code": "N", "vi_cncl_hour": "200138", "vi_count": "2", "vi_dmc_dprt": "-9.99", "vi_dmc_stnd_prc": "8810", "vi_dprt": "-10.60", "vi_kind_code": "3", "vi_prc": "7930", "vi_stnd_prc": "8870"}  # fmt: skip


def kst_ns(y, mo, d, h, mi, s):
    return int(datetime(y, mo, d, h, mi, s, tzinfo=KST).timestamp()) * 1_000_000_000


def test_vi_fields_name_only_what_the_recorded_rows_carry():
    from stockbot_io.providers import kis_events as ke

    assert set(REAL_DYNAMIC_UP) == set(ke.VI_ROW_FIELDS)
    up = ke.vi_fields(REAL_DYNAMIC_UP)
    assert (up["mapping"], up["kind_code"], up["static"], up["dynamic"], up["kind_consistent"]) == (
        "NOT_VERIFIED", "2", False, True, True)  # fmt: skip
    assert (up["direction"], up["trigger_price"], up["dynamic_base_price"], up["static_base_price"]) == ("UP", 8230, 7520, 0)
    assert up["dynamic_divergence_pct"] == "9.44"  # 원문 문자열 — float 로 바꾸지 않는다
    assert up["triggered_at_ns"] == kst_ns(2026, 9, 28, 19, 44, 53)
    assert up["released_at_ns"] == kst_ns(2026, 9, 28, 19, 47, 14)
    assert up["count_of_day"] == 1 and up["status_code"] == "N"
    assert up["not_in_source"] == ["last_price_before", "single_price_fill"]
    assert ke.vi_fields(REAL_BOTH_DOWN)["direction"] == "DOWN"
    both = ke.vi_fields(REAL_BOTH_TWO_BASES)  # 정적 8870 · 동적 8810 · 발동 7930 — 둘 다 아래
    assert (both["direction"], both["static"], both["dynamic"], both["kind_consistent"]) == ("DOWN", True, True, True)
    # 맞춰 볼 수 없으면 None — 지어내지 않는다.
    assert ke.vi_fields({**REAL_DYNAMIC_UP, "vi_dmc_dprt": "-9.44"})["direction"] is None  # 부호가 가격과 어긋남
    assert ke.vi_fields({**REAL_BOTH_DOWN, "vi_stnd_prc": "2800", "vi_dprt": "2.68"})["direction"] is None  # 두 기준가가 반대
    assert ke.vi_fields({**REAL_DYNAMIC_UP, "vi_kind_code": "1"})["kind_consistent"] is False
    odd = ke.vi_fields({"mksc_shrn_iscd": "005930", "vi_prc": "", "cntg_vi_hour": "25"})
    assert (odd["direction"], odd["trigger_price"], odd["triggered_at_ns"], odd["static"]) == (None, None, None, None)


class ViBoard:
    """모의 VI 현황 — 한 날짜의 ``rows``(시장 K/Q 꼬리표는 따로 든다), 응답은 최근 발동 순 앞 ``cap`` 행만, 다음 쪽 없음
    (2026-10-03 실수집 모양: 1쪽 30행에서 멈춤). 거르는 칸 = 시장(K/Q) · 분류(1 상승/2 하락) · 정렬(1 정적/2 동적/3 둘 다).
    ``loop`` = 늘 tr_cont=M 을 주고 다음 쪽에도 같은 쪽(예탁원 실측의 연속조회 루프). ``ignore`` = 그 칸을 무시한다.
    ``flip_div`` = 분류 1/2 를 거꾸로 거른다. ``fail_on`` = 참이면 HTTP 500."""

    def __init__(self, rows, *, cap=30, loop=False, ignore=(), flip_div=False, fail_on=None):
        self.rows, self.cap, self.loop, self.ignore, self.flip_div = rows, cap, loop, set(ignore), flip_div
        self.fail_on = fail_on
        self.calls: list[tuple[str, dict[str, str]]] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        p = dict(request.url.params)
        self.calls.append((request.headers.get("tr_cont", ""), p))
        if self.fail_on and self.fail_on(p):
            return httpx.Response(500, json={"rt_cd": "1", "msg_cd": "EGW00500"})
        picked = [r for m, r in self.rows if r["bsop_date"] == p["FID_INPUT_DATE_1"] and self._keep(m, r, p)]
        picked.sort(key=lambda r: r["cntg_vi_hour"], reverse=True)
        headers = {"tr_cont": "M" if self.loop else "D"}
        return httpx.Response(200, headers=headers, json={"rt_cd": "0", "output": picked[: self.cap]})

    def _keep(self, market, row, p):
        mk, div, kind = p["FID_MRKT_CLS_CODE"], p["FID_DIV_CLS_CODE"], p["FID_RANK_SORT_CLS_CODE"]
        if "FID_MRKT_CLS_CODE" not in self.ignore and mk in ("K", "Q") and mk != market:
            return False
        if div in ("1", "2"):
            base = next(int(row[k]) for k in ("vi_stnd_prc", "vi_dmc_stnd_prc") if int(row[k]) > 0)
            if (int(row["vi_prc"]) > base) != ((div == "1") != self.flip_div):
                return False
        sorted_by_kind = "FID_RANK_SORT_CLS_CODE" not in self.ignore and kind in ("1", "2", "3")
        return not sorted_by_kind or row["vi_kind_code"] == kind


def vi_row(n, *, day="20261006", up=True, kind="2"):
    """정규장 VI 한 건(n 분째 발동, 30초 뒤 해제) — 실수집 행과 같은 13칸."""
    base, hour = 10_000, f"{9 + n // 60:02d}{n % 60:02d}"
    dprt = "10.00" if up else "-10.00"
    static, dynamic = kind in ("1", "3"), kind in ("2", "3")
    return {
        "bsop_date": day, "cntg_vi_hour": hour + "00", "hts_kor_isnm": f"종목{n}", "mksc_shrn_iscd": f"{100000 + n:06d}",
        "vi_cls_code": "N", "vi_cncl_hour": hour + "30", "vi_count": "1",
        "vi_dmc_dprt": dprt if dynamic else "0.00", "vi_dmc_stnd_prc": str(base) if dynamic else "0",
        "vi_dprt": dprt if static else "0.00", "vi_kind_code": kind,
        "vi_prc": str(base * 11 // 10 if up else base * 9 // 10), "vi_stnd_prc": str(base) if static else "0",
    }  # fmt: skip


@pytest.fixture
def resolve_all(monkeypatch):
    def resolve(root, market, symbols, *, provider, at_ns, venue=None):
        return [{"symbol": s, "status": "RESOLVED", "instrument_id": f"KR-{int(s):09d}"} for s in symbols]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)


def vi_run(tmp_path, board, *extra):
    return run(tmp_path, board, "kis_vi", "--back-days", "0", "--commit", "--no-gc", *extra)


def committed_vi(tmp_path):
    return read(tmp_path, "market=KR/source=kis_vi/period=2026")["rows"]


def manifests(tmp_path):
    return [json.loads(p.read_text(encoding="utf-8")) for p in (tmp_path / "lake" / "jobs").glob("*.json")]


def test_a_full_page_is_split_until_every_slice_ends_below_the_cap(tmp_path, resolve_all):
    # 정규장 VI 80건(K 20 · Q 60) — 한 번에 물으면 최근 30건만 온다. Q 는 상승 30 · 하락 30, 각 종류 1/2/3 이 10건씩.
    rows = [("K", vi_row(n, up=n % 2 == 0)) for n in range(20)]
    rows += [("Q", vi_row(100 + n, up=n < 30, kind="123"[n % 3])) for n in range(60)]
    board = ViBoard(rows)
    assert vi_run(tmp_path, board) == 0
    asked = [(p["FID_MRKT_CLS_CODE"], p["FID_DIV_CLS_CODE"], p["FID_RANK_SORT_CLS_CODE"]) for _c, p in board.calls]
    # all(30, 꽉) → K(20) · Q(30, 꽉) → Q.1(30, 꽉) → Q.1.1/2/3(10씩) · Q.2(30, 꽉) → Q.2.1/2/3
    assert asked == [("0", "0", "0"), ("K", "0", "0"), ("Q", "0", "0"), ("Q", "1", "0"), ("Q", "1", "1"),
                     ("Q", "1", "2"), ("Q", "1", "3"), ("Q", "2", "0"), ("Q", "2", "1"), ("Q", "2", "2"),
                     ("Q", "2", "3")]  # fmt: skip
    got = committed_vi(tmp_path)
    assert len(got) == 80, "정규장 VI 전부 — 첫 쪽 30행에서 멈추지 않는다"
    fields = [json.loads(r["payload_json"])["vi"] for r in got]
    assert min(f["triggered_at_ns"] for f in fields) == kst_ns(2026, 10, 6, 9, 0, 0)
    assert sorted(r["occurred_at_ns"] for r in got) == sorted(f["triggered_at_ns"] for f in fields)
    assert {f["direction"] for f in fields} == {"UP", "DOWN"}
    (manifest,) = manifests(tmp_path)
    assert any("완료 1일" in line and "미완 []" in line for line in manifest["skipped"])
    # 매 쪽의 응답 헤더 tr_cont 원문이 계보에 남는다.
    assert all(":tr_cont=D:" in rev for rev in manifest["source_revisions"])
    assert any(":2026-10-06:all.Q.2.3:1:" in rev for rev in manifest["source_revisions"])


def test_a_continuation_that_loops_is_split_instead(tmp_path, resolve_all):
    rows = [("K", vi_row(n)) for n in range(25)] + [("Q", vi_row(100 + n)) for n in range(25)]
    board = ViBoard(rows, loop=True)
    assert vi_run(tmp_path, board) == 0
    # 꽉 찬 1쪽 + 같은 2쪽(루프) → K·Q 로 나눔(각 25행이지만 서버가 M 을 줘서 2쪽까지 묻고 루프를 잡는다).
    assert [(c, p["FID_MRKT_CLS_CODE"]) for c, p in board.calls] == [
        ("", "0"), ("N", "0"), ("", "K"), ("N", "K"), ("", "Q"), ("N", "Q")]  # fmt: skip
    assert len(committed_vi(tmp_path)) == 50
    (manifest,) = manifests(tmp_path)
    assert any("완료 1일" in line for line in manifest["skipped"])


def test_a_split_that_cannot_be_verified_leaves_the_date_incomplete(tmp_path, resolve_all):
    # 분류 칸이 거꾸로면(1 이 하락) 상승 조각에 하락 행 → 그 날짜는 미완. 받은 행은 그대로 싣는다(관측은 관측).
    board = ViBoard([("K", vi_row(n, up=n % 2 == 0)) for n in range(70)], flip_div=True)
    assert vi_run(tmp_path, board) == 0
    (manifest,) = manifests(tmp_path)
    assert any("반대 방향 행" in line for line in manifest["skipped"])
    assert any('미완 ["2026-10-06"]' in line for line in manifest["skipped"])
    assert committed_vi(tmp_path), "받은 행은 커밋된다"

    # 정렬 칸을 서버가 무시하고 한 조각이 30행을 넘으면, 가장 잘게 나눠도 꽉 차 미완 · 뒤쪽 미수집.
    board = ViBoard([("K", vi_row(n)) for n in range(40)], ignore=("FID_RANK_SORT_CLS_CODE",))
    assert vi_run(tmp_path / "b", board) == 0
    # all → K → K.1 → K.1.1/2/3(모두 40행 중 30) · K.2(0) · Q(0)
    assert len(board.calls) == 8
    (manifest,) = manifests(tmp_path / "b")
    assert any("가장 잘게 나눈 조회도 30행" in line for line in manifest["skipped"])


def test_vi_recollection_resumes_from_its_ledger(tmp_path, resolve_all):
    rows = [("K", vi_row(n, day=d)) for d in ("20261001", "20261002", "20261005", "20261006") for n in range(5)]
    ledger = tmp_path / "state" / "kis_vi_backfill" / "kis_vi.json"
    common = ("--from", "2026-10-01", "--to", "2026-10-06", "--ledger", str(ledger))
    first = ViBoard(rows, fail_on=lambda p: p["FID_INPUT_DATE_1"] == "20261005")
    assert vi_run(tmp_path, first, *common, "--max-calls", "3") == 0
    doc = json.loads(ledger.read_text(encoding="utf-8"))
    # 01·02 = DONE, 05 = 호출 실패, 06 = 예산 소진(3회) — 주말 03·04 는 단위가 아니다.
    assert {k: v["status"] for k, v in doc["units"].items()} == {
        "2026-10-01": "DONE", "2026-10-02": "DONE", "2026-10-05": "FAILED", "2026-10-06": "FAILED"}  # fmt: skip
    assert sum(doc["calls_by_utc_day"].values()) == 3
    second = ViBoard(rows)
    assert vi_run(tmp_path, second, *common) == 0
    assert sorted({p["FID_INPUT_DATE_1"] for _c, p in second.calls}) == ["20261005", "20261006"]
    doc = json.loads(ledger.read_text(encoding="utf-8"))
    assert {v["status"] for v in doc["units"].values()} == {"DONE"}
    assert len(committed_vi(tmp_path)) == 20


def test_vi_ledger_options_are_vi_only(tmp_path, capsys):
    assert run(tmp_path, Kis(), "kis_us_rights", "--from", "2026-10-01") == job.EXIT_PROVIDER
    assert "kis_vi 만" in capsys.readouterr().err
    assert run(tmp_path, Kis(), "kis_vi", "--ledger", str(tmp_path / "l.json")) == job.EXIT_PROVIDER
    assert "--from 과 함께" in capsys.readouterr().err
