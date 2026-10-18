"""stockbot/markets/kr/sources/kr_night_futures.py — KRX 야간선물 도우미(근월물 코드 · 세션 창 · 파서).

오프라인 완결(네트워크 0). 시세 fixture 는 **2026-08-02 02:4x KST 실조회 응답 원문**이다 — 손으로 만든 모양이
아니라 실제로 온 필드/타입을 그대로 태워야 파서가 라이브에서 깨지지 않는다. 야간 시장 provider 시험
(토큰화 · GDR · 공포탐욕 · provider)은 그 provider 와 함께 지웠다(2026-10-18 — 데스크 야간 축은 Rust).
"""
from __future__ import annotations

from datetime import datetime

import pytest

from stockbot.markets.kr.calendar.market_session import KST
from stockbot.markets.kr.sources import kr_night_futures as nm

# KIS ``FHMIF10000000`` + ``FID_COND_MRKT_DIV_CODE=CM`` + ``FID_INPUT_ISCD=A01609`` 실응답
# (scripts/probe_kis_night_futures.py · 2026-08-02 02:48 KST · output1 31필드 전량).
KIS_NIGHT_CM = {
    "rt_cd": "0", "msg_cd": "MCA00000", "msg1": "정상처리 되었습니다.",
    "output1": {
        "hts_kor_isnm": "F 202609", "futs_prpr": "978.40", "futs_prdy_vrss": "-52.25",
        "prdy_vrss_sign": "5", "futs_prdy_clpr": "937.00", "futs_prdy_ctrt": "-5.07",
        "acml_vol": "43403", "acml_tr_pbmn": "10947780700", "hts_otst_stpl_qty": "169240",
        "otst_stpl_qty_icdc": "508", "futs_oprc": "1040.65", "futs_hgpr": "1042.65",
        "futs_lwpr": "974.20", "futs_mxpr": "1113.10", "futs_llam": "948.20", "basis": "-0.67",
        "futs_sdpr": "1030.65", "hts_thpr": "1046.14", "dprt": "-6.48",
        "crbr_aply_mxpr": "0.00", "crbr_aply_llam": "0.00", "futs_last_tr_date": "20260910",
        "hts_rmnn_dynu": "39", "futs_lstn_medm_hgpr": "1533.20",
        "futs_lstn_medm_lwpr": "474.65", "delta_val": "1.0000", "gama": "0.0000",
        "theta": "0.0000", "vega": "0.0000", "rho": "0.0000", "mrkt_basis": "-68.41",
    },
    "output2": {"bstp_cls_code": "0001", "hts_kor_isnm": "종합", "bstp_nmix_prpr": "6595.45",
                "prdy_vrss_sign": "2", "bstp_nmix_prdy_vrss": "1001.89",
                "bstp_nmix_prdy_ctrt": "17.91"},
    "output3": {"bstp_cls_code": "2001", "hts_kor_isnm": "KOSPI200", "bstp_nmix_prpr": "1046.81",
                "prdy_vrss_sign": "2", "bstp_nmix_prdy_vrss": "174.32",
                "bstp_nmix_prdy_ctrt": "19.98"},
}
# 같은 TR 을 ``F``(정규장)로 부른 실응답의 output1 앞 14필드(같은 조회에서 관측).
KIS_DAY_F = {
    "rt_cd": "0",
    "output1": {
        "hts_kor_isnm": "F 202609", "futs_prpr": "1030.65", "futs_prdy_vrss": "163.05",
        "prdy_vrss_sign": "2", "futs_prdy_clpr": "867.60", "futs_prdy_ctrt": "18.79",
        "acml_vol": "167478", "acml_tr_pbmn": "42643658413", "futs_oprc": "937.00",
        "futs_hgpr": "1041.10", "futs_lwpr": "937.00", "futs_mxpr": "1041.10",
        "futs_sdpr": "867.60", "futs_last_tr_date": "20260910",
    },
}
# 종목코드가 틀렸을 때의 실거동(2026-07-22 실측): rt_cd=0 인데 output1 전 필드 공백.
KIS_EMPTY_BODY = {"rt_cd": "0", "output1": dict.fromkeys(KIS_NIGHT_CM["output1"], "")}

_SEP_CONTRACT = nm.FuturesContract(
    code="A01609", yyyymm="202609", expiry_kst=datetime(2026, 9, 10, 15, 45, tzinfo=KST),
)
_SUNDAY_KST = datetime(2026, 8, 2, 2, 48, tzinfo=KST)


# ── 1. 근월물 코드 · 세션 창 ───────────────────────────────────────────────────────────

def test_near_month_contract_matches_kis_last_trade_date():
    """KIS 가 알려준 ``futs_last_tr_date=20260910`` 과 우리 만기 규칙이 일치해야 한다.

    이 등식이 깨지면 우리가 만든 코드가 다른 계약을 가리킨다 — 화면의 '야간선물'이 조용히
    엉뚱한 월물이 된다(실응답으로 규칙을 잠근다).
    """
    contract = nm.near_month_futures_contract(_SUNDAY_KST)
    assert contract.code == "A01609"
    assert contract.yyyymm == "202609"
    assert contract.expiry_kst.strftime("%Y%m%d") == KIS_NIGHT_CM["output1"]["futs_last_tr_date"]


@pytest.mark.parametrize(
    ("moment", "expected"),
    [
        (datetime(2026, 8, 2, 2, 0, tzinfo=KST), "A01609"),     # 9월물 만기 전
        (datetime(2026, 9, 10, 15, 44, tzinfo=KST), "A01609"),  # 롤오버 1분 전
        (datetime(2026, 9, 10, 15, 46, tzinfo=KST), "A01612"),  # 롤오버 직후
        (datetime(2026, 12, 10, 15, 46, tzinfo=KST), "A01703"),  # 12월물 → 다음 해 3월물
        (datetime(2027, 1, 5, 9, 0, tzinfo=KST), "A01703"),
    ],
)
def test_near_month_code_rolls_at_expiry(moment, expected):
    assert nm.near_month_futures_code(moment) == expected


def test_near_month_requires_timezone_aware():
    with pytest.raises(ValueError, match="timezone-aware"):
        nm.near_month_futures_contract(datetime(2026, 8, 2, 2, 0))


@pytest.mark.parametrize(
    ("moment", "expected"),
    [
        (datetime(2026, 8, 3, 17, 59, tzinfo=KST), nm.SESSION_CLOSED),  # 월 18:00 직전
        (datetime(2026, 8, 3, 18, 0, tzinfo=KST), nm.SESSION_OPEN),     # 월 개시
        (datetime(2026, 8, 4, 4, 59, tzinfo=KST), nm.SESSION_OPEN),     # 화 새벽(월요일 밤 세션)
        (datetime(2026, 8, 4, 5, 0, tzinfo=KST), nm.SESSION_CLOSED),    # 화 05:00 종료
        (datetime(2026, 8, 8, 2, 0, tzinfo=KST), nm.SESSION_OPEN),      # 토 새벽 = 금요일 밤 세션
        (datetime(2026, 8, 8, 18, 0, tzinfo=KST), nm.SESSION_CLOSED),   # 토 저녁 = 세션 없음
        (datetime(2026, 8, 9, 2, 0, tzinfo=KST), nm.SESSION_CLOSED),    # 일 새벽 = 세션 없음
        (_SUNDAY_KST, nm.SESSION_CLOSED),
    ],
)
def test_night_session_window(moment, expected):
    assert nm.night_session_state(moment) == expected


# ── 2. KIS 파서 ──────────────────────────────────────────────────────────────────

def test_parse_kis_night_futures_real_payload():
    """실응답 검산: 현재가 - 기준가 = 응답 등락 (기준가가 전일종가가 아님을 수치로 못박는다)."""
    quote = nm.parse_kis_night_futures(
        KIS_NIGHT_CM, contract=_SEP_CONTRACT, now=_SUNDAY_KST,
    )
    assert quote is not None
    assert quote.price == pytest.approx(978.40)
    assert quote.base_price == pytest.approx(1030.65)
    assert quote.change == pytest.approx(-52.25)
    assert quote.change_pct == pytest.approx(-5.07)
    assert quote.price - quote.base_price == pytest.approx(quote.change)
    assert quote.base_price != float(KIS_NIGHT_CM["output1"]["futs_prdy_clpr"])
    assert quote.contract_name == "F 202609"
    assert quote.last_trade_date == "20260910"
    # 세션 밖 조회 = 마지막 세션 종가. 나이를 감추지 않는다.
    assert quote.session_state == nm.SESSION_CLOSED
    assert "전일 종가가 아니다" in quote.change_basis


def test_parse_kis_day_session_uses_day_basis_label():
    quote = nm.parse_kis_night_futures(
        KIS_DAY_F, contract=_SEP_CONTRACT, market_div=nm.DAY_MARKET_DIV, now=_SUNDAY_KST,
    )
    assert quote is not None and quote.price == pytest.approx(1030.65)
    assert quote.change_basis == nm.DAY_CHANGE_BASIS
    assert quote.market_div == "F"


def test_parse_kis_never_falls_back_to_index_outputs():
    """output1 공백(rt_cd=0)이면 ``None`` — output3 의 KOSPI200 **지수**를 선물이라 부르지 않는다."""
    assert nm.parse_kis_night_futures(KIS_EMPTY_BODY, contract=_SEP_CONTRACT) is None
    assert KIS_EMPTY_BODY.get("output3") is None  # fixture 자체엔 지수가 없어도 결과가 같아야 한다
    with_index = {**KIS_EMPTY_BODY, "output3": KIS_NIGHT_CM["output3"]}
    assert nm.parse_kis_night_futures(with_index, contract=_SEP_CONTRACT) is None


def test_parse_kis_rejects_other_contract():
    """rt_cd=0 · 가격 유효라도 **요청한 계약이 아니면** 버린다(값으로 신원 판정)."""
    december = nm.FuturesContract(
        code="A01612", yyyymm="202612", expiry_kst=datetime(2026, 12, 10, 15, 45, tzinfo=KST),
    )
    assert nm.parse_kis_night_futures(KIS_NIGHT_CM, contract=december) is None


def test_parse_kis_accepts_when_only_one_identity_field_present():
    """이름이 없어도 최종거래일이 맞으면 채택(둘 중 하나면 된다) · 둘 다 없으면 버린다."""
    body = dict(KIS_NIGHT_CM["output1"])
    payload_no_name = {"rt_cd": "0", "output1": {**body, "hts_kor_isnm": ""}}
    assert nm.parse_kis_night_futures(payload_no_name, contract=_SEP_CONTRACT) is not None
    payload_blind = {
        "rt_cd": "0", "output1": {**body, "hts_kor_isnm": "", "futs_last_tr_date": ""},
    }
    assert nm.parse_kis_night_futures(payload_blind, contract=_SEP_CONTRACT) is None


@pytest.mark.parametrize("payload", [None, "x", {}, {"output1": []}, {"output1": {"futs_prpr": "0"}}])
def test_parse_kis_drops_unusable(payload):
    assert nm.parse_kis_night_futures(payload, contract=_SEP_CONTRACT) is None


def test_parse_kis_unknown_sign_code_drops_change_not_price():
    """부호 코드가 미지면 등락을 0 으로 강등하지 않고 ``None`` 으로 둔다(가격은 살린다)."""
    payload = {"rt_cd": "0", "output1": {**KIS_NIGHT_CM["output1"], "prdy_vrss_sign": "9"}}
    quote = nm.parse_kis_night_futures(payload, contract=_SEP_CONTRACT)
    assert quote is not None and quote.price == pytest.approx(978.40)
    assert quote.change is None and quote.change_pct is None
