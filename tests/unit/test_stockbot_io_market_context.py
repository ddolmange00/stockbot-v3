"""DAT-22 — 시장 맥락 수집(KIS 시세·CNN) → lake `features` (`python/stockbot_io`).

전부 오프라인(`httpx.MockTransport`)이다. 응답 값은 2026-09-24 실호출(시세 키)에서 줄여 옮겼다:
KOSPI 폭 311/548/55/0/0 · VKOSPI 일별 09-23 42.98 · 09-22 42.42 · 장전 예상 종합 +2.00% · CNN 34.69.
보는 것: ① KIS 클라이언트 — 시세 경로·TR 만, quote 키 네임스페이스 가드, 레거시와 같은 토큰 캐시
재사용, 재시도, 오류 문구에 비밀 없음 ② 수집기 — 묶음별 시각 규칙(장중 = 수신 시각 · 일봉 = 요청일
이전 거래일만 · 장전 = 창 안에서만) ③ job — dry-run 무기록, 커밋, 재관측 병합(첫 수신 유지), 충돌 기록.
"""

from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover - 미설치는 통과가 아니라 결함이다
    pytest.fail(f"stockcore 가 설치되어 있지 않다 ({exc})", pytrace=False)

from stockbot_io.jobs import ingest_market_context as job
from stockbot_io.providers.base import ProviderError, RawRequest
from stockbot_io.providers.kis import KisQuoteClient, QuoteCredentials, token_cache_path
from stockbot_io.providers.kr.kis_market_context import KisMarketContextProvider
from stockbot_io.providers.us.cnn_fear_greed import CnnFearGreedProvider

KST = timezone(timedelta(hours=9))
BASE = "https://openapi.koreainvestment.com:9443"
APP_KEY = "PSfakeappkey000000000000000000000000"
APP_SECRET = "fakesecret" * 18
ENV = {
    "KIS_QUOTE_APP_KEY": APP_KEY,
    "KIS_QUOTE_APP_SECRET": APP_SECRET,
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": BASE,
}


def ns(moment: datetime) -> int:
    return int(moment.timestamp()) * 1_000_000_000


#: 2026-09-24 10:30 KST(장중).
INTRADAY_NS = ns(datetime(2026, 9, 24, 10, 30, tzinfo=KST))
#: 2026-09-24 08:45 KST(장전 예상 창).
PREOPEN_NS = ns(datetime(2026, 9, 24, 8, 45, tzinfo=KST))


def index_price(adv: str, dec: str, unch: str, up: str = "0", down: str = "0") -> dict[str, Any]:
    return {
        "rt_cd": "0",
        "msg_cd": "MCA00000",
        "msg1": "정상처리 되었습니다.",
        "output": {
            "bstp_nmix_prpr": "7080.92",
            "ascn_issu_cnt": adv,
            "down_issu_cnt": dec,
            "stnr_issu_cnt": unch,
            "uplm_issu_cnt": up,
            "lslm_issu_cnt": down,
        },
    }


def index_daily(*rows: tuple[str, str]) -> dict[str, Any]:
    return {
        "rt_cd": "0",
        "msg_cd": "MCA00000",
        "output1": {"bstp_nmix_prpr": rows[0][1]},
        "output2": [{"stck_bsop_date": day, "bstp_nmix_prpr": close} for day, close in rows],
    }


EXPECTED = {
    "rt_cd": "0",
    "msg_cd": "MCA00000",
    "output1": {"bstp_nmix_prpr": "0.00"},
    "output2": [
        {
            "bstp_cls_code": "0001",
            "hts_kor_isnm": "종합",
            "bstp_nmix_prdy_ctrt": "2.00",
            "ascn_issu_cnt": "507",
            "stnr_issu_cnt": "139",
            "down_issu_cnt": "169",
        },
        {
            "bstp_cls_code": "1001",
            "hts_kor_isnm": "코스닥",
            "bstp_nmix_prdy_ctrt": "1.10",
            "ascn_issu_cnt": "900",
            "stnr_issu_cnt": "200",
            "down_issu_cnt": "600",
        },
    ],
}


class Kis:
    """모의 KIS: 토큰 발급 + 시세 TR. 호출을 기록한다."""

    def __init__(self, *, daily_rows: tuple[tuple[str, str], ...] | None = None) -> None:
        self.token_posts = 0
        self.calls: list[tuple[str, str, dict[str, str]]] = []
        self.fail_next: list[dict[str, Any]] = []
        self.daily_rows = daily_rows or (
            ("20260924", "43.50"),
            ("20260923", "42.98"),
            ("20260922", "42.42"),
        )

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            self.token_posts += 1
            return httpx.Response(
                200, json={"access_token": f"tok-{self.token_posts}", "expires_in": 86_400}
            )
        tr_id = request.headers["tr_id"]
        params = dict(request.url.params)
        self.calls.append((request.url.path, tr_id, params))
        if self.fail_next:
            return httpx.Response(200, json=self.fail_next.pop(0))
        if tr_id == "FHPUP02100000":
            return httpx.Response(
                200,
                json=index_price("311", "548", "55")
                if params["FID_INPUT_ISCD"] == "0001"
                else index_price("856", "786", "94", "4"),
            )
        if tr_id == "FHPUP02120000":
            return httpx.Response(200, json=index_daily(*self.daily_rows))
        if tr_id == "FHKUP11750000":
            return httpx.Response(200, json=EXPECTED)
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "UNKNOWN"})


def kis_client(handler: Kis, tmp_path: Path, **kwargs: Any) -> KisQuoteClient:
    return KisQuoteClient(
        QuoteCredentials.from_env(ENV),
        httpx.Client(transport=httpx.MockTransport(handler)),
        token_cache_dir=tmp_path / "state",
        sleep=lambda _s: None,
        **kwargs,
    )


# ── KIS 클라이언트 ──────────────────────────────────────────────────────────────


def test_quote_credentials_are_read_by_name_and_guarded() -> None:
    creds = QuoteCredentials.from_env(ENV)
    assert APP_KEY not in repr(creds) and APP_SECRET not in repr(creds)
    with pytest.raises(ProviderError, match="KIS_QUOTE_APP_SECRET"):
        QuoteCredentials.from_env({k: v for k, v in ENV.items() if k != "KIS_QUOTE_APP_SECRET"})
    with pytest.raises(ProviderError, match="KIS_QUOTE_ACCOUNT_NO"):
        QuoteCredentials.from_env({**ENV, "KIS_QUOTE_ACCOUNT_NO": "12345678"})
    with pytest.raises(ProviderError, match="호스트"):
        QuoteCredentials.from_env({**ENV, "KIS_QUOTE_ENV": "paper"})


def test_only_quote_paths_and_tr_ids_reach_the_network(tmp_path) -> None:
    handler = Kis()
    client = kis_client(handler, tmp_path)
    with pytest.raises(ProviderError, match="시세 경로"):
        client.get("/uapi/domestic-stock/v1/trading/order-cash", "FHKST01010100", {})
    with pytest.raises(ProviderError, match="시세 TR"):
        client.get("/uapi/domestic-stock/v1/quotations/inquire-price", "TTTC0802U", {})
    assert handler.token_posts == 0 and handler.calls == []


def test_token_cache_is_the_legacy_file_and_is_reused(tmp_path) -> None:
    handler = Kis()
    now = datetime(2026, 9, 24, 1, 0, tzinfo=UTC)
    first = kis_client(handler, tmp_path, now=lambda: now)
    first.get(
        "/uapi/domestic-stock/v1/quotations/inquire-index-price",
        "FHPUP02100000",
        {"FID_INPUT_ISCD": "0001"},
    )
    cache = token_cache_path(tmp_path / "state", QuoteCredentials.from_env(ENV))
    assert cache.name.startswith("kis_token.prod.") and cache.name.endswith(".json")
    stored = json.loads(cache.read_text(encoding="utf-8"))
    assert set(stored) == {"fingerprint", "access_token", "expires_at_iso"}
    assert first.issued_token and handler.token_posts == 1

    second = kis_client(handler, tmp_path, now=lambda: now + timedelta(hours=1))
    second.get(
        "/uapi/domestic-stock/v1/quotations/inquire-index-price",
        "FHPUP02100000",
        {"FID_INPUT_ISCD": "0001"},
    )
    assert handler.token_posts == 1 and not second.issued_token  # 캐시 재사용 — 두 번째 발급 없음

    later = kis_client(handler, tmp_path, now=lambda: now + timedelta(hours=24))
    later.get(
        "/uapi/domestic-stock/v1/quotations/inquire-index-price",
        "FHPUP02100000",
        {"FID_INPUT_ISCD": "0001"},
    )
    assert handler.token_posts == 2  # 만료(24h - 10분 여유) 뒤 재발급


def test_retries_and_errors_carry_no_secret(tmp_path) -> None:
    handler = Kis()
    handler.fail_next = [
        {"rt_cd": "1", "msg_cd": "EGW00201", "msg1": "초당 거래건수를 초과하였습니다."},
        {"rt_cd": "1", "msg_cd": "EGW00123", "msg1": "기간이 만료된 token 입니다."},
    ]
    client = kis_client(handler, tmp_path)
    body = client.get(
        "/uapi/domestic-stock/v1/quotations/inquire-index-price",
        "FHPUP02100000",
        {"FID_INPUT_ISCD": "0001"},
    )
    assert body["rt_cd"] == "0"
    assert handler.token_posts == 2  # 만료 코드 → 강제 재발급 한 번

    handler.fail_next = [{"rt_cd": "1", "msg_cd": "OPSQ0001", "msg1": "입력값 오류"}]
    with pytest.raises(ProviderError) as caught:
        client.get("/uapi/domestic-stock/v1/quotations/inquire-index-price", "FHPUP02100000", {})
    message = str(caught.value)
    assert "OPSQ0001" in message and APP_KEY not in message and APP_SECRET not in message


# ── KIS 시장 맥락 수집기 ─────────────────────────────────────────────────────────


def test_intraday_breadth_is_stamped_at_receipt(tmp_path) -> None:
    provider = KisMarketContextProvider(
        kis_client(Kis(), tmp_path), feature_set="intraday", now_ns=lambda: INTRADAY_NS
    )
    report = provider.normalize_report(provider.fetch(RawRequest("KR", "2026-09-24")))
    by_id = {row["feature_id"]: row for row in report.rows}
    assert by_id["kr_breadth_kospi_adv"]["value_raw"] == 311
    assert by_id["kr_breadth_kospi_dec"]["value_raw"] == 548
    assert by_id["kr_breadth_kosdaq_limit_up"]["value_raw"] == 4
    ratio = by_id["kr_breadth_kospi_adv_ratio"]
    assert ratio["value_kind"] == "RATIO" and ratio["value"] == pytest.approx(311 / 859)
    assert ratio["sample_n"] == 859
    assert {row["ts_ns"] for row in report.rows} == {INTRADAY_NS}
    assert {row["instrument_id"] for row in report.rows} == {"MKT:KR"}
    assert len(report.rows) == 12 and report.skipped == []


def test_daily_keeps_only_sessions_before_the_request_date(tmp_path) -> None:
    provider = KisMarketContextProvider(
        kis_client(Kis(), tmp_path), feature_set="daily", now_ns=lambda: INTRADAY_NS
    )
    report = provider.normalize_report(provider.fetch(RawRequest("KR", "2026-09-24")))
    vkospi = [row for row in report.rows if row["feature_id"] == "kr_mkt_vkospi"]
    assert [row["value"] for row in vkospi] == [42.42, 42.98]  # 09-24(장중) 행은 확정 종가가 아니다
    # 일봉 ts = 그 거래일 정규장 개장(09:00 KST), 수신 시각은 따로.
    assert vkospi[1]["ts_ns"] == ns(datetime(2026, 9, 23, 9, 0, tzinfo=KST))
    assert vkospi[1]["available_at_ns"] == INTRADAY_NS
    assert {row["feature_id"] for row in report.rows} == {
        "kr_mkt_vkospi",
        "kr_mkt_kospi",
        "kr_mkt_kosdaq",
    }


def test_preopen_rows_exist_only_inside_the_window(tmp_path) -> None:
    inside = KisMarketContextProvider(
        kis_client(Kis(), tmp_path), feature_set="preopen", now_ns=lambda: PREOPEN_NS
    )
    report = inside.normalize_report(inside.fetch(RawRequest("KR", "2026-09-24")))
    by_id = {row["feature_id"]: row for row in report.rows}
    assert by_id["kr_preopen_kospi_exp_change_pct"]["value"] == 2.0
    assert by_id["kr_preopen_kospi_exp_adv"]["value_raw"] == 507
    assert by_id["kr_preopen_kosdaq_exp_dec"]["value_raw"] == 600

    outside = KisMarketContextProvider(
        kis_client(Kis(), tmp_path), feature_set="preopen", now_ns=lambda: INTRADAY_NS
    )
    late = outside.normalize_report(outside.fetch(RawRequest("KR", "2026-09-24")))
    assert late.rows == [] and "창" in late.skipped[0]


# ── CNN ──────────────────────────────────────────────────────────────────────


def cnn_body(score: float = 34.6857142857143) -> dict[str, Any]:
    body: dict[str, Any] = {
        "fear_and_greed": {
            "score": score,
            "rating": "fear",
            "timestamp": "2026-09-23T23:02:03+00:00",
        },
        "fear_and_greed_historical": {
            "data": [
                {"x": 1_790_035_200_000.0, "y": 27.31, "rating": "fear"},
                {"x": 1_790_121_600_000.0, "y": 35.23, "rating": "fear"},
                {"x": 1_790_204_523_000.0, "y": score, "rating": "fear"},
            ]
        },
    }
    for key in (
        "market_momentum_sp500",
        "stock_price_strength",
        "stock_price_breadth",
        "put_call_options",
        "market_volatility_vix",
        "junk_bond_demand",
        "safe_haven_demand",
    ):
        body[key] = {"score": 31.8, "rating": "fear", "timestamp": 1_790_195_782_000.0, "data": []}
    return body


def cnn_http(body: dict[str, Any], seen: list[httpx.Request] | None = None) -> httpx.Client:
    def handler(request: httpx.Request) -> httpx.Response:
        if seen is not None:
            seen.append(request)
        return httpx.Response(200, json=body)

    return httpx.Client(transport=httpx.MockTransport(handler))


def test_cnn_index_history_and_components(tmp_path) -> None:
    seen: list[httpx.Request] = []
    received = ns(datetime(2026, 9, 24, 1, 0, tzinfo=UTC))
    provider = CnnFearGreedProvider(cnn_http(cnn_body(), seen), now_ns=lambda: received)
    report = provider.normalize_report(provider.fetch(RawRequest("US", "2026-09-24")))
    assert (
        "Mozilla" in seen[0].headers["User-Agent"]
        and seen[0].headers["Referer"] == "https://www.cnn.com/"
    )
    index = [row for row in report.rows if row["feature_id"] == "us_mkt_fear_greed_cnn"]
    assert [row["value"] for row in index] == [
        27.31,
        35.23,
        34.6857142857143,
    ]  # 마지막 점 = 현재값 한 번
    assert index[-1]["ts_ns"] == 1_790_204_523 * 1_000_000_000
    parts = [row for row in report.rows if row["feature_id"] != "us_mkt_fear_greed_cnn"]
    assert len(parts) == 7 and {row["instrument_id"] for row in report.rows} == {"MKT:US"}

    # CNN 시각이 수신보다 늦으면(시계 차이) 행을 만들지 않고 사유를 남긴다.
    skewed = CnnFearGreedProvider(cnn_http(cnn_body()), now_ns=lambda: 1_790_200_000_000_000_000)
    late = skewed.normalize_report(skewed.fetch(RawRequest("US", "2026-09-24")))
    assert any("시계 차이" in line for line in late.skipped)


# ── job ──────────────────────────────────────────────────────────────────────


def run_job(tmp_path: Path, argv: list[str], handler: Any, now: int, capsys) -> tuple[int, str]:
    code = job.main(
        argv,
        client=httpx.Client(transport=httpx.MockTransport(handler)),
        environ=ENV,
        now_ns=lambda: now,
        sleep=lambda _s: None,
    )
    return code, capsys.readouterr().out


def test_job_dry_run_writes_nothing(tmp_path, capsys) -> None:
    lake = tmp_path / "lake" / "features"
    code, out = run_job(
        tmp_path,
        [
            "--provider",
            "kis",
            "--set",
            "intraday",
            "--lake-root",
            str(lake),
            "--token-cache-dir",
            str(tmp_path / "state"),
        ],
        Kis(),
        INTRADAY_NS,
        capsys,
    )
    assert code == job.EXIT_OK
    manifest = json.loads(out.strip().splitlines()[-1])
    assert manifest["dry_run"] is True and manifest["committed"] is False
    assert (
        manifest["partition"] == "market=KR/scope=MARKET/period=2026-09" and manifest["rows"] == 12
    )
    assert not lake.exists()
    assert APP_KEY not in out and APP_SECRET not in out


def test_job_commits_merges_and_keeps_the_first_receipt(tmp_path, capsys) -> None:
    lake = tmp_path / "lake" / "features"
    argv = [
        "--provider", "kis", "--set", "daily", "--set", "intraday",
        "--lake-root", str(lake), "--token-cache-dir", str(tmp_path / "state"), "--commit", "--no-gc",
    ]  # fmt: skip
    code, _ = run_job(tmp_path, argv, Kis(), INTRADAY_NS, capsys)
    assert code == job.EXIT_OK
    partition = "market=KR/scope=MARKET/period=2026-09"
    first = stockcore.lake_read_features(str(lake), partition)
    assert first["generation"] == 1
    assert len(first["rows"]) == 6 + 12  # 일봉 3지수 × 2거래일 + 장중 폭 12

    # 한 시간 뒤: 일봉은 재관측(같은 값), 폭은 새 순간 → 추가만.
    code, _ = run_job(tmp_path, argv, Kis(), INTRADAY_NS + 3_600_000_000_000, capsys)
    assert code == job.EXIT_OK
    second = stockcore.lake_read_features(str(lake), partition)
    assert second["generation"] == 2 and len(second["rows"]) == 18 + 12
    manifests = sorted((tmp_path / "lake" / "jobs").glob("*.json"))
    assert any(
        any(
            "재관측 6행" in line for line in json.loads(path.read_text(encoding="utf-8"))["skipped"]
        )
        for path in manifests
    )

    # 같은 거래일 종가가 다르게 오면 첫 수신이 남고 충돌은 manifest 에 적힌다.
    revised = Kis(daily_rows=(("20260923", "99.99"), ("20260922", "42.42")))
    code, _ = run_job(tmp_path, ["--provider", "kis", "--set", "daily", "--lake-root", str(lake),
                                 "--token-cache-dir", str(tmp_path / "state"), "--commit", "--no-gc"],
                      revised, INTRADAY_NS + 7_200_000_000_000, capsys)  # fmt: skip
    assert code == job.EXIT_OK
    third = stockcore.lake_read_features(str(lake), partition)
    assert third["generation"] == 2  # 추가된 행이 없으면 새 generation 도 없다
    vkospi = {
        row["ts_ns"]: row["value"] for row in third["rows"] if row["feature_id"] == "kr_mkt_vkospi"
    }
    assert vkospi[ns(datetime(2026, 9, 23, 9, 0, tzinfo=KST))] == 42.98
    latest = max(
        (tmp_path / "lake" / "jobs").glob("*.json"), key=lambda path: path.stat().st_mtime_ns
    )
    assert any(
        "첫 수신" in line for line in json.loads(latest.read_text(encoding="utf-8"))["skipped"]
    )


def test_job_refuses_the_wrong_root_and_missing_keys(tmp_path, capsys) -> None:
    code, _ = run_job(
        tmp_path,
        ["--provider", "cnn", "--lake-root", str(tmp_path / "lake" / "canonical")],
        Kis(),
        INTRADAY_NS,
        capsys,
    )
    assert code == job.EXIT_LAKE
    code = job.main(
        [
            "--provider",
            "kis",
            "--set",
            "intraday",
            "--lake-root",
            str(tmp_path / "lake" / "features"),
        ],
        client=httpx.Client(transport=httpx.MockTransport(Kis())),
        environ={},
        now_ns=lambda: INTRADAY_NS,
    )
    out = capsys.readouterr().out
    assert code == job.EXIT_PROVIDER
    assert "KIS_QUOTE_APP_KEY" in json.loads(out.strip().splitlines()[-1])["error"]
