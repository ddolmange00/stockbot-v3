"""DAT-24 — 관측 전용 종목 범위 KIS 계열 → lake ``features`` 종목 파티션(``scope=INSTRUMENT/set=<묶음>``).

오프라인(`httpx.MockTransport`, symbol master 는 `stockcore.symbol_resolve` 를 바꿔 끼운다). 응답 칸 이름은 실호출
전이라 모의 칸은 지어낸 것이다 — 수집기는 칸을 해석하지 않고 수치 칸을 원문 이름 그대로 옮긴다. 보는 것:
① 추정실적 = 수신 순간 스냅샷, 다음 날 다시 받으면 새 순간 행(판본 이력) · 블록/행 번호 표기 ② 이력형(프로그램·
체결량) = 그 날짜 개장 시각, 확정 여유 전·비개장일 행 없음, 빈 칸 = MISSING, 늘 빈 칸 = 싣지 않음 ③ 판정 못 한 종목은
행 없음 + manifest ④ US 순위 = 거래소 venue 로 판정, 목록 위치 ``pos`` · 업종 소속 ``icod`` ⑤ 묶음마다 자기 파티션,
재실행 = 재관측 ⑥ 러너 창·시장 혼합·master 없는 커밋 거부, 키가 출력에 없음.

종목 파티션 바인딩(`stockcore.instrument_features_partition`)이 없는 stockcore 에서는 건너뛴다(통합 때 maturin 재설치).
"""

from __future__ import annotations

import json
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
import pytest
import stockcore
from stockbot_io.jobs import ingest_symbol_features as job
from stockbot_io.providers import kis_symbol_observe as kso

pytestmark = pytest.mark.skipif(
    not hasattr(stockcore, "instrument_features_partition"),
    reason="installed stockcore predates the instrument-scope features binding",
)

KST = timezone(timedelta(hours=9))
KIS_ENV = {
    "KIS_QUOTE_APP_KEY": "PSfakeappkey000000000000000000000000",
    "KIS_QUOTE_APP_SECRET": "fakesecret" * 18,
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
KR_IDS = {"005930": "KR-000000335", "000660": "KR-000000044"}
US_IDS = {("AAPL", "NAS"): "US-000000015", ("IBM", "NYS"): "US-000000020"}


def ns(moment: datetime) -> int:
    return int(moment.timestamp()) * 1_000_000_000


#: 2026-10-06(화) 17:00 KST — KR 장 마감 뒤(확정 여유 18:30 전), 두 러너 창 밖.
RUN = ns(datetime(2026, 10, 6, 17, 0, tzinfo=KST))


@pytest.fixture(autouse=True)
def resolver(monkeypatch):
    calls: list = []

    def resolve(root, market, symbols, *, provider, at_ns, venue=None):
        calls.append((market, tuple(symbols), venue, at_ns))
        out = []
        for symbol in symbols:
            found = KR_IDS.get(symbol) if market == "KR" else US_IDS.get((symbol, venue))
            out.append(
                {"symbol": symbol, "status": "RESOLVED", "instrument_id": found}
                if found
                else {"symbol": symbol, "status": "UNKNOWN", "instrument_id": None}
            )
        return out

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    return calls


class Kis:
    """모의 KIS — TR 별 응답. ``estimate`` = 추정실적 값(날마다 바꿔 판본 이력을 본다)."""

    def __init__(self, estimate: str = "100") -> None:
        self.estimate = estimate
        self.calls: list[tuple[str, dict[str, str]]] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        tr = request.headers["tr_id"]
        params = dict(request.url.params)
        self.calls.append((tr, params))
        ok = {"rt_cd": "0"}
        if tr == "HHKST668300C0":
            if params["SHT_CD"] == "999999":
                return httpx.Response(200, json={"rt_cd": "1", "msg_cd": "EGW99999"})
            return httpx.Response(200, json={**ok,
                "output1": {"sht_cd": params["SHT_CD"], "item_kor_nm": "가상", "capital": "1,000"},
                "output2": [{"data1": self.estimate, "data2": "", "data3": "-"},
                            {"data1": "7", "data2": "8", "data3": "-"}],
                # 결산년월: 실적 연도 = 수(2026-10 실스냅샷 표기) · 추정 연도 = 표지 붙은 표기 · 모르는 표기.
                "output4": [{"dt": "2025.12"}, {"dt": "2026.12E"}, {"dt": "2027.12(E)"}, {"dt": "추정"}],
            })  # fmt: skip
        if tr == "FHKST03010800":
            return httpx.Response(200, json={**ok, "output1": {"x": "1"}, "output2": [
                {"stck_bsop_date": "20261006", "shnu_cnqn_smtn": "5"},     # 당일: 확정 여유 전
                {"stck_bsop_date": "20261005", "shnu_cnqn_smtn": "4"},     # 개천절 대체휴일
                {"stck_bsop_date": "20261003", "shnu_cnqn_smtn": "3"},     # 토요일
                {"stck_bsop_date": "20261002", "shnu_cnqn_smtn": "2", "seln_cnqn_smtn": ""},
                {"stck_bsop_date": "20260930", "shnu_cnqn_smtn": "1", "seln_cnqn_smtn": "3"},
            ]})  # fmt: skip
        if tr == "FHPPG04650201":
            return httpx.Response(200, json={**ok, "output": [
                {"stck_bsop_date": "20261002", "whol_smtn_ntby_qty": "-12", "pgm_nm": "abc"},
            ]})  # fmt: skip
        if tr == "HHPST074500C0":  # 대차: output1 · 날짜 칸 bsop_date
            return httpx.Response(200, json={**ok, "output1": [
                {"bsop_date": "20261007", "new_stcn": "9", "rdmp_stcn": "1", "rmnd_stcn": "1000"},
                {"bsop_date": "20261006", "new_stcn": "5", "rdmp_stcn": "2", "rmnd_stcn": "992", "stck_prpr": "100.00"},
            ]})  # fmt: skip
        if tr == "FHPST04830000":  # 공매도 체결: output1 = 현재가 요약(시계열 아님) · output2 = 날짜 행
            return httpx.Response(200, json={**ok, "output1": {"stck_prpr": "100"}, "output2": [
                {"stck_bsop_date": "20261007", "ssts_cntg_qty": "40", "acml_vol": "1000"},
                {"stck_bsop_date": "20261006", "ssts_cntg_qty": "", "acml_vol": "900"},
            ]})  # fmt: skip
        if tr in {tr_id for _path, tr_id, _variants in kso.RANKINGS.values()}:
            rows = {"NAS": [{"symb": "AAPL", "rate": "3.5"}, {"symb": "ZZZZ", "rate": "1"}],
                    "NYS": [{"symb": "IBM", "rate": "-2"}], "AMS": []}[params["EXCD"]]  # fmt: skip
            return httpx.Response(200, json={**ok, "output1": {"nrec": "2"}, "output2": rows})
        if tr == "HHDFS76370100":
            codes = {"NAS": [{"icod": "1010"}, {"icod": "0020"}], "NYS": [], "AMS": []}
            return httpx.Response(200, json={**ok, "output2": codes[params["EXCD"]]})
        if tr == "HHDFS76370000":
            return httpx.Response(200, json={**ok, "output2": [{"symb": "AAPL", "last": "190.5"}]})
        raise AssertionError(f"unexpected TR {tr}")


def run(tmp_path: Path, handler: Kis, *argv: str, now: int = RUN) -> int:
    return job.main(
        ["--lake-root", str(tmp_path / "lake" / "features"), "--token-cache-dir",
         str(tmp_path / "state"), "--symbol-master", "master", *argv],
        client=httpx.Client(transport=httpx.MockTransport(handler)),
        environ=KIS_ENV, now_ns=lambda: now, sleep=lambda _s: None,
    )  # fmt: skip


def read(tmp_path: Path, partition: str) -> dict[str, Any]:
    return stockcore.lake_read_features(str(tmp_path / "lake" / "features"), partition)


def manifests(tmp_path: Path) -> list[dict[str, Any]]:
    return [
        json.loads(p.read_text(encoding="utf-8"))
        for p in sorted((tmp_path / "lake" / "jobs").glob("*.json"))
    ]


KR_ARGS = ("--set", "kr_est", "--set", "kr_trdvol", "--set", "kr_pgm_stk",
           "--symbols", "005930,000660,123456,999999", "--commit", "--no-gc")  # fmt: skip


def test_kr_sets_commit_into_their_own_partitions(tmp_path, capsys, resolver):
    handler = Kis()
    assert run(tmp_path, handler, *KR_ARGS) == job.EXIT_OK
    est = read(tmp_path, "market=KR/scope=INSTRUMENT/set=kr_est/period=2026-10")
    by = {(r["instrument_id"], r["feature_id"]): r for r in est["rows"]}
    samsung = "KR-000000335"
    assert by[(samsung, "kr_est__o2_r00_data1")]["value"] == 100.0
    # 칸 이름은 행 번호까지라 r00 의 data2 는 어느 종목에서도 비어 있다 = 수인지 몰라 싣지 않음(0 도 아님).
    assert (samsung, "kr_est__o2_r00_data2") not in by
    assert by[(samsung, "kr_est__o2_r01_data2")]["value"] == 8.0
    assert by[(samsung, "kr_est__o1_capital")]["value"] == 1000.0
    # 결산년월 열도 같은 순간에 — 연.월 수 + 추정 표지(수 아닌 표기라 value_cells 는 버리던 칸).
    labels = {f: by[(samsung, f"kr_est__{f}")]["value"] for f in (
        "o4_r00_dt", "o4_r00_dt_e", "o4_r01_dt", "o4_r01_dt_e", "o4_r02_dt", "o4_r02_dt_e")}  # fmt: skip
    assert labels == {"o4_r00_dt": 2025.12, "o4_r00_dt_e": 0.0, "o4_r01_dt": 2026.12, "o4_r01_dt_e": 1.0,
                      "o4_r02_dt": 2027.12, "o4_r02_dt_e": 1.0}  # fmt: skip
    assert (samsung, "kr_est__o4_r03_dt") not in by and (samsung, "kr_est__o4_r03_dt_e") not in by
    assert not any(f.endswith("data3") for _i, f in by)  # 늘 "-" = 수인지 모른다
    assert {r["ts_ns"] for r in est["rows"]} == {RUN} and {r["available_at_ns"] for r in est["rows"]} == {RUN}
    # 이력형: 그 날짜 개장, 확정 여유 전(10-06)·토요일(10-03) 행 없음, 10-02·10-05 만.
    vol = read(tmp_path, "market=KR/scope=INSTRUMENT/set=kr_trdvol/period=2026-10")
    days = sorted({datetime.fromtimestamp(r["ts_ns"] / 1e9, KST).isoformat() for r in vol["rows"]})
    assert days == ["2026-10-02T09:00:00+09:00"]
    sell = [r for r in vol["rows"] if r["feature_id"] == "kr_trdvol__seln_cnqn_smtn"]
    assert [r["quality"] for r in sell] == ["MISSING", "MISSING"]  # 빈 칸 = 값 없음, 0 아님
    # 09-30 개장(00:00 UTC)은 UTC 로 9월 — 그 달 파티션.
    september = read(tmp_path, "market=KR/scope=INSTRUMENT/set=kr_trdvol/period=2026-09")
    assert {r["value"] for r in september["rows"] if r["feature_id"].endswith("seln_cnqn_smtn")} == {3.0}
    pgm = read(tmp_path, "market=KR/scope=INSTRUMENT/set=kr_pgm_stk/period=2026-10")
    assert {r["feature_id"] for r in pgm["rows"]} == {"kr_pgm_stk__whol_smtn_ntby_qty"}
    # 판정: 한 번에(종목 목록), 수집 시작 순간.
    assert [(m, v, at) for m, _s, v, at in resolver] == [("KR", None, RUN)]
    found = manifests(tmp_path)
    assert {m["partition"] for m in found} == {
        f"market=KR/scope=INSTRUMENT/set={s}/period=2026-10" for s in ("kr_est", "kr_trdvol", "kr_pgm_stk")
    } | {"market=KR/scope=INSTRUMENT/set=kr_trdvol/period=2026-09"
    }
    assert "123456:UNKNOWN" in found[0]["unresolved_symbols"]
    assert any("o4_r03_dt 표기 '추정' 모름" in line for m in found for line in m["skipped"])
    assert any("EGW99999" in line for line in found[0]["skipped"])
    out = capsys.readouterr()
    assert KIS_ENV["KIS_QUOTE_APP_SECRET"] not in out.out + out.err
    assert all(KIS_ENV["KIS_QUOTE_APP_SECRET"] not in json.dumps(m) for m in found)


def test_a_rerun_reobserves_and_the_next_day_adds_the_next_estimate_snapshot(tmp_path):
    assert run(tmp_path, Kis(), *KR_ARGS) == 0
    est_partition = "market=KR/scope=INSTRUMENT/set=kr_est/period=2026-10"
    vol_partition = "market=KR/scope=INSTRUMENT/set=kr_trdvol/period=2026-09"
    first = read(tmp_path, est_partition)
    # 같은 날 다시 = 이력형은 재관측(새 generation 없음), 스냅샷은 수신 순간이 달라 새 행.
    assert run(tmp_path, Kis(), *KR_ARGS, now=RUN + 60 * 10**9) == 0
    assert read(tmp_path, vol_partition)["generation"] == 1
    later = RUN + 86_400 * 10**9
    assert run(tmp_path, Kis(estimate="120"), *KR_ARGS, now=later) == 0
    after = read(tmp_path, est_partition)
    history = sorted(
        (r["ts_ns"], r["value"]) for r in after["rows"]
        if r["instrument_id"] == "KR-000000335" and r["feature_id"] == "kr_est__o2_r00_data1"
    )  # fmt: skip
    assert history[0] == (RUN, 100.0) and history[-1] == (later, 120.0)
    assert len(after["rows"]) > len(first["rows"])
    instruments = [r["instrument_id"] for r in after["rows"]]
    assert instruments == sorted(instruments)  # 종목 먼저 정렬(row-group 통계)


def test_us_rankings_resolve_by_exchange_and_keep_the_list_position(tmp_path, resolver):
    handler = Kis()
    now = ns(datetime(2026, 10, 7, 6, 30, tzinfo=KST))  # US 마감 뒤, KR 장 전
    assert run(tmp_path, handler, "--set", "us_rank", "--set", "us_ind", "--commit", now=now) == 0
    updown = read(tmp_path, "market=US/scope=INSTRUMENT/set=us_rank_updown/period=2026-10")
    rows = {(r["instrument_id"], r["feature_id"]): r["value"] for r in updown["rows"]}
    assert rows[("US-000000015", "us_rank_updown__up_pos")] == 1.0
    assert rows[("US-000000015", "us_rank_updown__up_rate")] == 3.5
    assert rows[("US-000000020", "us_rank_updown__down_rate")] == -2.0
    # 5종 × (변형 1~2) × 거래소 3 = 순위 호출 24 + 업종 목록 3 + 업종 1(앞자리 0 코드는 건너뜀).
    trs = [tr for tr, _p in handler.calls]
    assert sum(tr in {kso.RANKINGS[s][1] for s in kso.RANKINGS} for tr in trs) == 24
    assert trs.count("HHDFS76370000") == 1
    ind = read(tmp_path, "market=US/scope=INSTRUMENT/set=us_ind/period=2026-10")
    assert {(r["feature_id"], r["value"]) for r in ind["rows"]} == {
        ("us_ind__icod", 1010.0), ("us_ind__last", 190.5),
    }  # fmt: skip
    # ZZZZ@NAS 는 master 가 모른다 — 행 없음, venue 별로 한 번씩 판정.
    assert {v for _m, _s, v, _at in resolver} == {"NAS", "NYS"}
    found = manifests(tmp_path)
    assert any("ZZZZ@NAS:UNKNOWN" in m["unresolved_symbols"] for m in found)
    assert any("'0020'" in line for m in found for line in m["skipped"])


def test_refusals(tmp_path, capsys):
    session = ns(datetime(2026, 10, 6, 10, 0, tzinfo=KST))
    busy = Kis()
    assert run(tmp_path, busy, *KR_ARGS, now=session) == job.EXIT_PROVIDER
    assert busy.calls == [] and "러너와 같은 시세 키" in capsys.readouterr().err
    assert run(tmp_path, Kis(), "--set", "kr_est", "--set", "us_rank", "--symbols", "005930") == 2
    assert "한 실행 = 한 시장" in capsys.readouterr().err
    code = job.main(
        ["--lake-root", str(tmp_path / "lake" / "features"), "--token-cache-dir", str(tmp_path),
         "--set", "kr_est", "--symbols", "005930", "--commit"],
        client=httpx.Client(transport=httpx.MockTransport(Kis())), environ=KIS_ENV,
        now_ns=lambda: RUN, sleep=lambda _s: None,
    )  # fmt: skip
    assert code == job.EXIT_PROVIDER and "--symbol-master" in capsys.readouterr().err
    assert run(tmp_path, Kis(), "--set", "kr_est") == job.EXIT_PROVIDER  # 종목 목록 없음
    bad_root = job.main(
        ["--lake-root", str(tmp_path / "lake" / "canonical"), "--token-cache-dir", str(tmp_path),
         "--set", "us_rank"],
        client=httpx.Client(transport=httpx.MockTransport(Kis())), environ=KIS_ENV,
    )  # fmt: skip
    assert bad_root == job.EXIT_LAKE


class StatusKis:
    """``FHKST01010100`` 현재가 — 005930 은 2026-06-01 실측 응답형태(`test_stock_status.py`), 000660 은 거래정지
    (양성 표기는 실측된 적 없다 — V2 표의 뜻), 123456 은 상태 칸 없는 응답(스키마 표류), 035720 은 모르는 표기."""

    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, str]]] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        tr = request.headers["tr_id"]
        params = dict(request.url.params)
        self.calls.append((tr, params))
        assert tr == "FHKST01010100" and request.url.path.endswith("/quotations/inquire-price")
        normal = {"iscd_stat_cls_code": "55", "mrkt_warn_cls_code": "00", "sltr_yn": "N",
                  "temp_stop_yn": "N", "mang_issu_cls_code": "N", "ssts_yn": "Y",
                  "short_over_yn": "N", "vi_cls_code": "N", "stck_prpr": "341250",
                  "hts_frgn_ehrt": "50.12", "frgn_hldn_qty": "2950000000",
                  "lstn_stcn": "5919637922", "cpfn": "7780", "stck_fcam": "100", "pbr": "1.38"}
        output = {
            "005930": normal,
            "000660": {**normal, "iscd_stat_cls_code": "58", "temp_stop_yn": "Y", "hts_frgn_ehrt": "", "pbr": ""},
            "123456": {"stck_prpr": "1000"},
            "035720": {**normal, "mang_issu_cls_code": "X", "mrkt_warn_cls_code": "", "frgn_hldn_qty": "N/A"},
        }[params["FID_INPUT_ISCD"]]
        return httpx.Response(200, json={"rt_cd": "0", "output": output})


def test_kr_status_snapshot_keeps_codes_and_never_folds_blanks_into_normal(tmp_path, resolver, monkeypatch):
    monkeypatch.setitem(KR_IDS, "035720", "KR-000000700")
    monkeypatch.setitem(KR_IDS, "123456", "KR-000000900")
    handler = StatusKis()
    assert run(tmp_path, handler, "--set", "kr_status", "--symbols", "005930,000660,123456,035720",
               "--commit", "--no-gc") == 0  # fmt: skip
    partition = stockcore.instrument_features_partition("KR", "kr_status", RUN)
    rows = read(tmp_path, partition)["rows"]
    got = {(r["instrument_id"], r["feature_id"]): (r["value"], r["quality"]) for r in rows}
    assert got[("KR-000000335", "kr_status__iscd_stat_cls_code")] == (55.0, "HEALTHY")
    assert got[("KR-000000335", "kr_status__mrkt_warn_cls_code")] == (0.0, "HEALTHY")
    assert got[("KR-000000335", "kr_status__temp_stop_yn")] == (0.0, "HEALTHY")
    assert got[("KR-000000044", "kr_status__iscd_stat_cls_code")] == (58.0, "HEALTHY")
    assert got[("KR-000000044", "kr_status__temp_stop_yn")] == (1.0, "HEALTHY")
    # Unknown spelling and a blank code are MISSING rows, not "normal".
    assert got[("KR-000000700", "kr_status__mang_issu_cls_code")] == (None, "MISSING")
    assert got[("KR-000000700", "kr_status__mrkt_warn_cls_code")] == (None, "MISSING")
    # The foreign fields (RPT-N7): the raw numbers; a blank or an unknown spelling is MISSING, never 0.
    assert got[("KR-000000335", "kr_status__hts_frgn_ehrt")] == (50.12, "HEALTHY")
    assert got[("KR-000000335", "kr_status__frgn_hldn_qty")] == (2_950_000_000.0, "HEALTHY")
    assert got[("KR-000000044", "kr_status__hts_frgn_ehrt")] == (None, "MISSING")
    assert got[("KR-000000700", "kr_status__frgn_hldn_qty")] == (None, "MISSING")
    # The quote fields (company_analysis KR): the same answer's raw numbers, a blank MISSING.
    assert got[("KR-000000335", "kr_status__lstn_stcn")] == (5_919_637_922.0, "HEALTHY")
    assert got[("KR-000000335", "kr_status__cpfn")] == (7_780.0, "HEALTHY")
    assert got[("KR-000000335", "kr_status__stck_fcam")] == (100.0, "HEALTHY")
    assert got[("KR-000000335", "kr_status__pbr")] == (1.38, "HEALTHY")
    assert got[("KR-000000044", "kr_status__pbr")] == (None, "MISSING")
    # An answer without any status field gives no observation at all.
    assert not any(i == "KR-000000900" for i, _f in got)
    assert all(r["ts_ns"] == r["available_at_ns"] == RUN for r in rows)
    skipped = [line for m in manifests(tmp_path) for line in m["skipped"]]
    assert any("123456" in line and "스키마 표류" in line for line in skipped)
    assert any("mang_issu_cls_code=X" in line for line in skipped)
    assert any("frgn_hldn_qty=N/A" in line for line in skipped)


def test_kr_status_hot_reads_the_runner_claims(tmp_path, resolver):
    hd = tmp_path / "hot_demand.v1.json"
    hd.write_text(json.dumps({"schema": "hot_demand.v1", "produced_at_ns": RUN, "producer": "t", "unplaced": [],
        "entries": [
            {"market": "KR", "instrument_id": "005930", "reason": "OPEN_POSITION", "strategy_id": None,
             "requested_at_ns": 1},
            {"market": "KR", "instrument_id": "000660", "reason": "ENTRY_NEAR_CANDIDATE", "strategy_id": "S04",
             "requested_at_ns": 1, "priority": 2},
        ]}), encoding="utf-8")  # fmt: skip
    handler = StatusKis()
    session = ns(datetime(2026, 10, 6, 10, 0, tzinfo=KST))
    assert run(tmp_path, handler, "--set", "kr_status", "--hot-demand", str(hd), "--allow-market-hours",
               "--commit", "--no-gc", now=session) == 0  # fmt: skip
    assert [p["FID_INPUT_ISCD"] for _tr, p in handler.calls] == ["005930"]  # observing candidate: not asked
    # The shared reader (stockbot_io.hot_demand): the document's as-of is in the manifest, not dropped.
    skipped = [line for m in manifests(tmp_path) for line in m["skipped"]]
    assert any("produced_at 2026-10-06T08:00:00+00:00" in line for line in skipped)


def test_kr_short_inputs_lending_settles_next_morning_short_sales_the_same_evening(tmp_path):
    """DAT-27: 대차는 다음 날 07:00 KST 전 행을 쓰지 않고(미확정 첫 수신 방지), 공매도 체결은 그날 18:30 뒤면 쓴다.
    빈 칸 = MISSING(0 아님). 두 묶음은 각자 파티션, 계보에는 자기 TR 만."""
    evening = ns(datetime(2026, 10, 7, 20, 50, tzinfo=KST))
    handler = Kis()
    assert run(tmp_path, handler, "--set", "kr_loan", "--set", "kr_ssts", "--symbols", "005930",
               "--commit", "--no-gc", now=evening) == job.EXIT_OK  # fmt: skip
    loan = read(tmp_path, "market=KR/scope=INSTRUMENT/set=kr_loan/period=2026-10")
    days = {datetime.fromtimestamp(r["ts_ns"] / 1e9, KST).date().isoformat() for r in loan["rows"]}
    assert days == {"2026-10-06"}  # 10-07 대차 = 10-08 07:00 전이라 아직 안 씀
    by = {r["feature_id"]: r["value"] for r in loan["rows"]}
    assert by["kr_loan__rmnd_stcn"] == 992.0 and by["kr_loan__new_stcn"] == 5.0
    ssts = read(tmp_path, "market=KR/scope=INSTRUMENT/set=kr_ssts/period=2026-10")
    cells = {(datetime.fromtimestamp(r["ts_ns"] / 1e9, KST).day, r["feature_id"]): r for r in ssts["rows"]}
    assert cells[(7, "kr_ssts__ssts_cntg_qty")]["value"] == 40.0  # 공매도 = 그날 저녁 확정
    assert cells[(6, "kr_ssts__ssts_cntg_qty")]["quality"] == "MISSING"  # 빈 칸 ≠ 0
    assert not any(f.startswith("kr_ssts__stck_prpr") for _d, f in cells)  # output1 요약은 시계열이 아니다
    params = dict(handler.calls)
    assert params["HHPST074500C0"]["MRKT_DIV_CLS_CODE"] == "3" and params["HHPST074500C0"]["MKSC_SHRN_ISCD"] == "005930"
    trs = {m["partition"].split("set=")[1].split("/")[0]: m for m in manifests(tmp_path)}
    assert set(trs) == {"kr_loan", "kr_ssts"}


def test_kr_short_flow_backfill_pages_back_towards_the_window_start(tmp_path):
    """company_analysis KR (lead 2026-10-18 item 4): ``history_pages`` walks kr_ssts / kr_loan back — a call that
    does not reach the window's start is asked again ending the day before its oldest row, until a page adds no
    new day; each day observed once; the daily run (one page) asks once."""
    from datetime import date

    from stockbot_io.providers.base import CallBudget
    from stockbot_io.providers.kis import KisQuoteClient, QuoteCredentials

    calls: list[tuple[str, dict[str, str]]] = []
    first_listed = date(2026, 6, 1)

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        tr = request.headers["tr_id"]
        params = dict(request.url.params)
        calls.append((tr, params))
        end = params.get("FID_INPUT_DATE_2") or params["END_DATE"]
        day = date(int(end[:4]), int(end[4:6]), int(end[6:]))
        cap, rows = (30, []) if tr == "FHPST04830000" else (100, [])
        while len(rows) < cap and day >= first_listed:
            if day.weekday() < 5:
                stamp = day.strftime("%Y%m%d")
                rows.append({"stck_bsop_date": stamp, "ssts_cntg_qty": "1"} if tr == "FHPST04830000"
                            else {"bsop_date": stamp, "rmnd_stcn": "5"})  # fmt: skip
            day -= timedelta(days=1)
        key = "output2" if tr == "FHPST04830000" else "output1"
        return httpx.Response(200, json={"rt_cd": "0", key: rows})

    def observer(pages: int) -> kso.SymbolObserver:
        client = KisQuoteClient(
            QuoteCredentials.from_env(KIS_ENV),
            httpx.Client(transport=httpx.MockTransport(handler)),
            token_cache_dir=tmp_path,
            sleep=lambda _s: None,
            min_interval_s=0.0,
        )
        return kso.SymbolObserver(client, budget=CallBudget(100), now_ns=lambda: RUN,
                                  history_sessions=125, history_pages=pages)  # fmt: skip

    report = observer(10).fetch_set("kr_ssts", date_iso="2026-10-06", symbols=["005930"])
    ends = [p["FID_INPUT_DATE_2"] for tr, p in calls if tr == "FHPST04830000"]
    assert len(ends) >= 4 and ends == sorted(ends, reverse=True) and len(set(ends)) == len(ends)
    days = [obs.ts_ns for obs in report.observations]
    assert len(days) == len(set(days))
    oldest = min(datetime.fromtimestamp(t / 1e9, KST).date() for t in days)
    assert oldest <= date(2026, 6, 3)
    calls.clear()
    observer(1).fetch_set("kr_loan", date_iso="2026-10-06", symbols=["005930"])
    assert len(calls) == 1


def test_kr_status_adds_the_dictionary_kinds_to_the_ordinary_shares(tmp_path, resolver, monkeypatch):
    """Readiness follow-up ② (lead 2026-10-11): the daily kr_status asks the universe's ordinary shares and the
    symbol dictionary's REIT · fund · KDR · foreign shares, never an ETF; an unreadable dictionary leaves the
    ordinary shares asked."""
    universe = tmp_path / "kis_sector_master.json"
    universe.write_text(json.dumps({"markets": {"KOSPI": {"005930": ["삼성전자", "ST"]}}}), encoding="utf-8")
    dictionary = tmp_path / "symbol_dictionary.json"
    dictionary.write_text(json.dumps({"markets": {"KR": {"status": "OK", "rows": {
        "005930": ["삼성전자", None, "KOSPI", "STOCK"],
        "000660": ["리츠라 치고", None, "KOSPI", "REIT"],
        "123456": ["어느 ETF", None, "KOSPI", "ETF"],
    }}}}), encoding="utf-8")  # fmt: skip
    handler = StatusKis()
    assert run(tmp_path, handler, "--set", "kr_status", "--universe", str(universe),
               "--status-dictionary", str(dictionary), "--dry-run") == 0  # fmt: skip
    assert sorted(p["FID_INPUT_ISCD"] for _tr, p in handler.calls) == ["000660", "005930"]

    missing = StatusKis()
    assert run(tmp_path, missing, "--set", "kr_status", "--universe", str(universe),
               "--status-dictionary", str(tmp_path / "nope.json"), "--dry-run") == 0  # fmt: skip
    assert [p["FID_INPUT_ISCD"] for _tr, p in missing.calls] == ["005930"]


def test_settlement_labels_keep_the_estimate_mark_and_the_foreign_fields_stay_raw():
    """``kr_est`` 결산년월: 2026-10 실스냅샷은 실적 연도만 수(``2025.12``)로 남았다 — 추정 연도 표기(수 아님)를 연.월 +
    추정 표지로 읽는다. 모르는 표기 = 칸 없음 + 원문. ``kr_status`` 외국인 두 칸(RPT-N7) = 원문 수, 아니면 빈 칸."""
    assert kso.settlement_cells("o4_r00", {"dt": "2025.12"}) == ({"o4_r00_dt": "2025.12", "o4_r00_dt_e": "0"}, None)
    assert kso.settlement_cells("o4_r03", {"dt": "2026.12E"}) == ({"o4_r03_dt": "2026.12", "o4_r03_dt_e": "1"}, None)
    assert kso.settlement_cells("o4_r04", {"dt": "2027.12 (E)"}) == ({"o4_r04_dt": "2027.12", "o4_r04_dt_e": "1"}, None)
    assert kso.settlement_cells("o4_r01", {"dt": "202612"}) == ({"o4_r01_dt": "2026.12", "o4_r01_dt_e": "0"}, None)
    assert kso.settlement_cells("o4_r02", {"dt": "추정"}) == ({}, "추정")
    assert kso.settlement_cells("o4_r02", {"dt": ""}) == ({}, None)
    assert kso.settlement_cells("o2_r00", {"data1": "1"}) == ({}, None)
    cells, odd = kso.foreign_cells({"hts_frgn_ehrt": "50.12", "frgn_hldn_qty": "N/A"})
    assert cells == {"hts_frgn_ehrt": "50.12", "frgn_hldn_qty": ""} and odd == ["frgn_hldn_qty=N/A"]
    assert kso.foreign_cells({}) == ({"hts_frgn_ehrt": "", "frgn_hldn_qty": ""}, [])
    cells, odd = kso.quote_cells({"lstn_stcn": "1,000", "cpfn": "N/A", "pbr": "0.85"})
    assert cells == {"lstn_stcn": "1,000", "cpfn": "", "stck_fcam": "", "pbr": "0.85"}
    assert odd == ["cpfn=N/A"]
