"""DART 지배구조·자본거래 이벤트 파서 — 무네트워크 결정론 테스트.

fixture 는 전부 2026-08-02 라이브 probe(``scripts/probe_dart_governance.py``) 응답의 발췌다.
이 축의 함정은 **날짜 포맷이 API 마다 다르다**는 것이라(YYYY-MM-DD / rcept_dt 부재 / 한글 표기)
그 세 경로를 각각 태운다.
"""
from __future__ import annotations

import pytest
from trade.observe.providers.dart_client import DartApiError
from trade.observe.providers.dart_governance_events import (
    load_governance_events,
    parse_convertible_bonds,
    parse_insider_trades,
    parse_major_holder_changes,
    parse_rights_offerings,
    parse_treasury_acquisitions,
    parse_treasury_disposals,
    parse_warrant_bonds,
)

_INSIDER = {"status": "000", "list": [
    {
        "rcept_no": "20240807000304", "rcept_dt": "2024-08-07", "corp_code": "00126380",
        "corp_name": "삼성전자", "repror": "정용준", "isu_exctv_rgist_at": "비등기임원",
        "isu_exctv_ofcps": "부사장", "isu_main_shrholdr": "-",
        "sp_stock_lmp_cnt": "2,000", "sp_stock_lmp_irds_cnt": "1,000",
        "sp_stock_lmp_rate": "0", "sp_stock_lmp_irds_rate": "0",
    },
    {
        "rcept_no": "20260731000755", "rcept_dt": "2026-07-31", "corp_code": "00126380",
        "corp_name": "삼성전자", "repror": "노태문", "isu_exctv_rgist_at": "등기임원",
        "isu_exctv_ofcps": "대표사장", "isu_main_shrholdr": "-",
        "sp_stock_lmp_cnt": "124,280", "sp_stock_lmp_irds_cnt": "3,045",
        "sp_stock_lmp_rate": "0.00", "sp_stock_lmp_irds_rate": "0.00",
    },
]}
_MAJOR = {"status": "000", "list": [{
    "rcept_no": "20260731000779", "rcept_dt": "2026-07-31", "corp_code": "00126380",
    "corp_name": "삼성전자", "report_tp": "일반", "repror": "삼성물산",
    "stkqy": "1,151,275,799", "stkqy_irds": "-99,646", "stkrt": "19.69",
    "stkrt_irds": "-0.00", "ctr_stkqy": "39,580,000", "ctr_stkrt": "0.68",
    "report_resn": "- 보유주식수 변동\n- 보유주식등에 관한 계약의 변경",
}]}
_TREASURY_ACQUIRE = {"status": "000", "list": [{
    "rcept_no": "20260129000003", "corp_cls": "Y", "corp_code": "00126380",
    "corp_name": "삼성전자", "aqpln_stk_ostk": "22,000,000", "aqpln_stk_estk": "-",
    "aqpln_prc_ostk": "3,572,800,000,000", "aqpln_prc_estk": "-",
    "aqexpd_bgd": "2026년 01월 30일", "aqexpd_edd": "2026년 04월 29일",
    "aq_pp": "임직원 주식보상", "aq_mth": "유가증권시장을 통한 장내 매수",
    "aq_dd": "2026년 01월 28일",
}]}
_TREASURY_DISPOSE = {"status": "000", "list": [{
    "rcept_no": "20250725000794", "corp_code": "00126380", "corp_name": "삼성전자",
    "dppln_stk_ostk": "779,315", "dppln_stk_estk": "-",
    "dppln_prc_ostk": "51,356,858,500", "dppln_prc_estk": "-",
    "dpprpd_bgd": "2025년 07월 28일", "dpprpd_edd": "2025년 07월 28일",
    "dp_pp": "임원 등 성과급의 자기주식 지급", "dp_m_mkt": "-", "dp_m_ovtm": "-",
    "dp_m_otc": "-", "dp_m_etc": "779,315", "dp_dd": "2025년 07월 25일",
}]}
_CONVERTIBLE = {"status": "000", "list": [{
    "rcept_no": "20240502000387", "corp_cls": "K", "corp_code": "01208849",
    "corp_name": "나인테크", "bddd": "2024년 05월 02일", "bd_fta": "10,000,000,000",
    "bd_knd": "무기명식 이권부 무보증 사모 전환사채", "bdis_mthn": "사모",
    "cv_prc": "2,981", "cvisstk_cnt": "3,354,579", "cvisstk_tisstk_vs": "7.13",
    "act_mktprcfl_cvprc_lwtrsprc": "2,087", "fdpp_op": "10,000,000,000",
    "fdpp_fclt": "-", "fdpp_bsninh": "-", "fdpp_dtrp": "-", "fdpp_ocsa": "-",
    "fdpp_etc": "-",
}]}
_WARRANT = {"status": "000", "list": [{
    "rcept_no": "20210726000305", "corp_cls": "K", "corp_code": "00131504",
    "corp_name": "서한", "bddd": "2021년 07월 26일", "bd_fta": "15,000,000,000",
    "bd_knd": "무기명식 무보증 비분리형 사모 신주인수권부사채", "bdis_mthn": "사모",
    "ex_prc": "2,436", "nstk_isstk_cnt": "6,157,635", "nstk_isstk_tisstk_vs": "5.75",
    "act_mktprcfl_cvprc_lwtrsprc": "1,706", "bdwt_div_atn": "비분리",
    "fdpp_op": "15,000,000,000", "fdpp_fclt": "-", "fdpp_bsninh": "-",
    "fdpp_dtrp": "-", "fdpp_ocsa": "-", "fdpp_etc": "-",
}]}
_RIGHTS = {"status": "000", "list": [{
    "rcept_no": "20250225003127", "corp_cls": "K", "corp_code": "01208849",
    "corp_name": "나인테크", "nstk_ostk_cnt": "1,377,410", "nstk_estk_cnt": "-",
    "fv_ps": "100", "bfic_tisstk_ostk": "43,664,104", "bfic_tisstk_estk": "3,259,973",
    "fdpp_op": "3,999,998,640", "ic_mthn": "제3자배정증자", "ssl_at": "N",
    "fdpp_fclt": "-", "fdpp_bsninh": "-", "fdpp_dtrp": "-", "fdpp_ocsa": "-",
    "fdpp_etc": "-",
}]}
_NO_DATA = {"status": "013", "message": "조회된 데이타가 없습니다."}


def test_insider_rows_keep_the_hyphenated_receipt_date_and_sort_newest_first():
    rows = parse_insider_trades(_INSIDER)

    assert [row.filed_date for row in rows] == ["2026-07-31", "2024-08-07"]
    assert rows[0].reporter == "노태문"
    assert rows[0].officer_role == "대표사장"
    assert rows[0].registration == "등기임원"
    assert rows[0].major_shareholder is None      # "-" 는 값 없음이지 문자열이 아니다
    assert rows[0].shares_after == 124_280.0
    assert rows[0].shares_change == 3_045.0
    assert rows[0].ownership_pct == 0.0


def test_insider_limit_keeps_the_newest_rows():
    assert [row.filed_date for row in parse_insider_trades(_INSIDER, limit=1)] == [
        "2026-07-31"
    ]


def test_major_holder_rows_are_hyphenated_and_preserve_negative_changes():
    rows = parse_major_holder_changes(_MAJOR)

    assert rows[0].filed_date == "2026-07-31"     # 조사 메모의 'YYYYMMDD' 서술을 실측이 정정
    assert rows[0].shares == 1_151_275_799.0
    assert rows[0].shares_change == -99_646.0
    assert rows[0].holding_pct == 19.69
    assert "보유주식수 변동" in rows[0].reason


def test_treasury_rows_derive_the_filing_date_from_the_receipt_number():
    acquisitions = parse_treasury_acquisitions(_TREASURY_ACQUIRE)
    disposals = parse_treasury_disposals(_TREASURY_DISPOSE)

    acquire = acquisitions[0]
    assert acquire.kind == "ACQUISITION"
    assert acquire.filed_date == "2026-01-29"     # rcept_dt 필드가 없다 → rcept_no[:8]
    assert acquire.decided_date == "2026-01-28"   # "2026년 01월 28일" 한글 표기
    assert acquire.period_start == "2026-01-30"
    assert acquire.common_shares == 22_000_000.0
    assert acquire.preferred_shares is None
    assert acquire.amount_krw == 3_572_800_000_000.0

    dispose = disposals[0]
    assert dispose.kind == "DISPOSAL"
    assert dispose.filed_date == "2025-07-25"
    assert dispose.method == "기타처분"           # 수량이 실린 열만 처분 경로로 읽는다
    assert dispose.amount_krw == 51_356_858_500.0


def test_convertible_bond_carries_the_refix_floor_as_a_dilution_risk():
    event = parse_convertible_bonds(_CONVERTIBLE)[0]

    assert event.kind == "CONVERTIBLE_BOND"
    assert event.filed_date == "2024-05-02"
    assert event.conversion_price == 2_981.0
    assert event.new_shares == 3_354_579.0
    assert event.shares_vs_total_pct == 7.13
    assert event.refix is True and event.refix_floor_price == 2_087.0
    assert event.face_amount_krw == 10_000_000_000.0
    assert event.funding_purpose == "운영자금 10,000,000,000"


def test_warrant_bond_reads_the_exercise_price_and_keeps_the_separable_flag():
    event = parse_warrant_bonds(_WARRANT)[0]

    assert event.kind == "WARRANT_BOND"
    assert event.conversion_price == 2_436.0      # CB 의 cv_prc 가 아니라 ex_prc
    assert event.new_shares == 6_157_635.0
    assert event.shares_vs_total_pct == 5.75
    assert "비분리" in event.security_kind


def test_rights_offering_has_no_issue_price_and_derives_the_dilution_ratio():
    event = parse_rights_offerings(_RIGHTS)[0]

    assert event.kind == "RIGHTS_OFFERING"
    assert event.conversion_price is None         # 응답에 발행가액이 없다(액면가 fv_ps 뿐)
    assert event.new_shares == 1_377_410.0
    assert event.shares_vs_total_pct == pytest.approx(
        1_377_410 / (43_664_104 + 3_259_973) * 100
    )
    assert event.refix is False
    assert event.issue_method == "제3자배정증자"


def test_no_data_status_is_an_empty_axis_not_an_error():
    assert parse_convertible_bonds(_NO_DATA) == []


def test_api_error_status_is_not_neutralised_into_no_events():
    with pytest.raises(DartApiError):
        parse_insider_trades({"status": "020", "message": "일일 한도 초과"})


def _fixture_get_json(url: str, params: dict[str, str]) -> dict:
    payloads = {
        "elestock.json": _INSIDER,
        "majorstock.json": _MAJOR,
        "tsstkAqDecsn.json": _TREASURY_ACQUIRE,
        "tsstkDpDecsn.json": _TREASURY_DISPOSE,
        "cvbdIsDecsn.json": _CONVERTIBLE,
        "bdwtIsDecsn.json": _WARRANT,
        "piicDecsn.json": _RIGHTS,
    }
    for name, payload in payloads.items():
        if url.endswith(name):
            return payload
    raise AssertionError(url)


def test_load_governance_events_makes_seven_calls_and_merges_the_axes(tmp_path):
    urls: list[str] = []

    def get_json(url: str, params: dict[str, str]) -> dict:
        urls.append(url.rsplit("/", 1)[-1])
        return _fixture_get_json(url, params)

    load = load_governance_events(
        get_json, "secret", "00126380",
        bgn_de="20230801", end_de="20260802", cache_dir=tmp_path,
    )

    assert load.call_count == 7 and len(urls) == 7
    assert len(load.insider_trades) == 2
    assert len(load.major_holders) == 1
    assert len(load.treasury_events) == 2       # 취득 + 처분
    assert len(load.dilution_events) == 3       # CB + BW + 유증
    assert load.blank_reasons == ()             # 네 축 모두 행이 있다
    assert len(load.sources) == 7

    urls.clear()
    load_governance_events(
        get_json, "secret", "00126380",
        bgn_de="20230801", end_de="20260802", cache_dir=tmp_path,
    )
    assert urls == []                            # 같은 요청키 → 캐시 히트(콜 0)


def test_load_governance_events_isolates_one_failing_endpoint(tmp_path):
    def get_json(url: str, params: dict[str, str]) -> dict:
        if url.endswith("cvbdIsDecsn.json"):
            raise RuntimeError("DART 500")
        return _fixture_get_json(url, params)

    load = load_governance_events(
        get_json, "secret", "00126380",
        bgn_de="20230801", end_de="20260802", cache_dir=tmp_path,
    )

    # CB 만 죽고 같은 축의 BW·유증은 남는다. 실패는 사유로 표면화된다.
    assert len(load.dilution_events) == 2
    assert dict(load.blank_reasons)["dilution_events"].startswith("cvbdIsDecsn 조회 실패")
    assert "cvbdIsDecsn" not in load.sources
    assert load.insider_trades and load.treasury_events


def test_empty_axis_is_explained_rather_than_silently_empty(tmp_path):
    def get_json(url: str, params: dict[str, str]) -> dict:
        if url.endswith(("cvbdIsDecsn.json", "bdwtIsDecsn.json", "piicDecsn.json")):
            return _NO_DATA
        return _fixture_get_json(url, params)

    load = load_governance_events(
        get_json, "secret", "00126380",
        bgn_de="20230801", end_de="20260802", cache_dir=tmp_path,
    )

    assert load.dilution_events == ()
    assert "해당 공시 없음" in dict(load.blank_reasons)["dilution_events"]


def test_load_governance_events_validates_its_window(tmp_path):
    with pytest.raises(ValueError):
        load_governance_events(
            _fixture_get_json, "secret", "00126380",
            bgn_de="20260802", end_de="20230801", cache_dir=tmp_path,
        )
