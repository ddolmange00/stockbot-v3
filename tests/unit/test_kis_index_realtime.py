"""KIS 실시간 지수·업종 provider 계약 테스트 (SH-8.12 그룹 C · 네트워크 0).

payload 픽스처는 2026-07-22 실응답 그대로다
(`scripts/probe_kis_krx_replacement.py --fields` 덤프 · 모듈 docstring 에 원문 기록).
핵심 계약 = **값과 관측시각(`fetched_at_utc`)이 항상 함께 간다**(owner 요구).
"""
from __future__ import annotations

from datetime import UTC, datetime

import pytest

from stockbot.markets.kr.sources.kis_index_realtime import (
    IndexSnapshot,
    KisIndexRealtimeProvider,
    fetch_realtime_index,
    fetch_sector_quotes,
    parse_index_quote,
    parse_realtime_index,
    parse_sector_quotes,
)

# ── 실응답 픽스처 (2026-07-22 라이브 덤프 verbatim) ─────────────────────────────────────────
REALTIME_INDEX_PAYLOAD = {
    "rt_cd": "0",
    "msg1": "정상처리 되었습니다.",
    "output1": {},  # 선물 본체 — 항상 공백(코드 체계 미확정)
    "output2": {
        "bstp_cls_code": "0001", "hts_kor_isnm": "종합", "bstp_nmix_prpr": "6747.95",
        "prdy_vrss_sign": "2", "bstp_nmix_prdy_vrss": "231.68", "bstp_nmix_prdy_ctrt": "3.56",
    },
    "output3": {
        "bstp_cls_code": "2001", "hts_kor_isnm": "KOSPI200", "bstp_nmix_prpr": "1073.39",
        "prdy_vrss_sign": "2", "bstp_nmix_prdy_vrss": "40.87", "bstp_nmix_prdy_ctrt": "3.96",
    },
}

SECTOR_PAYLOAD = {
    "rt_cd": "0",
    "output1": {"bstp_nmix_prpr": "6747.95", "ascn_issu_cnt": "485", "down_issu_cnt": "382"},
    "output2": [
        {"bstp_cls_code": "0001", "hts_kor_isnm": "종합", "bstp_nmix_prpr": "6747.95",
         "bstp_nmix_prdy_vrss": "231.68", "prdy_vrss_sign": "2", "bstp_nmix_prdy_ctrt": "3.56",
         "acml_vol": "391092", "acml_tr_pbmn": "24810735", "acml_vol_rlim": "100.00",
         "acml_tr_pbmn_rlim": ""},
        {"bstp_cls_code": "0002", "hts_kor_isnm": "대형주", "bstp_nmix_prpr": "7418.35",
         "bstp_nmix_prdy_vrss": "271.13", "prdy_vrss_sign": "2", "bstp_nmix_prdy_ctrt": "3.79",
         "acml_vol": "82873", "acml_tr_pbmn": "21415017", "acml_vol_rlim": "21.19",
         "acml_tr_pbmn_rlim": ""},
        {"bstp_cls_code": "0003", "hts_kor_isnm": "중형주", "bstp_nmix_prpr": "3774.53",
         "bstp_nmix_prdy_vrss": "32.23", "prdy_vrss_sign": "2", "bstp_nmix_prdy_ctrt": "0.86",
         "acml_vol": "55573", "acml_tr_pbmn": "1748235", "acml_vol_rlim": "14.21",
         "acml_tr_pbmn_rlim": ""},
    ],
}


class _StubClient:
    """query() 계약만 흉내내는 스텁(네트워크 0). ``payload`` 가 Exception 이면 raise."""

    def __init__(self, payload: object) -> None:
        self.payload = payload
        self.calls: list[dict] = []

    def query(self, *, tr_id: str, path: str, params: dict) -> dict:
        self.calls.append({"tr_id": tr_id, "path": path, "params": params})
        if isinstance(self.payload, Exception):
            raise self.payload
        return self.payload  # type: ignore[return-value]


# ── 파싱: 실응답 → 값 ────────────────────────────────────────────────────────────────────
def test_parse_realtime_index_reads_output2_and_output3():
    quotes = parse_realtime_index(REALTIME_INDEX_PAYLOAD)
    assert [q.name for q in quotes] == ["종합", "KOSPI200"]
    assert quotes[0].code == "0001"
    assert quotes[0].current == pytest.approx(6747.95)
    assert quotes[0].change == pytest.approx(231.68)
    assert quotes[0].change_pct == pytest.approx(3.56)
    assert quotes[1].current == pytest.approx(1073.39)


def test_parse_sector_quotes_keeps_every_row_including_size_segments():
    """규모지수(종합/대형주/중형주)와 산업 업종을 분류하지 않고 전 행을 싣는다(코드 경계 미확인)."""
    quotes = parse_sector_quotes(SECTOR_PAYLOAD)
    assert [q.name for q in quotes] == ["종합", "대형주", "중형주"]
    assert quotes[1].change_pct == pytest.approx(3.79)


# ── 부호 정규화: 하락일이 0 이나 양수로 강등되지 않는다 ──────────────────────────────────────
@pytest.mark.parametrize("raw_change", ["231.68", "-231.68"])
def test_down_sign_yields_negative_regardless_of_raw_field_sign(raw_change):
    """하락일 응답 미관측(모듈 §미확인) → 부호는 prdy_vrss_sign 으로만 판정.

    원본이 절대값이든 음수든 결과가 같아야 한다(그래야 어느 쪽이어도 안전).
    """
    quote = parse_index_quote({
        "bstp_cls_code": "0001", "hts_kor_isnm": "종합", "bstp_nmix_prpr": "6500.00",
        "prdy_vrss_sign": "5", "bstp_nmix_prdy_vrss": raw_change, "bstp_nmix_prdy_ctrt": "3.56",
    })
    assert quote is not None
    assert quote.change == pytest.approx(-231.68)
    assert quote.change_pct == pytest.approx(-3.56)


def test_flat_sign_yields_zero_change():
    quote = parse_index_quote({
        "hts_kor_isnm": "종합", "bstp_nmix_prpr": "6500.00",
        "prdy_vrss_sign": "3", "bstp_nmix_prdy_vrss": "0", "bstp_nmix_prdy_ctrt": "0",
    })
    assert quote is not None and quote.change == 0.0 and quote.change_pct == 0.0


def test_unknown_sign_code_drops_row_instead_of_guessing():
    """미지 부호코드를 0/양수로 강등하지 않는다(원칙 D — 모르는 것을 정상으로 만들지 않음)."""
    assert parse_index_quote({
        "hts_kor_isnm": "종합", "bstp_nmix_prpr": "6500.00",
        "prdy_vrss_sign": "9", "bstp_nmix_prdy_vrss": "1.0", "bstp_nmix_prdy_ctrt": "1.0",
    }) is None


@pytest.mark.parametrize("row", [
    None, "not-a-dict", {},
    {"hts_kor_isnm": "", "bstp_nmix_prpr": "1", "prdy_vrss_sign": "2",
     "bstp_nmix_prdy_vrss": "1", "bstp_nmix_prdy_ctrt": "1"},                      # 이름 공백
    {"hts_kor_isnm": "종합", "bstp_nmix_prpr": "0", "prdy_vrss_sign": "2",
     "bstp_nmix_prdy_vrss": "1", "bstp_nmix_prdy_ctrt": "1"},                      # 가격 0
    {"hts_kor_isnm": "종합", "bstp_nmix_prpr": "abc", "prdy_vrss_sign": "2",
     "bstp_nmix_prdy_vrss": "1", "bstp_nmix_prdy_ctrt": "1"},                      # 가격 비수치
    {"hts_kor_isnm": "종합", "bstp_nmix_prpr": "100", "prdy_vrss_sign": "2",
     "bstp_nmix_prdy_ctrt": "1"},                                                  # 대비 필드 결측
])
def test_malformed_rows_are_dropped(row):
    assert parse_index_quote(row) is None


@pytest.mark.parametrize("payload", [None, "junk", {}, {"output2": "not-a-list"}])
def test_garbage_payload_yields_empty_not_crash(payload):
    assert parse_realtime_index(payload) == []
    assert parse_sector_quotes(payload) == []


# ── 완료기준 3: 값과 fetched_at_utc 가 **함께** 간다 ──────────────────────────────────────
def _assert_invariant(snap: IndexSnapshot) -> None:
    """불변식: 값 있음 ⇔ 관측시각 있음 ⇔ blank_reason 없음. 조용한 폴백이면 여기서 깨진다."""
    has_values = bool(snap.quotes)
    assert has_values == (snap.fetched_at_utc is not None), (
        f"값과 관측시각이 따로 논다: quotes={len(snap.quotes)} fetched_at={snap.fetched_at_utc!r}"
    )
    assert has_values == (snap.blank_reason is None)
    assert snap.source == "kis"


def test_fetch_realtime_index_stores_value_with_observation_time():
    snap = fetch_realtime_index(_StubClient(REALTIME_INDEX_PAYLOAD))
    _assert_invariant(snap)
    assert snap.quotes[0].current == pytest.approx(6747.95)
    # 시각이 실제 ISO UTC 로 채워진다(placeholder 아님).
    assert snap.fetched_at_utc is not None and snap.fetched_at_utc.startswith("20")
    assert "+00:00" in snap.fetched_at_utc


def test_fetch_sector_quotes_stores_value_with_observation_time():
    snap = fetch_sector_quotes(_StubClient(SECTOR_PAYLOAD))
    _assert_invariant(snap)
    assert len(snap.quotes) == 3


def test_fetch_sends_confirmed_tr_and_params():
    """실측 확정된 TR/path/params 로만 나간다(드리프트 가드)."""
    client = _StubClient(REALTIME_INDEX_PAYLOAD)
    fetch_realtime_index(client)
    assert client.calls[0]["tr_id"] == "FHMIF10000000"
    assert client.calls[0]["path"] == "/uapi/domestic-futureoption/v1/quotations/inquire-price"
    assert client.calls[0]["params"] == {"FID_COND_MRKT_DIV_CODE": "F", "FID_INPUT_ISCD": "101W09"}

    sector_client = _StubClient(SECTOR_PAYLOAD)
    fetch_sector_quotes(sector_client)
    assert sector_client.calls[0]["tr_id"] == "FHPUP02140000"
    assert sector_client.calls[0]["params"]["FID_MRKT_CLS_CODE"] == "K"


def test_fetch_mutating_params_does_not_poison_module_constants():
    """호출자가 params dict 를 만져도 모듈 상수가 오염되지 않는다(복사본 전달)."""
    client = _StubClient(REALTIME_INDEX_PAYLOAD)
    fetch_realtime_index(client)
    client.calls[0]["params"]["FID_INPUT_ISCD"] = "TAMPERED"
    fetch_realtime_index(client)
    assert client.calls[1]["params"]["FID_INPUT_ISCD"] == "101W09"


# ── 실패는 실패로 보인다(조용한 폴백 금지) ────────────────────────────────────────────────
def test_fetch_failure_is_honest_blank_not_silent_empty():
    snap = fetch_realtime_index(_StubClient(RuntimeError("boom")))
    _assert_invariant(snap)
    assert snap.blank_reason is not None and "RuntimeError" in snap.blank_reason


def test_empty_response_carries_reason_and_no_timestamp():
    snap = fetch_realtime_index(_StubClient({"rt_cd": "1", "output2": {}, "output3": {}}))
    _assert_invariant(snap)
    assert snap.fetched_at_utc is None
    assert "사용 가능한 행 없음" in (snap.blank_reason or "")


# ── owner 요구: 장 마감 후 = 마지막 포착값 + **그때의** 시각 ───────────────────────────────
def test_provider_keeps_last_good_value_with_its_original_timestamp():
    """실패 시 마지막 성공값을 돌려주되 시각은 **관측 당시** 그대로 — 옛 값을 방금 값으로 위장하지 않는다."""
    snaps = iter([
        fetch_realtime_index(_StubClient(REALTIME_INDEX_PAYLOAD)),   # 1회차 성공
        fetch_realtime_index(_StubClient(RuntimeError("market closed"))),  # 2회차 실패
    ])
    provider = KisIndexRealtimeProvider(object(), fetch_index=lambda _c: next(snaps))

    first = provider.get_index()
    _assert_invariant(first)
    captured_at = first.fetched_at_utc

    second = provider.get_index()
    _assert_invariant(second)
    assert second.quotes == first.quotes
    assert second.fetched_at_utc == captured_at, "재사용값의 시각이 현재시각으로 갱신되면 나이가 숨겨진다"


def test_provider_returns_honest_blank_when_never_succeeded():
    provider = KisIndexRealtimeProvider(
        object(), fetch_index=lambda _c: fetch_realtime_index(_StubClient(RuntimeError("x"))),
    )
    snap = provider.get_index()
    _assert_invariant(snap)
    assert snap.quotes == ()


def test_provider_refreshes_timestamp_on_new_success():
    snaps = iter([
        IndexSnapshot(quotes=(), fetched_at_utc=None, source="kis", blank_reason="첫 실패"),
        fetch_realtime_index(_StubClient(REALTIME_INDEX_PAYLOAD)),
    ])
    provider = KisIndexRealtimeProvider(object(), fetch_index=lambda _c: next(snaps))
    assert provider.get_index().quotes == ()
    fresh = provider.get_index()
    _assert_invariant(fresh)
    assert fresh.fetched_at_utc is not None


def test_provider_sectors_last_good_is_independent_of_index():
    """지수/업종 last-good 슬롯이 서로 오염되지 않는다."""
    provider = KisIndexRealtimeProvider(
        object(),
        fetch_index=lambda _c: fetch_realtime_index(_StubClient(REALTIME_INDEX_PAYLOAD)),
        fetch_sectors=lambda _c: fetch_sector_quotes(_StubClient(RuntimeError("nope"))),
    )
    assert len(provider.get_index().quotes) == 2
    sectors = provider.get_sectors()
    _assert_invariant(sectors)
    assert sectors.quotes == ()


import stockbot.markets.kr.sources.kis_index_realtime as kir  # noqa: E402


class TestKosdaqRealtimeWiring:
    """코스닥 실시간 지수(SH-8.12 배선). 파라미터는 probe 실측 확정, 컨테이너 배치는 미확인이라
    output1/output2 를 **둘 다** 보되 값을 지어내지는 않는다."""

    def test_kosdaq_params_are_the_probe_confirmed_set(self) -> None:
        """``FID_MRKT_CLS_CODE`` 는 생략하면 OPSQ2001 이라 반드시 실린다(probe 실측)."""
        assert kir.SECTOR_KOSDAQ_PARAMS["FID_INPUT_ISCD"] == "1001"
        assert kir.SECTOR_KOSDAQ_PARAMS["FID_MRKT_CLS_CODE"]
        assert kir.SECTOR_KOSDAQ_PARAMS["FID_COND_SCR_DIV_CODE"] == "20214"
        # 코스피와 ISCD 만 달라야 한다 — 그 외 파라미터를 임의 변형하면 조용한 거짓 응답 위험.
        assert {k: v for k, v in kir.SECTOR_KOSDAQ_PARAMS.items() if k != "FID_INPUT_ISCD"} == {
            k: v for k, v in kir.SECTOR_KOSPI_PARAMS.items() if k != "FID_INPUT_ISCD"
        }

    def test_composite_read_from_output1(self) -> None:
        quote = kir.parse_category_composite({
            "output1": {"bstp_cls_code": "1001", "hts_kor_isnm": "종합",
                        "bstp_nmix_prpr": "753.34", "bstp_nmix_prdy_vrss": "12.3",
                        "bstp_nmix_prdy_ctrt": "1.66", "prdy_vrss_sign": "2"},
            "output2": [],
        })
        assert quote is not None and quote.current == 753.34

    def test_composite_falls_back_to_output2_composite_row(self) -> None:
        """output1 이 비면 output2 의 ``종합`` 행에서 찾는다(코스피 실응답 형태)."""
        quote = kir.parse_category_composite({
            "output1": {},
            "output2": [
                {"bstp_cls_code": "1002", "hts_kor_isnm": "기타서비스",
                 "bstp_nmix_prpr": "900.0", "bstp_nmix_prdy_vrss": "1.0",
                 "bstp_nmix_prdy_ctrt": "0.1", "prdy_vrss_sign": "2"},
                {"bstp_cls_code": "1001", "hts_kor_isnm": "종합",
                 "bstp_nmix_prpr": "753.34", "bstp_nmix_prdy_vrss": "12.3",
                 "bstp_nmix_prdy_ctrt": "1.66", "prdy_vrss_sign": "2"},
            ],
        })
        assert quote is not None and quote.current == 753.34
        assert quote.name == "종합"  # 코드가 아니라 이름으로 골랐다(코스닥 코드값 미확인)

    def test_composite_absent_is_none_not_fabricated(self) -> None:
        """종합을 못 찾으면 아무 업종 행이나 종합이라 부르지 않는다."""
        assert kir.parse_category_composite({
            "output1": {},
            "output2": [{"bstp_cls_code": "1002", "hts_kor_isnm": "기타서비스",
                         "bstp_nmix_prpr": "900.0", "bstp_nmix_prdy_vrss": "1.0",
                         "bstp_nmix_prdy_ctrt": "0.1", "prdy_vrss_sign": "2"}],
        }) is None

    def test_fetch_kosdaq_index_uses_confirmed_params_and_is_fail_soft(self) -> None:
        class _Client:
            def __init__(self, raises=None):
                self.params = None
                self._raises = raises

            def query(self, *, tr_id, path, params):
                self.params = params
                if self._raises:
                    raise self._raises
                return {"rt_cd": "0", "output1": {
                    "bstp_cls_code": "1001", "hts_kor_isnm": "종합", "bstp_nmix_prpr": "753.34",
                    "bstp_nmix_prdy_vrss": "12.3", "bstp_nmix_prdy_ctrt": "1.66",
                    "prdy_vrss_sign": "2"}}

        ok = _Client()
        snap = kir.fetch_kosdaq_index(ok)
        assert ok.params["FID_INPUT_ISCD"] == "1001"
        assert snap.quotes[0].current == 753.34
        assert snap.fetched_at_utc is not None and snap.blank_reason is None

        bad = kir.fetch_kosdaq_index(_Client(raises=RuntimeError("boom")))
        assert bad.quotes == () and bad.fetched_at_utc is None
        assert "실패" in bad.blank_reason  # 조용한 빈값이 아니라 사유

    def test_kosdaq_never_falls_back_to_kospi_sector_rows(self) -> None:
        """⚠️ 실사고 재현(2026-07-22): 코스닥 조회가 **코스피 6747.95** 를 반환했다.

        실덤프(ISCD=1001)는 아래 모양이다 — 기존 테스트의 mock 은 ``output1`` 에 이름을 넣어
        현실을 재현하지 못했고, 그래서 이 결함이 배선을 그대로 통과했다:

          output1 = {hts_kor_isnm: None, bstp_cls_code: None, bstp_nmix_prpr: "753.34"}  ← 정답
          output2 = 38행 **전부 코스피 업종**(0001 종합 6747.95 …)  ← ISCD 와 무관하게 고정

        이름이 없다는 이유로 output1 을 폐기하면 output2 폴백이 발동해 코스피를 코스닥이라
        보고한다. 화면에는 "코스닥 실시간"으로 코스피가 떴고, **값 자체를 알아야만** 잡히는
        조용한 거짓값이었다.
        """
        class _Client:
            def query(self, *, tr_id, path, params):
                return {
                    "rt_cd": "0",
                    # 실덤프 그대로 — 이름·코드가 비어 온다.
                    "output1": {
                        "hts_kor_isnm": None, "bstp_cls_code": None,
                        "bstp_nmix_prpr": "753.34", "bstp_nmix_prdy_vrss": "3.70",
                        "bstp_nmix_prdy_ctrt": "0.49", "prdy_vrss_sign": "2",
                    },
                    # ISCD=1001 인데도 코스피 업종이 온다.
                    "output2": [{
                        "bstp_cls_code": "0001", "hts_kor_isnm": "종합",
                        "bstp_nmix_prpr": "6747.95", "bstp_nmix_prdy_vrss": "231.68",
                        "bstp_nmix_prdy_ctrt": "3.56", "prdy_vrss_sign": "2",
                    }],
                }

        snap = kir.fetch_kosdaq_index(_Client())

        assert snap.quotes[0].current == 753.34, "코스피 6747.95 로 폴백되면 안 된다"
        assert snap.quotes[0].current < 2000, "코스닥 지수 범위(700~900) — 4자리면 코스피 오배선"
        # 두 시장이 화면에서 같은 이름으로 뜨면 오배선을 눈으로 못 잡는다.
        assert snap.quotes[0].name != "종합"

    def test_kospi_still_uses_sector_fallback(self) -> None:
        """코스닥 폴백 차단이 **코스피 경로까지 막으면 안 된다** — 코스피는 output2 첫 행이 종합이다."""
        payload = {
            "rt_cd": "0",
            "output1": {},   # 코스피는 output1 이 비어도
            "output2": [{
                "bstp_cls_code": "0001", "hts_kor_isnm": "종합",
                "bstp_nmix_prpr": "6747.95", "bstp_nmix_prdy_vrss": "231.68",
                "bstp_nmix_prdy_ctrt": "3.56", "prdy_vrss_sign": "2",
            }],
        }

        assert kir.parse_category_composite(payload).current == 6747.95      # 기본 = 폴백 허용
        assert kir.parse_category_composite(payload, allow_sector_fallback=False) is None

    def test_provider_preserves_last_good_kosdaq_with_original_timestamp(self) -> None:
        """마감 후/일시 실패 = 마지막 포착값 + **그때의** 시각(현재시각으로 갱신하면 위장이다)."""
        good = kir.IndexSnapshot(
            quotes=(kir.IndexQuote(code="1001", name="종합", current=753.34,
                                   change=12.3, change_pct=1.66),),
            fetched_at_utc="2026-07-22T05:00:00+00:00", source="kis", blank_reason=None,
        )
        blank = kir.IndexSnapshot(quotes=(), fetched_at_utc=None, source="kis",
                                  blank_reason="조회 실패")
        seq = [good, blank]
        provider = kir.KisIndexRealtimeProvider(
            object(), fetch_kosdaq=lambda _c: seq.pop(0), close_reference=_no_reference,
        )
        first = provider.get_kosdaq_index()
        assert first.quotes[0].current == 753.34
        second = provider.get_kosdaq_index()
        assert second.quotes[0].current == 753.34
        assert second.fetched_at_utc == "2026-07-22T05:00:00+00:00"


# ══════════════════════════════════════════════════════════════════════════════════════
# 등락률 타당성 가드 (KP-4.4c · 2026-08-03) — 네트워크 0 · 디스크는 tmp_path 만
# ══════════════════════════════════════════════════════════════════════════════════════
# 실사고 관측: 주말(2026-08-02T20:16Z) fetch 스냅샷이 종합 **+17.91%**(지수 6595.45 · 대비 1001.89)를
# 일간 등락으로 데스크 KPI 스트립(랜딩 헤드라인)에 띄웠다. 같은 날 실측한 지수 일봉 캐시
# (data/state/kospi_index_history.json · provenance 전 구간 kis)는 20260731 종가 6595.45 ·
# 20260730 종가 5593.56 으로 **같은 등락률을 재현**한다 → 교차검증은 PASS 이고 기대범위 가드가 잡는다.
# 아래 픽스처 숫자는 그 실측값 그대로다(합성 아님) — 가드가 실제 화면 상태를 재현하는지 고정한다.
_REAL_KOSPI_CLOSES = (6595.45, 5593.56, 5663.24)   # 20260731 · 20260730 · 20260729 종가(최신순)
_REAL_KOSDAQ_CLOSES = (719.76, 644.78, 662.68)     # 같은 날짜의 코스닥 종가(최신순)
_NOW = datetime(2026, 8, 3, 0, 0, tzinfo=UTC)      # 캐시 최신봉 20260731 로부터 2일


def _no_reference(_market: str) -> kir.DailyCloseRef:
    """교차검증 기준 없음(판정 보류) — 디스크를 만지지 않는 기본 주입 seam."""
    return kir._NO_REFERENCE_AXIS


def _ref(closes, *, latest="20260731", reason=None) -> kir.DailyCloseRef:
    return kir.DailyCloseRef(closes=tuple(closes), latest_date=latest, unknown_reason=reason)


def _quote_from(base: float, pct: float, *, code="0001", name="종합") -> kir.IndexQuote:
    """기준종가 ``base`` 대비 ``pct``% 인 행(행 자체는 내부 정합)."""
    current = base * (1.0 + pct / 100.0)
    return kir.IndexQuote(code=code, name=name, current=current,
                          change=current - base, change_pct=pct)


class TestChangePlausibilityGuard:
    """①일봉 캐시 교차검증 ②역대범위 상한 — 어느 쪽도 값을 고치거나 버리지 않는다(원값 보존)."""

    # ── ① 정상 범위 통과 ────────────────────────────────────────────────────────────
    def test_plausible_change_passes_both_guards(self) -> None:
        """장중 정상: 캐시 최신 종가(=직전 거래일)로 등락률이 재현되고 범위도 정상."""
        verdict = kir.check_change_plausibility(
            _quote_from(5593.56, 2.31), _ref((5593.56, 5663.24, 6023.66)),
        )
        assert verdict.suspect is False and verdict.reason is None
        assert verdict.cross_check == kir.CROSS_CHECK_PASS

    def test_off_session_base_shift_does_not_create_false_suspect(self) -> None:
        """마감 후에는 **그날 종가가 이미 캐시에 있어** 기준이 한 칸 밀린다.

        기준을 캐시 최신 하나로 찍으면 그 밀림이 곧 거짓 suspect 가 된다(첫 후보로는 0.00% 가
        나온다). 실측 코스닥 행(719.76 · +11.63%)이 정확히 그 형상이고, 범위 안이라 통과해야 한다.
        """
        verdict = kir.check_change_plausibility(
            kir.IndexQuote(code="", name="코스닥 종합", current=719.76,
                           change=74.98, change_pct=11.63),
            _ref(_REAL_KOSDAQ_CLOSES),
        )
        assert verdict.cross_check == kir.CROSS_CHECK_PASS
        assert verdict.suspect is False

    # ── ② 캐시 교차 괴리 → suspect ──────────────────────────────────────────────────
    def test_cross_check_mismatch_is_suspect(self) -> None:
        """최근 종가 어느 것으로도 재현되지 않는 등락률 = 기준(전일종가)이 다른 값이라는 증거."""
        verdict = kir.check_change_plausibility(
            kir.IndexQuote(code="0001", name="종합", current=6747.95,
                           change=231.68, change_pct=3.56),
            _ref(_REAL_KOSPI_CLOSES),
        )
        assert verdict.suspect is True
        assert verdict.cross_check == kir.CROSS_CHECK_FAIL
        assert "교차검증 실패" in verdict.reason
        assert "6595.45" in verdict.reason and "+3.56%" in verdict.reason   # 원값·기준 후보 보존

    # ── ③ ±12% 초과 → suspect(캐시 없음) ────────────────────────────────────────────
    def test_range_guard_fires_without_any_reference(self) -> None:
        """KOSPI200 처럼 일봉 캐시 축이 없는 행은 1차가 UNKNOWN 이어도 2차가 잡는다."""
        verdict = kir.check_change_plausibility(
            kir.IndexQuote(code="2001", name="KOSPI200", current=1046.81,
                           change=174.32, change_pct=19.98),
            kir._NO_REFERENCE_AXIS,
        )
        assert verdict.suspect is True
        assert verdict.cross_check == kir.CROSS_CHECK_UNKNOWN
        assert "역대 최대 일간 변동" in verdict.reason and "UNKNOWN" in verdict.reason

    def test_cross_check_pass_beats_the_range_prior_and_only_annotates(self) -> None:
        """실사고 행 그대로: 일봉 캐시가 재현하면(PASS) 범위를 넘어도 **보류하지 않는다**.

        직접 증거(완료봉 재현) > 크기 prior. 여기서 "검증 실패"를 띄우면 진짜 값을 가리는
        과검출이고(이 데이터 계열은 일간 ±5~11% 가 상시) 그것은 정직성 원칙의 역방향 위반이다.
        대신 주석으로 맥락을 주고, **같은 KIS 원천이라 독립 검증이 아니라는 한계**도 함께 밝힌다.
        """
        verdict = kir.check_change_plausibility(
            kir.IndexQuote(code="0001", name="종합", current=6595.45,
                           change=1001.89, change_pct=17.91),
            _ref(_REAL_KOSPI_CLOSES),
        )
        assert verdict.suspect is False and verdict.reason is None
        assert verdict.cross_check == kir.CROSS_CHECK_PASS
        assert verdict.note and "+17.91%" in verdict.note
        assert "재현" in verdict.note and "5593.56" in verdict.note
        assert "독립 검증은 아님" in verdict.note        # 같은 원천 한계를 숨기지 않는다

    def test_cross_check_fail_stays_suspect_even_when_also_out_of_range(self) -> None:
        """재현 불가 + 범위 초과 = 두 사유가 모두 남는다(강한 증거를 요약으로 지우지 않는다)."""
        verdict = kir.check_change_plausibility(
            kir.IndexQuote(code="0001", name="종합", current=6747.95,
                           change=1500.0, change_pct=28.5),
            _ref(_REAL_KOSPI_CLOSES),
        )
        assert verdict.suspect is True and verdict.note is None
        assert verdict.cross_check == kir.CROSS_CHECK_FAIL
        assert "교차검증 실패" in verdict.reason and "역대 최대 일간 변동" in verdict.reason

    def test_pass_within_range_carries_no_note(self) -> None:
        """정상 행에는 표식이 하나도 붙지 않는다(주석 남발 = 새로운 소음)."""
        verdict = kir.check_change_plausibility(
            _quote_from(5593.56, 2.31), _ref((5593.56, 5663.24, 6023.66)),
        )
        assert verdict.suspect is False and verdict.reason is None and verdict.note is None

    @pytest.mark.parametrize("over", [12.01, -12.01, 26.53])
    @pytest.mark.parametrize("under", [11.99, -11.99, 0.0])
    def test_range_threshold_is_the_documented_constant(self, over, under) -> None:
        """경계는 상수 그대로다 — 초과만 잡고 이하(역대 범위 안)는 통과시킨다."""
        assert kir.MAX_DAILY_MOVE_PCT == 12.0
        assert kir.check_change_plausibility(
            _quote_from(1000.0, over), kir._NO_REFERENCE_AXIS).suspect is True
        assert kir.check_change_plausibility(
            _quote_from(1000.0, under), kir._NO_REFERENCE_AXIS).suspect is False

    # ── ④ 캐시 부재/낡음 → 1차 UNKNOWN(거짓 PASS 금지) + 2차는 그대로 작동 ────────────
    def test_missing_cache_file_is_unknown_not_pass(self, tmp_path) -> None:
        ref = kir.daily_close_reference("KOSPI", tmp_path, now=_NOW)
        assert ref.closes == ()
        assert ref.unknown_reason and "교차검증 보류" in ref.unknown_reason
        # 기준이 없으면 정상 범위 값도 PASS 가 아니라 UNKNOWN 이다(모르는 것을 통과로 강등 금지).
        ok = kir.check_change_plausibility(_quote_from(1000.0, 1.5), ref)
        assert ok.suspect is False and ok.cross_check == kir.CROSS_CHECK_UNKNOWN
        # 그래도 2차는 작동한다.
        bad = kir.check_change_plausibility(_quote_from(1000.0, 17.91), ref)
        assert bad.suspect is True and "UNKNOWN" in bad.reason

    def test_stale_cache_is_unknown_not_a_wrong_baseline(self, tmp_path) -> None:
        """낡은 기준으로 낸 FAIL 은 거짓 고발이다 — 신선도 밖이면 판정을 보류한다."""
        from stockbot.markets.kr.market_context.krx_index_history import save_cache

        save_cache(tmp_path / "kospi_index_history.json",
                   {"20260601": [5900.0, 6100.0, 5800.0, 6000.0]}, idx_name="코스피")
        ref = kir.daily_close_reference("KOSPI", tmp_path, now=_NOW)
        assert ref.closes == () and ref.latest_date == "20260601"
        assert "낡음" in ref.unknown_reason

    def test_corrupt_cache_envelope_is_unknown(self, tmp_path) -> None:
        (tmp_path / "kospi_index_history.json").write_text('{"version": 99, "bars": {}}')
        ref = kir.daily_close_reference("KOSPI", tmp_path, now=_NOW)
        assert ref.closes == () and ref.unknown_reason

    def test_reference_reads_real_cache_shape_newest_first(self, tmp_path) -> None:
        """실제 캐시 형상(``{version, idx_name, bars:{YYYYMMDD:[o,h,l,c]}}``)에서 최신순 종가."""
        from stockbot.markets.kr.market_context.krx_index_history import save_cache

        save_cache(tmp_path / "kospi_index_history.json", {
            "20260728": [6400.27, 6413.57, 5992.91, 6023.66],
            "20260729": [6089.11, 6228.52, 5262.77, 5663.24],
            "20260730": [5681.77, 5976.82, 5547.41, 5593.56],
            "20260731": [5657.79, 6630.77, 5629.76, 6595.45],
            "20260801": None,                                    # 비거래일 마커
        }, idx_name="코스피")
        ref = kir.daily_close_reference("KOSPI", tmp_path, now=_NOW)
        assert ref.closes == _REAL_KOSPI_CLOSES     # 최신 3개·최신순
        assert ref.latest_date == "20260731" and ref.unknown_reason is None

    def test_reference_invariant_values_xor_reason(self, tmp_path) -> None:
        """불변식: 기준이 없으면 반드시 사유가 있다(조용한 빈 튜플 = 거짓 PASS 통로)."""
        for ref in (kir.daily_close_reference("KOSPI", tmp_path, now=_NOW),
                    kir.daily_close_reference("KOSDAQ", tmp_path, now=_NOW),
                    kir._NO_REFERENCE_AXIS):
            assert bool(ref.closes) == (ref.unknown_reason is None)

    # ── ⑤ suspect 행 스키마·사유 왕복 ───────────────────────────────────────────────
    def test_suspect_rows_stay_in_rows_with_raw_values(self) -> None:
        """suspect 행을 rows 에서 빼지 않는다 — 빼면 화면이 "원래 없는 데이터"로 읽고 원값도 잃는다."""
        snap = kir.IndexSnapshot(
            quotes=(kir.IndexQuote(code="0001", name="종합", current=6595.45,
                                   change=1001.89, change_pct=17.91),
                    kir.IndexQuote(code="0003", name="중형주", current=3676.74,
                                   change=178.73, change_pct=5.11)),
            fetched_at_utc="2026-08-02T20:16:50+00:00", source="kis", blank_reason=None,
        )
        out = kir.apply_plausibility(snap, lambda _q: kir._NO_REFERENCE_AXIS)

        assert len(out.quotes) == 2                      # 행 수 보존
        assert out.fetched_at_utc == snap.fetched_at_utc and out.blank_reason is None
        flagged, normal = out.quotes
        assert flagged.suspect is True and flagged.suspect_reason
        assert (flagged.current, flagged.change, flagged.change_pct) == (6595.45, 1001.89, 17.91)
        assert normal.suspect is False and normal.suspect_reason is None

    def test_apply_is_idempotent(self) -> None:
        """마지막 포착값을 다시 태워도 표식이 누적되거나 뒤집히지 않는다."""
        snap = kir.IndexSnapshot(
            quotes=(kir.IndexQuote(code="0001", name="종합", current=6595.45,
                                   change=1001.89, change_pct=17.91),),
            fetched_at_utc="2026-08-02T20:16:50+00:00", source="kis", blank_reason=None,
        )
        once = kir.apply_plausibility(snap, lambda _q: kir._NO_REFERENCE_AXIS)
        twice = kir.apply_plausibility(once, lambda _q: kir._NO_REFERENCE_AXIS)
        assert once.quotes == twice.quotes

    def test_blank_snapshot_is_untouched(self) -> None:
        blank = kir.IndexSnapshot(quotes=(), fetched_at_utc=None, source="kis",
                                  blank_reason="조회 실패")
        assert kir.apply_plausibility(blank, lambda _q: kir._NO_REFERENCE_AXIS) is blank

    # ── provider 배선: 시장별 기준을 옳게 고른다 ────────────────────────────────────
    def test_provider_cross_checks_only_the_kospi_composite_row(self) -> None:
        """일봉 캐시 축이 있는 행(코스피 종합)만 대조하고, KOSPI200 은 조회조차 하지 않는다."""
        asked: list[str] = []

        def reference(market: str) -> kir.DailyCloseRef:
            asked.append(market)
            return _ref(_REAL_KOSPI_CLOSES)

        provider = kir.KisIndexRealtimeProvider(
            object(),
            fetch_index=lambda _c: fetch_realtime_index(_StubClient(REALTIME_INDEX_PAYLOAD)),
            close_reference=reference,
        )
        rows = provider.get_index().quotes

        assert asked == ["KOSPI"]                     # 시장당 1회 · 축 없는 행은 조회 없음
        composite, kospi200 = rows
        assert composite.name == "종합" and composite.suspect is True   # 3.56% 는 캐시와 불일치
        assert "교차검증 실패" in composite.suspect_reason
        assert kospi200.name == "KOSPI200" and kospi200.suspect is False  # 3.96% · 축 없음·범위 내

    def test_provider_sectors_ask_kospi_reference_once_for_38_rows(self) -> None:
        asked: list[str] = []

        def reference(market: str) -> kir.DailyCloseRef:
            asked.append(market)
            return _ref(_REAL_KOSPI_CLOSES)

        provider = kir.KisIndexRealtimeProvider(
            object(),
            fetch_sectors=lambda _c: fetch_sector_quotes(_StubClient(SECTOR_PAYLOAD)),
            close_reference=reference,
        )
        rows = provider.get_sectors().quotes
        assert asked == ["KOSPI"]
        assert [r.name for r in rows] == ["종합", "대형주", "중형주"]
        assert rows[1].suspect is False               # 업종 행은 캐시 축 없음 + 범위 내

    def test_provider_kosdaq_uses_the_kosdaq_reference(self) -> None:
        asked: list[str] = []

        def reference(market: str) -> kir.DailyCloseRef:
            asked.append(market)
            return _ref(_REAL_KOSDAQ_CLOSES)

        snap = kir.IndexSnapshot(
            quotes=(kir.IndexQuote(code="", name="코스닥 종합", current=719.76,
                                   change=74.98, change_pct=11.63),),
            fetched_at_utc="2026-08-02T20:16:50+00:00", source="kis", blank_reason=None,
        )
        provider = kir.KisIndexRealtimeProvider(
            object(), fetch_kosdaq=lambda _c: snap, close_reference=reference,
        )
        row = provider.get_kosdaq_index().quotes[0]
        assert asked == ["KOSDAQ"]
        assert row.suspect is False                   # 캐시가 재현 + 범위 내(실측 행)

    def test_reference_failure_degrades_to_unknown_without_losing_the_quote(self) -> None:
        """가드는 값의 부속이다 — 기준 조회가 터져도 시세 행을 잃지 않고 판정만 보류한다."""
        def boom(_market: str) -> kir.DailyCloseRef:
            raise RuntimeError("cache blew up")

        snap = kir.IndexSnapshot(
            quotes=(kir.IndexQuote(code="0001", name="종합", current=6595.45,
                                   change=12.0, change_pct=0.18),),
            fetched_at_utc="2026-08-02T20:16:50+00:00", source="kis", blank_reason=None,
        )
        provider = kir.KisIndexRealtimeProvider(
            object(), fetch_index=lambda _c: snap, close_reference=boom,
        )
        row = provider.get_index().quotes[0]
        assert row.current == 6595.45 and row.suspect is False   # 값은 그대로·범위 내

    def test_provider_last_good_carries_the_verdict_of_its_observation(self) -> None:
        """재사용되는 마지막 포착값은 **관측 당시** 판정을 그대로 들고 다닌다(값·시각과 같은 취급)."""
        good = kir.IndexSnapshot(
            quotes=(kir.IndexQuote(code="0001", name="종합", current=6595.45,
                                   change=1001.89, change_pct=17.91),),
            fetched_at_utc="2026-08-02T20:16:50+00:00", source="kis", blank_reason=None,
        )
        blank = kir.IndexSnapshot(quotes=(), fetched_at_utc=None, source="kis",
                                  blank_reason="조회 실패")
        seq = [good, blank]
        provider = kir.KisIndexRealtimeProvider(
            object(), fetch_index=lambda _c: seq.pop(0), close_reference=_no_reference,
        )
        first = provider.get_index()
        second = provider.get_index()
        assert first.quotes[0].suspect is True
        assert second.quotes == first.quotes
        assert second.fetched_at_utc == "2026-08-02T20:16:50+00:00"
