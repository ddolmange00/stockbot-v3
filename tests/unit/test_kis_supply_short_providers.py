"""KIS 수급·공매도 provider (SH-8.12 그룹 A) — 무네트워크(전부 mock).

fixture payload 는 2026-07-22 라이브 probe 실응답(005930)에서 필드명·값 형태를 그대로 딴 것이다
(`scripts/probe_kis_krx_replacement.py --fields`). 필드명을 지어내지 않는다.
"""
from __future__ import annotations

import math

import pytest
from trade.observe.providers.kis_supply_short_providers import (
    INVESTOR_PATH,
    INVESTOR_TR_ID,
    SHORT_SALE_PATH,
    SHORT_SALE_TR_ID,
    KisShortSaleVolumeProvider,
    KisSupplyFlowProvider,
    KisSupplyShortParseError,
    ShortSaleDay,
    fetch_kis_investor_flow,
    fetch_kis_short_sale,
    parse_kis_investor_flow,
    parse_kis_short_sale,
)
from trade.strategy.signals.enrich.flow import SupplyFlowProvider
from trade.strategy.signals.flow_signals.supply_flow import compute_supply_flow_signal


def _investor_row(date: str, frgn: str, orgn: str) -> dict[str, str]:
    """실응답 형태(문자열 값 + 미사용 필드 동반)."""
    return {
        "stck_bsop_date": date,
        "stck_clpr": "259000",
        "prdy_vrss": "15000",
        "prsn_ntby_qty": "-3654326",
        "frgn_ntby_qty": "1943936",
        "orgn_ntby_qty": "1823763",
        "prsn_ntby_tr_pbmn": "-940343",
        "frgn_ntby_tr_pbmn": frgn,
        "orgn_ntby_tr_pbmn": orgn,
    }


def _investor_payload(rows: list[dict[str, str]] | None = None) -> dict:
    """KIS inquire-investor envelope. output 은 NEWEST-FIRST(실측)."""
    if rows is None:
        rows = [
            _investor_row("20260721", "500751", "468826"),
            _investor_row("20260720", "283920", "-359076"),
            _investor_row("20260716", "-213962", "-1168341"),
        ]
    return {"rt_cd": "0", "msg1": "정상처리 되었습니다.", "output": rows}


def _short_row(date: str, ratio: str, qty: str) -> dict[str, str]:
    return {
        "stck_bsop_date": date,
        "stck_clpr": "259000",
        "acml_vol": "20386896",
        "ssts_cntg_qty": qty,
        "ssts_vol_rlim": ratio,
        "acml_ssts_cntg_qty": "3661054",
        "acml_ssts_cntg_qty_rlim": "2.63",
    }


def _short_payload(rows: list[dict[str, str]] | None = None) -> dict:
    if rows is None:
        rows = [
            _short_row("20260721", "2.28", "463986"),
            _short_row("20260720", "2.57", "688988"),
            _short_row("20260716", "4.68", "1262542"),
        ]
    return {
        "rt_cd": "0",
        "output1": {"stck_prpr": "259000", "acml_vol": "20386896"},
        "output2": rows,
    }


class _FakeClient:
    """client.query 스텁 — 호출 인자를 기록하고 고정 payload 를 돌려준다(네트워크 0)."""

    def __init__(self, payload: dict | Exception) -> None:
        self._payload = payload
        self.calls: list[dict] = []

    def query(self, *, tr_id: str, path: str, params: dict) -> dict:
        self.calls.append({"tr_id": tr_id, "path": path, "params": params})
        if isinstance(self._payload, Exception):
            raise self._payload
        return self._payload


# --- 파서 -------------------------------------------------------------------


def test_investor_parse_reverses_to_ascending_and_uses_net_value_fields():
    """NEWEST-FIRST 응답 → 오름차순(compute_supply_flow_signal 계약) + 순매수 *대금* 필드 사용."""
    days = parse_kis_investor_flow(_investor_payload())

    assert [d.date for d in days] == ["20260716", "20260720", "20260721"]
    # frgn_ntby_tr_pbmn(대금)이지 frgn_ntby_qty(수량 1943936)가 아니다 — KRX 어댑터와 의미 일치.
    assert days[-1].foreign_net == 500751.0
    assert days[-1].inst_net == 468826.0
    assert days[0].foreign_net == -213962.0


def test_investor_parse_feeds_supply_flow_signal_contract():
    """파서 산출이 실제 소비자(compute_supply_flow_signal)에서 기대대로 읽힌다."""
    rows = [
        _investor_row("20260721", "300", "300"),
        _investor_row("20260720", "200", "200"),
        _investor_row("20260716", "100", "100"),
    ]
    signal = compute_supply_flow_signal(parse_kis_investor_flow(_investor_payload(rows)))

    assert signal.combined_streak == 3
    assert signal.qualifies is True
    assert signal.data_as_of == "20260721"


def test_investor_parse_drops_rows_without_date_or_any_net():
    rows = [
        _investor_row("20260721", "500751", "468826"),
        {"stck_bsop_date": "", "frgn_ntby_tr_pbmn": "1", "orgn_ntby_tr_pbmn": "1"},
        {"stck_bsop_date": "20260720", "frgn_ntby_tr_pbmn": "", "orgn_ntby_tr_pbmn": ""},
    ]
    days = parse_kis_investor_flow(_investor_payload(rows))

    assert [d.date for d in days] == ["20260721"]


def test_investor_parse_keeps_partial_row_without_zero_coercion():
    """한쪽 net 만 결측이면 행을 살리되 NaN 으로 정직하게 둔다(0 강등 금지 — 원칙 D)."""
    rows = [{"stck_bsop_date": "20260721", "frgn_ntby_tr_pbmn": "500751", "orgn_ntby_tr_pbmn": ""}]
    days = parse_kis_investor_flow(_investor_payload(rows))

    assert days[0].foreign_net == 500751.0
    assert math.isnan(days[0].inst_net)


@pytest.mark.parametrize(
    "payload",
    [
        {"rt_cd": "0"},  # output 컨테이너 자체 부재
        {"rt_cd": "0", "output": {"stck_bsop_date": "20260721"}},  # list 아님
    ],
)
def test_investor_parse_fails_loud_on_envelope_drift(payload):
    with pytest.raises(KisSupplyShortParseError):
        parse_kis_investor_flow(payload)


def test_investor_parse_fails_loud_when_net_field_renamed():
    """전 행에서 필수 필드가 사라지면(필드명 변경/TR 교체) 조용한 빈 리스트가 아니라 예외."""
    rows = [{"stck_bsop_date": "20260721", "frgn_ntby_qty": "1943936"}]
    with pytest.raises(KisSupplyShortParseError, match="frgn_ntby_tr_pbmn"):
        parse_kis_investor_flow(_investor_payload(rows))


def test_investor_parse_empty_output_is_not_an_error():
    """빈 output 은 스키마 파손이 아니다 — 실패 계수는 provider 계층 몫."""
    assert parse_kis_investor_flow(_investor_payload([])) == []


def test_short_sale_parse_reads_output2_ascending():
    days = parse_kis_short_sale(_short_payload())

    assert [d.date for d in days] == ["20260716", "20260720", "20260721"]
    assert days[-1] == ShortSaleDay(
        date="20260721", short_volume_ratio_pct=2.28, short_volume_qty=463986.0
    )


def test_short_sale_parse_drops_row_without_ratio():
    rows = [_short_row("20260721", "2.28", "463986"), _short_row("20260720", "", "688988")]
    days = parse_kis_short_sale(_short_payload(rows))

    assert [d.date for d in days] == ["20260721"]


def test_short_sale_parse_fails_loud_on_missing_output2():
    with pytest.raises(KisSupplyShortParseError, match="output2"):
        parse_kis_short_sale({"rt_cd": "0", "output1": {}})


# --- fetch 래퍼 --------------------------------------------------------------


def test_fetch_investor_flow_sends_probe_verified_tr_and_clips_window():
    client = _FakeClient(_investor_payload())

    days = fetch_kis_investor_flow(client, "005930", "20260720", "20260721")

    assert client.calls[0]["tr_id"] == INVESTOR_TR_ID
    assert client.calls[0]["path"] == INVESTOR_PATH
    assert client.calls[0]["params"] == {
        "FID_COND_MRKT_DIV_CODE": "J",
        "FID_INPUT_ISCD": "005930",
    }
    # 이 TR 은 날짜 파라미터가 없어 30행을 통째로 준다 → 호출자 창으로 잘라 KRX 와 구간 일치.
    assert [d.date for d in days] == ["20260720", "20260721"]


def test_fetch_short_sale_sends_probe_verified_tr_with_date_window():
    client = _FakeClient(_short_payload())

    days = fetch_kis_short_sale(client, "005930", "20260720", "20260721")

    assert client.calls[0]["tr_id"] == SHORT_SALE_TR_ID
    assert client.calls[0]["path"] == SHORT_SALE_PATH
    assert client.calls[0]["params"]["FID_INPUT_DATE_1"] == "20260720"
    assert client.calls[0]["params"]["FID_INPUT_DATE_2"] == "20260721"
    assert [d.date for d in days] == ["20260720", "20260721"]


# --- provider ---------------------------------------------------------------


def test_kis_supply_provider_satisfies_supply_flow_seam(tmp_path):
    provider = KisSupplyFlowProvider(tmp_path / "supply", _FakeClient(_investor_payload()))

    assert isinstance(provider, SupplyFlowProvider)
    assert provider.get_investor_flows("005930", "20260721")


def test_kis_supply_provider_caches_within_scan(tmp_path):
    client = _FakeClient(_investor_payload())
    provider = KisSupplyFlowProvider(tmp_path / "supply", client)

    provider.get_investor_flows("005930", "20260721")
    provider.get_investor_flows("005930", "20260721")

    assert len(client.calls) == 1


def test_kis_supply_provider_writes_its_own_cache_prefix(tmp_path):
    """캐시 prefix 는 소스별로 분리돼 있다 — 같은 디렉터리를 다른 provider 와 공유해도 안전."""
    shared = tmp_path / "supply"
    KisSupplyFlowProvider(shared, _FakeClient(_investor_payload())).get_investor_flows(
        "005930", "20260721"
    )
    names = {p.name for p in shared.glob("*.json")}

    assert names == {"KR_supply_flow_kis_20260721.json"}


def test_kis_short_sale_provider_returns_short_sale_days(tmp_path):
    provider = KisShortSaleVolumeProvider(tmp_path / "short", _FakeClient(_short_payload()))

    days = provider.get_short_sale_days("005930", "20260721")

    assert all(isinstance(d, ShortSaleDay) for d in days)


def test_kis_short_sale_provider_is_not_a_short_interest_seam(tmp_path):
    """공매도 *거래* provider 를 *잔고* seam 으로 오배선하는 것을 구조적으로 막는다."""
    provider = KisShortSaleVolumeProvider(tmp_path / "short", _FakeClient(_short_payload()))

    assert not hasattr(provider, "get_short_balances")


# --- KIS 단일 소스 (RD-8.9: pykrx 폴백 삭제) ----------------------------------


def test_kis_supply_provider_is_the_only_source_and_reports_empty_honestly(tmp_path):
    """폴백이 없다 — KIS 가 비면 빈 결과 + breaker 계수(조용한 대체 소스 없음)."""
    provider = KisSupplyFlowProvider(
        tmp_path / "supply", _FakeClient(_investor_payload([])), max_consecutive_failures=1
    )

    assert provider.get_investor_flows("005930", "20260721") == []
    assert provider.had_systemic_failure is True
    assert provider.peek_investor_flows("005930", "20260721") is None


def test_kis_supply_peek_reports_kis_source_after_enrichment(tmp_path):
    provider = KisSupplyFlowProvider(tmp_path / "supply", _FakeClient(_investor_payload()))
    provider.get_investor_flows("005930", "20260721")

    peeked = provider.peek_investor_flows("005930", "20260721")

    assert peeked is not None
    rows, source = peeked
    assert source == "kis"
    assert {row.date for row in rows} == {"20260716", "20260720", "20260721"}
