"""종목 거래상태 hard 필터 테스트 (Phase 1-B L1).

라이브 실측(2026-05-31 paper probe): iscd_stat_cls_code/mrkt_warn_cls_code/sltr_yn present,
trht_yn 부재. 매핑 출처 V2 fetch_kr_stock_status.

분기 테이블(원칙 H): 정상/관리/위험/경고/거래정지/정리매매/시장경고/미정의/trht_yn 부재.
"""
from __future__ import annotations

from stockbot.markets.kr.gates.stock_status import classify_status, parse_kis_status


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


# --- 전용 Y/N 플래그 (2026-06-01 probe: temp_stop_yn / mang_issu_cls_code) ---------


def test_temp_stop_yn_blocks_when_iscd_masks_halt():
    # iscd 가 신용코드('55')로 정지를 가려도 temp_stop_yn=Y 가 거래정지를 잡는다.
    st = classify_status("55", "00", "N", temp_stop_yn="Y")
    assert st.tradeable is False
    assert any("거래정지" in r for r in st.block_reasons)
    assert any("temp_stop_yn" in r for r in st.block_reasons)


def test_temp_stop_yn_n_passes():
    st = classify_status("55", "00", "N", temp_stop_yn="N")
    assert st.tradeable is True
    assert st.temp_stop_yn == "N"


def test_mang_issu_blocks_when_iscd_masks_management():
    # iscd 가 신용코드('57')로 관리지정을 가려도 mang_issu_cls_code=Y 가 잡는다.
    st = classify_status("57", "00", "N", mang_issu_cls_code="Y")
    assert st.tradeable is False
    assert any("관리종목" in r for r in st.block_reasons)
    assert st.mang_issu_yn == "Y"


def test_mang_issu_n_passes():
    st = classify_status("55", "00", "N", mang_issu_cls_code="N")
    assert st.tradeable is True
    assert st.mang_issu_yn == "N"


def test_temp_stop_not_double_counted_with_iscd_58():
    # iscd 58(거래정지) + temp_stop_yn Y → 거래정지 사유 카테고리 1회만.
    st = classify_status("58", "00", "N", temp_stop_yn="Y")
    halts = [r for r in st.block_reasons if "거래정지" in r]
    assert len(halts) == 1


def test_mang_not_double_counted_with_iscd_51():
    # iscd 51(관리) + mang_issu_cls_code Y → 관리종목 사유 카테고리 1회만.
    st = classify_status("51", "00", "N", mang_issu_cls_code="Y")
    mgmt = [r for r in st.block_reasons if "관리종목" in r]
    assert len(mgmt) == 1


def test_temp_stop_and_trht_prefers_temp_stop_label():
    # 둘 다 Y면 전용 temp_stop_yn 을 출처로 표기(주 신호).
    st = classify_status("00", "00", "N", trht_yn="Y", temp_stop_yn="Y")
    halts = [r for r in st.block_reasons if "거래정지" in r]
    assert len(halts) == 1
    assert "temp_stop_yn" in halts[0]


def test_flags_default_none_back_compat():
    # 전용 플래그 미주입(기존 호출부) → 'N' fallback, 정상 통과.
    st = classify_status("00", "00", "N")
    assert st.temp_stop_yn == "N"
    assert st.mang_issu_yn == "N"
    assert st.tradeable is True


def test_parse_kis_status_live_full_shape_normal_passes():
    # 라이브 005930 전체 실측 응답형태(ssts_yn='Y' 정상=공매도가능, 차단 아님).
    out = {
        "iscd_stat_cls_code": "55", "mrkt_warn_cls_code": "00", "sltr_yn": "N",
        "temp_stop_yn": "N", "mang_issu_cls_code": "N", "ssts_yn": "Y",
        "short_over_yn": "N", "vi_cls_code": "N", "stck_prpr": "341250",
    }
    st = parse_kis_status(out)
    assert st.tradeable is True
    assert st.block_reasons == []
    assert st.temp_stop_yn == "N"
    assert st.mang_issu_yn == "N"


def test_dedicated_flags_normalize_whitespace_lowercase():
    # ' y ' → 정상화 후 'Y' 차단(공백/소문자 회귀 가드, Codex 검수 지적).
    st = classify_status("55", "00", "N", temp_stop_yn=" y ", mang_issu_cls_code=" y ")
    assert st.tradeable is False
    assert st.temp_stop_yn == "Y"
    assert st.mang_issu_yn == "Y"
    assert any("거래정지" in r for r in st.block_reasons)
    assert any("관리종목" in r for r in st.block_reasons)


def test_dedicated_flags_unexpected_value_fail_open():
    # 예상 밖 값('1')은 'Y'가 아니므로 차단하지 않음(fail-open, 정상 통과).
    st = classify_status("55", "00", "N", temp_stop_yn="1", mang_issu_cls_code="X")
    assert st.tradeable is True
    assert st.temp_stop_yn == "1"
    assert st.mang_issu_yn == "X"


def test_parse_kis_status_extracts_dedicated_flags():
    out = {
        "iscd_stat_cls_code": "55", "mrkt_warn_cls_code": "00", "sltr_yn": "N",
        "temp_stop_yn": "Y", "mang_issu_cls_code": "N",
    }
    st = parse_kis_status(out)
    assert st.tradeable is False
    assert st.temp_stop_yn == "Y"
    assert any("거래정지" in r for r in st.block_reasons)
