"""DAT-22 — 시장 맥락 수집(KIS 시세·KRX·CNN) → lake `features` (`python/stockbot_io`).

전부 오프라인(`httpx.MockTransport`)이다. 응답 값은 2026-09-24 실호출(시세 키)에서 줄여 옮겼다:
KOSPI 폭 311/548/55/0/0 · KOSPI 7080.92 · VKOSPI 42.98 · 국고채10년 ETF 104,395원 · 장전 예상 종합 +2.00% ·
CNN 34.69. 장중·장전 묶음은 거래일에만 값을 만들므로 요청일을 거래일 2026-09-23(수)으로 두고, 휴장
판정은 2026-09-24(추석)로 본다(`rust/stock-data/tests/golden_calendar.rs` 와 같은 사실).
보는 것: ① KIS 클라이언트 — 시세 경로·TR 만, quote 키 네임스페이스 가드, 레거시와 같은 토큰 캐시
재사용·저장 실패 기록, 재시도, 오류 문구에 비밀 없음 ② 수집기 — 휴장일·창 밖이면 시세 TR 0회, 모르는
거래일은 휴장으로 접지 않음, 묶음별 시각 규칙, 일봉 페이지 이어 받기 ③ KOSPI 공포·탐욕 산출 — 지표별
점수·지수·미래 값 없음·일별 창 규칙·늦는 일별 원자료 대기·실시간 이어 붙이기·금리차 반올림 ④ job — dry-run
무기록, 커밋, 재관측 병합(첫 수신 유지), 추가 0행이면 커밋 없음, 산출 커밋 ⑤ KRX — 정규장 KOSPI200 풋/콜·종가 기준
상승·하락 종목 수·상품 점검, 최근 5거래일 재수집, 빈 응답 실패, 재시도, 키 환경변수 이름.
"""

from __future__ import annotations

import json
from dataclasses import replace
from datetime import UTC, date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover - 미설치는 통과가 아니라 결함이다
    pytest.fail(f"stockcore 가 설치되어 있지 않다 ({exc})", pytrace=False)

from stockbot_io.derive import kr_fear_greed as fg
from stockbot_io.jobs import ingest_market_context as job
from stockbot_io.normalize.bars import NormalizeError, session_open_ns
from stockbot_io.normalize.features import feature_row
from stockbot_io.normalize.sessions import is_trading_session
from stockbot_io.providers.base import ProviderError, RawRequest
from stockbot_io.providers.kis import (
    RATE_LIMIT_RETRIES,
    KisQuoteClient,
    QuoteCredentials,
    token_cache_path,
)
from stockbot_io.providers.kr.ecos_rates import EcosRatesProvider
from stockbot_io.providers.kr.kis_market_context import OPEN_DAY, KisMarketContextProvider
from stockbot_io.providers.kr.krx_market_context import KrxMarketContextProvider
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


#: 2026-09-23(수) 10:30 KST — 거래일 장중.
INTRADAY_NS = ns(datetime(2026, 9, 23, 10, 30, tzinfo=KST))
#: 2026-09-23 08:45 KST — 장전 예상 창.
PREOPEN_NS = ns(datetime(2026, 9, 23, 8, 45, tzinfo=KST))
#: 2026-09-23 16:10 KST — 장 마감 뒤.
AFTER_CLOSE_NS = ns(datetime(2026, 9, 23, 16, 10, tzinfo=KST))
#: 2026-09-24(추석) 10:30 KST — 휴장일 장중 시각.
HOLIDAY_NS = ns(datetime(2026, 9, 24, 10, 30, tzinfo=KST))
QUOTE_TRS = {"FHPUP02100000", "FHKST01010100", "FHKUP11750000"}


def index_price(
    level: str, change: str, adv: str, dec: str, unch: str, up: str = "0"
) -> dict[str, Any]:
    return {
        "rt_cd": "0",
        "msg_cd": "MCA00000",
        "msg1": "정상처리 되었습니다.",
        "output": {
            "bstp_nmix_prpr": level,
            "bstp_nmix_prdy_ctrt": change,
            "ascn_issu_cnt": adv,
            "down_issu_cnt": dec,
            "stnr_issu_cnt": unch,
            "uplm_issu_cnt": up,
            "lslm_issu_cnt": "0",
        },
    }


def index_daily(rows: list[tuple[str, str]]) -> dict[str, Any]:
    return {
        "rt_cd": "0",
        "msg_cd": "MCA00000",
        "output1": {"bstp_nmix_prpr": rows[0][1] if rows else "0"},
        "output2": [
            {"stck_bsop_date": day, "bstp_nmix_prpr": close, "bstp_nmix_prdy_ctrt": "-1.33"}
            for day, close in rows
        ],
    }


def etf_daily(rows: list[tuple[str, str]]) -> dict[str, Any]:
    return {
        "rt_cd": "0",
        "msg_cd": "MCA00000",
        "output1": {"stck_prpr": rows[0][1] if rows else "0"},
        "output2": [{"stck_bsop_date": day, "stck_clpr": close} for day, close in rows],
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
    """모의 KIS: 토큰 발급 + 휴장일 조회 + 시세 TR. 호출을 기록한다.

    일봉은 ``daily_rows``(최근 것부터)를 ``FID_INPUT_DATE_1`` 이하에서 100행씩 잘라 준다 — 실제와 같은
    페이지 규칙이다.
    """

    def __init__(
        self,
        *,
        daily_rows: list[tuple[str, str]] | None = None,
        etf_rows: list[tuple[str, str]] | None = None,
        open_days: tuple[str, ...] = ("20260922", "20260923"),
        closed_days: tuple[str, ...] = ("20260924", "20260925"),
    ) -> None:
        self.token_posts = 0
        self.calls: list[tuple[str, str, dict[str, str]]] = []
        self.fail_next: list[dict[str, Any]] = []
        self.daily_rows = daily_rows or [
            ("20260923", "43.50"),
            ("20260922", "42.98"),
            ("20260921", "42.42"),
        ]
        self.etf_rows = etf_rows or [
            ("20260923", "104395"),
            ("20260922", "103820"),
            ("20260921", "103700"),
        ]
        self.open_days = open_days
        self.closed_days = closed_days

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
        if tr_id == "CTCA0903R":
            base = params["BASS_DT"]
            known = [*self.open_days, *self.closed_days]
            rows = [
                {"bass_dt": day, "opnd_yn": "Y" if day in self.open_days else "N", "tr_day_yn": "Y"}
                for day in sorted(known)
                if day >= base
            ]
            return httpx.Response(200, json={"rt_cd": "0", "msg_cd": "MCA00000", "output": rows})
        if tr_id == "FHPUP02100000":
            code = params["FID_INPUT_ISCD"]
            body = {
                "0001": index_price("7080.92", "0.90", "311", "548", "55"),
                "1001": index_price("812.40", "1.14", "856", "786", "94", "4"),
                "0503": index_price("42.98", "1.32", "0", "0", "0"),
            }[code]
            return httpx.Response(200, json=body)
        if tr_id == "FHPUP02120000":
            end = params["FID_INPUT_DATE_1"]
            page = [row for row in self.daily_rows if row[0] <= end][:100]
            return httpx.Response(200, json=index_daily(page))
        if tr_id == "FHKST01010100":
            return httpx.Response(200, json={"rt_cd": "0", "output": {"stck_prpr": "104395"}})
        if tr_id == "FHKST03010100":
            start, end = params["FID_INPUT_DATE_1"], params["FID_INPUT_DATE_2"]
            page = [row for row in self.etf_rows if start <= row[0] <= end][:100]
            return httpx.Response(200, json=etf_daily(page))
        if tr_id == "FHKUP11750000":
            return httpx.Response(200, json=EXPECTED)
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "UNKNOWN"})

    def quote_calls(self) -> list[str]:
        return [tr for _path, tr, _params in self.calls if tr in QUOTE_TRS]


def kis_client(handler: Kis, tmp_path: Path, **kwargs: Any) -> KisQuoteClient:
    return KisQuoteClient(
        QuoteCredentials.from_env(ENV),
        httpx.Client(transport=httpx.MockTransport(handler)),
        token_cache_dir=kwargs.pop("cache_dir", tmp_path / "state"),
        sleep=lambda _s: None,
        **kwargs,
    )


def provider_for(handler: Kis, tmp_path: Path, feature_set: str, now: int, **kwargs: Any):
    return KisMarketContextProvider(
        kis_client(handler, tmp_path), feature_set=feature_set, now_ns=lambda: now, **kwargs
    )


def run_set(handler: Kis, tmp_path: Path, feature_set: str, now: int, day: str, **kwargs: Any):
    provider = provider_for(handler, tmp_path, feature_set, now, **kwargs)
    return provider.normalize_report(provider.fetch(RawRequest("KR", day)))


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
    with pytest.raises(
        ProviderError, match="시세 TR"
    ):  # 휴장일 조회만 정확히 허용 — CTCA 접두 전체가 아니다
        client.get("/uapi/domestic-stock/v1/quotations/chk-holiday", "CTCA0904R", {})
    assert handler.token_posts == 0 and handler.calls == []
    body = client.get(
        "/uapi/domestic-stock/v1/quotations/chk-holiday", "CTCA0903R", {"BASS_DT": "20260923"}
    )
    assert body["output"][0]["bass_dt"] == "20260923"


def test_token_cache_is_the_legacy_file_and_is_reused(tmp_path) -> None:
    handler = Kis()
    now = datetime(2026, 9, 24, 1, 0, tzinfo=UTC)
    path = "/uapi/domestic-stock/v1/quotations/inquire-index-price"
    first = kis_client(handler, tmp_path, now=lambda: now)
    first.get(path, "FHPUP02100000", {"FID_INPUT_ISCD": "0001"})
    cache = token_cache_path(tmp_path / "state", QuoteCredentials.from_env(ENV))
    assert cache.name.startswith("kis_token.prod.") and cache.name.endswith(".json")
    stored = json.loads(cache.read_text(encoding="utf-8"))
    assert set(stored) == {"fingerprint", "access_token", "expires_at_iso"}
    assert first.issued_token and handler.token_posts == 1 and first.cache_error is None

    second = kis_client(handler, tmp_path, now=lambda: now + timedelta(hours=1))
    second.get(path, "FHPUP02100000", {"FID_INPUT_ISCD": "0001"})
    assert handler.token_posts == 1 and not second.issued_token  # 캐시 재사용 — 두 번째 발급 없음

    later = kis_client(handler, tmp_path, now=lambda: now + timedelta(hours=24))
    later.get(path, "FHPUP02100000", {"FID_INPUT_ISCD": "0001"})
    assert handler.token_posts == 2  # 만료(24h - 10분 여유) 뒤 재발급


def test_token_cache_is_shared_with_the_legacy_runner(tmp_path) -> None:
    from stockbot.shared.kis import auth as legacy

    creds = QuoteCredentials.from_env(ENV)
    state = tmp_path / "state"
    assert token_cache_path(state, creds) == legacy.token_cache_path(
        state, "prod", APP_KEY, APP_SECRET
    )
    # 레거시 러너가 쓴 캐시(같은 파일·형식)를 읽어 그대로 쓴다 — 발급 없음.
    now = datetime(2026, 9, 24, 1, 0, tzinfo=UTC)
    state.mkdir(parents=True)
    token_cache_path(state, creds).write_text(
        json.dumps(
            {
                "fingerprint": legacy._fingerprint(APP_KEY, APP_SECRET),
                "access_token": "legacy-token",
                "expires_at_iso": (now + timedelta(hours=5)).isoformat(),
            }
        ),
        encoding="utf-8",
    )
    seen: list[str] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request.headers.get("authorization", ""))
        return Kis()(request)

    client = KisQuoteClient(
        creds,
        httpx.Client(transport=httpx.MockTransport(handler)),
        token_cache_dir=state,
        now=lambda: now,
        sleep=lambda _s: None,
    )
    client.get(
        "/uapi/domestic-stock/v1/quotations/inquire-index-price",
        "FHPUP02100000",
        {"FID_INPUT_ISCD": "0001"},
    )
    assert seen == ["Bearer legacy-token"] and not client.issued_token


def test_token_cache_write_failure_is_recorded_not_swallowed(tmp_path) -> None:
    blocker = tmp_path / "not-a-dir"
    blocker.write_text("x", encoding="utf-8")  # 디렉터리 자리에 파일 — 캐시를 쓸 수 없다
    handler = Kis()
    client = kis_client(handler, tmp_path, cache_dir=blocker)
    client.get(
        "/uapi/domestic-stock/v1/quotations/inquire-index-price",
        "FHPUP02100000",
        {"FID_INPUT_ISCD": "0001"},
    )
    assert (
        client.issued_token and client.cache_error is not None
    )  # 토큰은 쓰고, 못 쓴 사유는 남긴다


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



def test_rate_limit_backs_off_exponentially_on_its_own_budget(tmp_path) -> None:
    """EGW00201 = 따로 센 지수 backoff(0.5·1·2·4·8·8 초) — 2026-10-13 분봉 적재가 2회 만에 포기해 012205 를 놓쳤다."""
    rate = {"rt_cd": "1", "msg_cd": "EGW00201", "msg1": "초당 거래건수를 초과하였습니다."}
    handler = Kis()
    sleeps: list[float] = []
    client = KisQuoteClient(
        QuoteCredentials.from_env(ENV),
        httpx.Client(transport=httpx.MockTransport(handler)),
        token_cache_dir=tmp_path / "state",
        sleep=sleeps.append,
        min_interval_s=0.0,
    )
    path, tr, params = "/uapi/domestic-stock/v1/quotations/inquire-index-price", "FHPUP02100000", {"FID_INPUT_ISCD": "0001"}
    handler.fail_next = [rate] * 4  # the old shared budget (2) gave up here
    assert client.get(path, tr, params)["rt_cd"] == "0"
    assert sleeps == [0.5, 1.0, 2.0, 4.0] and client.rate_limit_retries == 4

    handler.fail_next = [rate] * (RATE_LIMIT_RETRIES + 1)
    sleeps.clear()
    with pytest.raises(ProviderError, match="EGW00201"):
        client.get(path, tr, params)
    assert sleeps == [0.5, 1.0, 2.0, 4.0, 8.0, 8.0] and handler.fail_next == []

    # A rate refusal does not spend the token/5xx budget: two of them, then an expired token, then success.
    handler.fail_next = [rate, rate, {"rt_cd": "1", "msg_cd": "EGW00123", "msg1": "기간이 만료된 token 입니다."}]
    assert client.get(path, tr, params)["rt_cd"] == "0"


# ── KIS 시장 맥락 수집기 ─────────────────────────────────────────────────────────


def test_intraday_on_a_trading_day_is_stamped_at_receipt(tmp_path) -> None:
    report = run_set(Kis(), tmp_path, "intraday", INTRADAY_NS, "2026-09-23")
    by_id = {row["feature_id"]: row for row in report.rows}
    assert by_id["kr_breadth_kospi_adv"]["value_raw"] == 311
    assert by_id["kr_breadth_kospi_dec"]["value_raw"] == 548
    assert by_id["kr_breadth_kosdaq_limit_up"]["value_raw"] == 4
    ratio = by_id["kr_breadth_kospi_adv_ratio"]
    assert ratio["value_kind"] == "RATIO" and ratio["value"] == pytest.approx(311 / 859)
    assert ratio["sample_n"] == 859
    assert by_id["kr_mkt_kospi_last"]["value"] == 7080.92
    assert by_id["kr_mkt_vkospi_last"]["value"] == 42.98
    # 전일 대비율은 KIS 값 그대로(부호 포함 %).
    change = by_id["kr_mkt_vkospi_last_change_pct"]
    assert (change["value_kind"], change["value"]) == ("RATIO", 1.32)
    etf = by_id["kr_mkt_ktb10y_etf_last"]
    assert (etf["value_kind"], etf["value_raw"], etf["value_scale"]) == ("PRICE", 104_395, 0)
    values = [row for row in report.rows if row["feature_id"] != OPEN_DAY]
    assert {row["ts_ns"] for row in values} == {INTRADAY_NS}
    assert {row["instrument_id"] for row in report.rows} == {"MKT:KR"}
    assert len(values) == 12 + 3 + 3 + 1 and report.skipped == []
    # 거래일 판정도 행으로 — 그 날짜 00:00 KST, 받은 시각은 따로.
    assert by_id[OPEN_DAY]["value_raw"] == 1
    assert by_id[OPEN_DAY]["ts_ns"] == ns(datetime(2026, 9, 23, tzinfo=KST))


def test_holiday_and_closed_window_call_no_quote_tr(tmp_path) -> None:
    # 추석(휴장) — 휴장일 조회 한 번뿐, 시세 TR 0회, 사유 한 줄, 남는 행은 휴장 판정(0) 하나.
    holiday = Kis()
    report = run_set(holiday, tmp_path, "intraday", HOLIDAY_NS, "2026-09-24")
    assert [(row["feature_id"], row["value_raw"]) for row in report.rows] == [(OPEN_DAY, 0)]
    assert holiday.quote_calls() == [] and "휴장" in report.skipped[0]

    # 거래일이라도 장 마감 뒤는 창 밖이다 — 지난 장중 값을 지금 시각으로 찍지 않는다.
    after = Kis()
    report = run_set(after, tmp_path, "intraday", AFTER_CLOSE_NS, "2026-09-23")
    assert [(row["feature_id"], row["value_raw"]) for row in report.rows] == [(OPEN_DAY, 1)]
    assert after.quote_calls() == [] and "창" in report.skipped[0]

    late = Kis()
    report = run_set(late, tmp_path, "preopen", INTRADAY_NS, "2026-09-23")
    assert [row["feature_id"] for row in report.rows] == [OPEN_DAY]
    assert late.quote_calls() == [] and "장전" in report.skipped[0]


def test_an_unknown_trading_day_is_not_folded_into_a_holiday(tmp_path) -> None:
    unknown = Kis(open_days=(), closed_days=())  # 조회가 요청일을 답하지 않는다
    provider = provider_for(unknown, tmp_path, "intraday", INTRADAY_NS)
    raw = provider.fetch(RawRequest("KR", "2026-09-23"))
    assert unknown.quote_calls() == []
    with pytest.raises(NormalizeError, match="거래일인지 모른다"):
        provider.normalize_report(raw)


def test_daily_keeps_only_sessions_before_the_request_date(tmp_path) -> None:
    handler = Kis()
    report = run_set(handler, tmp_path, "daily", INTRADAY_NS, "2026-09-23")
    vkospi = [row for row in report.rows if row["feature_id"] == "kr_mkt_vkospi"]
    assert [row["value"] for row in vkospi] == [42.42, 42.98]  # 09-23(장중) 행은 확정 종가가 아니다
    # 일봉 ts = 그 거래일 정규장 개장(09:00 KST), 수신 시각은 따로.
    assert vkospi[1]["ts_ns"] == ns(datetime(2026, 9, 22, 9, 0, tzinfo=KST))
    assert vkospi[1]["available_at_ns"] == INTRADAY_NS
    etf = [row for row in report.rows if row["feature_id"] == "kr_mkt_ktb10y_etf"]
    assert [(row["value_kind"], row["value_raw"]) for row in etf] == [
        ("PRICE", 103_700),
        ("PRICE", 103_820),
    ]
    change = [row for row in report.rows if row["feature_id"] == "kr_mkt_vkospi_change_pct"]
    assert [(row["ts_ns"], row["value"]) for row in change] == [
        (vkospi[0]["ts_ns"], -1.33),
        (vkospi[1]["ts_ns"], -1.33),
    ]
    assert {row["feature_id"] for row in report.rows} == {
        "kr_mkt_vkospi",
        "kr_mkt_kospi",
        "kr_mkt_kosdaq",
        "kr_mkt_vkospi_change_pct",
        "kr_mkt_kospi_change_pct",
        "kr_mkt_kosdaq_change_pct",
        "kr_mkt_ktb10y_etf",
    }


ECOS_SERIES = {
    "010200000": [("20260921", "4.056"), ("20260922", "4.04"), ("20260923", "4.006")],
    "010300000": [("20260921", "4.724"), ("20260922", "4.713"), ("20260923", "4.689")],
    "010320000": [("20260921", "10.523"), ("20260922", "10.514"), ("20260923", "10.489")],
    # 국고채(10년): 2026-10-14 탐침(scripts/probe_ecos_ktb10y.py) 실호출 값.
    "010210000": [("20260922", "4.461"), ("20260923", "4.392")],
}  # 2026-09-25 ECOS 실호출 값


class Ecos:
    """모의 ECOS StatisticSearch — URL 경로(키 · 범위 · 항목)를 읽어 범위 안 행을 준다(없으면 INFO-200)."""

    def __init__(
        self,
        series: dict[str, list[tuple[str, str]]],
        *,
        result: dict[str, str] | None = None,
        relabel: dict[str, str] | None = None,
    ) -> None:
        self.series, self.result, self.relabel = series, result, relabel or {}
        self.asked: list[tuple[str, str, str]] = []
        self.keys: set[str] = set()

    def __call__(self, request: httpx.Request) -> httpx.Response:
        parts = request.url.path.split("/")
        key, start, end, item = parts[3], parts[-3], parts[-2], parts[-1]
        self.keys.add(key)
        self.asked.append((item, start, end))
        if self.result:
            return httpx.Response(200, json={"RESULT": self.result})
        rows = [(day, value) for day, value in self.series.get(item, []) if start <= day <= end]
        if not rows:
            return httpx.Response(
                200, json={"RESULT": {"CODE": "INFO-200", "MESSAGE": "자료 없음"}}
            )
        code = self.relabel.get(item, item)
        body = [
            {"STAT_CODE": "817Y002", "ITEM_CODE1": code, "TIME": day, "DATA_VALUE": value}
            for day, value in rows
        ]
        return httpx.Response(200, json={"StatisticSearch": {"row": body}})


def ecos_provider(handler: Ecos, key: str = "ecos-key") -> EcosRatesProvider:
    client = httpx.Client(transport=httpx.MockTransport(handler))
    return EcosRatesProvider(key, client, history_sessions=5, now_ns=lambda: INTRADAY_NS)


def test_ecos_rates_by_item_code_before_the_request_date() -> None:
    ecos = Ecos(ECOS_SERIES)
    provider = ecos_provider(ecos)
    raw = provider.fetch(RawRequest("KR", "2026-09-23"))
    report = provider.normalize_report(raw)
    # 요청일 전날까지(09-23 행은 묻지 않는다), 키는 URL 경로에만 — 계보(endpoint)에는 없다.
    assert {end for _item, _start, end in ecos.asked} == {"20260922"} and ecos.keys == {"ecos-key"}
    assert all("ecos-key" not in payload.endpoint for payload in raw.payloads)
    by = {(r["feature_id"], r["ts_ns"]): r["value"] for r in report.rows}
    assert len(by) == 7
    assert by[("kr_rate_corp_bbb_3y", session_open_ns("KR", "2026-09-22"))] == 10.514
    assert by[("kr_rate_ktb_10y", session_open_ns("KR", "2026-09-22"))] == 4.461
    assert by[("kr_rate_corp_aa_3y", session_open_ns("KR", "2026-09-22"))] == 4.713
    # 자료 없음(INFO-200)은 사유만 · 0 이하 금리는 값이 아니다.
    empty = ecos_provider(Ecos({}))
    none = empty.normalize_report(empty.fetch(RawRequest("KR", "2026-09-23")))
    assert none.rows == [] and len(none.skipped) == 4
    zero = ecos_provider(Ecos({"010300000": [("20260922", "0")]}))
    rep = zero.normalize_report(zero.fetch(RawRequest("KR", "2026-09-23")))
    assert rep.rows == [] and any("0 이하" in line for line in rep.skipped)
    # 다른 결과 코드는 오류(문구에 키 없음) · 응답 항목 코드가 요청과 다르면 오류.
    refused = ecos_provider(
        Ecos({}, result={"CODE": "INFO-100", "MESSAGE": "인증키 오류"}), "secret-k"
    )
    with pytest.raises(ProviderError, match="INFO-100") as caught:
        refused.fetch(RawRequest("KR", "2026-09-23"))
    assert "secret-k" not in str(caught.value)
    swapped = ecos_provider(Ecos(ECOS_SERIES, relabel={"010300000": "010310000"}))
    with pytest.raises(NormalizeError, match="ITEM_CODE1"):
        swapped.normalize_report(swapped.fetch(RawRequest("KR", "2026-09-23")))


def sessions_back(end: date, count: int) -> list[str]:
    """평일만 거슬러 센 날짜(YYYYMMDD, 최근 것부터) — 페이지 시험용 가짜 거래일."""
    days, day = [], end
    while len(days) < count:
        if is_trading_session("KR", day.isoformat()):
            days.append(day.strftime("%Y%m%d"))
        day -= timedelta(days=1)
    return days


def test_daily_pages_back_for_the_requested_history(tmp_path) -> None:
    days = sessions_back(date(2026, 9, 23), 260)
    handler = Kis(
        daily_rows=[(day, f"{100 + i / 10:.2f}") for i, day in enumerate(days)],
        etf_rows=[(day, str(100_000 + i)) for i, day in enumerate(days)],
    )
    report = run_set(handler, tmp_path, "daily", INTRADAY_NS, "2026-09-23", history_sessions=150)
    pages = [params for _path, tr, params in handler.calls if tr == "FHPUP02120000"]
    kospi_pages = [p["FID_INPUT_DATE_1"] for p in pages if p["FID_INPUT_ISCD"] == "0001"]
    # 첫 페이지 100행의 가장 오래된 날 바로 전날에서 다음 페이지가 시작한다.
    oldest_first_page = min(days[:100])
    step = datetime.strptime(oldest_first_page, "%Y%m%d") - timedelta(days=1)
    assert kospi_pages == ["20260923", step.strftime("%Y%m%d")]
    kospi = [row for row in report.rows if row["feature_id"] == "kr_mkt_kospi"]
    assert len(kospi) == 199  # 두 페이지 200행 - 요청일 행
    etf_pages = [params for _path, tr, params in handler.calls if tr == "FHKST03010100"]
    assert len(etf_pages) == 2
    etf = [row for row in report.rows if row["feature_id"] == "kr_mkt_ktb10y_etf"]
    assert len(etf) == 199


def test_preopen_rows_exist_only_inside_the_window(tmp_path) -> None:
    report = run_set(Kis(), tmp_path, "preopen", PREOPEN_NS, "2026-09-23")
    by_id = {row["feature_id"]: row for row in report.rows}
    assert by_id["kr_preopen_kospi_exp_change_pct"]["value"] == 2.0
    assert by_id["kr_preopen_kospi_exp_adv"]["value_raw"] == 507
    assert by_id["kr_preopen_kosdaq_exp_dec"]["value_raw"] == 600


# ── KOSPI 공포·탐욕 산출 ────────────────────────────────────────────────────────


def fg_sessions(count: int, *, breadth: float | None = None) -> list[fg.Session]:
    """오르내리는 KOSPI · 흔들리는 VKOSPI · 느린 채권 ETF — 평일 날짜."""
    days = sorted(sessions_back(date(2026, 9, 22), count))
    out = []
    for i, day in enumerate(days):
        wave = (i % 37) - 18
        out.append(
            fg.Session(
                day=f"{day[:4]}-{day[4:6]}-{day[6:]}",
                kospi=5000.0 + 4.0 * i + 30.0 * wave,
                vkospi=20.0 + (i % 23) * 0.7,
                etf=100_000.0 + 15.0 * i,
                breadth=breadth,
            )
        )
    return out


def test_component_scores_follow_the_fixed_rules() -> None:
    # 시장 폭 = 상승·하락 거래량 비 · 주가 강도 = 52주 신고가·신저가 순비(3.0.0) — 둘 다 그날 값만으로 점수.
    sessions = [
        replace(s, strength=(12 - 30) / (12 + 30))
        for s in fg_sessions(400, breadth=(3_110_000 - 5_480_000) / (3_110_000 + 5_480_000))
    ]
    scores = fg.component_scores(sessions)
    early, last = scores[100], scores[-1]
    assert early["momentum"] is None  # 이력 부족 — 0 이나 50 으로 채우지 않는다
    assert last["breadth"] == pytest.approx(50 * (1 + (3_110_000 - 5_480_000) / 8_590_000))
    assert last["strength"] == pytest.approx(50 * (1 - 18 / 42))
    # 원자료가 없는 날의 두 지표는 값이 없다(지수 위치·종목 수 대용으로 채우지 않는다).
    bare = fg.component_scores(fg_sessions(400))[-1]
    assert bare["strength"] is None and bare["breadth"] is None
    for name in ("momentum", "volatility", "safe_haven"):
        assert 0 < last[name] < 100
    value, count = fg.index_of(last)
    present = [v for v in last.values() if v is not None]
    assert count == 5 and value == pytest.approx(sum(present) / 5)
    assert (
        last["put_call"] is None and last["junk_bond"] is None
    )  # 원자료 없는 지표는 0·50 으로 채우지 않는다
    # 평탄한 입력은 백분위를 한쪽 끝으로 몰지 않는다(중간 순위).
    flat = [
        fg.Session(day=s.day, kospi=s.kospi, vkospi=20.0, etf=s.etf, breadth=None) for s in sessions
    ]
    assert fg.component_scores(flat)[-1]["volatility"] == pytest.approx(50.0)


def _mid_rank(window: list[float], x: float) -> float:
    return (
        (sum(1 for y in window if y < x) + sum(1 for y in window if y == x) / 2) / len(window) * 100
    )


def test_component_rules_pinned_by_hand() -> None:
    """창 길이(125·250·50·20)·변동성 뒤집기·안전자산 부호를 손 계산과 맞춘다(평탄 입력은 이것을 못 가린다)."""
    import math

    n = 400
    k = [1000 + 2 * i + 50 * math.sin(i / 7) for i in range(n)]
    v = [20 + 5 * math.sin(i / 11) + 0.01 * i for i in range(n)]
    e = [100_000 + 30 * i + 200 * math.cos(i / 5) for i in range(n)]
    days = sorted(sessions_back(date(2026, 9, 22), n))
    sessions = [
        fg.Session(day=f"{d[:4]}-{d[4:6]}-{d[6:]}", kospi=k[i], vkospi=v[i], etf=e[i], breadth=None)
        for i, d in enumerate(days)
    ]
    last = fg.component_scores(sessions)[-1]
    span = range(n - 250, n)
    mom = {j: k[j] / (sum(k[j - 124 : j + 1]) / 125) - 1 for j in span}
    vol = {j: v[j] / (sum(v[j - 49 : j + 1]) / 50) - 1 for j in span}
    safe = {j: (k[j] / k[j - 20] - 1) - (e[j] / e[j - 20] - 1) for j in span}
    assert last["momentum"] == pytest.approx(_mid_rank(list(mom.values()), mom[n - 1]))
    assert last["volatility"] == pytest.approx(100 - _mid_rank(list(vol.values()), vol[n - 1]))
    assert last["safe_haven"] == pytest.approx(_mid_rank(list(safe.values()), safe[n - 1]))
    # 주가 강도는 KOSPI 종가 범위가 아니라 신고가·신저가 원자료로만(3.0.0) — 원자료가 없으면 값 없음.
    assert last["strength"] is None
    # 신고가·신저가가 둘 다 0 인 날은 관측된 균형(순 0 = 50)이지 결손이 아니다 — 그 규칙은 산출 커널의 것이라
    # `stock_data::kr_derive::fear_greed` 단위 시험(`no_new_highs_and_no_new_lows_is_a_balance_not_a_gap`)이 고정한다.

    # 마지막 날 VKOSPI 가 50일 평균의 두 배로 튀면 창에서 가장 높아 공포 쪽(0 근처), 채권이 갈수록 빨리 빠지면
    # 주식 - 채권 20일 수익률 차가 마지막에 가장 커 탐욕 쪽(100 근처).
    spike = [
        fg.Session(
            day=s.day,
            kospi=1000.0,
            vkospi=40.0 if i == n - 1 else 20.0,
            etf=100_000 - 0.5 * i * i,
            breadth=None,
        )
        for i, s in enumerate(sessions)
    ]
    extreme = fg.component_scores(spike)[-1]
    assert extreme["volatility"] < 1 and extreme["safe_haven"] > 99


def test_daily_rows_need_a_covered_window_live_needs_120() -> None:
    sessions = fg_sessions(300)
    live_like = fg.component_scores(sessions)
    daily_like = fg.component_scores(sessions, daily=True)
    # 300거래일: 모멘텀 원값은 124번째부터라 창 250 을 덮으려면 373번째가 필요 — 일별은 아직 없음, 실시간은 있음.
    assert live_like[-1]["momentum"] is not None and daily_like[-1]["momentum"] is None
    # 일별 = 원자료 이력이 창(250)을 덮고 창 안 표본 225 이상: 다시 받을 수 없는 금리차가 한 날 빠져도 남고,
    # 창 안 표본이 222 면 없고, 이력이 창보다 짧으면(240거래일) 없다 — 실시간은 표본 120 이상이면 있다.
    many = fg_sessions(400)

    def spread(i: int) -> float:
        return 5.0 + 0.01 * (i % 7)

    gap = [replace(s, credit=None if i == 300 else spread(i)) for i, s in enumerate(many)]
    assert fg.component_scores(gap, daily=True)[-1]["junk_bond"] is not None
    holes = [replace(s, credit=None if i % 9 == 0 else spread(i)) for i, s in enumerate(many)]
    assert fg.component_scores(holes, daily=True)[-1]["junk_bond"] is None
    young = [replace(s, credit=spread(i) if i >= 160 else None) for i, s in enumerate(many)]
    assert fg.component_scores(young, daily=True)[-1]["junk_bond"] is None
    assert fg.component_scores(young)[-1]["junk_bond"] is not None


def test_scores_never_use_later_sessions() -> None:
    sessions = fg_sessions(400)
    before = fg.component_scores(sessions[:380])
    after = fg.component_scores(sessions)
    assert after[:380] == before


def test_index_needs_three_components() -> None:
    assert fg.index_of({"momentum": 40.0, "strength": 60.0, "breadth": None}) == (None, 2)
    assert fg.index_of({"momentum": 40.0, "strength": 60.0, "breadth": 20.0}) == (40.0, 3)


def history_rows(sessions: list[fg.Session], received: int) -> list[dict[str, Any]]:
    rows = []
    for s in sessions:
        at = session_open_ns("KR", s.day)
        rows.append(feature_row("KR", "kr_mkt_kospi", at, received, kind="STAT", value=s.kospi))
        rows.append(feature_row("KR", "kr_mkt_vkospi", at, received, kind="STAT", value=s.vkospi))
        rows.append(
            feature_row(
                "KR", "kr_mkt_ktb10y_etf", at, received, kind="PRICE", raw=int(s.etf), scale=0
            )
        )
    return rows


#: 날마다 같은 KRX 원자료의 점수 — 시장 폭 = 거래량 400 : 450, 주가 강도 = 52주 신고가 30 : 신저가 10.
BREADTH_SCORE = 50 * (1 - 50 / 850)
STRENGTH_SCORE = 50 * (1 + 20 / 40)


def krx_rows(
    sessions: list[fg.Session],
    received: int,
    *,
    volume: bool = True,
    highs: bool = True,
    pcr: bool = True,
) -> list[dict[str, Any]]:
    """KRX 종가 기준 일별 원자료(날마다 같게): 상승·하락 거래량 · 52주 신고가·신저가 · 풋/콜 0.7."""
    rows = []
    for s in sessions:
        at = session_open_ns("KR", s.day)
        counts = []
        if volume:
            counts += [
                ("kr_breadth_kospi_adv_volume_close", 400),
                ("kr_breadth_kospi_dec_volume_close", 450),
            ]
        if highs:
            counts += [
                ("kr_breadth_kospi_high52w_close", 30),
                ("kr_breadth_kospi_low52w_close", 10),
            ]
        for feature_id, count in counts:
            rows.append(feature_row("KR", feature_id, at, received, kind="QTY", raw=count, scale=0))
        if pcr:
            rows.append(
                feature_row("KR", "kr_opt_k200_put_call", at, received, kind="RATIO", value=0.7)
            )
    return rows


def live_rows(at: int, *, vkospi: bool = True) -> list[dict[str, Any]]:
    rows = [
        feature_row("KR", "kr_mkt_kospi_last", at, at, kind="STAT", value=6700.0),
        feature_row("KR", "kr_mkt_ktb10y_etf_last", at, at, kind="PRICE", raw=106_100, scale=0),
        feature_row("KR", "kr_breadth_kospi_adv", at, at, kind="QTY", raw=311, scale=0),
        feature_row("KR", "kr_breadth_kospi_dec", at, at, kind="QTY", raw=548, scale=0),
    ]
    if vkospi:
        rows.append(feature_row("KR", "kr_mkt_vkospi_last", at, at, kind="STAT", value=33.0))
    return rows


def test_derive_writes_live_rows_and_only_missing_daily_rows() -> None:
    sessions = fg_sessions(400)
    received = INTRADAY_NS - 3_600_000_000_000
    committed = [*history_rows(sessions, received), *krx_rows(sessions, received)]
    # 이 판본의 일별 지수가 이미 있는 날은 다시 쓰지 않는다. 옛 판본(1.0.0) 행은 새 판본을 막지 않는다.
    kept_day = session_open_ns("KR", sessions[-1].day)
    old_day = session_open_ns("KR", sessions[-2].day)
    committed.append(
        feature_row(
            "KR", fg.DAILY_ID, kept_day, received, kind="STAT", value=50.0,
            version=fg.DERIVED_VERSION,
        )
    )  # fmt: skip
    committed.append(feature_row("KR", fg.DAILY_ID, old_day, received, kind="STAT", value=50.0))
    report = fg.derive(committed, live_rows(INTRADAY_NS), INTRADAY_NS + 1)
    daily = [row for row in report.rows if row["feature_id"] == fg.DAILY_ID]
    assert daily and kept_day not in {row["ts_ns"] for row in daily}
    assert old_day in {row["ts_ns"] for row in daily}
    assert {row["feature_version"] for row in report.rows} == {fg.DERIVED_VERSION}
    # 일별 지표 행 = 일곱 지표 모두, 지수와 같은 ts — 산출되지 않은 지표(금리 이력 없음 → 정크본드)는 값 없음(MISSING)
    # 행이다(3.0.0: 읽는 쪽이 다른 날 값이나 0 으로 채우지 않게). 폭·강도 = KRX 종가 기준 원자료.
    last = daily[-1]
    parts = {
        row["feature_id"]: row
        for row in report.rows
        if row["ts_ns"] == last["ts_ns"] and row["feature_id"].startswith(f"{fg.DAILY_ID}_")
    }
    assert set(parts) == {f"{fg.DAILY_ID}_{n}" for n in fg.COMPONENTS}
    missing = parts[f"{fg.DAILY_ID}_junk_bond"]
    assert missing["value"] is None and missing["quality"] == "MISSING"
    present = [row["value"] for row in parts.values() if row["value"] is not None]
    assert len(present) == 6
    assert parts[f"{fg.DAILY_ID}_breadth"]["value"] == pytest.approx(BREADTH_SCORE)
    assert parts[f"{fg.DAILY_ID}_strength"]["value"] == pytest.approx(STRENGTH_SCORE)
    assert last["value"] == pytest.approx(sum(present) / 6)
    # 창이 차는 차례대로 지표 3~6개 — HEALTHY 는 5개부터.
    assert {row["sample_n"] for row in daily} == {3, 4, 5, 6}
    assert all((row["quality"] == "HEALTHY") == (row["sample_n"] >= 5) for row in daily)
    assert daily[-1]["sample_n"] == 6
    live = {row["feature_id"]: row for row in report.rows if row["ts_ns"] == INTRADAY_NS}
    index = live[fg.INDEX_ID]
    assert index["sample_n"] == 6 and index["quality"] == "HEALTHY"
    values = [live[f"{fg.INDEX_ID}_{name}"]["value"] for name in fg.COMPONENTS]
    assert index["value"] == pytest.approx(sum(v for v in values if v is not None) / 6)
    assert any(
        "ECOS 회사채 금리차 이력 부족(최근 250거래일 중 0개" in line for line in report.skipped
    )
    # 실시간 폭·강도 = 마지막 거래일 점수(장중 원천 없음 — KIS 장중 종목 수는 지표에 쓰지 않는다).
    assert live[f"{fg.INDEX_ID}_breadth"]["value"] == pytest.approx(BREADTH_SCORE)
    assert live[f"{fg.INDEX_ID}_strength"]["value"] == pytest.approx(STRENGTH_SCORE)
    assert {row["available_at_ns"] for row in live.values()} == {INTRADAY_NS + 1}

    # VKOSPI 현재값이 없으면 그 지표는 MISSING 행 + 사유, 지수는 나머지 5개로.
    partial = fg.derive(committed, live_rows(INTRADAY_NS, vkospi=False), INTRADAY_NS + 1)
    by_id = {row["feature_id"]: row for row in partial.rows if row["ts_ns"] == INTRADAY_NS}
    assert by_id[f"{fg.INDEX_ID}_volatility"]["quality"] == "MISSING"
    assert by_id[fg.INDEX_ID]["sample_n"] == 5
    assert any("VKOSPI 현재값 없음" in line for line in partial.skipped)


def test_put_call_and_junk_bond_rules_and_the_live_carry_over() -> None:
    sessions = fg_sessions(400)
    # 풋/콜: 마지막 5거래일 평균이 창에서 가장 높으면(풋 쏠림) 공포 쪽 · 정크본드: 금리차가 가장 넓으면 공포 쪽.
    rich = [
        fg.Session(
            day=s.day, kospi=s.kospi, vkospi=s.vkospi, etf=s.etf, breadth=None,
            pcr=0.7 + (0.5 if i >= len(sessions) - 5 else 0.0) + 0.001 * (i % 7),
            credit=5.0 + (2.0 if i == len(sessions) - 1 else 0.0) + 0.01 * (i % 5),
        )
        for i, s in enumerate(sessions)
    ]  # fmt: skip
    last = fg.component_scores(rich)[-1]
    assert last["put_call"] < 2 and last["junk_bond"] < 1
    window = [
        sum(r.pcr for r in rich[j - 4 : j + 1]) / 5 for j in range(len(rich) - 250, len(rich))
    ]
    x = window[-1]
    expected = (
        100 - (sum(1 for y in window if y < x) + sum(1 for y in window if y == x) / 2) / 250 * 100
    )
    assert last["put_call"] == pytest.approx(expected)

    # 실시간: 지금 점에는 일별 원자료가 없으니 마지막 거래일의 풋/콜·정크본드(와 폭·강도) 점수가 들어간다.
    rows = [
        *history_rows(rich, INTRADAY_NS - 3_600_000_000_000),
        *krx_rows(rich, INTRADAY_NS - 3_600_000_000_000, pcr=False),
    ]
    for s in rich:
        at = session_open_ns("KR", s.day)
        rows.append(
            feature_row("KR", "kr_opt_k200_put_call", at, at + 1, kind="RATIO", value=s.pcr)
        )
        rows.append(feature_row("KR", "kr_rate_corp_aa_3y", at, at + 1, kind="STAT", value=4.0))
        rows.append(
            feature_row("KR", "kr_rate_corp_bbb_3y", at, at + 1, kind="STAT", value=4.0 + s.credit)
        )
    report = fg.derive(rows, live_rows(INTRADAY_NS), INTRADAY_NS + 1)
    live = {r["feature_id"]: r for r in report.rows if r["ts_ns"] == INTRADAY_NS}
    assert live[f"{fg.INDEX_ID}_put_call"]["value"] == pytest.approx(last["put_call"])
    assert live[f"{fg.INDEX_ID}_junk_bond"]["value"] == pytest.approx(last["junk_bond"])
    assert live[fg.INDEX_ID]["sample_n"] == 7


def test_late_daily_inputs_wait_and_live_takes_the_day_before() -> None:
    sessions = [replace(s, pcr=0.7 + 0.001 * (i % 7)) for i, s in enumerate(fg_sessions(400))]
    received = INTRADAY_NS - 3_600_000_000_000
    rows = [*history_rows(sessions, received), *krx_rows(sessions, received, pcr=False)]
    for s in sessions[:-1]:  # 마지막 거래일의 풋/콜은 아직 오지 않았다
        at = session_open_ns("KR", s.day)
        rows.append(
            feature_row("KR", "kr_opt_k200_put_call", at, received, kind="RATIO", value=s.pcr)
        )
    first = fg.derive(rows, live_rows(INTRADAY_NS), INTRADAY_NS + 1)
    last_day = session_open_ns("KR", sessions[-1].day)
    days = {r["ts_ns"] for r in first.rows if r["feature_id"] == fg.DAILY_ID}
    # 앞 거래일에는 풋/콜 점수가 있는데 마지막 거래일에는 없다 — 그날 일별 행은 기다린다.
    assert last_day not in days and session_open_ns("KR", sessions[-2].day) in days
    assert any("다음 실행이 다시 본다" in line for line in first.skipped)
    # 실시간 풋/콜 = 한 거래일 앞 점수, 쓴 날은 사유에.
    live = {r["feature_id"]: r for r in first.rows if r["ts_ns"] == INTRADAY_NS}
    before = fg.component_scores(sessions[:-1])[-1]["put_call"]
    assert before is not None
    assert live[f"{fg.INDEX_ID}_put_call"]["value"] == pytest.approx(before)
    assert any(f"{sessions[-2].day} 점수를 씀" in line for line in first.skipped)
    # 값 없음(MISSING) 첫 수신도 자리를 잡는다 — 같은 순간의 이번 값은 lake 에 들어가지 않으므로 쓰지 않는다.
    missing = feature_row("KR", "kr_opt_k200_put_call", last_day, received, kind="RATIO")
    value = feature_row(
        "KR", "kr_opt_k200_put_call", last_day, INTRADAY_NS, kind="RATIO", value=sessions[-1].pcr
    )
    held = fg.derive([*rows, missing], [value], INTRADAY_NS + 1)
    assert last_day not in {r["ts_ns"] for r in held.rows if r["feature_id"] == fg.DAILY_ID}
    # 다음 거래일 종가가 KRX 보다 먼저 와도(아침 krx 실패) 두 날 모두 KRX 재수집 창 안이라 기다린다.
    nxt = replace(sessions[-1], day="2026-09-23", kospi=sessions[-1].kospi + 10.0, pcr=0.72)
    later = [*rows, *first.rows, *history_rows([nxt], INTRADAY_NS)]
    waiting = fg.derive(later, [], INTRADAY_NS + 2)
    assert not [r for r in waiting.rows if r["feature_id"] == fg.DAILY_ID]
    assert sum("원자료 미수신" in line for line in waiting.skipped) == 2
    # 원자료가 들어오면 두 날 모두 풋/콜과 함께 쓰인다(다른 날은 이미 있다).
    arrived = [
        feature_row(
            "KR", "kr_opt_k200_put_call", session_open_ns("KR", s.day), INTRADAY_NS + 3,
            kind="RATIO", value=s.pcr,
        )
        for s in (sessions[-1], nxt)
    ] + krx_rows([nxt], INTRADAY_NS + 3, pcr=False)  # fmt: skip
    second = fg.derive([*later, *arrived], [], INTRADAY_NS + 4)
    days = [r["ts_ns"] for r in second.rows if r["feature_id"] == fg.DAILY_ID]
    assert days == [last_day, session_open_ns("KR", nxt.day)]
    put_call = {r["ts_ns"] for r in second.rows if r["feature_id"] == f"{fg.DAILY_ID}_put_call"}
    assert put_call == set(days)


def test_daily_rows_wait_for_the_first_krx_fill() -> None:
    # KRX 원자료가 lake 에 하나도 없으면(첫 채움 전) 일별 행을 쓰지 않는다 — 한 번 쓴 날은 다시 쓰지 않으므로
    # 채움 전에 쓰면 이력 전체가 KRX 지표 없이 굳는다. 실시간은 쓴다.
    rows = history_rows(fg_sessions(400), INTRADAY_NS - 3_600_000_000_000)
    report = fg.derive(rows, live_rows(INTRADAY_NS), INTRADAY_NS + 1)
    assert not [r for r in report.rows if r["feature_id"] == fg.DAILY_ID]
    assert any("모두 시작되기 전" in line for line in report.skipped)
    assert any(r["feature_id"] == fg.INDEX_ID and r["value"] is not None for r in report.rows)
    # 폭·풋/콜은 이력 전체에 있어도 신고가·신저가(bars 52주 이력이 필요)가 최근 5거래일부터면 그 앞 거래일은 쓰지
    # 않는다 — 한 번 쓴 날은 다시 쓰지 않으므로, 강도 없이 굳히지 않고 나중의 채움이 채울 수 있게.
    sessions = fg_sessions(400)
    received = INTRADAY_NS - 3_600_000_000_000
    partial = fg.derive(
        [
            *history_rows(sessions, received),
            *krx_rows(sessions, received, highs=False),
            *krx_rows(sessions[-5:], received, volume=False, pcr=False),
        ],
        [],
        INTRADAY_NS,
    )
    days = {r["ts_ns"] for r in partial.rows if r["feature_id"] == fg.DAILY_ID}
    assert days == {session_open_ns("KR", s.day) for s in sessions[-5:]}
    assert any(
        "시작되기 전 395거래일" in line and "52주 신고가" not in line for line in partial.skipped
    )
    # 신고가·신저가가 하나도 없으면 무엇을 기다리는지 말한다.
    none = fg.derive(
        [*history_rows(sessions, received), *krx_rows(sessions, received, highs=False)],
        [],
        INTRADAY_NS,
    )
    assert not [r for r in none.rows if r["feature_id"] == fg.DAILY_ID]
    assert any("아직 없는 원자료: KOSPI 52주 신고가" in line for line in none.skipped)
    # 대기는 원자료로 판정 — 원자료가 다 와도 창 표본이 모자라 점수가 없는 날은 기다리지 않고 쓴다.
    gappy = [
        replace(s, pcr=None if 330 <= i <= 351 else 0.7 + 0.001 * (i % 7))
        for i, s in enumerate(sessions)
    ]
    rows = [*history_rows(gappy, received), *krx_rows(gappy, received, pcr=False)]
    rows += [
        feature_row(
            "KR", "kr_opt_k200_put_call", session_open_ns("KR", s.day), received, kind="RATIO",
            value=s.pcr,
        )
        for s in gappy
        if s.pcr is not None
    ]  # fmt: skip
    latest = session_open_ns("KR", gappy[-1].day)
    written = fg.derive(rows, [], INTRADAY_NS).rows
    assert latest in {r["ts_ns"] for r in written if r["feature_id"] == fg.DAILY_ID}
    put_call = [
        r for r in written if r["feature_id"] == f"{fg.DAILY_ID}_put_call" and r["ts_ns"] == latest
    ]
    assert [(r["value"], r["quality"]) for r in put_call] == [(None, "MISSING")]


def test_equal_spreads_rank_as_ties_after_rounding() -> None:
    # 같은 금리차 0.2 가 두 가지 뺄셈(0.3-0.1 · 0.4-0.2)으로 온다 — 반올림하지 않으면 다른 부동소수가 돼
    # 평탄한 금리차의 순위가 한쪽으로 쏠린다(마지막 날 70).
    sessions = fg_sessions(300)
    rows = history_rows(sessions, INTRADAY_NS - 3_600_000_000_000)
    for i, s in enumerate(sessions):
        at = session_open_ns("KR", s.day)
        aa, bbb = (0.1, 0.3) if i % 2 else (0.2, 0.4)
        rows.append(feature_row("KR", "kr_rate_corp_aa_3y", at, at + 1, kind="STAT", value=aa))
        rows.append(feature_row("KR", "kr_rate_corp_bbb_3y", at, at + 1, kind="STAT", value=bbb))
    report = fg.derive(rows, live_rows(INTRADAY_NS), INTRADAY_NS + 1)
    live = {r["feature_id"]: r for r in report.rows if r["ts_ns"] == INTRADAY_NS}
    assert live[f"{fg.INDEX_ID}_junk_bond"]["value"] == pytest.approx(50.0)


def test_derive_prefers_the_committed_first_receipt() -> None:
    sessions = fg_sessions(400)
    received = INTRADAY_NS - 3_600_000_000_000
    committed = history_rows(sessions, received)
    base = fg.derive(committed, live_rows(INTRADAY_NS), INTRADAY_NS + 1)
    # 이번 실행이 이미 커밋된 순간의 KOSPI 종가를 다르게 받아도(병합은 그 값을 버린다) 점수는 커밋된 값으로.
    at = session_open_ns("KR", sessions[-1].day)
    revised = feature_row("KR", "kr_mkt_kospi", at, INTRADAY_NS, kind="STAT", value=1.0)
    again = fg.derive(committed, [revised, *live_rows(INTRADAY_NS)], INTRADAY_NS + 1)

    def index(report):
        return next(r["value"] for r in report.rows if r["feature_id"] == fg.INDEX_ID)

    assert index(again) == pytest.approx(index(base))


def test_derive_without_history_writes_a_missing_index() -> None:
    report = fg.derive([], live_rows(INTRADAY_NS), INTRADAY_NS + 1)
    by_id = {row["feature_id"]: row for row in report.rows}
    assert by_id[fg.INDEX_ID]["value"] is None and by_id[fg.INDEX_ID]["quality"] == "MISSING"
    # 폭·강도는 거래일 종가 원자료뿐 — 없으면 값 없음 행 + 사유(장중 종목 수로 대신하지 않는다, 0 도 아니다).
    for name in ("breadth", "strength"):
        assert by_id[f"{fg.INDEX_ID}_{name}"]["value"] is None
        assert by_id[f"{fg.INDEX_ID}_{name}"]["quality"] == "MISSING"
    assert any("상승·하락 거래량) 원자료가 lake 에 아직 없다" in line for line in report.skipped)
    assert any("3개 미만" in line for line in report.skipped)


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


def test_cnn_component_cnn_left_out_is_a_value_less_row_not_zero() -> None:
    """CNN 이 구성을 빼고 보내면(score 0 + 원값 없음 · 구획 없음) 0 · HEALTHY 가 아니라 MISSING 행."""
    body = cnn_body()
    body["stock_price_strength"] = {
        "score": 0,
        "rating": "extreme fear",
        "timestamp": 1_790_195_782_000.0,
        "data": [],
    }
    del body["stock_price_breadth"]
    body["put_call_options"] = {
        "score": 0.0,
        "rating": "extreme fear",
        "timestamp": 1_790_195_782_000.0,
        "data": [{"x": 1_790_195_782_000.0, "y": 0.61}],
    }
    received = ns(datetime(2026, 9, 24, 1, 0, tzinfo=UTC))
    provider = CnnFearGreedProvider(cnn_http(body), now_ns=lambda: received)
    report = provider.normalize_report(provider.fetch(RawRequest("US", "2026-09-24")))
    by_id = {
        row["feature_id"]: row
        for row in report.rows
        if row["feature_id"] != "us_mkt_fear_greed_cnn"
    }
    assert len(by_id) == 7
    for tail, ts in (("strength", 1_790_195_782 * 10**9), ("breadth", 1_790_204_523 * 10**9)):
        row = by_id[f"us_mkt_fear_greed_cnn_{tail}"]
        assert (row["value"], row["quality"], row["sample_n"], row["ts_ns"]) == (
            None,
            "MISSING",
            None,
            ts,
        )
        assert any(
            line.startswith(f"us_mkt_fear_greed_cnn_{tail}: CNN 구성 값 없음")
            for line in report.skipped
        )
    # 원값이 있는 0 은 CNN 이 낸 점수 0 이다.
    assert (
        by_id["us_mkt_fear_greed_cnn_put_call"]["value"],
        by_id["us_mkt_fear_greed_cnn_put_call"]["quality"],
    ) == (0.0, "HEALTHY")
    assert by_id["us_mkt_fear_greed_cnn_momentum"]["value"] == 31.8
    assert [r["value"] for r in report.rows if r["feature_id"] == "us_mkt_fear_greed_cnn"][
        -1
    ] == 34.6857142857143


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


def kis_argv(tmp_path: Path, *extra: str) -> list[str]:
    return [
        "--provider", "kis", *extra, "--lake-root", str(tmp_path / "lake" / "features"),
        "--token-cache-dir", str(tmp_path / "state"),
    ]  # fmt: skip


def job_manifests(tmp_path: Path) -> list[dict[str, Any]]:
    """실행 순서(시작 시각)대로 — 파일 시각은 해상도가 거칠어 쓰지 않는다."""
    found = [
        json.loads(path.read_text(encoding="utf-8"))
        for path in (tmp_path / "lake" / "jobs").glob("*.json")
    ]
    return sorted(found, key=lambda m: (m["started_at_ns"], m["finished_at_ns"]))


def test_job_dry_run_writes_nothing(tmp_path, capsys) -> None:
    code, out = run_job(
        tmp_path, kis_argv(tmp_path, "--set", "intraday"), Kis(), INTRADAY_NS, capsys
    )
    assert code == job.EXIT_OK
    manifest = json.loads(out.strip().splitlines()[-1])
    assert manifest["dry_run"] is True and manifest["committed"] is False
    assert manifest["partition"] == "market=KR/scope=MARKET/period=2026-09"
    assert manifest["rows"] == 20
    assert manifest["token"] == {"issued": True, "cache_error": None}
    assert not (tmp_path / "lake").exists()
    assert APP_KEY not in out and APP_SECRET not in out


def test_job_commits_merges_and_keeps_the_first_receipt(tmp_path, capsys) -> None:
    lake = tmp_path / "lake" / "features"
    argv = [*kis_argv(tmp_path, "--set", "daily", "--set", "intraday"), "--commit", "--no-gc"]
    code, _ = run_job(tmp_path, argv, Kis(), INTRADAY_NS, capsys)
    assert code == job.EXIT_OK
    partition = "market=KR/scope=MARKET/period=2026-09"
    first = stockcore.lake_read_features(str(lake), partition)
    assert first["generation"] == 1
    # 일봉(종가 4 + 대비율 3) × 2거래일 + 장중 19 + 거래일 판정
    assert len(first["rows"]) == 14 + 20

    # 한 시간 뒤: 일봉은 재관측(같은 값), 장중은 새 순간 → 추가만.
    code, _ = run_job(tmp_path, argv, Kis(), INTRADAY_NS + 3_600_000_000_000, capsys)
    assert code == job.EXIT_OK
    second = stockcore.lake_read_features(str(lake), partition)
    assert second["generation"] == 2 and len(second["rows"]) == 34 + 19
    latest = job_manifests(tmp_path)[-1]
    assert latest["rows"] == 19 and latest["generation"] == 2 and latest["committed"] is True
    assert any("재관측 15행" in line for line in latest["skipped"])  # 일봉 14 + 거래일 판정

    # 같은 거래일 종가가 다르게 오면 첫 수신이 남고 충돌은 manifest 에 적힌다. 추가 0행 = 커밋 없음.
    revised = Kis(daily_rows=[("20260922", "99.99"), ("20260921", "42.42")])
    argv = [*kis_argv(tmp_path, "--set", "daily"), "--commit", "--no-gc"]
    code, _ = run_job(tmp_path, argv, revised, INTRADAY_NS + 7_200_000_000_000, capsys)
    assert code == job.EXIT_OK
    third = stockcore.lake_read_features(str(lake), partition)
    assert third["generation"] == 2
    vkospi = {
        row["ts_ns"]: row["value"] for row in third["rows"] if row["feature_id"] == "kr_mkt_vkospi"
    }
    assert vkospi[ns(datetime(2026, 9, 22, 9, 0, tzinfo=KST))] == 42.98
    latest = job_manifests(tmp_path)[-1]
    assert latest["committed"] is False and latest["generation"] is None and latest["rows"] == 0
    assert any("첫 수신" in line for line in latest["skipped"])


def test_job_holiday_run_commits_only_the_verdict(tmp_path, capsys) -> None:
    argv = [*kis_argv(tmp_path, "--set", "intraday"), "--commit", "--no-gc"]
    handler = Kis()
    code, _ = run_job(tmp_path, argv, handler, HOLIDAY_NS, capsys)
    assert code == job.EXIT_OK and handler.quote_calls() == []
    rows = stockcore.lake_read_features(
        str(tmp_path / "lake" / "features"), "market=KR/scope=MARKET/period=2026-09"
    )["rows"]
    assert [(row["feature_id"], row["value_raw"]) for row in rows] == [(OPEN_DAY, 0)]


def test_job_derives_and_commits_the_fear_greed_rows(tmp_path, capsys) -> None:
    days = sessions_back(date(2026, 9, 22), 400)
    handler = Kis(
        daily_rows=[("20260923", "7080.92")]
        + [(day, f"{5000 + 3 * (400 - i) + 40 * ((i % 29) - 14)}") for i, day in enumerate(days)],
        etf_rows=[(day, str(104_000 - 5 * i)) for i, day in enumerate(days)],
    )
    daily = [*kis_argv(tmp_path, "--set", "daily", "--history-sessions", "400"), "--commit"]
    code, _ = run_job(
        tmp_path, [*daily, "--no-gc", "--derive", "kr_fear_greed"], handler, INTRADAY_NS, capsys
    )
    assert code == job.EXIT_OK
    live = [*kis_argv(tmp_path, "--set", "intraday", "--derive", "kr_fear_greed"), "--commit"]
    later = INTRADAY_NS + 300_000_000_000
    code, _ = run_job(tmp_path, [*live, "--no-gc"], handler, later, capsys)
    assert code == job.EXIT_OK
    rows = stockcore.lake_read_features(
        str(tmp_path / "lake" / "features"), "market=KR/scope=MARKET/period=2026-09"
    )["rows"]
    index = [row for row in rows if row["feature_id"] == fg.INDEX_ID]
    assert len(index) == 1 and index[0]["ts_ns"] == later and index[0]["value"] is not None
    # KRX 원자료가 없으면(첫 채움 전) 일별 행은 쓰지 않고 사유는 manifest 에.
    assert not any(row["feature_id"] == fg.DAILY_ID for row in rows)
    assert any("모두 시작되기 전" in line for line in job_manifests(tmp_path)[0]["skipped"])


def test_job_commits_collected_rows_when_the_derive_fails(tmp_path, capsys, monkeypatch) -> None:
    def broken(*_args, **_kwargs):
        raise RuntimeError("격리된 파일이 있다")

    monkeypatch.setattr(job, "read_committed", broken)
    argv = [
        *kis_argv(tmp_path, "--set", "intraday", "--derive", "kr_fear_greed"),
        "--commit",
        "--no-gc",
    ]
    code, _ = run_job(tmp_path, argv, Kis(), INTRADAY_NS, capsys)
    assert code == job.EXIT_LAKE
    rows = stockcore.lake_read_features(
        str(tmp_path / "lake" / "features"), "market=KR/scope=MARKET/period=2026-09"
    )["rows"]
    assert len(rows) == 20  # 수집 행은 들어갔다(산출 행만 없음)
    assert any("derive RuntimeError" in line for line in job_manifests(tmp_path)[-1]["skipped"])


def krx_row(
    prod: str,
    side: str,
    name: str,
    volume: int,
    day: str = "20260922",
    *,
    oi: str = "9,999",
    iv: str = "99.00",
) -> dict[str, str]:
    return {
        "BAS_DD": day, "PROD_NM": prod, "RGHT_TP_NM": side, "ISU_NM": name,
        "ACC_TRDVOL": str(volume), "ISU_CD": "B016A745", "ACC_OPNINT_QTY": oi, "IMP_VOLT": iv,
    }  # fmt: skip


def krx_body(day: str = "20260922") -> dict[str, Any]:
    """2026-09-24 실호출 모양을 줄인 옵션 일별 — 정규장 KOSPI200(월물·위클리)만 센다."""
    return {
        "OutBlock_1": [
            krx_row(
                "코스피200 옵션", "CALL", "코스피200 C 202610   745.0 (정규)", 100, day,
                oi="1,200", iv="18.50",
            ),
            krx_row(
                "코스피200 옵션", "PUT", "코스피200 P 202610   745.0 (정규)", 80, day,
                oi="2,400", iv="21.00",
            ),
            krx_row(
                "코스피200 위클리(목) 옵션", "CALL", "코스피위클리 C 2609W4 745.0 (정규)", 50, day,
                oi="300", iv="25.00",
            ),
            krx_row(
                "코스피200 위클리(목) 옵션", "PUT", "코스피위클리 P 2609W4 745.0 (정규)", 70, day,
                oi="600", iv="30.00",
            ),
            krx_row("코스피200 옵션", "PUT", "코스피200 P 202610   745.0 (야간)", 999, day),
            krx_row("미니코스피200 옵션", "PUT", "미니코스피 P 202610   752.5 (정규)", 999, day),
            krx_row("코스닥150 위클리(목) 옵션", "PUT", "코스닥위클리 P 2609W4 1,175", 999, day),
        ]
    }


def stock_row(change: str, day: str = "20260922", market: str = "KOSPI") -> dict[str, str]:
    return {
        "BAS_DD": day, "MKT_NM": market, "CMPPREVDD_PRC": change, "ISU_CD": "005930",
        "ACC_TRDVOL": "1,000",
    }  # fmt: skip


def stock_body(day: str = "20260922") -> dict[str, Any]:
    """유가증권 일별(줄임) — 상승 2 · 하락 3 · 보합 1 · 전일 대비가 빈 종목 1."""
    return {
        "OutBlock_1": [stock_row(c, day) for c in ("115", "20", "-5", "-1,200", "-30", "0", "")]
    }


class Krx:
    """모의 KRX: 날짜별 옵션·유가증권 일별(없는 날 = 빈 목록, 유가증권 기본 = 옵션이 있는 날의 `stock_body`).
    AUTH_KEY 헤더와 물은 날(옵션 기준)을 기록하고, ``fail_next`` 번은 503 으로 답한다."""

    def __init__(
        self, days: dict[str, dict[str, Any]], stocks: dict[str, dict[str, Any]] | None = None
    ) -> None:
        self.days = days
        self.stocks = {day: stock_body(day) for day in days} if stocks is None else stocks
        self.asked: list[str] = []
        self.keys: set[str] = set()
        self.fail_next = 0

    def __call__(self, request: httpx.Request) -> httpx.Response:
        day = request.url.params["basDd"]
        self.keys.add(request.headers.get("AUTH_KEY", ""))
        if self.fail_next:
            self.fail_next -= 1
            return httpx.Response(503)
        if request.url.path.endswith("stk_bydd_trd"):
            return httpx.Response(200, json=self.stocks.get(day, {"OutBlock_1": []}))
        self.asked.append(day)
        return httpx.Response(200, json=self.days.get(day, {"OutBlock_1": []}))


def krx_report(options: dict[str, Any], stocks: dict[str, Any] | None = None):
    krx = Krx({"20260922": options}, None if stocks is None else {"20260922": stocks})
    provider = KrxMarketContextProvider("key", httpx.Client(transport=httpx.MockTransport(krx)))
    return provider.normalize_report(provider.fetch(RawRequest("KR", "2026-09-22")))


def test_krx_counts_regular_kospi200_options_and_close_breadth() -> None:
    received = ns(datetime(2026, 9, 23, 7, 30, tzinfo=KST))
    client = httpx.Client(transport=httpx.MockTransport(Krx({"20260922": krx_body()})))
    provider = KrxMarketContextProvider("key", client, now_ns=lambda: received)
    report = provider.normalize_report(provider.fetch(RawRequest("KR", "2026-09-22")))
    by_id = {row["feature_id"]: row for row in report.rows}
    assert by_id["kr_opt_k200_put_volume"]["value_raw"] == 150  # 야간·미니·코스닥150 은 세지 않는다
    assert by_id["kr_opt_k200_call_volume"]["value_raw"] == 150
    assert by_id["kr_opt_k200_put_call"]["value"] == pytest.approx(1.0)
    # 미결제약정 = 정규장 KOSPI200(월물+위클리) 행만 · 내재변동성 = 월물 정규장 거래량 가중(1.2.0).
    assert by_id["kr_opt_k200_put_oi"]["value_raw"] == 3_000
    assert by_id["kr_opt_k200_call_oi"]["value_raw"] == 1_500
    assert by_id["kr_opt_k200_put_call_oi"]["value"] == pytest.approx(2.0)
    assert by_id["kr_opt_k200m_call_iv_vw"]["value"] == pytest.approx(18.5)
    assert by_id["kr_opt_k200m_put_iv_vw"]["value"] == pytest.approx(21.0)
    assert by_id["kr_opt_k200m_put_iv_vw"]["sample_n"] == 1
    # 종가 기준 KOSPI 상승·하락 종목 수 — 보합은 싣지 않고, 전일 대비가 빈 종목은 세지 않고 사유만.
    assert by_id["kr_breadth_kospi_adv_close"]["value_raw"] == 2
    assert by_id["kr_breadth_kospi_dec_close"]["value_raw"] == 3
    # 같은 종목들의 거래량을 상승·하락 쪽으로 더한다(보합·빈 종목 제외) — 시장 폭의 본뜻(3.0.0).
    assert by_id["kr_breadth_kospi_adv_volume_close"]["value_raw"] == 2_000
    assert by_id["kr_breadth_kospi_dec_volume_close"]["value_raw"] == 3_000
    assert any("빈 종목 1개" in line for line in report.skipped)
    assert {row["ts_ns"] for row in report.rows} == {ns(datetime(2026, 9, 22, 9, 0, tzinfo=KST))}
    assert {row["available_at_ns"] for row in report.rows} == {received}

    empty = KrxMarketContextProvider("key", httpx.Client(transport=httpx.MockTransport(Krx({}))))
    holiday = empty.normalize_report(empty.fetch(RawRequest("KR", "2026-09-24")))
    assert holiday.rows == [] and len(holiday.skipped) == 2
    assert all("휴장" in line for line in holiday.skipped)

    def refused(_request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, json={"respCode": "401", "respMsg": "Unauthorized API Call"})

    with pytest.raises(ProviderError, match="Unauthorized"):
        KrxMarketContextProvider("key", httpx.Client(transport=httpx.MockTransport(refused))).fetch(
            RawRequest("KR", "2026-09-22")
        )
    # 월물 정규장이 없으면(이름이 바뀌었을 수 있다) 오류 — 일부 상품만의 비율로 접지 않는다.
    with pytest.raises(NormalizeError, match="상품 이름"):
        krx_report({"OutBlock_1": [krx_row("미니코스피200 옵션", "PUT", "미니 P (정규)", 5)]})
    # 목록의 상품이 왔는데 정규장 행이 없으면(표기가 바뀌었을 수 있다) 오류.
    relabeled = krx_body()
    relabeled["OutBlock_1"] = [
        row for row in relabeled["OutBlock_1"] if "위클리(목)" not in row["PROD_NM"]
    ] + [krx_row("코스피200 위클리(목) 옵션", "PUT", "코스피위클리 P 2609W4 745.0 (주간)", 9)]
    with pytest.raises(NormalizeError, match="정규장 행 없는 상품"):
        krx_report(relabeled)
    # 목록 밖 KOSPI200 옵션 상품은 세지 않고 사유만.
    extra = krx_body()
    extra["OutBlock_1"].append(krx_row("코스피200 위클리(화) 옵션", "PUT", "위클리 P (정규)", 999))
    report = krx_report(extra)
    put = next(r for r in report.rows if r["feature_id"] == "kr_opt_k200_put_volume")
    assert put["value_raw"] == 150 and any("목록 밖" in line for line in report.skipped)
    # 다른 날짜의 행 · KOSPI 가 아닌 유가증권 행은 원문 손상이다.
    moved = krx_body()
    moved["OutBlock_1"][0]["BAS_DD"] = "20260919"
    with pytest.raises(NormalizeError, match="BAS_DD"):
        krx_report(moved)
    with pytest.raises(NormalizeError, match="MKT_NM"):
        krx_report(krx_body(), {"OutBlock_1": [stock_row("5", market="KOSDAQ")]})


def test_krx_open_interest_and_iv_are_never_zero_filled() -> None:
    """미결제약정·내재변동성(1.2.0, 실호출 미확인 필드): 없는 칸은 0 이 아니라 MISSING/DEGRADED 와 사유."""
    monthly = "코스피200 옵션"
    body = {
        "OutBlock_1": [
            krx_row(monthly, "CALL", "코스피200 C 202610 745.0 (정규)", 100, oi="1,000", iv="20.00"),
            krx_row(monthly, "CALL", "코스피200 C 202610 750.0 (정규)", 300, oi="", iv="24.00"),
            krx_row(monthly, "CALL", "코스피200 C 202610 755.0 (정규)", 0, oi="50", iv="99.00"),
            krx_row(monthly, "PUT", "코스피200 P 202610 745.0 (정규)", 40, oi="-", iv="-"),
            krx_row(monthly, "PUT", "코스피200 P 202610 740.0 (정규)", 60, oi="-", iv="0"),
        ]
    }
    report = krx_report(body)
    by_id = {row["feature_id"]: row for row in report.rows}
    call_oi = by_id["kr_opt_k200_call_oi"]
    assert (call_oi["value_raw"], call_oi["quality"], call_oi["sample_n"]) == (1_050, "DEGRADED", 2)
    put_oi = by_id["kr_opt_k200_put_oi"]
    assert (put_oi["value_raw"], put_oi["quality"]) == (None, "MISSING")
    assert by_id["kr_opt_k200_put_call_oi"]["quality"] == "MISSING"
    # 가중 평균 = (100×20 + 300×24) ÷ 400 — 거래 없는 종목(99)은 가중치 0 이라 빠진다.
    call_iv = by_id["kr_opt_k200m_call_iv_vw"]
    assert call_iv["value"] == pytest.approx(23.0) and call_iv["quality"] == "HEALTHY"
    assert call_iv["sample_n"] == 2
    # 풋은 거래 있는 종목의 값이 "-"·0 뿐 — 0 을 평균하지 않고 값 없음.
    put_iv = by_id["kr_opt_k200m_put_iv_vw"]
    assert (put_iv["value"], put_iv["quality"]) == (None, "MISSING")
    assert any("ACC_OPNINT_QTY 없음" in line for line in report.skipped)
    assert any("kr_opt_k200m_put_iv_vw" in line for line in report.skipped)
    # 거래량 풋/콜 규칙은 그대로다.
    assert by_id["kr_opt_k200_put_volume"]["value_raw"] == 100
    assert by_id["kr_opt_k200_call_volume"]["value_raw"] == 400


def krx_job(
    tmp_path: Path,
    krx: Krx,
    *extra: str,
    environ: dict[str, str] | None = None,
    sleeps: list[float] | None = None,
) -> int:
    argv = ["--provider", "krx", *extra, "--lake-root", str(tmp_path / "lake" / "features")]
    return job.main(
        [*argv, "--commit", "--no-gc"],
        client=httpx.Client(transport=httpx.MockTransport(krx)),
        environ={"KRX_OPENAPI_KEY": "k-secret"} if environ is None else environ,
        now_ns=lambda: INTRADAY_NS,
        sleep=sleeps.append if sleeps is not None else (lambda _s: None),
    )


def test_job_krx_pages_back_one_session_per_request(tmp_path, capsys) -> None:
    krx = Krx({"20260922": krx_body("20260922"), "20260918": krx_body("20260918")})
    code = krx_job(tmp_path, krx, "--history-sessions", "2")
    captured = capsys.readouterr()
    assert code == job.EXIT_OK and "k-secret" not in captured.out + captured.err
    # 09-23 요청 → 09-22(자료) · 09-21(빈 날) · 주말 건너뜀 · 09-18(자료).
    assert krx.asked == ["20260922", "20260921", "20260918"] and krx.keys == {"k-secret"}
    outcome = stockcore.lake_read_features(
        str(tmp_path / "lake" / "features"), "market=KR/scope=MARKET/period=2026-09"
    )
    # 파티션 계보 = 그 파티션 행을 만든 원문만(두 날 × 두 응답) — 빈 날 09-21 의 응답은 job manifest 에만.
    assert len(outcome["source_revisions"]) == 4
    rows = outcome["rows"]
    assert sorted({r["feature_id"] for r in rows}) == [
        "kr_breadth_kospi_adv_close", "kr_breadth_kospi_adv_volume_close",
        "kr_breadth_kospi_dec_close", "kr_breadth_kospi_dec_volume_close",
        "kr_opt_k200_call_oi", "kr_opt_k200_call_volume", "kr_opt_k200_put_call",
        "kr_opt_k200_put_call_oi", "kr_opt_k200_put_oi", "kr_opt_k200_put_volume",
        "kr_opt_k200m_call_iv_vw", "kr_opt_k200m_put_iv_vw",
    ]  # fmt: skip
    assert len(rows) == 24
    # --bars-root 없이는 신고가·신저가를 세지 않고 그렇게 말한다.
    assert any("--bars-root 없음" in line for line in job_manifests(tmp_path)[-1]["skipped"])


def test_job_krx_rechecks_recent_sessions_retries_and_fails_on_nothing(tmp_path, capsys) -> None:
    # 기본 = 지난 5거래일을 다시 받는다 — 아침에 아직 발행되지 않은 날(09-22)은 다음 실행이 채운다.
    days = ("20260921", "20260918", "20260917", "20260916", "20260915")
    krx = Krx({day: krx_body(day) for day in days})
    assert krx_job(tmp_path, krx) == job.EXIT_OK
    assert krx.asked == ["20260922", *days]
    # 실패한 요청은 쉼을 두고 다시 묻는다.
    sleeps: list[float] = []
    flaky = Krx({"20260922": krx_body("20260922")})
    flaky.fail_next = 1
    code = krx_job(tmp_path / "flaky", flaky, "--history-sessions", "1", sleeps=sleeps)
    assert code == job.EXIT_OK and sleeps == [job.KRX_RETRY_S]
    # 평일이 모두 빈 응답이면 성공이 아니다(휴장·미발행이 그만큼 이어질 수 없다).
    assert krx_job(tmp_path / "none", Krx({})) == job.EXIT_PROVIDER
    assert "0거래일" in capsys.readouterr().err
    # 키가 없거나, KRX_ 가 아닌 환경변수 이름이면 시작하지 않는다(다른 비밀을 KRX 로 보내지 않게).
    assert krx_job(tmp_path / "nokey", krx, environ={}) == job.EXIT_PROVIDER
    assert "KRX API 키" in capsys.readouterr().err
    wrong = krx_job(tmp_path / "wrong", krx, "--api-key-env", "KIS_QUOTE_APP_SECRET")
    assert wrong == job.EXIT_PROVIDER and "KRX_" in capsys.readouterr().err


def test_job_ecos_commits_rates_and_guards_the_key(tmp_path, capsys) -> None:
    def run(root: Path, handler: Ecos, *extra: str, environ: dict[str, str] | None = None) -> int:
        argv = ["--provider", "ecos", *extra, "--lake-root", str(root / "lake" / "features")]
        return job.main(
            [*argv, "--commit", "--no-gc"],
            client=httpx.Client(transport=httpx.MockTransport(handler)),
            environ={"BOK_API_KEY": "ecos-secret"} if environ is None else environ,
            now_ns=lambda: INTRADAY_NS,
            sleep=lambda _s: None,
        )

    assert run(tmp_path, Ecos(ECOS_SERIES)) == job.EXIT_OK
    captured = capsys.readouterr()
    assert "ecos-secret" not in captured.out + captured.err
    outcome = stockcore.lake_read_features(
        str(tmp_path / "lake" / "features"), "market=KR/scope=MARKET/period=2026-09"
    )
    assert len(outcome["rows"]) == 7  # 세 항목 × 09-21·09-22 + 국고채 10년 09-22(요청일 09-23 전)
    assert "ecos-secret" not in json.dumps(job_manifests(tmp_path)) + json.dumps(
        outcome["source_revisions"]
    )
    # 범위에 자료가 하나도 없으면 성공이 아니다 · 키 이름은 BOK_·ECOS_ 만.
    assert run(tmp_path / "none", Ecos({})) == job.EXIT_PROVIDER
    assert "ECOS 금리 0행" in capsys.readouterr().err
    wrong = run(tmp_path / "wrong", Ecos(ECOS_SERIES), "--api-key-env", "KIS_QUOTE_APP_SECRET")
    assert wrong == job.EXIT_PROVIDER and "BOK_" in capsys.readouterr().err


def test_job_refuses_the_wrong_root_missing_keys_and_missing_cache(tmp_path, capsys) -> None:
    code, _ = run_job(
        tmp_path,
        ["--provider", "cnn", "--lake-root", str(tmp_path / "lake" / "canonical")],
        Kis(),
        INTRADAY_NS,
        capsys,
    )
    assert code == job.EXIT_LAKE
    code, _ = run_job(
        tmp_path, ["--provider", "cnn", "--lake-root", str(tmp_path / "features")], Kis(),
        INTRADAY_NS, capsys,
    )  # fmt: skip
    assert code == job.EXIT_LAKE  # …/features 라도 lake 아래가 아니면 거부
    code = job.main(
        kis_argv(tmp_path, "--set", "intraday"),
        client=httpx.Client(transport=httpx.MockTransport(Kis())),
        environ={},
        now_ns=lambda: INTRADAY_NS,
    )
    out = capsys.readouterr().out
    assert code == job.EXIT_PROVIDER
    assert "KIS_QUOTE_APP_KEY" in json.loads(out.strip().splitlines()[-1])["error"]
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
        environ=ENV,
        now_ns=lambda: INTRADAY_NS,
    )
    assert code == job.EXIT_PROVIDER  # 토큰 캐시 없이 돌지 않는다
