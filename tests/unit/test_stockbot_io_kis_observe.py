"""DAT-24 — KIS 관측 전용 시장 범위 계열(`stockbot_io.providers.kis_observe`) → lake `features`.

전부 오프라인(`httpx.MockTransport`). 응답 **필드 이름은 실호출 전**이라 모의 응답의 수치 칸 이름은 지어낸 것이다 —
이 수집기는 필드를 골라 뜻을 붙이지 않고 수치 칸을 원문 이름 그대로 옮기므로, 보는 것은 이름이 아니라 규칙이다:
① 수치 칸만 · 빈 칸 = 값 없는(MISSING) 행 · 늘 빈 칸·글자 칸·날짜/코드 칸은 싣지 않음 ② 확정 시각(정규장 완료 +
여유) 전의 당일 행·개장일이 아닌 날짜는 쓰지 않음 ③ 기간 끝을 거슬러 이어 받기 ④ 호출 예산 · 계열 실패 격리 ·
러너 창 안 거부 ⑤ job 커밋·재관측(첫 수신 유지) · US 묶음은 US 파티션.
경로·TR·파라미터 이름은 KIS 공식 `examples_llm` 사본과 같다.
"""

from __future__ import annotations

import json
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

import httpx
import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover - 미설치는 통과가 아니라 결함이다
    pytest.fail(f"stockcore 가 설치되어 있지 않다 ({exc})", pytrace=False)

from stockbot_io.jobs import ingest_market_context as job
from stockbot_io.normalize.bars import session_open_ns
from stockbot_io.providers import kis_observe as obs
from stockbot_io.providers.base import ProviderError, RawRequest
from stockbot_io.providers.kis import KisQuoteClient, QuoteCredentials

KST = timezone(timedelta(hours=9))
ET = ZoneInfo("America/New_York")
BASE = "https://openapi.koreainvestment.com:9443"
ENV = {
    "KIS_QUOTE_APP_KEY": "PSfakeappkey000000000000000000000000",
    "KIS_QUOTE_APP_SECRET": "fakesecret" * 18,
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": BASE,
}


def ns(moment: datetime) -> int:
    return int(moment.timestamp()) * 1_000_000_000


#: 2026-09-30(수) 19:20 KST — KR 마감(15:30) + 3시간 뒤 · US 장 전(06:20 ET).
KR_RUN = ns(datetime(2026, 9, 30, 19, 20, tzinfo=KST))
#: 2026-10-01 08:10 KST = 2026-09-30 19:10 ET — US 마감 + 3시간 · KR 장전 창 전.
US_RUN = ns(datetime(2026, 10, 1, 8, 10, tzinfo=KST))
#: 2026-09-30 10:00 KST — KR 정규장 안.
KR_SESSION = ns(datetime(2026, 9, 30, 10, 0, tzinfo=KST))

PROGRAM_DAYS = ("20260930", "20260929", "20260928", "20260925", "20260923", "20260922")


def program_row(day: str, board: str) -> dict[str, str]:
    """프로그램매매 종합(일별) 한 행 — 수치 칸 이름은 지어낸 것(규칙 검사용)."""
    return {
        "stck_bsop_date": day,
        "hts_kor_isnm": "코스피" if board == "K" else "코스닥",
        "arbt_smtn_ntby_tr_pbmn": "-1,234" if board == "K" else "-12",
        "nabt_smtn_ntby_tr_pbmn": f"{int(day[-2:]) * 100}",
        "whol_smtn_ntby_qty": "" if day == "20260929" else "777",
        "prdy_vrss_sign": "2",
        "always_blank_amt": "",
        "invt_opnn": "BUY",
    }


class Kis:
    """모의 KIS — 토큰 발급 + 관측 TR. 기간 TR 은 [시작, 끝] 안의 행을 최근 것부터 ``page`` 개씩 준다."""

    def __init__(self, *, page: int = 3, overseas: dict[str, list[dict[str, str]]] | None = None):
        self.page = page
        self.calls: list[tuple[str, dict[str, str]]] = []
        self.overseas = overseas if overseas is not None else {".DJI": us_rows()}

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        tr_id = request.headers["tr_id"]
        params = dict(request.url.params)
        self.calls.append((tr_id, params))
        if tr_id == "FHPPG04600001":
            board = params["FID_MRKT_CLS_CODE"]
            rows = [
                program_row(day, board)
                for day in PROGRAM_DAYS
                if params["FID_INPUT_DATE_1"] <= day <= params["FID_INPUT_DATE_2"]
            ]
            return ok({"output": rows[: self.page]})
        if tr_id == "FHKST649100C0":
            end = params["FID_INPUT_DATE_1"]
            rows = [
                {"bsop_date": day, "cust_dpmn_amt": "612,345", "uncl_amt": "9,876"}
                for day in ("20260929", "20260928")
                if day <= end
            ]
            return ok({"output": rows})
        if tr_id == "FHKST03030100":
            code = params["FID_INPUT_ISCD"]
            if code not in self.overseas:
                return httpx.Response(
                    200, json={"rt_cd": "1", "msg_cd": "OPSQ0001", "msg1": "없는 종목"}
                )
            rows = [
                row
                for row in self.overseas[code]
                if params["FID_INPUT_DATE_1"] <= row["stck_bsop_date"] <= params["FID_INPUT_DATE_2"]
            ]
            return ok({"output1": {"ovrs_nmix_prpr": "1"}, "output2": [*rows[: self.page], {}]})
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "UNKNOWN"})


def ok(body: dict[str, Any]) -> httpx.Response:
    return httpx.Response(200, json={"rt_cd": "0", "msg_cd": "MCA00000", **body})


def us_rows() -> list[dict[str, str]]:
    return [
        {"stck_bsop_date": day, "ovrs_nmix_prpr": close, "acml_vol": "0", "mod_yn": "N"}
        for day, close in (
            ("20260930", "46,512.30"),
            ("20260929", "46,400.10"),
            ("20260928", "46,111.00"),
        )
    ]


def provider(handler: Kis, feature_set: str, now: int, **kwargs: Any) -> obs.KisObserveProvider:
    client = KisQuoteClient(
        QuoteCredentials.from_env(ENV),
        httpx.Client(transport=httpx.MockTransport(handler)),
        token_cache_dir=None,
        sleep=lambda _s: None,
    )
    budget = kwargs.pop("budget", obs.CallBudget(100))
    return obs.KisObserveProvider(
        client, feature_set=feature_set, budget=budget, now_ns=lambda: now, **kwargs
    )


def report_of(handler: Kis, feature_set: str, now: int, day: str, **kwargs: Any):
    source = provider(handler, feature_set, now, **kwargs)
    return source.normalize_report(source.fetch(RawRequest(source.market, day)))


# ── provider ─────────────────────────────────────────────────────────────────


def test_program_daily_moves_every_numeric_cell_and_never_zero_fills() -> None:
    handler = Kis()
    report = report_of(handler, "program_daily", KR_RUN, "2026-09-30")
    ids = sorted({row["feature_id"] for row in report.rows})
    assert ids == [
        f"kr_pgm_{board}_{name}"
        for board in ("kosdaq", "kospi")
        for name in (
            "arbt_smtn_ntby_tr_pbmn",
            "nabt_smtn_ntby_tr_pbmn",
            "prdy_vrss_sign",
            "whol_smtn_ntby_qty",
        )
    ]
    # 개장일 5일(09-25 추석 연휴는 일봉 라벨이 없어 뺀다) × 4칸 × 2보드.
    sessions = {"2026-09-22", "2026-09-23", "2026-09-28", "2026-09-29", "2026-09-30"}
    assert {row["ts_ns"] for row in report.rows} == {session_open_ns("KR", d) for d in sessions}
    assert len(report.rows) == 40
    assert {row["value_kind"] for row in report.rows} == {"STAT"}
    assert {row["instrument_id"] for row in report.rows} == {"MKT:KR"}
    assert {row["available_at_ns"] for row in report.rows} == {KR_RUN}
    kospi = {
        (row["feature_id"], row["ts_ns"]): row
        for row in report.rows
        if row["feature_id"].startswith("kr_pgm_kospi_")
    }
    day29 = session_open_ns("KR", "2026-09-29")
    assert kospi[("kr_pgm_kospi_arbt_smtn_ntby_tr_pbmn", day29)]["value"] == -1234.0
    # 빈 칸은 0 이 아니라 값 없는 행.
    blank = kospi[("kr_pgm_kospi_whol_smtn_ntby_qty", day29)]
    assert (blank["value"], blank["quality"], blank["sample_n"]) == (None, "MISSING", None)
    assert any("MISSING" in line for line in report.skipped)
    # 늘 빈 칸은 수인지 몰라 싣지 않고, 글자 칸·이름·날짜 칸은 값이 아니다.
    assert any("always_blank_amt" in line for line in report.skipped)
    assert not any("invt_opnn" in r["feature_id"] or "isnm" in r["feature_id"] for r in report.rows)
    assert any("개장일이 아닌 날짜의 행 2개" in line for line in report.skipped)
    # 기간 끝을 거슬러 3행씩: 보드마다 (09-30·29·28) → (09-25·23·22) → 빈 페이지.
    ends = [p["FID_INPUT_DATE_2"] for tr, p in handler.calls if p.get("FID_MRKT_CLS_CODE") == "K"]
    assert ends == ["20260930", "20260927", "20260921"]


def test_rows_before_the_settle_time_are_not_final() -> None:
    # 마감 직후(16:00 KST)에는 그날 행이 확정치가 아닐 수 있다 — 쓰지 않고 센다.
    early = ns(datetime(2026, 9, 30, 16, 0, tzinfo=KST))
    report = report_of(Kis(), "program_daily", early, "2026-09-30")
    assert session_open_ns("KR", "2026-09-30") not in {row["ts_ns"] for row in report.rows}
    assert any("확정 여유 전" in line for line in report.skipped)


def test_market_funds_pages_by_its_single_date_argument() -> None:
    handler = Kis()
    report = report_of(handler, "market_funds", KR_RUN, "2026-09-30")
    assert sorted({row["feature_id"] for row in report.rows}) == [
        "kr_fund_cust_dpmn_amt",
        "kr_fund_uncl_amt",
    ]
    assert len(report.rows) == 4
    assert {row["value"] for row in report.rows} == {612_345.0, 9_876.0}
    # 끝일 09-30 → 받은 가장 이른 날(09-28) 하루 전 09-27 → 빈 페이지에서 멈춘다.
    assert [p["FID_INPUT_DATE_1"] for _tr, p in handler.calls] == ["20260930", "20260927"]


def test_a_failing_series_is_isolated_and_all_failing_is_an_error() -> None:
    report = report_of(Kis(), "overseas_index", US_RUN, "2026-09-30", codes=(".DJI", "NOPE"))
    assert {row["feature_id"] for row in report.rows} == {
        "us_idx_dji_ovrs_nmix_prpr",
        "us_idx_dji_acml_vol",
    }
    assert {row["instrument_id"] for row in report.rows} == {"MKT:US"}
    assert {row["ts_ns"] for row in report.rows} == {
        session_open_ns("US", d) for d in ("2026-09-28", "2026-09-29", "2026-09-30")
    }
    # 거래량 "0" 은 원문의 값이다(지수의 0) — 빈 칸이 아니므로 그대로 옮긴다.
    assert any(
        "overseas:N:NOPE: 호출 실패" in line and "OPSQ0001" in line for line in report.skipped
    )
    with pytest.raises(ProviderError, match="모든 계열 실패"):
        report_of(Kis(overseas={}), "overseas_index", US_RUN, "2026-09-30")


def test_the_call_budget_stops_paging_and_says_so() -> None:
    handler = Kis()
    report = report_of(handler, "program_daily", KR_RUN, "2026-09-30", budget=obs.CallBudget(2))
    assert len(handler.calls) == 2
    assert any("호출 예산 2회 소진" in line for line in report.skipped)
    # 받은 페이지의 행은 쓴다(코스피 두 페이지, 코스닥 0).
    assert {row["feature_id"].split("_")[2] for row in report.rows} == {"kospi"}


def test_the_us_default_indices_carry_vix_from_the_kis_master() -> None:
    # Cboe 원천은 약관이 저장을 금지해 VIX 를 KIS 해외지수(마스터 PVIX)로 옮김(f1 2026-10-18).
    series = {s.label: s for s in obs.series_of("overseas_index")}
    assert series["overseas:N:VIX"].prefix == "us_idx_vix_"
    assert series["overseas:N:VIX"].params("20260901", "20260930")["FID_INPUT_ISCD"] == "VIX"


def test_futures_without_a_code_calls_nothing() -> None:
    handler = Kis()
    report = report_of(handler, "futures_daily", KR_RUN, "2026-09-30")
    assert handler.calls == [] and report.rows == []
    assert any("--futures-code 없음" in line for line in report.skipped)
    assert obs.series_of("futures_daily", futures_code="101W09")[0].prefix == "kr_fut_101w09_"


def test_runner_window_covers_both_regular_sessions() -> None:
    assert obs.runner_window(KR_SESSION) is not None
    us_session = ns(datetime(2026, 9, 30, 11, 0, tzinfo=ET))
    assert obs.runner_window(us_session) is not None
    assert obs.runner_window(KR_RUN) is None and obs.runner_window(US_RUN) is None
    saturday = ns(datetime(2026, 10, 3, 10, 0, tzinfo=KST))
    assert obs.runner_window(saturday) is None


# ── job ──────────────────────────────────────────────────────────────────────


def run_job(tmp_path: Path, handler: Kis, now: int, *extra: str) -> int:
    argv = [
        "--provider", "kis_obs", *extra, "--lake-root", str(tmp_path / "lake" / "features"),
        "--token-cache-dir", str(tmp_path / "state"), "--commit", "--no-gc",
    ]  # fmt: skip
    return job.main(
        argv,
        client=httpx.Client(transport=httpx.MockTransport(handler)),
        environ=ENV,
        now_ns=lambda: now,
        sleep=lambda _s: None,
    )


def manifests(tmp_path: Path) -> list[dict[str, Any]]:
    found = [
        json.loads(path.read_text(encoding="utf-8"))
        for path in (tmp_path / "lake" / "jobs").glob("*.json")
    ]
    return sorted(found, key=lambda m: (m["started_at_ns"], m["finished_at_ns"]))


def test_job_commits_kr_sets_and_a_rerun_is_a_reobservation(tmp_path, capsys) -> None:
    sets = ("--set", "program_daily", "--set", "market_funds")
    assert run_job(tmp_path, Kis(), KR_RUN, *sets) == job.EXIT_OK
    lake = str(tmp_path / "lake" / "features")
    partition = "market=KR/scope=MARKET/period=2026-09"
    first = stockcore.lake_read_features(lake, partition)
    assert first["generation"] == 1 and len(first["rows"]) == 44
    latest = manifests(tmp_path)[-1]
    assert latest["provider"] == "kis_observe" and latest["committed"] is True
    assert any("kis_obs 호출" in line for line in latest["skipped"])
    # 다음 날 같은 응답 = 재관측 — 새 generation 없음.
    assert run_job(tmp_path, Kis(), KR_RUN + 86_400 * 10**9, *sets) == job.EXIT_OK
    assert stockcore.lake_read_features(lake, partition)["generation"] == 1
    out = capsys.readouterr()
    assert ENV["KIS_QUOTE_APP_SECRET"] not in out.out + out.err


def test_job_us_set_writes_the_us_partition(tmp_path) -> None:
    assert run_job(tmp_path, Kis(), US_RUN, "--set", "overseas_index") == job.EXIT_OK
    rows = stockcore.lake_read_features(
        str(tmp_path / "lake" / "features"), "market=US/scope=MARKET/period=2026-09"
    )["rows"]
    assert {row["instrument_id"] for row in rows} == {"MKT:US"} and len(rows) == 6
    assert manifests(tmp_path)[-1]["date"] == "2026-09-30"  # 뉴욕 날짜


def test_job_refuses_runner_hours_mixed_markets_and_foreign_flags(tmp_path, capsys) -> None:
    handler = Kis()
    assert run_job(tmp_path, handler, KR_SESSION, "--set", "program_daily") == job.EXIT_PROVIDER
    assert handler.calls == []
    assert "러너와 같은 시세 키" in capsys.readouterr().err
    allowed = run_job(
        tmp_path / "manual", handler, KR_SESSION, "--set", "market_funds", "--allow-market-hours"
    )
    assert allowed == job.EXIT_OK and handler.calls
    mixed = run_job(tmp_path, Kis(), KR_RUN, "--set", "program_daily", "--set", "overseas_index")
    assert mixed == job.EXIT_PROVIDER and "한 시장" in capsys.readouterr().err
    kis_set = run_job(tmp_path, Kis(), KR_RUN, "--set", "daily")
    assert kis_set == job.EXIT_PROVIDER and "묶음이 아니다" in capsys.readouterr().err
    flag = job.main(
        ["--provider", "ecos", "--codes", "SPX", "--lake-root", str(tmp_path / "lake" / "features")]
    )
    assert flag == job.EXIT_PROVIDER and "kis_obs 전용" in capsys.readouterr().err
