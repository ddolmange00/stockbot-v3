"""trade/observe/providers/night_market.py — 야간 시장 축(토큰화 perp·GDR·야간선물·공포탐욕).

오프라인 완결(네트워크 0). 시세 fixture 는 **2026-08-02 02:4x KST 실조회 응답 원문**이다 —
손으로 만든 모양이 아니라 실제로 온 필드/타입(문자열 숫자·중첩 배열)을 그대로 태워야 파서가
라이브에서 깨지지 않는다.

커버 축:
  · 파서(binance premiumIndex · hyperliquid metaAndAssetCtxs · KIS FHMIF10000000 CM/F)
  · KIS 응답 **신원 guard**(요청 계약과 다른 계약이 오면 채택하지 않는다)
  · 근월물 코드 산출·분기 롤오버 · 야간세션 창 판정
  · 정규장 종가 로컬 SSOT 해석(chart_series → company_analysis → 부재)
  · 행 조립의 결손 분기(종가 없음·환율 없음·시세 없음)
  · 공포탐욕 합성(정규화·클램프·등가중·전 재료 공개·전 재료 결손)
"""
from __future__ import annotations

from datetime import UTC, datetime
from itertools import pairwise

import pytest

from stockbot.markets.kr.calendar.market_session import KST
from stockbot.markets.kr.sources import night_market as nm
from stockbot.shared.utils.atomic_json import write_json
from tests.unit._analysis_lake import store_raw_analysis

# ── 실조회 fixture (2026-08-02 · 원문 그대로) ─────────────────────────────────────────────

BINANCE_SAMSUNG = {
    "symbol": "SAMSUNGUSDT", "markPrice": "162.97020014", "indexPrice": "163.15339306",
    "estimatedSettlePrice": "163.09102796", "lastFundingRate": "0.00000000",
    "interestRate": "0.00000000", "nextFundingTime": 1785614400000, "time": 1785605946143,
}
BINANCE_SKHYNIX = {
    "symbol": "SKHYNIXUSDT", "markPrice": "1081.21306182", "indexPrice": "1082.82799478",
    "estimatedSettlePrice": "1082.87199658", "lastFundingRate": "-0.00000007",
    "interestRate": "0.00000000", "nextFundingTime": 1785614400000, "time": 1785605947144,
}
BINANCE_HYUNDAI = {
    "symbol": "HYUNDAIUSDT", "markPrice": "256.13681915", "indexPrice": "256.13681915",
    "estimatedSettlePrice": "256.12730991", "lastFundingRate": "0.00000000",
    "interestRate": "0.00000000", "nextFundingTime": 1785614400000, "time": 1785605947144,
}

HYPERLIQUID_XYZ = [
    {"universe": [
        {"szDecimals": 4, "name": "xyz:XYZ100", "maxLeverage": 30},
        {"szDecimals": 3, "name": "xyz:SKHX", "maxLeverage": 20},
        {"szDecimals": 3, "name": "xyz:SMSN", "maxLeverage": 20},
        {"szDecimals": 2, "name": "xyz:KR200", "maxLeverage": 20},
    ]},
    [
        {"funding": "0.0", "prevDayPx": "1.0", "markPx": "1.0", "midPx": "1.0"},
        {"funding": "-0.0000041825", "openInterest": "327264.618", "prevDayPx": "1122.1",
         "dayNtlVlm": "106371118.9848000109", "premium": "-0.0020397162", "oraclePx": "1085.2",
         "markPx": "1083.9", "midPx": "1083.05", "impactPxs": ["1082.814", "1083.159"],
         "dayBaseVlm": "97071.4549999999"},
        {"funding": "0.00000625", "openInterest": "406721.0140000001", "prevDayPx": "170.74",
         "dayNtlVlm": "20474058.6526699886", "premium": "-0.0014127576", "oraclePx": "163.51",
         "markPx": "163.44", "midPx": "163.29", "impactPxs": ["163.247", "163.311"],
         "dayBaseVlm": "123737.7720000001"},
        {"funding": "0.0000243796", "openInterest": "1258.1832", "prevDayPx": "995.38",
         "dayNtlVlm": "216154.341721", "premium": "-0.0022798982", "oraclePx": "982.5",
         "markPx": "982.5", "midPx": "980.23", "impactPxs": ["976.23", "984.29"],
         "dayBaseVlm": "220.2882"},
    ],
]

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


# ── 2. 파서 ──────────────────────────────────────────────────────────────────────────

def test_parse_binance_accepts_single_dict_and_list():
    single = nm.parse_binance_premium_index(BINANCE_SAMSUNG)
    assert single["SAMSUNGUSDT"].price_usd == pytest.approx(162.97020014)
    assert single["SAMSUNGUSDT"].venue == "binance"
    # ``time`` 은 거래소가 준 관측 시각이다 — 조회 시각으로 덮으면 나이가 사라진다.
    assert single["SAMSUNGUSDT"].fetched_at_utc == "2026-08-01T17:39:06.143000+00:00"
    both = nm.parse_binance_premium_index([BINANCE_SAMSUNG, BINANCE_SKHYNIX])
    assert set(both) == {"SAMSUNGUSDT", "SKHYNIXUSDT"}


@pytest.mark.parametrize(
    "payload",
    [None, "x", {}, {"symbol": "SAMSUNGUSDT"}, {"symbol": "SAMSUNGUSDT", "markPrice": "0"},
     {"symbol": "", "markPrice": "1"}, {"symbol": "S", "markPrice": "nan"}],
)
def test_parse_binance_drops_unusable(payload):
    assert nm.parse_binance_premium_index(payload) == {}


def test_parse_hyperliquid_pairs_universe_by_index():
    marks = nm.parse_hyperliquid_asset_ctxs(HYPERLIQUID_XYZ, fetched_at_utc="2026-08-01T17:54:00+00:00")
    assert marks["xyz:SMSN"].price_usd == pytest.approx(163.44)
    assert marks["xyz:SKHX"].price_usd == pytest.approx(1083.9)
    assert marks["xyz:KR200"].prev_day_px == pytest.approx(995.38)
    assert marks["xyz:SMSN"].venue == "hyperliquid"


def test_parse_hyperliquid_survives_length_mismatch():
    """universe 와 ctxs 길이가 어긋나도 짝이 맞는 앞부분만 쓴다(엉뚱한 자산에 값 붙이기 금지)."""
    meta, ctxs = HYPERLIQUID_XYZ
    marks = nm.parse_hyperliquid_asset_ctxs([meta, ctxs[:2]])
    assert set(marks) == {"xyz:XYZ100", "xyz:SKHX"}
    assert "xyz:SMSN" not in marks


@pytest.mark.parametrize("payload", [None, {}, [], [{"universe": []}], ["x", []], [{}, []]])
def test_parse_hyperliquid_drops_unusable(payload):
    assert nm.parse_hyperliquid_asset_ctxs(payload) == {}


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


# ── 3. 정규장 종가 로컬 SSOT ────────────────────────────────────────────────────────────

def _write_chart(observe_dir, symbol, *, date, close):
    write_json(
        observe_dir / "chart_series" / f"KR_{symbol}_1d.json",
        {"schema_version": "chart_series.v1", "symbol": symbol, "bars": [
            {"date": "2026-07-30", "close": 1.0},
            {"date": date, "close": close},
        ]},
    )


def test_resolve_regular_close_prefers_chart_series(tmp_path):
    _write_chart(tmp_path, "005930", date="2026-07-31", close=262500.0)
    store_raw_analysis(
        tmp_path, "KR", "005930",
        {"market_snapshot": {"price": 999.0, "price_as_of": "2026-08-01T16:21:46+00:00"}},
    )
    close = nm.resolve_regular_close(tmp_path, "005930")
    assert close is not None
    assert close.close_krw == 262500.0 and close.close_date == "2026-07-31"
    assert close.source == "chart_series"


def test_resolve_regular_close_falls_back_to_company_analysis(tmp_path):
    store_raw_analysis(
        tmp_path, "KR", "000660",
        {"market_snapshot": {"price": 1718000.0, "price_as_of": "2026-08-01T17:23:15+00:00"}},
    )
    close = nm.resolve_regular_close(tmp_path, "000660")
    assert close is not None and close.source == "company_analysis"
    assert close.close_krw == 1718000.0 and close.close_date == "2026-08-01"


def test_resolve_regular_close_missing_is_none_not_zero(tmp_path):
    assert nm.resolve_regular_close(tmp_path, "005380") is None


def test_resolve_regular_close_rejects_nonpositive(tmp_path):
    _write_chart(tmp_path, "005930", date="2026-07-31", close=0.0)
    store_raw_analysis(tmp_path, "KR", "005930", {"market_snapshot": {"price": -1}})
    assert nm.resolve_regular_close(tmp_path, "005930") is None


# ── 4. 행 조립 ─────────────────────────────────────────────────────────────────────────

_SAMSUNG = nm.TokenizedInstrument("005930", "삼성전자", "SAMSUNGUSDT", "xyz:SMSN")
_CLOSE_SAMSUNG = nm.RegularClose("005930", 262500.0, "2026-07-31", "chart_series")


def test_tokenized_row_converts_and_cross_checks_two_venues():
    rows = nm.build_tokenized_rows(
        [_SAMSUNG],
        binance=nm.parse_binance_premium_index(BINANCE_SAMSUNG),
        hyperliquid=nm.parse_hyperliquid_asset_ctxs(HYPERLIQUID_XYZ),
        closes={"005930": _CLOSE_SAMSUNG},
        usdkrw=1436.6,
    )
    row = rows[0]
    assert row.status == nm.STATUS_OK and row.venue == "binance"     # 깊은 쪽이 primary
    assert row.price_krw == pytest.approx(162.97020014 * 1436.6, rel=1e-6)
    assert row.change_pct == pytest.approx(-10.81, abs=0.02)
    # 두 거래소 마크가 붙어 있어야 값이 믿을 만하다(한쪽 고장은 이 수치로 드러난다).
    assert row.cross_venue_diff_pct == pytest.approx(0.29, abs=0.05)


def test_tokenized_row_without_local_close_keeps_price_but_refuses_change():
    rows = nm.build_tokenized_rows(
        [_SAMSUNG], binance=nm.parse_binance_premium_index(BINANCE_SAMSUNG),
        hyperliquid={}, closes={}, usdkrw=1436.6,
    )
    row = rows[0]
    assert row.status == nm.STATUS_NO_LOCAL_CLOSE
    assert row.price_krw is not None          # 아는 것은 낸다
    assert row.change_pct is None             # 모르는 분모를 지어내지 않는다
    assert "지어내지 않는다" in row.blank_reason
    assert row.cross_venue_diff_pct is None   # 한 거래소만 있으면 교차검증 없음


def test_tokenized_row_without_fx_refuses_krw_conversion():
    rows = nm.build_tokenized_rows(
        [_SAMSUNG], binance=nm.parse_binance_premium_index(BINANCE_SAMSUNG),
        hyperliquid={}, closes={"005930": _CLOSE_SAMSUNG}, usdkrw=None,
    )
    row = rows[0]
    assert row.status == nm.STATUS_NO_FX
    assert row.price_usd is not None and row.price_krw is None and row.change_pct is None


def test_tokenized_row_falls_back_to_hyperliquid_when_binance_missing():
    rows = nm.build_tokenized_rows(
        [_SAMSUNG], binance={}, hyperliquid=nm.parse_hyperliquid_asset_ctxs(HYPERLIQUID_XYZ),
        closes={"005930": _CLOSE_SAMSUNG}, usdkrw=1436.6,
    )
    assert rows[0].venue == "hyperliquid" and rows[0].status == nm.STATUS_OK


def test_tokenized_row_without_any_quote_is_explicit():
    rows = nm.build_tokenized_rows(
        [_SAMSUNG], binance={}, hyperliquid={},
        closes={"005930": _CLOSE_SAMSUNG}, usdkrw=1436.6,
    )
    assert rows[0].status == nm.STATUS_NO_QUOTE and rows[0].blank_reason


def test_gdr_row_divides_by_dr_ratio():
    inst = nm.GdrInstrument("005930", "삼성전자 GDR", "SMSN.IL", 25.0)
    rows = nm.build_gdr_rows(
        [inst], quotes={"SMSN.IL": 4188.0},
        quote_times={"SMSN.IL": "2026-07-31T15:35:23+00:00"},
        closes={"005930": _CLOSE_SAMSUNG}, usdkrw=1436.6,
    )
    row = rows[0]
    assert row.status == nm.STATUS_OK
    assert row.price_krw == pytest.approx(4188.0 * 1436.6 / 25.0, rel=1e-6)
    assert row.change_pct == pytest.approx(-8.32, abs=0.02)
    # 런던 종가 시각을 그대로 보존한다(조회 시각으로 덮으면 20시간 전 값이 '방금'이 된다).
    assert row.fetched_at_utc == "2026-07-31T15:35:23+00:00"


def test_gdr_row_rejects_bad_ratio():
    inst = nm.GdrInstrument("005930", "삼성전자 GDR", "SMSN.IL", 0.0)
    rows = nm.build_gdr_rows(
        [inst], quotes={"SMSN.IL": 4188.0}, quote_times={},
        closes={"005930": _CLOSE_SAMSUNG}, usdkrw=1436.6,
    )
    assert rows[0].status == nm.STATUS_NO_QUOTE and "ratio" in rows[0].blank_reason


# ── 5. 공포·탐욕 합성 ───────────────────────────────────────────────────────────────────

@pytest.mark.parametrize(
    ("pct", "expected"),
    [(0.0, 50.0), (3.0, 100.0), (-3.0, 0.0), (1.5, 75.0), (-1.5, 25.0),
     (99.0, 100.0), (-99.0, 0.0)],
)
def test_change_score_is_linear_then_clamped(pct, expected):
    assert nm.score_from_change_pct(pct) == pytest.approx(expected)


def test_change_score_none_for_unusable():
    assert nm.score_from_change_pct(None) is None
    assert nm.score_from_change_pct(float("nan")) is None


@pytest.mark.parametrize(
    ("vix", "expected"),
    [(8.0, 90.0), (12.0, 90.0), (15.0, 75.0), (17.5, 62.5), (20.0, 50.0),
     (25.0, 35.0), (30.0, 20.0), (60.0, 20.0)],
)
def test_vix_score_interpolates_between_anchors(vix, expected):
    assert nm.score_from_vix(vix) == pytest.approx(expected)


def test_vix_score_is_monotone_decreasing():
    """VIX 는 역방향 축이다 — 어디서든 올라가면 점수가 내려가야 한다(앵커 순서 사고 방지)."""
    grid = [nm.score_from_vix(v) for v in [x / 2 for x in range(10, 80)]]
    assert all(a >= b for a, b in pairwise(grid))


@pytest.mark.parametrize(
    ("score", "label"),
    [(0.0, "공포"), (24.9, "공포"), (25.0, "위축"), (44.9, "위축"), (45.0, "중립"),
     (54.9, "중립"), (55.0, "탐욕"), (74.9, "탐욕"), (75.0, "과열"), (100.0, "과열")],
)
def test_fear_greed_bands(score, label):
    assert nm.fear_greed_label(score) == label


def test_fear_greed_label_unknown_for_none():
    assert nm.fear_greed_label(None) == nm.UNKNOWN_LABEL


# 합성 게이트의 기준 시각(순수 함수 — utc_now 폴백에 기대지 않는다) + 신선한 대표 관측 시각.
_GAUGE_NOW = datetime(2026, 8, 1, 17, 48, tzinfo=UTC)
_FRESH_AT = "2026-08-01T17:40:00+00:00"


def _fresh_gauge_kwargs() -> dict:
    """전 재료가 신선도 게이트를 통과하는 관측 시각·세션 세트(각 테스트가 덮어써서 변주)."""
    return {
        "night_futures_observed_at": _FRESH_AT, "night_futures_session": nm.SESSION_OPEN,
        "tokenized_observed_at": _FRESH_AT, "us_futures_observed_at": _FRESH_AT,
        "vix_observed_at": _FRESH_AT, "gdr_observed_at": _FRESH_AT, "now": _GAUGE_NOW,
    }


def test_compose_fear_greed_averages_available_and_publishes_every_component():
    gauge = nm.compose_fear_greed(
        night_futures_pct=-5.07, tokenized_pcts=[-10.94, -9.72],
        us_futures_pcts=[0.42, 0.61], vix_level=15.99, gdr_pcts=[-8.32],
        **_fresh_gauge_kwargs(),
    )
    # 0 + 0 + 58.5 + 70.05 + 0 → 5축 평균
    assert gauge.available_count == 5 and gauge.component_count == 5
    assert gauge.score == pytest.approx(25.7, abs=0.2)
    assert gauge.label == "위축"
    keys = [c.key for c in gauge.components]
    assert keys == ["night_futures", "tokenized_perp", "us_futures", "vix", "gdr"]
    # 재료별 원값·점수·사유·관측시각이 전부 나가야 한다(블랙박스 금지).
    for component in gauge.components:
        assert component.detail
        assert (component.score is None) is (component.available is False)
        assert component.observed_at_utc == _FRESH_AT


def test_compose_fear_greed_partial_uses_only_available():
    gauge = nm.compose_fear_greed(
        night_futures_pct=None, tokenized_pcts=[], us_futures_pcts=[3.0],
        vix_level=None, gdr_pcts=[],
        **_fresh_gauge_kwargs(),
    )
    assert gauge.available_count == 1 and gauge.score == pytest.approx(100.0)
    missing = {c.key for c in gauge.components if not c.available}
    assert missing == {"night_futures", "tokenized_perp", "vix", "gdr"}
    for component in gauge.components:
        if not component.available:
            assert component.score is None and component.detail


def test_compose_fear_greed_all_missing_is_not_neutral():
    """재료 0건을 '중립 50'으로 강등하지 않는다 — 모름은 모름으로 낸다."""
    gauge = nm.compose_fear_greed(
        night_futures_pct=None, tokenized_pcts=[], us_futures_pcts=[],
        vix_level=None, gdr_pcts=[],
    )
    assert gauge.score is None and gauge.label == nm.UNKNOWN_LABEL
    assert gauge.available_count == 0 and gauge.blank_reason
    assert len(gauge.components) == 5


def test_compose_fear_greed_ignores_nonfinite_inputs():
    gauge = nm.compose_fear_greed(
        night_futures_pct=float("inf"), tokenized_pcts=[float("nan"), 3.0],
        us_futures_pcts=[], vix_level=float("nan"), gdr_pcts=[],
        **_fresh_gauge_kwargs(),
    )
    tokenized = next(c for c in gauge.components if c.key == "tokenized_perp")
    assert tokenized.value == pytest.approx(3.0)          # NaN 만 빠지고 실값은 살아남는다
    assert not any(c.available for c in gauge.components if c.key in {"night_futures", "vix"})


def test_compose_fear_greed_excludes_stale_change_material_but_keeps_value():
    """낡은 등락형 재료(>6h)는 평균에서 빠지되 값·시각·사유는 공개된다.

    실사고(2026-08-26): 낡은 재료가 시각 없이 합성돼 게이지가 '탐욕'으로 위장됐다 —
    제외는 숨김이 아니라 값+나이+사유의 정직 공개와 함께 간다.
    """
    stale_at = "2026-08-01T09:00:00+00:00"        # _GAUGE_NOW 로부터 8.8h 전
    kwargs = _fresh_gauge_kwargs()
    kwargs["gdr_observed_at"] = stale_at
    gauge = nm.compose_fear_greed(
        night_futures_pct=0.0, tokenized_pcts=[0.0], us_futures_pcts=[0.0],
        vix_level=20.0, gdr_pcts=[3.0],
        **kwargs,
    )
    gdr = next(c for c in gauge.components if c.key == "gdr")
    assert not gdr.available and gdr.score is None
    assert gdr.value == pytest.approx(3.0)                 # 값은 숨기지 않는다
    assert gdr.observed_at_utc == stale_at
    assert "8.8h" in gdr.detail and "제외" in gdr.detail
    assert gauge.available_count == 4
    assert gauge.score == pytest.approx(50.0)              # +3% 낡은 재료가 평균을 못 민다


def test_compose_fear_greed_vix_level_gets_wider_freshness_window():
    """VIX 는 수준형 재료 — 6h 를 넘어도 24h 안이면 유효하고, 24h 를 넘으면 제외된다."""
    within_day = "2026-08-01T01:48:00+00:00"      # 16h 전
    beyond_day = "2026-07-31T10:00:00+00:00"      # 31.8h 전
    kwargs = _fresh_gauge_kwargs()
    kwargs["vix_observed_at"] = within_day
    fresh = nm.compose_fear_greed(
        night_futures_pct=None, tokenized_pcts=[], us_futures_pcts=[],
        vix_level=20.0, gdr_pcts=[], **kwargs,
    )
    assert next(c for c in fresh.components if c.key == "vix").available

    kwargs["vix_observed_at"] = beyond_day
    stale = nm.compose_fear_greed(
        night_futures_pct=None, tokenized_pcts=[], us_futures_pcts=[],
        vix_level=20.0, gdr_pcts=[], **kwargs,
    )
    vix = next(c for c in stale.components if c.key == "vix")
    assert not vix.available and "제외" in vix.detail


def test_compose_fear_greed_excludes_futures_outside_night_session():
    """야간세션 밖의 선물 값 = 마지막 세션 종가 — '지금 심리' 재료가 아니다."""
    kwargs = _fresh_gauge_kwargs()
    kwargs["night_futures_session"] = nm.SESSION_CLOSED
    gauge = nm.compose_fear_greed(
        night_futures_pct=-5.07, tokenized_pcts=[], us_futures_pcts=[],
        vix_level=None, gdr_pcts=[], **kwargs,
    )
    futures = next(c for c in gauge.components if c.key == "night_futures")
    assert not futures.available and "세션" in futures.detail
    assert futures.value == pytest.approx(-5.07)


def test_compose_fear_greed_excludes_material_without_observed_time():
    """관측 시각 미제공 = 신선도 판정 불가 → 재료 제외(unknown 을 신선으로 강등하지 않는다)."""
    kwargs = _fresh_gauge_kwargs()
    kwargs["tokenized_observed_at"] = None
    gauge = nm.compose_fear_greed(
        night_futures_pct=None, tokenized_pcts=[2.0], us_futures_pcts=[],
        vix_level=None, gdr_pcts=[], **kwargs,
    )
    tokenized = next(c for c in gauge.components if c.key == "tokenized_perp")
    assert not tokenized.available and "관측 시각 미제공" in tokenized.detail
    assert gauge.score is None


# ── 6. Provider(전 축 주입 — 네트워크 0) ────────────────────────────────────────────────

def _provider(tmp_path, **over):
    def yahoo(symbols):
        table = {
            "KRW=X": 1436.6, "^VIX": 15.99, "SMSN.IL": 4188.0,
        }
        return [
            {"symbol": sym, "label": label, "current": table[sym], "prev_close": None,
             "change_pct": None, "market_time_utc": "2026-07-31T15:35:23+00:00"}
            for sym, label in symbols if sym in table
        ]

    kwargs = {
        "yahoo_fetch": yahoo,
        "kis_client": object(),
        "binance_fetch": lambda syms: nm.parse_binance_premium_index(
            [BINANCE_SAMSUNG, BINANCE_SKHYNIX, BINANCE_HYUNDAI]
        ),
        "hyperliquid_fetch": lambda: nm.parse_hyperliquid_asset_ctxs(
            HYPERLIQUID_XYZ, fetched_at_utc="2026-08-01T17:54:00+00:00"
        ),
        "kis_futures_fetch": lambda client, contract: nm.parse_kis_night_futures(
            KIS_NIGHT_CM, contract=contract, now=_SUNDAY_KST
        ),
        "observe_dir": tmp_path,
    }
    kwargs.update(over)
    return nm.NightMarketProvider(**kwargs)


def test_provider_snapshot_end_to_end(tmp_path):
    _write_chart(tmp_path, "005930", date="2026-07-31", close=262500.0)
    _write_chart(tmp_path, "000660", date="2026-07-31", close=1718000.0)

    snap = _provider(tmp_path).snapshot(
        us_futures_pcts=[0.42, 0.61],
        us_futures_observed_at="2026-08-01T17:40:00+00:00",
        now=_SUNDAY_KST.astimezone(UTC),
    )

    by_symbol = {row.symbol: row for row in snap.tokenized}
    assert by_symbol["005930"].status == nm.STATUS_OK
    assert by_symbol["000660"].status == nm.STATUS_OK
    # 현대차는 로컬 종가가 없다 → 행이 사라지는 게 아니라 사유가 보인다(숨김 금지).
    assert by_symbol["005380"].status == nm.STATUS_NO_LOCAL_CLOSE
    assert by_symbol["005380"].blank_reason

    assert snap.gdr[0].status == nm.STATUS_OK
    assert snap.night_futures is not None and snap.night_futures.contract_code == "A01609"
    assert snap.night_futures_blank_reason is None
    # 역외 perp 은 야간선물과 **다른 키**로 나가고 기준도 자기 것을 쓴다.
    assert snap.index_perp is not None
    assert snap.index_perp.contract_code == nm.INDEX_PERP_HL_NAME
    assert snap.index_perp.change_basis == nm.INDEX_PERP_BASIS
    assert snap.usdkrw == pytest.approx(1436.6)
    # 신선도 게이트(2026-08-26): 일요일 새벽 관측 —
    #   · 야간세션 CLOSED → 선물 재료 제외(값 표시는 유지)
    #   · VIX·GDR 의 Yahoo 관측시각(금 15:35 UTC)은 26h 전 → 각 24h/6h 상한 초과로 제외
    #   · perp(분 단위 신선)·미선물(시각 주입)만 재료로 남는다 — 낡은 값이 심리를 못 만든다.
    gauge = snap.fear_greed
    assert gauge.component_count == 5
    available = {c.key for c in gauge.components if c.available}
    assert available == {"tokenized_perp", "us_futures"}
    futures_comp = next(c for c in gauge.components if c.key == "night_futures")
    assert "세션" in futures_comp.detail and futures_comp.value is not None
    vix_comp = next(c for c in gauge.components if c.key == "vix")
    assert "제외" in vix_comp.detail and vix_comp.observed_at_utc == "2026-07-31T15:35:23+00:00"


def test_provider_fetches_and_caches_missing_regular_closes_off_hours(tmp_path):
    calls = []

    def regular_close(_client, symbol, _moment):
        calls.append(symbol)
        return nm.RegularClose(symbol, 100000.0, "2026-08-07", "kis_daily_history")

    provider = _provider(tmp_path, regular_close_fetch=regular_close)
    first = provider.snapshot(now=_SUNDAY_KST.astimezone(UTC))
    second = provider.snapshot(now=_SUNDAY_KST.astimezone(UTC))

    assert all(row.status == nm.STATUS_OK for row in first.tokenized)
    assert all(row.status == nm.STATUS_OK for row in second.tokenized)
    assert calls == ["005930", "000660", "005380"]


def test_provider_refetches_stale_local_close(tmp_path):
    """분모 종가가 기대 최종 거래일보다 낡으면 KIS 일봉으로 재확인해 **새 분모**로 산출한다.

    실사고(2026-08-26): 000660 로컬 종가가 19일 전(08-07)인 채 OK 로 통과 → perp 대비 +18.4% 가
    공포탐욕을 '탐욕'으로 견인. 낡음의 판정 기준 = ``expected_last_kr_trade_date``.
    """
    _write_chart(tmp_path, "005930", date="2026-07-31", close=262500.0)
    _write_chart(tmp_path, "000660", date="2026-07-10", close=1422000.0)   # 3주 낡음
    calls: list[str] = []

    def regular_close(_client, symbol, _moment):
        calls.append(symbol)
        return nm.RegularClose(symbol, 1718000.0, "2026-07-31", "kis_daily_history")

    snap = _provider(tmp_path, regular_close_fetch=regular_close).snapshot(
        now=_SUNDAY_KST.astimezone(UTC)
    )
    row = {r.symbol: r for r in snap.tokenized}["000660"]
    assert row.status == nm.STATUS_OK
    assert row.close_krw == pytest.approx(1718000.0)
    assert row.close_date == "2026-07-31"
    assert "000660" in calls
    # 신선한 005930 은 재확인하지 않는다(콜 절약 — 낡은 것만 두드린다).
    assert "005930" not in calls


def test_provider_marks_stale_close_honestly_when_refetch_fails(tmp_path):
    """재확인까지 실패하면 낡은 분모로 등락%를 만들지 않고 STALE 사유를 정직하게 낸다."""
    _write_chart(tmp_path, "005930", date="2026-07-31", close=262500.0)
    _write_chart(tmp_path, "000660", date="2026-07-10", close=1422000.0)

    def failing(_client, _symbol, _moment):
        raise RuntimeError("kis down")

    snap = _provider(tmp_path, regular_close_fetch=failing).snapshot(
        now=_SUNDAY_KST.astimezone(UTC)
    )
    row = {r.symbol: r for r in snap.tokenized}["000660"]
    assert row.status == nm.STATUS_STALE_LOCAL_CLOSE
    assert row.change_pct is None
    assert row.price_usd is not None and row.close_krw == pytest.approx(1422000.0)
    assert "2026-07-10" in row.blank_reason and "2026-07-31" in row.blank_reason
    # 낡은 분모의 등락은 게이지 평균에 못 들어간다 — 신선한 005930 만 재료다.
    tokenized = next(c for c in snap.fear_greed.components if c.key == "tokenized_perp")
    assert tokenized.available
    assert tokenized.value == pytest.approx(-10.81, abs=0.05)


def test_provider_isolates_each_axis_failure(tmp_path):
    """한 축이 터져도 나머지 축은 산다 — 야간 카드가 통째로 비지 않는다."""
    _write_chart(tmp_path, "005930", date="2026-07-31", close=262500.0)

    def boom(*_a, **_k):
        raise RuntimeError("venue down")

    snap = _provider(
        tmp_path, binance_fetch=boom, kis_futures_fetch=boom,
    ).snapshot(now=_SUNDAY_KST.astimezone(UTC))

    # Binance 가 죽어도 Hyperliquid 로 값이 산다.
    assert snap.tokenized[0].venue == "hyperliquid"
    assert snap.tokenized[0].status == nm.STATUS_OK
    # KIS 축만 blank 이고 사유가 남는다.
    assert snap.night_futures is None and snap.night_futures_blank_reason
    assert snap.gdr[0].status == nm.STATUS_OK


def test_provider_without_kis_client_keeps_keyless_axes(tmp_path):
    _write_chart(tmp_path, "005930", date="2026-07-31", close=262500.0)
    snap = _provider(tmp_path, kis_client=None).snapshot(now=_SUNDAY_KST.astimezone(UTC))
    assert snap.night_futures is None
    assert "자격증명" in snap.night_futures_blank_reason
    assert snap.tokenized[0].status == nm.STATUS_OK
    assert snap.fear_greed.score is not None


def test_provider_without_fx_refuses_conversion_everywhere(tmp_path):
    _write_chart(tmp_path, "005930", date="2026-07-31", close=262500.0)
    snap = _provider(tmp_path, yahoo_fetch=lambda symbols: []).snapshot(
        now=_SUNDAY_KST.astimezone(UTC)
    )
    assert snap.usdkrw is None and snap.usdkrw_blank_reason
    assert all(row.price_krw is None for row in snap.tokenized)
    assert all(row.change_pct is None for row in snap.tokenized)
    vix = next(c for c in snap.fear_greed.components if c.key == "vix")
    assert not vix.available


# ── 7. 마지막 포착값 보존 (owner 규율: 못 받았다고 화면을 비우지 않는다) ────────────────────

def test_provider_keeps_last_good_marks_when_a_venue_goes_dark(tmp_path):
    """이번 조회가 비어도 **마지막 포착값 + 그때의 시각**이 유지된다(빈칸으로 뒤집히지 않는다)."""
    _write_chart(tmp_path, "005930", date="2026-07-31", close=262500.0)
    state = {"n": 0}

    def flaky(_symbols):
        state["n"] += 1
        return nm.parse_binance_premium_index(BINANCE_SAMSUNG) if state["n"] == 1 else {}

    provider = _provider(tmp_path, binance_fetch=flaky, hyperliquid_fetch=dict)
    first = provider.snapshot(now=_SUNDAY_KST.astimezone(UTC))
    second = provider.snapshot(now=_SUNDAY_KST.astimezone(UTC))

    assert first.tokenized[0].status == nm.STATUS_OK
    assert second.tokenized[0].status == nm.STATUS_OK
    assert second.tokenized[0].price_usd == first.tokenized[0].price_usd
    # 시각은 **갱신하지 않는다** — 옛 값이 방금 값으로 위장되면 안 된다.
    assert second.tokenized[0].fetched_at_utc == first.tokenized[0].fetched_at_utc


def test_provider_keeps_last_good_futures_only_for_the_same_contract(tmp_path):
    """롤오버 후에는 옛 월물을 재사용하지 않는다 — 캐시가 신원 guard 를 우회하면 안 된다."""
    _write_chart(tmp_path, "005930", date="2026-07-31", close=262500.0)
    state = {"n": 0}

    def flaky(_client, contract):
        state["n"] += 1
        if state["n"] == 1:
            return nm.parse_kis_night_futures(KIS_NIGHT_CM, contract=contract, now=_SUNDAY_KST)
        return None

    provider = _provider(tmp_path, kis_futures_fetch=flaky)
    first = provider.snapshot(now=_SUNDAY_KST.astimezone(UTC))
    assert first.night_futures is not None and first.night_futures.contract_code == "A01609"

    # 같은 계약 국면 — 실패해도 마지막 포착값 유지(관측 시각 그대로).
    same = provider.snapshot(now=_SUNDAY_KST.astimezone(UTC))
    assert same.night_futures is not None
    assert same.night_futures.observed_at_utc == first.night_futures.observed_at_utc
    assert same.night_futures_blank_reason is None

    # 롤오버 후(12월물 국면) — 9월물 캐시를 재사용하지 않고 사유를 남긴다.
    after_roll = provider.snapshot(now=datetime(2026, 9, 11, 2, 0, tzinfo=KST).astimezone(UTC))
    assert after_roll.night_futures is None
    assert "A01612" in after_roll.night_futures_blank_reason


def test_provider_keeps_last_good_fx(tmp_path):
    """환율 1회 실패로 원화 환산 전체가 꺼지지 않는다(마지막 환율 유지)."""
    _write_chart(tmp_path, "005930", date="2026-07-31", close=262500.0)
    state = {"n": 0}
    full = _provider(tmp_path)._yahoo_fetch

    def flaky(symbols):
        state["n"] += 1
        return full(symbols) if state["n"] == 1 else []

    provider = _provider(tmp_path, yahoo_fetch=flaky)
    provider.snapshot(now=_SUNDAY_KST.astimezone(UTC))
    second = provider.snapshot(now=_SUNDAY_KST.astimezone(UTC))
    assert second.usdkrw == pytest.approx(1436.6)
    assert second.tokenized[0].status == nm.STATUS_OK
