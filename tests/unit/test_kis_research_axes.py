"""리포트 심화 3축 KIS 어댑터 — 무네트워크 파서·폴백 테스트.

fixture 는 전부 ``scripts/probe_kis_research_axes.py`` 2026-08-02 실응답(005930) 발췌다.
지어낸 스키마로 파서를 통과시키면 실배선에서만 조용히 빈 섹션이 된다.
"""
from __future__ import annotations

import pytest

from stockbot.markets.kr.sources.kis_research_axes import (
    INVESTOR_DAILY_TR_ID,
    fetch_consensus_opinions,
    fetch_investor_flow_rows,
    fetch_loan_balances,
    fetch_short_sale_rows,
    merge_consensus_opinions,
    parse_consensus_opinions,
    parse_investor_daily,
    parse_investor_simple,
    parse_loan_balances,
    parse_short_sale_rows,
)
from stockbot.markets.kr.sources.kis_supply_short_providers import (
    INVESTOR_TR_ID,
    SHORT_SALE_TR_ID,
    KisSupplyShortParseError,
)

_OPINION_ROW = {
    "stck_bsop_date": "20260731", "invt_opnn": "BUY", "invt_opnn_cls_code": "2",
    "rgbf_invt_opnn": "BUY", "rgbf_invt_opnn_cls_code": "3", "mbcr_name": "삼성",
    "hts_goal_prc": "400000", "stck_prdy_clpr": "207000", "stck_nday_esdg": "-193000",
    "nday_dprt": "-48.25", "stft_esdg": "-137500", "dprt": "-34.38",
}
_INVESTOR_DAILY_ROW = {
    "stck_bsop_date": "20260731", "stck_clpr": "262500", "acml_vol": "58478873",
    "acml_tr_pbmn": "14924241538350", "frgn_ntby_qty": "8359011",
    "frgn_ntby_tr_pbmn": "2099936", "frgn_reg_ntby_qty": "8413406",
    "frgn_reg_ntby_pbmn": "2113789", "frgn_nreg_ntby_qty": "-54395",
    "frgn_nreg_ntby_pbmn": "-13852", "prsn_ntby_qty": "-11681307",
    "prsn_ntby_tr_pbmn": "-2958633", "orgn_ntby_qty": "3618959",
    "orgn_ntby_tr_pbmn": "935049", "scrt_ntby_qty": "408359", "scrt_ntby_tr_pbmn": "116000",
    "ivtr_ntby_qty": "1695857", "ivtr_ntby_tr_pbmn": "442896",
    "pe_fund_ntby_vol": "1324322", "pe_fund_ntby_tr_pbmn": "332808",
    "bank_ntby_qty": "48611", "bank_ntby_tr_pbmn": "12379", "insu_ntby_qty": "-166369",
    "insu_ntby_tr_pbmn": "-42816", "mrbn_ntby_qty": "11738", "mrbn_ntby_tr_pbmn": "2923",
    "fund_ntby_qty": "296441", "fund_ntby_tr_pbmn": "70860",
    "etc_corp_ntby_vol": "-296663", "etc_corp_ntby_tr_pbmn": "-76352",
    "etc_orgt_ntby_vol": "0", "etc_orgt_ntby_tr_pbmn": "0",
}
_SHORT_SALE_ROW = {
    "stck_bsop_date": "20260731", "stck_clpr": "262500", "acml_vol": "58478873",
    "ssts_cntg_qty": "1700722", "ssts_vol_rlim": "2.91", "acml_ssts_cntg_qty": "43136423",
    "acml_ssts_cntg_qty_rlim": "3.27", "acml_tr_pbmn": "14924241538350",
    "ssts_tr_pbmn": "428959384500", "ssts_tr_pbmn_rlim": "2.87",
    "acml_ssts_tr_pbmn": "12866665980890", "acml_ssts_tr_pbmn_rlim": "3.30",
    "stck_oprc": "257000", "stck_hgpr": "267000", "stck_lwpr": "243000",
    "avrg_prc": "252221",
}
_LOAN_ROW = {
    "bsop_date": "20260731", "stck_prpr": "262500.00", "prdy_vrss_sign": "2",
    "prdy_vrss": "55500.00", "prdy_ctrt": "26.81", "acml_vol": "58478873",
    "new_stcn": "5241643", "rdmp_stcn": "936771", "prdy_rmnd_vrss": "4304872",
    "rmnd_stcn": "94663584", "rmnd_amt": "24849190",
}


class _FakeClient:
    """query 를 경로별 응답표로 답하는 스텁. 호출 순서·파라미터를 그대로 기록한다."""

    def __init__(self, responses: dict[str, object]) -> None:
        self._responses = responses
        self.calls: list[tuple[str, dict[str, str]]] = []

    def query(self, *, tr_id: str, path: str, params: dict[str, str]):
        self.calls.append((tr_id, dict(params)))
        response = self._responses.get(tr_id)
        if isinstance(response, Exception):
            raise response
        if response is None:
            raise AssertionError(f"unexpected tr_id {tr_id}")
        return response


def test_consensus_parser_maps_probe_fields_and_marks_maintained() -> None:
    rows = parse_consensus_opinions({"output": [_OPINION_ROW]}, source_tr="FHKST663300C0")

    assert len(rows) == 1
    row = rows[0]
    assert row.date == "2026-07-31" and row.firm == "삼성"
    assert row.opinion == "BUY" and row.prior_opinion == "BUY"
    # 같은 행에서 코드가 2/3 로 갈렸다 — 문자열이 같으므로 유지로 판정하고 방향은 만들지 않는다.
    assert row.change == "MAINTAINED"
    assert row.opinion_code == "2" and row.prior_opinion_code == "3"
    assert row.target_price == 400_000.0 and row.close_price == 207_000.0
    assert row.divergence_pct == -34.38 and row.nday_divergence_pct == -48.25
    assert row.source_tr == "FHKST663300C0"


def test_consensus_parser_drops_identityless_rows_and_zero_targets() -> None:
    payload = {"output": [
        {**_OPINION_ROW, "mbcr_name": "  "},
        {**_OPINION_ROW, "stck_bsop_date": ""},
        {**_OPINION_ROW, "mbcr_name": "신규증권", "hts_goal_prc": "0",
         "rgbf_invt_opnn": "", "invt_opnn": "중립"},
    ]}

    rows = parse_consensus_opinions(payload, source_tr="FHKST663300C0")

    assert [row.firm for row in rows] == ["신규증권"]
    assert rows[0].target_price is None  # 0원 목표가는 "미제시"이지 0 이 아니다
    assert rows[0].change == "NEW"


def test_consensus_parser_fails_loud_on_schema_drift() -> None:
    with pytest.raises(KisSupplyShortParseError, match="missing 'output'"):
        parse_consensus_opinions({"output1": []}, source_tr="FHKST663300C0")
    with pytest.raises(KisSupplyShortParseError, match="mbcr_name"):
        parse_consensus_opinions(
            {"output": [{"stck_bsop_date": "20260731", "invt_opnn": "BUY"}]},
            source_tr="FHKST663300C0",
        )


def test_merge_consensus_folds_the_same_opinion_from_two_trs() -> None:
    primary = parse_consensus_opinions({"output": [_OPINION_ROW]}, source_tr="FHKST663300C0")
    secondary = parse_consensus_opinions(
        {"output": [{k: v for k, v in _OPINION_ROW.items() if k != "nday_dprt"}]},
        source_tr="FHKST663400C0",
    )

    merged = merge_consensus_opinions(primary, secondary)

    assert len(merged) == 1
    # 두 TR 이 같은 원장을 준다 — 이으면 100행이 200행이 되어 컨센서스가 부풀고, 필드가 더
    # 채워진 쪽(nday_dprt 보유)을 남겨야 정보가 사라지지 않는다.
    assert merged[0].nday_divergence_pct == -48.25


def test_investor_daily_parser_decomposes_institutions_and_unifies_units() -> None:
    rows = parse_investor_daily({"output2": [_INVESTOR_DAILY_ROW]})

    assert len(rows) == 1
    row = rows[0]
    assert row.date == "2026-07-31" and row.close == 262_500.0
    assert row.foreign_registered_net_qty == 8_413_406.0
    assert row.foreign_unregistered_net_qty == -54_395.0
    assert row.investment_trust_net_value == 442_896.0
    assert row.pension_net_qty == 296_441.0
    assert row.private_fund_net_qty == 1_324_322.0  # _ntby_vol 키(다른 축과 이름이 다르다)
    assert row.other_corporation_net_value == -76_352.0
    # acml_tr_pbmn(원) -> 백만원. 순매수 대금과 단위가 섞이면 비율이 백만배 틀린다.
    assert row.trade_value == 14_924_241.53835


def test_investor_daily_parser_keeps_missing_axes_as_none() -> None:
    thin = {k: v for k, v in _INVESTOR_DAILY_ROW.items() if not k.startswith(("ivtr", "fund"))}

    row = parse_investor_daily({"output2": [thin]})[0]

    assert row.investment_trust_net_qty is None and row.pension_net_qty is None
    assert row.foreign_net_qty == 8_359_011.0


def test_investor_simple_parser_fills_only_three_classes() -> None:
    payload = {"output": [{
        "stck_bsop_date": "20260721", "stck_clpr": "259000",
        "frgn_ntby_qty": "1943936", "orgn_ntby_qty": "1823763",
        "frgn_ntby_tr_pbmn": "500751", "orgn_ntby_tr_pbmn": "468826",
        "prsn_ntby_qty": "-3654326", "prsn_ntby_tr_pbmn": "-969577",
    }]}

    row = parse_investor_simple(payload)[0]

    assert row.foreign_net_value == 500_751.0 and row.individual_net_qty == -3_654_326.0
    assert row.investment_trust_net_qty is None and row.pension_net_value is None


def test_short_sale_parser_projects_every_report_field() -> None:
    row = parse_short_sale_rows({"output2": [_SHORT_SALE_ROW]})[0]

    assert row.date == "2026-07-31"
    assert row.short_qty == 1_700_722.0 and row.short_volume_ratio_pct == 2.91
    assert row.short_value == 428_959_384_500.0 and row.short_value_ratio_pct == 2.87
    assert row.short_avg_price == 252_221.0
    assert row.accum_short_qty == 43_136_423.0 and row.accum_short_ratio_pct == 3.27


def test_loan_parser_reads_bsop_date_and_drops_balanceless_rows() -> None:
    rows = parse_loan_balances({"output1": [_LOAN_ROW, {**_LOAN_ROW, "rmnd_stcn": ""}]})

    assert len(rows) == 1
    row = rows[0]
    assert row.date == "2026-07-31" and row.balance_qty == 94_663_584.0
    assert row.new_qty == 5_241_643.0 and row.redeem_qty == 936_771.0
    assert row.balance_change_qty == 4_304_872.0 and row.balance_value == 24_849_190.0
    assert row.close == 262_500.0


def test_investor_flow_falls_back_to_three_classes_when_decomposition_fails() -> None:
    client = _FakeClient({
        INVESTOR_DAILY_TR_ID: RuntimeError("KIS rt_cd=2 msg_cd=OPSQ2001"),
        INVESTOR_TR_ID: {"output": [{
            "stck_bsop_date": "20260731", "frgn_ntby_tr_pbmn": "500751",
            "orgn_ntby_tr_pbmn": "468826", "frgn_ntby_qty": "1943936",
            "orgn_ntby_qty": "1823763",
        }]},
    })

    rows, source, decomposed = fetch_investor_flow_rows(client, "005930", "20260802")

    assert source == INVESTOR_TR_ID and decomposed is False
    assert rows[0].foreign_net_value == 500_751.0
    assert rows[0].investment_trust_net_qty is None


def test_investor_flow_prefers_the_decomposed_tr_without_a_fallback_call() -> None:
    client = _FakeClient({INVESTOR_DAILY_TR_ID: {"output2": [_INVESTOR_DAILY_ROW]}})

    rows, source, decomposed = fetch_investor_flow_rows(client, "005930", "20260731")

    assert source == INVESTOR_DAILY_TR_ID and decomposed is True
    assert [tr for tr, _ in client.calls] == [INVESTOR_DAILY_TR_ID]
    assert client.calls[0][1]["FID_INPUT_DATE_1"] == "20260731"
    assert rows[0].securities_net_qty == 408_359.0


def test_consensus_enrichment_failure_keeps_the_primary_ledger() -> None:
    client = _FakeClient({
        "FHKST663300C0": {"output": [_OPINION_ROW]},
        "FHKST663400C0": RuntimeError("KIS rate limited"),
    })

    opinions, sources, cap_reached = fetch_consensus_opinions(
        client, "005930", "20250802", "20260802"
    )

    assert len(opinions) == 1 and sources == ("FHKST663300C0",)
    assert cap_reached is False


def test_consensus_reports_the_page_cap_so_truncation_is_not_hidden() -> None:
    rows = [
        {**_OPINION_ROW, "mbcr_name": f"증권{index}"}
        for index in range(100)
    ]
    client = _FakeClient({
        "FHKST663300C0": {"output": rows},
        "FHKST663400C0": {"output": []},
    })

    _, _, cap_reached = fetch_consensus_opinions(client, "005930", "20250802", "20260802")

    assert cap_reached is True


def test_loan_fetch_clips_rows_outside_the_requested_window() -> None:
    client = _FakeClient({"HHPST074500C0": {"output1": [
        _LOAN_ROW, {**_LOAN_ROW, "bsop_date": "20250101"},
    ]}})

    rows = fetch_loan_balances(client, "005930", "20260603", "20260802")

    assert [row.date for row in rows] == ["2026-07-31"]
    assert client.calls[0][1]["MRKT_DIV_CLS_CODE"] == "3"


def test_short_sale_fetch_reuses_the_scanner_tr_constants_and_clips_the_window() -> None:
    client = _FakeClient({SHORT_SALE_TR_ID: {"output2": [
        _SHORT_SALE_ROW, {**_SHORT_SALE_ROW, "stck_bsop_date": "20250101"},
    ]}})

    rows = fetch_short_sale_rows(client, "005930", "20260603", "20260802")

    assert [row.date for row in rows] == ["2026-07-31"]
    tr_id, params = client.calls[0]
    assert tr_id == SHORT_SALE_TR_ID  # 스캐너와 같은 TR 상수(정의 두 벌 금지)
    assert params["FID_INPUT_DATE_1"] == "20260603"
