"""KIS 실시간 지수·업종 provider 계약 테스트 (SH-8.12 그룹 C · 네트워크 0).

payload 픽스처는 2026-07-22 실응답 그대로다
(`scripts/probe_kis_krx_replacement.py --fields` 덤프 · 모듈 docstring 에 원문 기록).
핵심 계약 = **값과 관측시각(`fetched_at_utc`)이 항상 함께 간다**(owner 요구).
"""
from __future__ import annotations

import pytest
from trade.observe.providers.kis_index_realtime import (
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


import trade.observe.providers.kis_index_realtime as kir  # noqa: E402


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
        provider = kir.KisIndexRealtimeProvider(object(), fetch_kosdaq=lambda _c: seq.pop(0))
        first = provider.get_kosdaq_index()
        assert first.quotes[0].current == 753.34
        second = provider.get_kosdaq_index()
        assert second.quotes[0].current == 753.34
        assert second.fetched_at_utc == "2026-07-22T05:00:00+00:00"
