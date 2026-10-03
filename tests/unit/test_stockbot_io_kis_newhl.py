"""DAT-24 — 해외 신고·신저 순위(``HHDFS76300000``) ``OPSQ2001`` 처리.

2026-10-03(토) 실측: 같은 실행에서 ``MINX=9`` 순위(거래량급증·급등락)는 통과했는데 신고·신저 6조합만 ``OPSQ2001``. 우리 파라미터는
공식 예제와 칸·값이 같다. 보는 것: ① 뉴욕 비거래일·장 마감 전이면 부르지 않는다(사유) ② 첫 거절이면 실행당 한 번 ``GUBN2=0`` →
``MINX=0`` 을 시험하고, 통과한 변형으로 나머지를 받되 칸 앞에 변형 표지를 붙인다(뜻이 다른 값을 같은 이름에 섞지 않는다) ③ 모두
거절이면 그 실행의 신고·신저만 멈추고 사유(``msg1`` 포함), 다른 순위는 그대로.
"""

from __future__ import annotations

from datetime import datetime, timedelta, timezone

import httpx
import pytest
import stockcore
from stockbot_io.jobs import ingest_symbol_features as job
from stockbot_io.providers import kis_symbol_observe as kso

from ._open_data_harness import manifests, ns
from ._open_data_harness import resolver as resolver

pytestmark = [
    pytest.mark.usefixtures("resolver"),
    pytest.mark.skipif(
        not hasattr(stockcore, "instrument_features_partition"),
        reason="installed stockcore predates the instrument-scope features binding",
    ),
]
KST = timezone(timedelta(hours=9))
KIS_ENV = {
    "KIS_QUOTE_APP_KEY": "PSfakeappkey000000000000000000000000",
    "KIS_QUOTE_APP_SECRET": "fakesecret" * 18,
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
#: 2026-10-07 06:30 KST = 10-06(화) 17:30 ET — 뉴욕 정규장 마감 뒤.
AFTER_CLOSE = ns(datetime(2026, 10, 7, 6, 30, tzinfo=KST))
#: 2026-10-03 16:30 KST = 10-03(토) 03:30 ET — 뉴욕 비거래일(실측 실패 순간과 같은 요일).
SATURDAY = ns(datetime(2026, 10, 3, 16, 30, tzinfo=KST))


class Kis:
    def __init__(self, accept) -> None:
        self.accept = accept  # newhl 파라미터 → 통과 여부
        self.calls: list[tuple[str, dict[str, str]]] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        tr, params = request.headers["tr_id"], dict(request.url.params)
        self.calls.append((tr, params))
        if tr == "HHDFS76300000" and not self.accept(params):
            return httpx.Response(
                200,
                json={
                    "rt_cd": "2",
                    "msg_cd": "OPSQ2001",
                    "msg1": "ERROR : INPUT INVALID_CHECK_ACNO",
                },
            )
        rows = [{"symb": "AAPL", "rate": "3.5"}] if params["EXCD"] == "NAS" else []
        return httpx.Response(200, json={"rt_cd": "0", "output1": {}, "output2": rows})


def run(tmp_path, handler, now):
    return job.main(
        ["--lake-root", str(tmp_path / "lake" / "features"), "--token-cache-dir", str(tmp_path / "state"),
         "--symbol-master", "master", "--set", "us_rank_newhl", "--set", "us_rank_fluct", "--commit", "--no-gc"],
        client=httpx.Client(transport=httpx.MockTransport(handler)), environ=KIS_ENV,
        now_ns=lambda: now, sleep=lambda _s: None,
    )  # fmt: skip


def newhl_calls(handler):
    return [p for tr, p in handler.calls if tr == "HHDFS76300000"]


def lines(tmp_path):
    return [line for m in manifests(tmp_path) for line in m["skipped"]]


def test_a_new_york_non_trading_moment_does_not_call(tmp_path):
    handler = Kis(lambda p: True)
    assert run(tmp_path, handler, SATURDAY) == 0
    assert newhl_calls(handler) == []
    assert any("거래일이 아니다" in line and "가설 ①" in line for line in lines(tmp_path))
    assert any(tr == "HHDFS76260000" for tr, _ in handler.calls)  # 다른 순위는 그대로
    assert kso.us_session_reason(AFTER_CLOSE) is None


def test_a_rejected_default_tries_gubn2_then_tags_the_variant(tmp_path):
    handler = Kis(lambda p: p["GUBN2"] == "0")
    assert run(tmp_path, handler, AFTER_CLOSE) == 0
    calls = newhl_calls(handler)
    # 첫 거절(NAS:high, 공식 예제 파라미터) → GUBN2=0 통과 → 나머지 5조합은 GUBN2=0 으로(재시험 없음).
    assert [(c["EXCD"], c["GUBN"], c["GUBN2"], c["MINX"]) for c in calls] == [
        ("NAS", "1", "1", "9"), ("NAS", "1", "0", "9"), ("NAS", "0", "0", "9"),
        ("NYS", "1", "0", "9"), ("NYS", "0", "0", "9"), ("AMS", "1", "0", "9"), ("AMS", "0", "0", "9"),
    ]  # fmt: skip
    got = stockcore.lake_read_features(
        str(tmp_path / "lake" / "features"),
        "market=US/scope=INSTRUMENT/set=us_rank_newhl/period=2026-10",
    )["rows"]
    names = {r["feature_id"] for r in got}
    assert "us_rank_newhl__high_g0_pos" in names and "us_rank_newhl__low_g0_rate" in names
    assert not any(n.startswith("us_rank_newhl__high_pos") for n in names)
    text = lines(tmp_path)
    assert any("msg1='ERROR : INPUT INVALID_CHECK_ACNO'" in line for line in text)
    assert any("변형 g0" in line for line in text)


def test_all_variants_rejected_stops_only_new_high_low(tmp_path):
    handler = Kis(lambda p: False)
    assert run(tmp_path, handler, AFTER_CLOSE) == 0  # 급등락 행은 들어갔다
    calls = newhl_calls(handler)
    assert [(c["GUBN2"], c["MINX"]) for c in calls] == [("1", "9"), ("0", "9"), ("1", "0")]
    assert any("모두 거절" in line and "중단" in line for line in lines(tmp_path))
    fluct = stockcore.lake_read_features(
        str(tmp_path / "lake" / "features"),
        "market=US/scope=INSTRUMENT/set=us_rank_fluct/period=2026-10",
    )["rows"]
    assert fluct
