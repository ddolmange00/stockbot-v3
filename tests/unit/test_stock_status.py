"""종목 거래상태 hard 필터 테스트 (Phase 1-B L1).

라이브 실측(2026-05-31 paper probe): iscd_stat_cls_code/mrkt_warn_cls_code/sltr_yn present,
trht_yn 부재. 매핑 출처 V2 fetch_kr_stock_status.

분기 테이블(원칙 H): 정상/관리/위험/경고/거래정지/정리매매/시장경고/미정의/trht_yn 부재.
"""
from __future__ import annotations

from v3_discord.scanner.stock_status import classify_status, parse_kis_status


def test_normal_tradeable():
    st = classify_status("00", "00", "N")
    assert st.tradeable is True
    assert st.block_reasons == []
    assert st.status_key == "normal"


def test_credit_ok_code_55_tradeable():
    # 라이브 005930 실측값 = '55' (신용가능) → 통과
    st = classify_status("55", "00", "N")
    assert st.tradeable is True
    assert st.status_key == "credit_ok"


def test_management_blocked():
    st = classify_status("51", "00", "N")
    assert st.tradeable is False
    assert any("관리종목" in r for r in st.block_reasons)


def test_invest_risk_blocked():
    st = classify_status("52", "00", "N")
    assert st.tradeable is False
    assert any("투자위험" in r for r in st.block_reasons)


def test_invest_warn_blocked():
    st = classify_status("53", "00", "N")
    assert st.tradeable is False


def test_trading_halt_code_58_blocked():
    st = classify_status("58", "00", "N")
    assert st.tradeable is False
    assert any("거래정지" in r for r in st.block_reasons)


def test_invest_caution_passes():
    # 54 투자주의 = 참고, 차단 안 함
    st = classify_status("54", "00", "N")
    assert st.tradeable is True
    assert st.status_key == "invest_caut"


def test_overheat_passes():
    st = classify_status("59", "00", "N")
    assert st.tradeable is True


def test_mrkt_warn_warning_blocks():
    st = classify_status("00", "02", "N")
    assert st.tradeable is False
    assert any("시장경고" in r for r in st.block_reasons)


def test_mrkt_warn_risk_blocks():
    st = classify_status("00", "03", "N")
    assert st.tradeable is False


def test_mrkt_warn_caution_passes():
    st = classify_status("00", "01", "N")
    assert st.tradeable is True


def test_liquidation_sltr_blocks():
    st = classify_status("00", "00", "Y")
    assert st.tradeable is False
    assert any("정리매매" in r for r in st.block_reasons)


def test_trht_yn_backup_blocks_when_present():
    st = classify_status("00", "00", "N", trht_yn="Y")
    assert st.tradeable is False
    assert any("거래정지" in r for r in st.block_reasons)


def test_trht_yn_absent_none_ok():
    # 라이브엔 trht_yn 부재(None) — 정상 종목은 통과해야 함
    st = classify_status("00", "00", "N", trht_yn=None)
    assert st.tradeable is True


def test_trht_not_double_counted_with_iscd_58():
    # iscd 58(거래정지) + trht_yn Y → 거래정지 사유 중복 표기 안 함
    st = classify_status("58", "00", "N", trht_yn="Y")
    reasons = [r for r in st.block_reasons if "거래정지" in r]
    assert len(reasons) == 1


def test_unknown_code_fail_open_visible():
    st = classify_status("99", "00", "N")
    assert st.tradeable is True  # fail-open
    assert st.status_key == "unknown"
    assert "미정의(99)" in st.status_label


def test_empty_codes_default_normal():
    st = classify_status("", "", "")
    assert st.tradeable is True
    assert st.status_code == "00"
    assert st.sltr_yn == "N"


def test_multiple_block_reasons_accumulate():
    st = classify_status("51", "03", "Y")
    assert st.tradeable is False
    assert len(st.block_reasons) >= 3  # 관리 + 시장경고위험 + 정리매매


def test_parse_kis_status_from_output_dict():
    out = {
        "iscd_stat_cls_code": "51",
        "mrkt_warn_cls_code": "00",
        "sltr_yn": "N",
        # trht_yn 부재(라이브 실측)
        "stck_prpr": "12345",  # 무관 필드 공존
    }
    st = parse_kis_status(out)
    assert st.tradeable is False
    assert st.status_key == "management"


def test_parse_kis_status_empty_dict_fail_open():
    st = parse_kis_status({})
    assert st.tradeable is True
    assert st.status_code == "00"


def test_parse_kis_status_live_normal_shape():
    # 라이브 005930 실측 응답 형태
    out = {"iscd_stat_cls_code": "55", "mrkt_warn_cls_code": "00", "sltr_yn": "N"}
    st = parse_kis_status(out)
    assert st.tradeable is True
    assert st.status_key == "credit_ok"
