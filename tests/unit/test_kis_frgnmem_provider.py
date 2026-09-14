"""KisForeignMemberProvider — frgnmem-pchs-trend(FHKST644400C0) 라이브 provider 결정론 테스트.

네트워크 0: fake KIS 클라이언트(query) 주입. probe-verified 필드(frgn_ntby_qty_icdc·glob_ntby_qty·
bsop_hour)로 newest→oldest 파싱·fail-soft·honest-None·systemic-failure backstop·캡 검증.
"""
from __future__ import annotations

import pytest

from stockbot.markets.kr.sources.kis_frgnmem_provider import KisForeignMemberProvider
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError
from stockbot.strategies.signals.flow_signals.foreign_member_trend import (
    compute_foreign_member_trend,
)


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


def _rows(n: int = 5, icdc: float = 100.0, cum: float = 500.0):
    # KIS returns strings, newest→oldest.
    return [
        {"bsop_hour": f"09{i:02d}00", "frgn_ntby_qty_icdc": str(icdc), "glob_ntby_qty": str(cum)}
        for i in range(n)
    ]


def test_parses_newest_first_and_sends_v2_params():
    prov = KisForeignMemberProvider(_FakeClient({"output": _rows()}))
    samples = prov.get_foreign_member_samples("005930")
    assert samples is not None and len(samples) == 5
    assert samples[0].foreign_net_icdc == 100.0
    assert samples[0].cumulative_net_qty == 500.0
    tr, path, params = prov._client.calls[0]
    assert tr == "FHKST644400C0"
    assert "frgnmem-pchs-trend" in path
    assert params["FID_INPUT_ISCD_2"] == "99999"  # 외국계 전체 (V2 parity)
    assert params["FID_COND_MRKT_DIV_CODE"] == "J"
    # end-to-end into the pure signal
    sig = compute_foreign_member_trend(samples)
    assert sig is not None and sig.accumulating is True


def test_empty_output_is_none_and_trips_systemic_backstop():
    # after-hours: rt_cd=0 but output empty -> None + unusable counted.
    prov = KisForeignMemberProvider(_FakeClient({"output": []}))
    assert prov.get_foreign_member_samples("005930") is None
    assert prov.had_systemic_failure is True
    assert prov.failure_summary == "1/1"


def test_non_list_output_is_none():
    prov = KisForeignMemberProvider(_FakeClient({"output": {"frgn_ntby_qty_icdc": "5"}}))
    assert prov.get_foreign_member_samples("005930") is None


def test_api_error_is_fail_soft_none():
    prov = KisForeignMemberProvider(_FakeClient(raise_exc=KisApiError("boom", rt_cd="1")))
    assert prov.get_foreign_member_samples("005930") is None
    assert prov.had_systemic_failure is True


def test_auth_error_is_fail_soft_none():
    prov = KisForeignMemberProvider(_FakeClient(raise_exc=KisAuthError("token fail")))
    assert prov.get_foreign_member_samples("005930") is None


def test_non_kis_exception_propagates():
    prov = KisForeignMemberProvider(_FakeClient(raise_exc=ValueError("wiring bug")))
    with pytest.raises(ValueError):
        prov.get_foreign_member_samples("005930")


def test_caps_samples_at_max():
    prov = KisForeignMemberProvider(_FakeClient({"output": _rows(n=50)}))
    samples = prov.get_foreign_member_samples("005930")
    assert samples is not None and len(samples) == 30  # _MAX_SAMPLES


def test_systemic_backstop_clear_when_one_usable():
    prov = KisForeignMemberProvider(_FakeClient({"output": _rows()}))
    prov.get_foreign_member_samples("005930")
    assert prov.had_systemic_failure is False


def test_missing_core_field_drops_row_not_fabricate_zero():
    # Codex MAJOR: schema drift — rows lack the CORE field frgn_ntby_qty_icdc → dropped (not coerced
    # to 0.0). All-drift → empty → None + systemic-failure (a data outage must not read as "neutral").
    rows = [{"bsop_hour": "090000", "glob_ntby_qty": "100"} for _ in range(5)]
    prov = KisForeignMemberProvider(_FakeClient({"output": rows}))
    assert prov.get_foreign_member_samples("005930") is None
    assert prov.had_systemic_failure is True


def test_genuine_zero_delta_is_kept_not_dropped():
    # frgn_ntby_qty_icdc="0" is a VALID zero (no net change), not a missing field → kept (data present).
    rows = [
        {"bsop_hour": f"09{i:02d}00", "frgn_ntby_qty_icdc": "0", "glob_ntby_qty": "100"}
        for i in range(5)
    ]
    prov = KisForeignMemberProvider(_FakeClient({"output": rows}))
    samples = prov.get_foreign_member_samples("005930")
    assert samples is not None and len(samples) == 5
    assert samples[0].foreign_net_icdc == 0.0
    assert prov.had_systemic_failure is False
