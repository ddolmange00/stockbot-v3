"""KisStockStatusProvider — 거래상태 HARD-filter 라이브 provider 결정론 테스트 (R1).

네트워크 0: fake KIS 클라이언트(query) 주입. probe-verified 필드(iscd_stat_cls_code·
mrkt_warn_cls_code·sltr_yn·temp_stop_yn·mang_issu_cls_code)로 tradeable 판정 · fail-soft→None
(=호출자 통과) · list-or-dict output · systemic-failure 백스톱 · 거래일 캐시 검증.
"""
from __future__ import annotations

from stockbot.markets.kr.sources.kis_stock_status_provider import KisStockStatusProvider
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError


class _FakeClient:
    def __init__(self, payload=None, *, raise_exc=None):
        self._payload = payload
        self._raise = raise_exc
        self.calls = []

    def query(self, *, tr_id, path, params):
        self.calls.append((tr_id, path, params))
        if self._raise is not None:
            raise self._raise
        return self._payload


def _normal_output() -> dict:
    # 전부 정상(코드 '00', 플래그 'N') — probe 실측 baseline.
    return {
        "iscd_stat_cls_code": "00", "mrkt_warn_cls_code": "00", "sltr_yn": "N",
        "temp_stop_yn": "N", "mang_issu_cls_code": "N",
    }


def test_normal_stock_tradeable():
    prov = KisStockStatusProvider(_FakeClient({"output": _normal_output()}))
    st = prov.get_status("005930")
    assert st is not None and st.tradeable is True
    assert st.block_reasons == []


def test_halted_stock_not_tradeable():
    out = _normal_output()
    out["temp_stop_yn"] = "Y"  # 거래정지 전용 플래그
    st = KisStockStatusProvider(_FakeClient({"output": out})).get_status("000000")
    assert st is not None and st.tradeable is False
    assert any("거래정지" in r for r in st.block_reasons)


def test_management_stock_not_tradeable():
    out = _normal_output()
    out["mang_issu_cls_code"] = "Y"  # 관리종목 전용 플래그
    st = KisStockStatusProvider(_FakeClient({"output": out})).get_status("000000")
    assert st is not None and st.tradeable is False
    assert any("관리종목" in r for r in st.block_reasons)


def test_list_output_handled():
    # KIS가 output을 1-element 리스트로 감싸는 변형도 처리.
    st = KisStockStatusProvider(_FakeClient({"output": [_normal_output()]})).get_status("005930")
    assert st is not None and st.tradeable is True


def test_kis_error_fail_soft_to_none():
    # KisApiError / KisAuthError(첫 토큰 발급) → None(=상태불명 → 호출자 통과, 고recall).
    assert KisStockStatusProvider(_FakeClient(raise_exc=KisApiError("boom"))).get_status("X") is None
    assert KisStockStatusProvider(_FakeClient(raise_exc=KisAuthError("tok"))).get_status("X") is None


def test_malformed_envelope_none():
    assert KisStockStatusProvider(_FakeClient({"output": None})).get_status("X") is None


def test_systemic_failure_backstop():
    # 전수 실패(필터 무력화) → had_systemic_failure True (조용히 "never blocks" 방지).
    prov = KisStockStatusProvider(_FakeClient(raise_exc=KisApiError("boom")))
    prov.get_status("A")
    prov.get_status("B")
    assert prov.had_systemic_failure is True
    assert prov.failure_summary == "2/2"


def test_caches_per_symbol():
    fake = _FakeClient({"output": _normal_output()})
    prov = KisStockStatusProvider(fake)
    prov.get_status("005930")
    prov.get_status("005930")
    assert len(fake.calls) == 1  # 거래일 캐시 — 같은 종목 재조회 안 함


def test_uses_inquire_price_tr():
    fake = _FakeClient({"output": _normal_output()})
    KisStockStatusProvider(fake).get_status("005930")
    tr_id, path, params = fake.calls[0]
    assert tr_id == "FHKST01010100"
    assert path.endswith("/inquire-price")
    assert params["FID_INPUT_ISCD"] == "005930"


def test_schema_drift_dict_without_status_keys_is_unusable():
    # output이 dict이지만 상태 키가 전무(필드 rename/엔드포인트 오류) → unusable(None), 백스톱 트립.
    # parse_kis_status로 넘기면 classify_status가 전부 '정상'으로 fail-open(거래정지 통과)하는 걸 방지.
    fake = _FakeClient({"output": {"stck_prpr": "70000", "stck_oprc": "69000"}})  # 가격뿐, 상태키 0
    prov = KisStockStatusProvider(fake)
    assert prov.get_status("X") is None
    assert prov.had_systemic_failure is True  # 1/1 unusable → 백스톱(필터 무력화 표면화)
