from __future__ import annotations

import collections
import io
import zipfile
from dataclasses import replace
from datetime import UTC, datetime, timedelta
from types import SimpleNamespace
from zoneinfo import ZoneInfo

import pytest

from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.produce_company_analysis import CompanyAnalysisRequest, SectionLoad
from stockbot.markets.kr.analysis.produce_kr_company_analysis import (
    _INTRADAY_BACKFILL_SESSIONS,
    _INTRADAY_PAGES_PER_DATE,
    _INTRADAY_REFRESH_SESSIONS,
    _complete_intraday_sessions,
    _matches_daily_price_basis,
    _merge_intraday_bars,
    _plan_intraday_fetch,
    _stored_intraday_bars,
    produce_kr_company_analysis,
)
from stockbot.markets.kr.feed.kis_minute_records import MinuteBar
from stockbot.markets.kr.sources.kis_sector_master import (
    KisSectorRow,
    KisSectorTaxonomy,
    KisValueRow,
    KisValueSnapshot,
    ValueMetrics,
)
from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysisContractError,
    MarketSnapshot,
    SupplySnapshot,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from stockbot.shared.paths import display_extended_chart_path
from stockbot.shared.utils.atomic_json import read_json_or_none


def _session_minute_labels() -> list[str]:
    """KRX 정규장 1분봉 라벨(봉 **시작** 기준) — 09:00~15:19 연속 + 15:30 종가단일가.

    2026-08-02 실측 근거: 15:30 앵커 1페이지가 13:21~15:30 구간의 120행이었고, 시작라벨일 때만
    (연속 13:21~15:19 = 119 + 15:30 = 120) 정확히 맞는다(모듈 docstring 참조).
    """
    labels = [
        f"{9 + (minute // 60):02d}{minute % 60:02d}00"
        for minute in range((15 - 9) * 60 + 20)  # 09:00 .. 15:19
    ]
    labels.append("153000")
    return labels


def _fake_session_open(day: datetime) -> bool:
    """가짜 피드의 세션 집합 = 프로덕션 캘린더 SSOT(``kr_is_open_day``). 캘린더가 모르는 구간만 평일 폴백.

    구판은 '평일 = 세션' 이라 실측 휴장(예: 2026-07-17 — KR_AD_HOC_CLOSURES)을 세션으로 지어냈고, 생산자의
    캘린더 기반 보관 창(W3-T3 ``_merge_intraday_bars(is_open_day=)``)과 어긋나 심도 누적이 갈렸다.
    """
    from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day

    verdict = kr_is_open_day(day.strftime("%Y%m%d"))
    return day.weekday() < 5 if verdict is None else bool(verdict)


class _FakeQuoteClient:
    """KIS-faithful quote stub.

    The daily chart honours FID_INPUT_DATE_2 and caps one call at 100 newest-first rows,
    exactly as measured live (scripts/probe_kis_daily_paging.py, 2026-08-02), so the
    producer's paging is exercised end to end instead of against a fixed two-row page.

    The daily-minute chart (FHKST03010230) honours FID_INPUT_DATE_1/FID_INPUT_HOUR_1 and caps
    one call at 120 newest-first rows for that one trading day — the same 2026-08-02 live probe.
    It deliberately serves the FULL session even for the in-progress day so the producer's
    "완료 구간만" resample guard is actually exercised.
    """

    DAILY_PAGE_ROWS = 100
    MINUTE_PAGE_ROWS = 120
    LISTED_FROM = "20200102"

    def __init__(self) -> None:
        self.config = SimpleNamespace(
            tr_ids=SimpleNamespace(
                price="PRICE", daily_chart="DAILY", daily_minute_chart="DAILY_MINUTE",
            )
        )
        self.calls: list[str] = []
        self.daily_ranges: list[tuple[str, str]] = []
        self.minute_requests: list[tuple[str, str]] = []
        self.minute_market_divs: list[str] = []
        self.minute_tr_ids: list[str] = []
        self.price_symbols: list[str] = []
        # KIS 가 돌려주는 참고 PBR. 자체 계산(350조/50억주 = BPS 70,000 → 70,100/70,000 = 1.0014)과
        # 거의 같은 값이 기본이고, 교차검증 플래그 시험은 이 값을 바꿔 태운다.
        self.reference_pbr = "1.00"

    def _minute_rows(self, date: str, anchor: str) -> list[dict[str, str]]:
        labels = [label for label in _session_minute_labels() if label <= anchor]
        page = [(date, label) for label in labels[-self.MINUTE_PAGE_ROWS:]]
        # 실측 성질: 요청일 행이 페이지를 못 채우면 KIS 가 전 거래일 행으로 뒤를 채운다.
        # 이 성질을 재현해야 날짜 경계 오염(거래량 이중 계상) 회귀가 여기서도 잡힌다.
        filler = datetime.strptime(date, "%Y%m%d")
        while len(page) < self.MINUTE_PAGE_ROWS:
            filler -= timedelta(days=1)
            while not _fake_session_open(filler):
                filler -= timedelta(days=1)
            room = self.MINUTE_PAGE_ROWS - len(page)
            page = [
                (filler.strftime("%Y%m%d"), label)
                for label in _session_minute_labels()[-room:]
            ] + page
        rows: list[dict[str, str]] = []
        for index, (row_date, label) in enumerate(reversed(page)):  # NEWEST-FIRST
            close = 70000 + int(label[:2]) * 10 + int(label[2:4]) % 7
            rows.append({
                "stck_bsop_date": row_date,
                "stck_cntg_hour": label,
                "stck_oprc": str(close - 30),
                "stck_hgpr": str(close + 50),
                "stck_lwpr": str(close - 60),
                "stck_prpr": str(close),
                "cntg_vol": str(1000 + index),
            })
        return rows

    def _daily_rows(self, start: str, end: str) -> list[dict[str, str]]:
        rows: list[dict[str, str]] = []
        day = datetime.strptime(end, "%Y%m%d")
        floor = max(
            datetime.strptime(start, "%Y%m%d"), datetime.strptime(self.LISTED_FROM, "%Y%m%d")
        )
        while len(rows) < self.DAILY_PAGE_ROWS and day >= floor:
            if _fake_session_open(day):
                offset = (datetime(2026, 7, 30) - day).days
                close = 70100 - offset
                rows.append({
                    "stck_bsop_date": day.strftime("%Y%m%d"),
                    "stck_oprc": str(close - 200),
                    "stck_hgpr": str(close + 400),
                    "stck_lwpr": str(close - 600),
                    "stck_clpr": str(close),
                    "acml_vol": "1234567",
                })
            day -= timedelta(days=1)
        return rows

    def query(self, *, tr_id: str, path: str, params: dict[str, str]):
        self.calls.append(path)
        if path.endswith("inquire-price"):
            symbol = params["FID_INPUT_ISCD"]
            self.price_symbols.append(symbol)
            # 우선주(코드 끝 5/7/K 등)는 보통주보다 싸게 — 괴리율이 실제로 계산되는지 본다.
            price = "70100" if symbol == "005930" else "56080"
            # 주식수·자본금·액면가·참고 PBR 은 실제 inquire-price 응답에 함께 실린다
            # (examples/chk_inquire_price.py 필드 · 2026-08-02 실측 배선). BPS/PBR 자체 계산의
            # 분모가 여기서 온다 — 별도 콜이 붙지 않는 것이 이 축의 핵심 계약이다.
            return {"status": "000", "output": {
                "stck_prpr": price, "lstn_stcn": "5000000000", "cpfn": "897514",
                "stck_fcam": "100", "pbr": self.reference_pbr,
            }}
        if path.endswith("daily-credit-balance"):
            return {"status": "000", "output": [
                {
                    "deal_date": "20260729", "stlm_date": "20260731", "stck_prpr": "70100",
                    "whol_loan_new_stcn": "6625909", "whol_loan_rdmp_stcn": "8198061",
                    "whol_loan_rmnd_stcn": "21607489", "whol_loan_new_amt": "114013601",
                    "whol_loan_rdmp_amt": "162114051", "whol_loan_rmnd_amt": "446445107",
                    "whol_loan_rmnd_rate": "0.36", "whol_loan_gvrt": "10.09",
                    "whol_stln_new_stcn": "15329", "whol_stln_rdmp_stcn": "14271",
                    "whol_stln_rmnd_stcn": "5665", "whol_stln_rmnd_rate": "0.00",
                    "whol_stln_gvrt": "0.02",
                },
                {
                    "deal_date": "20260728", "stlm_date": "20260730", "stck_prpr": "70000",
                    "whol_loan_new_stcn": "2874878", "whol_loan_rdmp_stcn": "3136670",
                    "whol_loan_rmnd_stcn": "23249181", "whol_loan_new_amt": "57399866",
                    "whol_loan_rdmp_amt": "68878879", "whol_loan_rmnd_amt": "495876769",
                    "whol_loan_rmnd_rate": "0.39", "whol_loan_gvrt": "6.90",
                    "whol_stln_new_stcn": "1567", "whol_stln_rdmp_stcn": "3912",
                    "whol_stln_rmnd_stcn": "4607", "whol_stln_rmnd_rate": "0.00",
                    "whol_stln_gvrt": "0.00",
                },
            ]}
        if path.endswith("inquire-time-dailychartprice"):
            date, anchor = params["FID_INPUT_DATE_1"], params["FID_INPUT_HOUR_1"]
            self.minute_requests.append((date, anchor))
            self.minute_market_divs.append(params["FID_COND_MRKT_DIV_CODE"])
            self.minute_tr_ids.append(tr_id)
            return {"status": "000", "output2": self._minute_rows(date, anchor)}
        # 리포트 심화 3축 — 응답 모양은 scripts/probe_kis_research_axes.py 실측(2026-08-02) 발췌.
        if path.endswith(("invest-opinion", "invest-opbysec")):
            return {"status": "000", "output": [{
                "stck_bsop_date": "20260729", "invt_opnn": "매수",
                "invt_opnn_cls_code": "2", "rgbf_invt_opnn": "중립",
                "rgbf_invt_opnn_cls_code": "3", "mbcr_name": "한국투자",
                "hts_goal_prc": "95000", "stck_prdy_clpr": "70100", "dprt": "-26.2",
                "nday_dprt": "-25.0",
            }]}
        if path.endswith("investor-trade-by-stock-daily"):
            return {"status": "000", "output2": [{
                "stck_bsop_date": "20260730", "stck_clpr": "70100", "acml_vol": "1234567",
                "acml_tr_pbmn": "86542145700", "frgn_ntby_qty": "8359011",
                "frgn_ntby_tr_pbmn": "2099936", "frgn_reg_ntby_qty": "8413406",
                "frgn_reg_ntby_pbmn": "2113789", "frgn_nreg_ntby_qty": "-54395",
                "frgn_nreg_ntby_pbmn": "-13852", "prsn_ntby_qty": "-11681307",
                "prsn_ntby_tr_pbmn": "-2958633", "orgn_ntby_qty": "3618959",
                "orgn_ntby_tr_pbmn": "935049", "ivtr_ntby_qty": "1695857",
                "ivtr_ntby_tr_pbmn": "442896", "fund_ntby_qty": "296441",
                "fund_ntby_tr_pbmn": "70860", "pe_fund_ntby_vol": "1324322",
                "pe_fund_ntby_tr_pbmn": "332808",
            }]}
        if path.endswith("daily-short-sale"):
            return {"status": "000", "output1": {"stck_prpr": "70100"}, "output2": [{
                "stck_bsop_date": "20260730", "stck_clpr": "70100",
                "ssts_cntg_qty": "1700722", "ssts_vol_rlim": "2.91",
                "ssts_tr_pbmn": "428959384500", "ssts_tr_pbmn_rlim": "2.87",
                "avrg_prc": "252221", "acml_ssts_cntg_qty": "43136423",
                "acml_ssts_cntg_qty_rlim": "3.27", "acml_vol": "1234567",
                "acml_tr_pbmn": "86542145700",
            }]}
        if path.endswith("daily-loan-trans"):
            return {"status": "000", "output1": [{
                "bsop_date": "20260730", "stck_prpr": "70100.00", "new_stcn": "5241643",
                "rdmp_stcn": "936771", "prdy_rmnd_vrss": "4304872",
                "rmnd_stcn": "94663584", "rmnd_amt": "24849190",
            }]}
        if not path.endswith("inquire-daily-itemchartprice"):
            raise AssertionError(f"unexpected KIS path in fake quote client: {path}")
        start, end = params["FID_INPUT_DATE_1"], params["FID_INPUT_DATE_2"]
        self.daily_ranges.append((start, end))
        return {"status": "000", "output2": self._daily_rows(start, end)}


# DART 지배구조·자본거래 typed API 의 실응답 발췌(2026-08-02 · scripts/probe_dart_governance.py).
# 005930(내부자·5%·자사주 취득/처분) · 267320 나인테크(CB) · 011370 서한(BW) 실행 결과를 그대로
# 줄인 것이라, 파서가 실제 키/포맷(특히 날짜 3종)을 읽는지가 여기서 검증된다.
_GOVERNANCE_PAYLOADS: dict[str, dict] = {
    "elestock.json": {"status": "000", "list": [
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
    ]},
    "majorstock.json": {"status": "000", "list": [{
        "rcept_no": "20260731000779", "rcept_dt": "2026-07-31", "corp_code": "00126380",
        "corp_name": "삼성전자", "report_tp": "일반", "repror": "삼성물산",
        "stkqy": "1,151,275,799", "stkqy_irds": "-99,646", "stkrt": "19.69",
        "stkrt_irds": "-0.00", "ctr_stkqy": "39,580,000", "ctr_stkrt": "0.68",
        "report_resn": "- 보유주식수 변동",
    }]},
    "tsstkAqDecsn.json": {"status": "000", "list": [{
        "rcept_no": "20260129000003", "corp_cls": "Y", "corp_code": "00126380",
        "corp_name": "삼성전자", "aqpln_stk_ostk": "22,000,000", "aqpln_stk_estk": "-",
        "aqpln_prc_ostk": "3,572,800,000,000", "aqpln_prc_estk": "-",
        "aqexpd_bgd": "2026년 01월 30일", "aqexpd_edd": "2026년 04월 29일",
        "aq_pp": "임직원 주식보상", "aq_mth": "유가증권시장을 통한 장내 매수",
        "aq_dd": "2026년 01월 28일",
    }]},
    "tsstkDpDecsn.json": {"status": "000", "list": [{
        "rcept_no": "20260713000395", "corp_cls": "Y", "corp_code": "00126380",
        "corp_name": "삼성전자", "dppln_stk_ostk": "1,132,477", "dppln_stk_estk": "-",
        "dppln_prc_ostk": "322,755,945,000", "dppln_prc_estk": "-",
        "dpprpd_bgd": "2026년 07월 13일", "dpprpd_edd": "2026년 07월 13일",
        "dp_pp": "임원 등 성과급의 자기주식 지급", "dp_m_mkt": "-", "dp_m_ovtm": "-",
        "dp_m_otc": "-", "dp_m_etc": "1,132,477", "dp_dd": "2026년 07월 13일",
    }]},
    "cvbdIsDecsn.json": {"status": "000", "list": [{
        "rcept_no": "20240502000387", "corp_cls": "K", "corp_code": "00126380",
        "corp_name": "삼성전자", "bddd": "2024년 05월 02일", "bd_knd": "무기명식 사모 전환사채",
        "bd_fta": "10,000,000,000", "bdis_mthn": "사모", "cv_prc": "2,981",
        "cvisstk_cnt": "3,354,579", "cvisstk_tisstk_vs": "7.13",
        "act_mktprcfl_cvprc_lwtrsprc": "2,087", "fdpp_op": "10,000,000,000",
        "fdpp_fclt": "-", "fdpp_bsninh": "-", "fdpp_dtrp": "-", "fdpp_ocsa": "-",
        "fdpp_etc": "-",
    }]},
    "bdwtIsDecsn.json": {"status": "013", "message": "조회된 데이타가 없습니다."},
    "piicDecsn.json": {"status": "013", "message": "조회된 데이타가 없습니다."},
}


# 연간 재무 fixture — 계정 라인은 005930 실제 CFS(2026-08-02 캐시 대조)의 account_id 를 그대로
# 쓴다. ⚠️ 단기차입금만 표준계정코드가 없어 ``-표준계정코드 미사용-`` 인데, 이 문자열은 다른
# 계정도 공유하므로 파서가 **account_nm 폴백**으로만 집어야 한다 — 그 경로를 여기서 실제로 태운다.
# 금액 규모는 조 단위 대형주로 맞춰 BPS(=총자본/상장주식수)가 현재가와 같은 자릿수가 되게 했다.
_ANNUAL_FIXTURE: dict[str, dict[str, tuple[str, str]]] = {
    "2025": {
        "revenue": ("300000000000000", "280000000000000"),
        "operating_profit": ("45000000000000", "30000000000000"),
        "net_income": ("35000000000000", "24000000000000"),
        "assets": ("700000000000000", "660000000000000"),
        "liabilities": ("350000000000000", "360000000000000"),
        "equity": ("350000000000000", "300000000000000"),
        "capital_stock": ("897000000000", "897000000000"),
        "current_assets": ("300000000000000", "260000000000000"),
        "current_liabilities": ("150000000000000", "160000000000000"),
        "gross_profit": ("120000000000000", "100000000000000"),
        "cfo": ("60000000000000", "45000000000000"),
        "eps": ("5900", "4000"),
        "cash": ("40000000000000", "35000000000000"),
        "short_term_financial": ("20000000000000", "18000000000000"),
        "short_term_borrowings": ("10000000000000", "12000000000000"),
        "bonds": ("5000000000000", "6000000000000"),
        "long_term_borrowings": ("15000000000000", "14000000000000"),
        "interest_paid": ("1000000000000", "1200000000000"),
    },
}
_ANNUAL_FIXTURE["2024"] = {
    # 직전 연도 보고서 = 2025 보고서의 frmtrm 값을 당기로, 다시 그 앞 연도를 임의로 낮춘 것.
    name: (prior, str(int(prior) * 9 // 10))
    for name, (_current, prior) in _ANNUAL_FIXTURE["2025"].items()
}
_FIXTURE_ACCOUNTS: tuple[tuple[str, str, str, str], ...] = (
    ("revenue", "IS", "ifrs-full_Revenue", "매출액"),
    ("operating_profit", "IS", "dart_OperatingIncomeLoss", "영업이익"),
    ("net_income", "IS", "ifrs-full_ProfitLoss", "당기순이익"),
    ("gross_profit", "IS", "ifrs-full_GrossProfit", "매출총이익"),
    ("eps", "IS", "ifrs-full_BasicEarningsLossPerShare", "주당순이익"),
    ("assets", "BS", "ifrs-full_Assets", "자산총계"),
    ("liabilities", "BS", "ifrs-full_Liabilities", "부채총계"),
    ("equity", "BS", "ifrs-full_Equity", "자본총계"),
    ("capital_stock", "BS", "ifrs-full_IssuedCapital", "자본금"),
    ("current_assets", "BS", "ifrs-full_CurrentAssets", "유동자산"),
    ("current_liabilities", "BS", "ifrs-full_CurrentLiabilities", "유동부채"),
    ("cash", "BS", "ifrs-full_CashAndCashEquivalents", "현금및현금성자산"),
    ("short_term_financial", "BS",
     "ifrs-full_ShorttermDepositsNotClassifiedAsCashEquivalents", "단기금융상품"),
    ("short_term_borrowings", "BS", "-표준계정코드 미사용-", "단기차입금"),
    ("bonds", "BS", "ifrs-full_NoncurrentPortionOfNoncurrentBondsIssued", "사채"),
    ("long_term_borrowings", "BS",
     "ifrs-full_NoncurrentPortionOfNoncurrentLoansReceived", "장기차입금"),
    ("cfo", "CF", "ifrs-full_CashFlowsFromUsedInOperatingActivities", "영업활동현금흐름"),
    ("interest_paid", "CF",
     "ifrs-full_InterestPaidClassifiedAsOperatingActivities", "이자의 지급"),
    # 표준코드 미부여 문자열을 **다른 계정도 쓴다**는 실제 성질(파서가 코드로 집으면 오염된다).
    ("short_term_financial", "CF", "-표준계정코드 미사용-", "단기금융상품의 순감소(증가)"),
)
_STATEMENT_NAMES = {"IS": "손익계산서", "BS": "재무상태표", "CF": "현금흐름표"}


def _annual_financial_payload(business_year: str) -> dict:
    values = _ANNUAL_FIXTURE[business_year]
    common = {
        "rcept_no": f"2026033100{business_year}", "reprt_code": "11011",
        "bsns_year": business_year, "corp_code": "00126380", "account_detail": "-",
        "thstrm_nm": "당기", "frmtrm_nm": "전기", "currency": "KRW", "ord": "1",
    }
    return {
        "status": "000",
        "list": [
            {
                **common,
                "sj_div": division,
                "sj_nm": _STATEMENT_NAMES[division],
                "account_id": account_id,
                "account_nm": account_name,
                "thstrm_amount": values[key][0],
                "frmtrm_amount": values[key][1],
            }
            for key, division, account_id, account_name in _FIXTURE_ACCOUNTS
        ],
    }


def _dart_get_json(url: str, params: dict[str, str]) -> dict:
    for name, payload in _GOVERNANCE_PAYLOADS.items():
        if url.endswith(name):
            return payload
    if url.endswith("company.json"):
        return {
            "status": "000", "corp_name": "삼성전자주식회사", "stock_name": "삼성전자",
            "stock_code": "005930", "ceo_nm": "대표자", "corp_cls": "Y",
            "induty_code": "264", "est_dt": "19690113", "acc_mt": "12",
            "hm_url": "www.samsung.com", "ir_url": "https://www.samsung.com/sec/ir",
        }
    if url.endswith("fnlttSinglAcntAll.json"):
        if params["fs_div"] != "CFS" or params["bsns_year"] not in _ANNUAL_FIXTURE:
            return {"status": "013", "message": "no data"}
        return _annual_financial_payload(params["bsns_year"])
    if url.endswith("list.json"):
        return {
            "status": "000",
            "list": [{
                "report_nm": "주요사항보고서(자기주식취득결정)",
                "rcept_dt": "20260729", "rcept_no": "20260729000123",
            }],
        }
    raise AssertionError(url)


def _business_document_zip(receipt_no: str) -> bytes:
    xml = (
        "<DOCUMENT><SECTION-1><TITLE>II. 사업의 내용</TITLE>"
        "<SECTION-2><TITLE>1. 사업의 개요</TITLE>"
        "<P>당사는 반도체 제품을 생산ㆍ판매합니다. 해외 생산법인을 운영합니다.</P>"
        "</SECTION-2></SECTION-1>"
        "<SECTION-1><TITLE>III. 재무에 관한 사항</TITLE><P>복제 금지 문장</P></SECTION-1>"
        "</DOCUMENT>"
    ).encode()
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr(f"{receipt_no}.xml", xml)
    return output.getvalue()


def test_kr_producer_loads_only_verbatim_dart_business_facts_with_receipt(tmp_path) -> None:
    receipt_no = "20260331000123"
    byte_calls: list[tuple[str, dict[str, str]]] = []

    def get_json(url: str, params: dict[str, str]) -> dict:
        if url.endswith("list.json") and params.get("pblntf_detail_ty") == "A001":
            return {
                "status": "000",
                "list": [{
                    "report_nm": "사업보고서 (2025.12)",
                    "rcept_no": receipt_no,
                    "rcept_dt": "20260331",
                    "pblntf_detail_ty": "A001",
                }],
            }
        return _dart_get_json(url, params)

    def get_bytes(url: str, params: dict[str, str]) -> bytes:
        byte_calls.append((url, params))
        return _business_document_zip(params["rcept_no"])

    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=_FakeQuoteClient(),
        dart_get_json=get_json,
        dart_get_bytes=get_bytes,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
    )

    assert tuple(fact.text for fact in analysis.business_facts) == (
        "당사는 반도체 제품을 생산ㆍ판매합니다.",
        "해외 생산법인을 운영합니다.",
    )
    assert {fact.receipt_no for fact in analysis.business_facts} == {receipt_no}
    assert all("복제 금지 문장" not in fact.text for fact in analysis.business_facts)
    business = analysis.evidence.section("business")
    assert business.health.value == "LIVE"
    assert business.source == "opendart_document"
    # The sections load concurrently (concurrent_sections): which document is fetched first is
    # thread timing, not part of the contract — each is fetched exactly once.
    assert sorted(byte_calls, key=lambda call: call[1]["rcept_no"]) == [
        (
            "https://opendart.fss.or.kr/api/document.xml",
            {"crtfc_key": "secret", "rcept_no": receipt_no},
        ),
        (
            "https://opendart.fss.or.kr/api/document.xml",
            {"crtfc_key": "secret", "rcept_no": "20260729000123"},
        ),
    ]
    assert analysis.disclosures[0].receipt_no == "20260729000123"
    assert analysis.disclosures[0].document_status == "PARSED"


def test_kr_producer_loads_pit_safe_naver_news_when_credentials_are_configured(tmp_path) -> None:
    fetch_calls: list[tuple[str, dict, dict]] = []

    def fetch(url: str, params: dict, headers: dict) -> dict:
        fetch_calls.append((url, params, headers))
        return {
            "items": [{
                "title": "<b>삼성전자</b> 실적 발표",
                "originallink": "https://news.example/1",
                "description": "삼성전자 실적 발표",
                "pubDate": "Thu, 30 Jul 2026 09:55:00 +0900",
            }],
        }

    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=_FakeQuoteClient(),
        dart_get_json=_dart_get_json,
        dart_api_key="dart-secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        naver_client_id="naver-id",
        naver_client_secret="naver-secret",
        naver_fetch_fn=fetch,
    )

    assert [item.title for item in analysis.news] == ["삼성전자 실적 발표"]
    assert analysis.evidence.section("news").health.value == "LIVE"
    assert fetch_calls[0][1]["query"] == "삼성전자"
    assert fetch_calls[0][2] == {
        "X-Naver-Client-Id": "naver-id",
        "X-Naver-Client-Secret": "naver-secret",
    }
    persisted = str(analysis.to_dict())
    assert "dart-secret" not in persisted
    assert "naver-secret" not in persisted


def test_kr_producer_reuses_exact_kis_sector_taxonomy_with_provenance(tmp_path) -> None:
    taxonomy = KisSectorTaxonomy(
        rows={
            "005930": KisSectorRow(
                code="005930", name="삼성전자", sector="전기·전자",
                sector_code="0013", market="KOSPI",
            )
        },
        fetched_at_utc="2026-07-30T00:30:00+00:00",
        asof="20260730",
        sector_names_fetched_at_utc="2026-07-30T00:20:00+00:00",
    )

    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=_FakeQuoteClient(),
        dart_get_json=_dart_get_json,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        sector_taxonomy=taxonomy,
    )

    assert analysis.identity.sector == "전기·전자"
    identity = analysis.evidence.section("identity")
    assert identity.health.value == "LIVE"
    assert identity.source == "opendart_company+kis_sector_taxonomy"
    assert len(identity.member_revisions) == 2
    assert "sector" not in analysis.missing_capabilities
    assert "industry" in analysis.missing_capabilities
    assert "market_cap_krw" in analysis.missing_capabilities


def test_kr_producer_reuses_same_kis_daily_response_for_verified_market_cap(tmp_path) -> None:
    quote = _FakeQuoteClient()
    original_query = quote.query

    def query(*, tr_id: str, path: str, params: dict[str, str]):
        payload = original_query(tr_id=tr_id, path=path, params=params)
        if path.endswith("inquire-daily-itemchartprice"):
            payload["output1"] = {"hts_avls": "4000000"}
        return payload

    quote.query = query
    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=quote,
        dart_get_json=_dart_get_json,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
    )

    assert analysis.identity.market_cap_krw == 400_000_000_000_000.0
    assert "market_cap_krw" not in analysis.missing_capabilities
    identity = analysis.evidence.section("identity")
    assert identity.source == "opendart_company+kis_daily_market_cap"
    assert len(identity.member_revisions) == 2
    # 시총은 가장 최근 페이지(첫 일봉 콜)의 output1 에서만 온다 — 과거 페이지는 시총 출처가 아니다.
    assert quote.calls[0] == "/uapi/domestic-stock/v1/quotations/inquire-price"
    assert quote.daily_ranges[0][1] == "20260730"


def test_kr_producer_rejects_sector_taxonomy_from_after_analysis_pit(tmp_path) -> None:
    taxonomy = KisSectorTaxonomy(
        rows={}, fetched_at_utc="2026-07-30T01:01:00+00:00", asof="20260730"
    )

    with pytest.raises(ValueError, match="taxonomy fetched_at exceeds analysis PIT"):
        produce_kr_company_analysis(
            CompanyAnalysisRequest(
                symbol="005930", market="KR", fallback_name="삼성전자",
                pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
            ),
            company_store=CompanyAnalysisStore(tmp_path),
            chart_store=ChartSeriesStore(tmp_path),
            quote_client=_FakeQuoteClient(),
            dart_get_json=_dart_get_json,
            dart_api_key="secret",
            corp_code="00126380",
            cache_dir=tmp_path / "cache",
            now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
            sector_taxonomy=taxonomy,
        )


def test_kr_producer_preserves_old_sector_as_stale(
    tmp_path,
) -> None:
    taxonomy = KisSectorTaxonomy(
        rows={
            "005930": KisSectorRow(
                code="005930", name="삼성전자", sector="전기·전자",
                sector_code="0013", market="KOSPI",
            )
        },
        fetched_at_utc="2026-07-29T00:30:00+00:00",
        asof="20260729",
        sector_names_fetched_at_utc="2026-07-29T00:20:00+00:00",
    )
    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=_FakeQuoteClient(),
        dart_get_json=_dart_get_json,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        sector_taxonomy=taxonomy,
    )

    assert analysis.identity.sector == "전기·전자"
    assert analysis.evidence.section("identity").health.value == "STALE"
    assert "identity" in analysis.missing_capabilities


def test_kr_producer_distinguishes_naver_failure_from_verified_empty_news(tmp_path) -> None:
    def broken_fetch(_url: str, _params: dict, _headers: dict) -> dict:
        raise RuntimeError("provider detail must not persist")

    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=_FakeQuoteClient(),
        dart_get_json=_dart_get_json,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        naver_client_id="id",
        naver_client_secret="secret",
        naver_fetch_fn=broken_fetch,
    )

    assert analysis.news == ()
    news = analysis.evidence.section("news")
    assert news.health.value == "BROKEN"
    assert news.error_code == "PROVIDER_ERROR"
    assert "provider detail" not in str(analysis.to_dict())


def test_kr_producer_rejects_partial_naver_credentials_before_fetch(tmp_path) -> None:
    with pytest.raises(ValueError, match="both Naver"):
        produce_kr_company_analysis(
            CompanyAnalysisRequest(
                symbol="005930", market="KR", fallback_name="삼성전자",
                pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
            ),
            company_store=CompanyAnalysisStore(tmp_path),
            chart_store=ChartSeriesStore(tmp_path),
            quote_client=_FakeQuoteClient(),
            dart_get_json=_dart_get_json,
            dart_api_key="secret",
            corp_code="00126380",
            cache_dir=tmp_path / "cache",
            now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
            naver_client_id="id-only",
        )


def test_kr_producer_builds_one_pit_analysis_from_dart_and_accountless_kis(tmp_path) -> None:
    quote = _FakeQuoteClient()
    request = CompanyAnalysisRequest(
        symbol="005930", market="KR", fallback_name="삼성전자",
        pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
    )

    analysis = produce_kr_company_analysis(
        request,
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=quote,
        dart_get_json=_dart_get_json,
        dart_api_key="SECRET_NOT_TO_PERSIST",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        lake_root=tmp_path / "lake",
        investor_flows_window_fn=_FlowWindow(),
    )

    assert analysis.identity.name == "삼성전자"
    assert analysis.identity.corp_code == "00126380"
    assert analysis.financial_periods[0].period == "2025FY"
    assert analysis.financial_periods[0].revenue == 300_000_000_000_000
    assert analysis.disclosures[0].receipt_no == "20260729000123"
    assert analysis.market_snapshot.price == 70100.0
    assert analysis.evidence.section("business").health.value == "UNSUPPORTED"
    assert analysis.evidence.section("identity").health.value == "LIVE"
    assert analysis.evidence.section("fundamentals").health.value == "LIVE"
    assert analysis.evidence.section("disclosures").health.value == "LIVE"
    assert analysis.evidence.section("price_bars").health.value == "LIVE"
    assert "sector" in analysis.missing_capabilities
    assert "industry" in analysis.missing_capabilities
    assert "market_cap_krw" in analysis.missing_capabilities
    assert "ownership" not in analysis.missing_capabilities
    assert analysis.supply_snapshot is not None
    assert analysis.supply_snapshot.source_unit == "KRW"
    assert analysis.evidence.section("ownership").source == "investor_flows"
    assert ChartSeriesStore(tmp_path).load_by_id(analysis.market_snapshot.bar_revision) is not None
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") == analysis
    daily_path = "/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice"
    assert quote.calls[0] == "/uapi/domestic-stock/v1/quotations/inquire-price"
    assert not any(path.endswith("inquire-investor") for path in quote.calls)
    assert quote.calls.count(daily_path) == 8  # 100행/콜 캡 -> 750봉에 8콜
    assert quote.calls.count("/uapi/domestic-stock/v1/quotations/inquire-price") == 1


def test_kr_producer_persists_multi_year_daily_history_by_paging(tmp_path) -> None:
    """대표님 지시(2026-08-01): 일봉 신뢰성 = 기간. 1콜 100행 캡을 페이징으로 넘긴다."""
    quote = _FakeQuoteClient()
    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=quote,
        dart_get_json=_dart_get_json,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
    )

    series = ChartSeriesStore(tmp_path).load_by_id(analysis.market_snapshot.bar_revision)
    assert series is not None
    raw = ChartSeriesStore(tmp_path).load_by_id(analysis.market_snapshot.daily_basis.source_bar_revision)
    assert len(raw.bars) == 750  # 원본 목표 깊이는 유지하고 장중 진행봉만 분석에서 분리
    assert len(series.bars) == 749
    dates = [bar.date for bar in series.bars]
    assert dates == sorted(dates) and len(set(dates)) == len(dates)
    assert dates[-1] == "2026-07-29"
    span_days = (
        datetime.strptime(dates[-1], "%Y-%m-%d") - datetime.strptime(dates[0], "%Y-%m-%d")
    ).days
    assert span_days >= 1000  # 750 거래일 ≈ 2.9년 이상 소급(구 동작 = 약 5개월)
    assert series.interval == "1d" and series.source == "kis_daily_history"
    # 요청 종료일 커서가 페이지마다 과거로 내려간다(경계 중복 없이).
    ends = [end for _, end in quote.daily_ranges]
    assert ends == sorted(ends, reverse=True) and len(set(ends)) == len(ends)


def test_kr_producer_keeps_recent_bars_when_an_older_page_fails(tmp_path) -> None:
    """페이지 부분 실패는 이력 깊이만 줄인다 — 최근 끝은 온전하고 섹션은 살아 있다."""
    quote = _FakeQuoteClient()
    original_query = quote.query
    daily_calls = {"n": 0}

    def query(*, tr_id: str, path: str, params: dict[str, str]):
        if path.endswith("inquire-daily-itemchartprice"):
            daily_calls["n"] += 1
            if daily_calls["n"] >= 3:
                raise RuntimeError("KIS rate limited")
        return original_query(tr_id=tr_id, path=path, params=params)

    quote.query = query
    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=quote,
        dart_get_json=_dart_get_json,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
    )

    assert analysis.evidence.section("price_bars").health.value == "LIVE"
    series = ChartSeriesStore(tmp_path).load_by_id(analysis.market_snapshot.bar_revision)
    assert series is not None
    raw = ChartSeriesStore(tmp_path).load_by_id(analysis.market_snapshot.daily_basis.source_bar_revision)
    assert len(raw.bars) == 200 and raw.bars[-1].date == "2026-07-30"
    assert len(series.bars) == 199
    assert series.bars[-1].date == "2026-07-29"


def test_kr_producer_fails_price_bars_when_first_daily_page_fails(tmp_path) -> None:
    """첫 페이지 실패 = 데이터 자체 부재 — 조용히 짧은 시계열로 위장하지 않는다."""
    quote = _FakeQuoteClient()
    original_query = quote.query

    def query(*, tr_id: str, path: str, params: dict[str, str]):
        if path.endswith("inquire-daily-itemchartprice"):
            raise RuntimeError("KIS down")
        return original_query(tr_id=tr_id, path=path, params=params)

    quote.query = query
    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=quote,
        dart_get_json=_dart_get_json,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
    )

    assert analysis.evidence.section("price_bars").health.value == "BROKEN"
    assert analysis.market_snapshot is None


class _FakeShortProvider:
    """오름차순 아님(역순)으로 돌려줘도 loader 가 정렬해 SSOT 계약을 지키는지 검증용."""

    def __init__(self, days) -> None:
        self._days = days

    def get_short_balances(self, symbol: str, trading_date: str):
        return list(self._days)


def test_kr_producer_wires_krx_short_interest_when_provider_injected(tmp_path) -> None:
    from stockbot.strategies.signals.flow_signals.short_interest import ShortBalanceDay

    # 커버 진행(잔고 급감): 오래된 5.0% → 최신 3.0% (역순 입력으로 정렬 의존 제거 검증).
    # "5관측 전 대비"라 최신 + 5관측(대표님 2026-10-10).
    days = [
        ShortBalanceDay(date="20260727", short_ratio_pct=3.0, balance_qty=1_500_000.0),
        *(ShortBalanceDay(date=f"202607{d}", short_ratio_pct=4.0, balance_qty=2_000_000.0) for d in (24, 23, 22, 21)),
        ShortBalanceDay(date="20260717", short_ratio_pct=5.0, balance_qty=2_500_000.0),
    ]
    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=_FakeQuoteClient(),
        dart_get_json=_dart_get_json,
        dart_api_key="test-dart-key",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        short_provider=_FakeShortProvider(days),
    )

    assert analysis.short_interest is not None
    assert analysis.short_interest.short_ratio_pct == 3.0  # 최신(정렬 후 마지막)
    assert analysis.short_interest.rel_change_pct == pytest.approx((3.0 - 5.0) / 5.0 * 100)
    assert analysis.short_interest.cover_signal is True  # 40% 급감 > 30% 임계
    assert analysis.short_interest.data_date == "2026-07-27"
    # data_date(07-27)가 cutoff(07-30) 대비 3일 → 정상 공표 지연(T+2 + 수집) → LIVE
    assert analysis.evidence.section("short").health.value == "LIVE"
    assert analysis.short_interest.source_revision in {
        analysis.evidence.section("short").revision,
        *analysis.evidence.section("short").member_revisions,
    }


def _dart_get_json_with_quarter(url: str, params: dict[str, str]) -> dict:
    """연간(11011)에 더해 2025년 3Q(11014, 9개월 누적)를 제출한 회사 mock."""
    if url.endswith("fnlttSinglAcntAll.json") and params.get("reprt_code") == "11014":
        if params["bsns_year"] != "2025" or params["fs_div"] != "CFS":
            return {"status": "013", "message": "no data"}
        common = {
            "rcept_no": "20251114000456", "reprt_code": "11014", "bsns_year": "2025",
            "corp_code": "00126380", "sj_div": "IS", "sj_nm": "손익계산서",
            "account_detail": "-", "thstrm_nm": "제57기 3분기", "frmtrm_nm": "제56기 3분기",
            "currency": "KRW", "ord": "1",
        }
        # 실측 컬럼 배치(2026-08-04): 분기 손익의 ``frmtrm_amount`` 는 DART 가 주지 않고
        # 전년 **동기 3개월**이 ``frmtrm_q_amount`` 에 온다. 현금흐름은 연초 누적이다.
        return {"status": "000", "list": [
            {**common, "account_id": "ifrs-full_Revenue", "account_nm": "매출액",
             "thstrm_amount": "225000000", "frmtrm_q_amount": "210000000"},
            {**common, "account_id": "dart_OperatingIncomeLoss", "account_nm": "영업이익",
             "thstrm_amount": "22000000", "frmtrm_q_amount": "15000000"},
            {**common, "account_id": "ifrs-full_ProfitLoss", "account_nm": "당기순이익",
             "thstrm_amount": "18000000", "frmtrm_q_amount": "13000000"},
            {**common, "sj_div": "CF", "sj_nm": "현금흐름표",
             "account_id": "ifrs-full_CashFlowsFromUsedInOperatingActivities",
             "account_nm": "영업활동현금흐름",
             "thstrm_amount": "30000000", "frmtrm_q_amount": "24000000"},
        ]}
    return _dart_get_json(url, params)


def test_kr_producer_includes_recent_quarterly_periods_alongside_annual(tmp_path) -> None:
    request = CompanyAnalysisRequest(
        symbol="005930", market="KR", fallback_name="삼성전자",
        pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
    )

    analysis = produce_kr_company_analysis(
        request,
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=_FakeQuoteClient(),
        dart_get_json=_dart_get_json_with_quarter,
        dart_api_key="test-dart-key",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
    )

    by_type: dict[str, list] = {}
    for period in analysis.financial_periods:
        by_type.setdefault(period.period_type, []).append(period)
    assert any(p.period == "2025FY" for p in by_type.get("ANNUAL", []))
    quarters = by_type.get("QUARTERLY", [])
    assert len(quarters) == 1
    assert quarters[0].period == "2025 3Q" and quarters[0].fiscal_quarter == 3
    assert quarters[0].revenue == 225_000_000
    assert quarters[0].revenue_yoy_pct == pytest.approx((225000000 - 210000000) / 210000000 * 100)
    # SC-4: 한 분기 행 안에서 손익(3개월)과 현금흐름(누적)의 기간이 다르다는 사실이 각인된다.
    # 이 mock 은 3Q 하나만 제출하므로 형제 분기가 없어 현금흐름은 누적인 채로 남는다.
    assert quarters[0].income_basis == "QUARTER_3M"
    assert quarters[0].cash_flow_basis == "YTD_CUMULATIVE"
    assert quarters[0].operating_cash_flow == 30_000_000
    # 밸류에이션은 분기(11014)가 아니라 연간(11011) 재무에 앵커된다(EPS 오염 방지).
    assert analysis.valuation is not None
    assert "11011" in analysis.valuation.fundamentals_revision
    assert "11014" not in analysis.valuation.fundamentals_revision
    # 모든 분기 period 도 fundamentals evidence 로 pin 된다.
    pinned = {
        analysis.evidence.section("fundamentals").revision,
        *analysis.evidence.section("fundamentals").member_revisions,
    }
    assert quarters[0].source_revision in pinned
    assert "SECRET_NOT_TO_PERSIST" not in str(analysis.to_dict())


def test_kr_producer_refuses_account_bearing_quote_client_before_fetch(tmp_path) -> None:
    quote = _FakeQuoteClient()
    quote.config.account_no = "12345678"

    try:
        produce_kr_company_analysis(
            CompanyAnalysisRequest(
                symbol="005930", market="KR", fallback_name="삼성전자",
                pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
            ),
            company_store=CompanyAnalysisStore(tmp_path),
            chart_store=ChartSeriesStore(tmp_path),
            quote_client=quote,
            dart_get_json=_dart_get_json,
            dart_api_key="secret",
            corp_code="00126380",
            cache_dir=tmp_path / "cache",
            now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        )
    except RuntimeError as exc:
        assert "account-less" in str(exc)
    else:
        raise AssertionError("account-bearing quote client must be rejected")

    assert quote.calls == []


def test_kr_producer_can_use_exact_pinned_market_loader_without_kis(tmp_path) -> None:
    quote = _FakeQuoteClient()
    quote.config.account_no = "must-not-be-inspected"
    request = CompanyAnalysisRequest(
        symbol="005930", market="KR", fallback_name="삼성전자",
        pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
    )

    def pinned_market(inner: CompanyAnalysisRequest) -> SectionLoad[MarketSnapshot]:
        return SectionLoad(
            evidence=SourceEvidence(
                source="candidate_pin", section="price_bars", revision="market.pin1",
                member_revisions=("bars.pin1",), as_of=inner.pit_cutoff,
                health=EvidenceHealth.LIVE, coverage=1.0,
            ),
            payload=MarketSnapshot(
                price=70100.0, price_as_of=inner.pit_cutoff, bar_revision="bars.pin1",
            ),
        )

    analysis = produce_kr_company_analysis(
        request,
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=quote,
        dart_get_json=_dart_get_json,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        market_loader=pinned_market,
        pinned_supply=SupplySnapshot(
            data_date="2026-07-29",
            observed_at="2026-07-30T00:59:00+00:00",
            source_unit="KIS_TR_PBMN",
            source_revision="candidate-supply:pin1",
            foreign_net_buy=500.0,
            institution_net_buy=400.0,
        ),
    )

    assert analysis.market_snapshot is not None
    assert analysis.market_snapshot.bar_revision == "bars.pin1"
    assert analysis.supply_snapshot is not None
    assert analysis.supply_snapshot.source_revision == "candidate-supply:pin1"
    assert analysis.evidence.section("ownership").source == "candidate_scan_supply"
    assert quote.calls == []


def test_kr_producer_marks_verified_missing_financials_empty_and_keeps_other_sections(
    tmp_path,
) -> None:
    def no_financials(url: str, params: dict[str, str]) -> dict:
        if url.endswith("fnlttSinglAcntAll.json"):
            return {"status": "013", "message": "no data"}
        return _dart_get_json(url, params)

    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=_FakeQuoteClient(),
        dart_get_json=no_financials,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
    )

    assert analysis.financial_periods == ()
    assert analysis.evidence.section("fundamentals").health.value == "EMPTY"
    assert "fundamentals" not in analysis.missing_capabilities
    assert analysis.identity.name == "삼성전자"
    assert analysis.disclosures
    assert analysis.market_snapshot is not None


def test_kr_producer_isolates_kis_market_failure_and_still_saves_dart_analysis(tmp_path) -> None:
    quote = _FakeQuoteClient()

    def bad_query(*, tr_id: str, path: str, params: dict[str, str]):
        quote.calls.append(path)
        return {"output": {"stck_prpr": ""}}

    quote.query = bad_query
    analysis = produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=quote,
        dart_get_json=_dart_get_json,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
    )

    assert analysis.market_snapshot is None
    assert analysis.evidence.section("price_bars").health.value == "BROKEN"
    assert analysis.financial_periods
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") == analysis


def test_kr_investor_flows_read_failure_isolates_ownership_from_price_and_bars(tmp_path) -> None:
    def broken_window(*args, **kwargs):
        raise RuntimeError("investor_flows partition unreadable")

    analysis = _produce(tmp_path, _FakeQuoteClient(), investor_flows_window_fn=broken_window)

    assert analysis.market_snapshot is not None
    assert analysis.evidence.section("price_bars").health.value == "LIVE"
    assert analysis.supply_snapshot is None and analysis.investor_flow is None
    for name in ("ownership", "investor_flow"):
        assert "investor_flows 읽기 실패" in analysis.evidence.section(name).blank_reason
        assert name in analysis.missing_capabilities


# ---------------------------------------------------------------------------
# 리포트 심화 3축 배선 — 컨센서스 / 일별 수급 분해 / 공매도·대차 시계열
# ---------------------------------------------------------------------------


def _flow_cell(trust: float = 1_695_857.0, registered: float = 8_413_406.0, *, flow_id: str = "kis:KR:005930:x:0") -> dict:
    groups = {
        group: {"net_qty": 10.0, "net_value": 10_000_000.0}
        for group in (
            "foreign", "foreign_registered", "foreign_unregistered", "individual", "institution",
            "securities", "investment_trust", "private_fund", "bank", "insurance", "merchant_bank",
            "pension", "other_corporation", "other_financial",
        )
    }
    groups["investment_trust"] = {"net_qty": trust, "net_value": 21_000_000.0}
    groups["foreign_registered"] = {"net_qty": registered, "net_value": 52_000_000.0}
    return {"flow_id": flow_id, "revision": 0, "groups": groups}


class _FlowWindow:
    """``stockcore.investor_flows_window`` 대역 — 묻는 세션 전부 행(마지막 세션 직전은 거래 없음)."""

    def __init__(self, *, missing_last: int = 0, empty: bool = False, hole_at: int | None = None) -> None:
        self.calls: list[dict] = []
        self.missing_last = missing_last
        self.empty = empty
        self.hole_at = hole_at

    def __call__(self, root, sessions, cutoff_ns, *, tickers, mode, groups):
        self.calls.append(
            {"root": root, "sessions": list(sessions), "cutoff_ns": cutoff_ns, "tickers": tickers, "mode": mode, "groups": groups}
        )
        cells = []
        for i, day in enumerate(sessions):
            if self.empty or i >= len(sessions) - self.missing_last or i == self.hole_at:
                cells.append(None)
            elif i == len(sessions) - 2 - self.missing_last:
                cells.append("NO_TRADE")
            else:
                cells.append(_flow_cell(flow_id=f"kis:KR:005930:{day}:0"))
        return {"sessions": list(sessions), "covered": [True] * len(sessions), "cells": dict.fromkeys(tickers, cells)}


def _produce(tmp_path, quote, **kwargs):
    kwargs.setdefault("lake_root", tmp_path / "lake")
    kwargs.setdefault("investor_flows_window_fn", _FlowWindow())
    return produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=quote,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        **{"dart_get_json": _dart_get_json, **kwargs},
    )


def test_kr_forming_daily_observation_cannot_change_completed_indicators_or_drawdown(tmp_path):
    baseline = _produce(tmp_path / "before", _FakeQuoteClient())
    quote = _FakeQuoteClient()
    original_query = quote.query
    def query(*, tr_id, path, params):
        payload = original_query(tr_id=tr_id, path=path, params=params)
        if path.endswith("inquire-daily-itemchartprice"):
            for row in payload.get("output2", []):
                if row.get("stck_bsop_date") == "20260730":
                    row["stck_clpr"] = "100000"
                    row["stck_hgpr"] = "100100"
        return payload
    quote.query = query
    changed = _produce(tmp_path / "after", quote)
    assert changed.technicals.bar_revision == baseline.technicals.bar_revision
    assert changed.technicals.atr14 == baseline.technicals.atr14
    assert changed.technicals.sma20 == baseline.technicals.sma20
    assert changed.technicals.vp_poc == baseline.technicals.vp_poc
    assert changed.technicals.swing_support == baseline.technicals.swing_support
    assert changed.derived_metrics.drawdown == baseline.derived_metrics.drawdown
    assert changed.market_snapshot.daily_basis.source_bar_revision != baseline.market_snapshot.daily_basis.source_bar_revision
    assert changed.market_snapshot.daily_basis.completed_through == "2026-07-29"
    assert CompanyAnalysisStore(tmp_path / "after").load("KR", "005930") == changed


def test_unknown_completion_calendar_preserves_quote_but_never_manufactures_indicators_or_settled_date(tmp_path, monkeypatch):
    import stockbot.analysis.daily_analysis_basis as daily
    def unknown(*args):
        raise ValueError("calendar coverage unavailable")
    monkeypatch.setattr(daily, "_session", unknown)
    analysis = _produce(tmp_path, _FakeQuoteClient())
    assert analysis.market_snapshot.price == 70100
    assert analysis.market_snapshot.daily_basis.status == "NOT_READY"
    assert analysis.technicals is None and analysis.investor_flow is None
    assert analysis.derived_metrics.drawdown is None
    assert "미확인" in dict(analysis.derived_metrics.blank_reasons)["drawdown"]
    assert "미확인" in analysis.market_snapshot.daily_basis.blank_reason


def test_completed_daily_basis_cannot_lose_source_calendar_or_receipt_pins(tmp_path):
    analysis = _produce(tmp_path, _FakeQuoteClient())
    basis = analysis.market_snapshot.daily_basis
    for required in (basis.source_bar_revision, basis.calendar_revision, basis.revision):
        sections = tuple(replace(row, member_revisions=tuple(pin for pin in row.member_revisions if pin != required))
                         for row in analysis.evidence.sections)
        with pytest.raises(CompanyAnalysisContractError, match="daily analysis basis"):
            replace(analysis, evidence=replace(analysis.evidence, sections=sections))


def test_kr_producer_persists_consensus_investor_flow_and_short_flow(tmp_path) -> None:
    quote = _FakeQuoteClient()

    analysis = _produce(tmp_path, quote)

    assert analysis.consensus is not None
    assert analysis.consensus.opinions[0].firm == "한국투자"
    assert analysis.consensus.opinions[0].change == "CHANGED"  # 중립 -> 매수
    assert analysis.consensus.target_price_avg == 95_000.0
    assert analysis.consensus.window_end == "2026-07-30"
    assert analysis.evidence.section("consensus").health.value == "LIVE"

    assert analysis.investor_flow is not None
    assert analysis.investor_flow.decomposed is True
    assert analysis.investor_flow.source == "investor_flows"
    assert analysis.investor_flow.value_unit == "KRW"
    assert analysis.investor_flow.rows[-1].investment_trust_net_qty == 1_695_857.0
    assert analysis.investor_flow.rows[-1].foreign_registered_net_qty == 8_413_406.0
    assert analysis.investor_flow.rows[-1].close is None  # 데이터셋 밖 — 수정주가 일봉과 섞지 않는다
    assert analysis.evidence.section("investor_flow").health.value == "LIVE"

    assert analysis.short_flow is not None
    assert analysis.short_flow.sale_rows[-1].short_volume_ratio_pct == 2.91
    assert analysis.short_flow.loan_rows[-1].balance_qty == 94_663_584.0
    assert analysis.short_flow.sources == ("FHPST04830000", "HHPST074500C0")
    assert analysis.evidence.section("short_flow").health.value == "LIVE"

    # 저장본에서 다시 읽어도 같은 값이어야 한다(영속 왕복).
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") == analysis
    for name in ("consensus", "investor_flow", "short_flow"):
        assert name not in analysis.missing_capabilities


def test_kr_producer_reads_investor_flows_for_the_completed_sessions(tmp_path) -> None:
    """수급 = 정본 investor_flows(DAT-29 ②) — KIS 수급 TR 0콜, 세션 = 완료 일봉 날짜(진행봉 제외), LIVE · 기준 시각."""
    quote = _FakeQuoteClient()
    window = _FlowWindow()
    analysis = _produce(tmp_path, quote, investor_flows_window_fn=window)

    [call] = window.calls
    assert call["sessions"][-1] == "2026-07-29"  # 7/30 10시 KST의 당일 진행봉은 묻지 않는다
    assert len(call["sessions"]) == 30
    assert call["mode"] == "LIVE" and call["tickers"] == ["005930"]
    assert call["cutoff_ns"] == int(datetime(2026, 7, 30, 1, 0, tzinfo=UTC).timestamp()) * 1_000_000_000
    assert call["root"] == str(tmp_path / "lake")
    assert "other" not in call["groups"] and len(call["groups"]) == 14
    assert not any(path.endswith("investor-trade-by-stock-daily") for path in quote.calls)
    rows = analysis.investor_flow.rows
    assert len(rows) == 30
    # 거래 없음 = 14군 0(모름이 아니다).
    assert rows[-2].foreign_net_qty == 0.0 and rows[-2].pension_net_value == 0.0


def test_kr_investor_flow_not_yet_ingested_is_stale_not_zero(tmp_path) -> None:
    analysis = _produce(tmp_path, _FakeQuoteClient(), investor_flows_window_fn=_FlowWindow(missing_last=2))
    rows = analysis.investor_flow.rows
    assert rows[-1].date == "2026-07-27"
    section = analysis.evidence.section("investor_flow")
    assert section.health.value == "STALE"
    assert "2026-07-27" in section.blank_reason and "2개" in section.blank_reason


def test_kr_investor_flow_cut_by_an_unknown_session_says_how_short_it_is(tmp_path) -> None:
    window = _FlowWindow(hole_at=19)
    analysis = _produce(tmp_path, _FakeQuoteClient(), investor_flows_window_fn=window)
    sessions = window.calls[0]["sessions"]
    rows = analysis.investor_flow.rows
    assert len(rows) == 10 and rows[0].date == sessions[20]
    section = analysis.evidence.section("investor_flow")
    assert section.health.value == "LIVE"  # 최근은 다 있다 — 과거가 끊겼을 뿐
    assert section.coverage == 10 / 30
    assert f"{sessions[19]} 모름" in section.blank_reason and "(10/30)" in section.blank_reason


def test_kr_investor_flow_without_a_known_session_or_lake_is_missing(tmp_path) -> None:
    empty = _produce(tmp_path / "a", _FakeQuoteClient(), investor_flows_window_fn=_FlowWindow(empty=True))
    assert empty.investor_flow is None
    assert "investor_flows" in empty.evidence.section("investor_flow").blank_reason
    no_lake = _produce(tmp_path / "b", _FakeQuoteClient(), lake_root=None)
    assert no_lake.investor_flow is None
    assert "canonical lake" in no_lake.evidence.section("investor_flow").blank_reason
    assert "investor_flow" in no_lake.missing_capabilities
    # ownership 스냅샷도 같은 창 — 모름은 0 이 아니라 빈 구획이다.
    for analysis in (empty, no_lake):
        assert analysis.supply_snapshot is None
        assert "ownership" in analysis.missing_capabilities


class _EditedFlowWindow(_FlowWindow):
    """기본 창을 받은 뒤 칸 몇 개를 바꾼다 — ``edits`` = {뒤에서 n번째: 칸 | 칸을 바꾸는 함수}."""

    def __init__(self, edits: dict, **kwargs) -> None:
        super().__init__(**kwargs)
        self.edits = edits

    def __call__(self, root, sessions, cutoff_ns, *, tickers, mode, groups):
        window = super().__call__(root, sessions, cutoff_ns, tickers=tickers, mode=mode, groups=groups)
        cells = window["cells"][tickers[0]]
        for back, edit in self.edits.items():
            cells[-back] = edit(cells[-back]) if callable(edit) else edit
        return window


def _with_net_values(foreign, institution):
    def edit(cell):
        cell["groups"]["foreign"]["net_value"] = foreign
        cell["groups"]["institution"]["net_value"] = institution
        return cell
    return edit


def test_kr_ownership_snapshot_is_the_latest_investor_flows_row_in_won(tmp_path) -> None:
    """DAT-29 ⓑ — ownership 1일 스냅샷 = investor_flows 의 기준 시각 LIVE 최신 행, 금액 = 원(백만원 아님)."""
    quote = _FakeQuoteClient()
    window = _EditedFlowWindow({1: _with_net_values(1_234_000_000.0, -567_000_000.0)})
    analysis = _produce(tmp_path, quote, investor_flows_window_fn=window)

    supply = analysis.supply_snapshot
    assert supply is not None
    assert supply.source_unit == "KRW"
    assert supply.data_date == "2026-07-29"  # 완료 세션의 마지막 — 진행 중인 7/30 이 아니다
    assert (supply.foreign_net_buy, supply.institution_net_buy) == (1_234_000_000.0, -567_000_000.0)
    section = analysis.evidence.section("ownership")
    assert section.source == "investor_flows" and section.health.value == "LIVE"
    assert len(window.calls) == 1  # 수급 분해와 같은 창 한 번
    assert not any(path.endswith("inquire-investor") for path in quote.calls)
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") == analysis


def test_kr_ownership_snapshot_not_yet_ingested_is_stale_previous_session(tmp_path) -> None:
    analysis = _produce(tmp_path, _FakeQuoteClient(), investor_flows_window_fn=_FlowWindow(missing_last=2))
    assert analysis.supply_snapshot.data_date == "2026-07-27"
    section = analysis.evidence.section("ownership")
    assert section.health.value == "STALE" and "2개" in section.blank_reason


def test_kr_ownership_snapshot_keeps_an_unknown_group_unknown(tmp_path) -> None:
    one_blank = _produce(
        tmp_path / "a", _FakeQuoteClient(),
        investor_flows_window_fn=_EditedFlowWindow({1: _with_net_values(3_000_000.0, None)}),
    )
    assert one_blank.supply_snapshot.data_date == "2026-07-29"
    assert one_blank.supply_snapshot.foreign_net_buy == 3_000_000.0
    assert one_blank.supply_snapshot.institution_net_buy is None  # 0 이 아니다

    # 최신 행에 두 군 다 값이 없으면 그 날을 0 으로 만들지 않고 이전 실제 행을 쓴다(그 사이 거래 없음 1세션).
    both_blank = _produce(
        tmp_path / "b", _FakeQuoteClient(),
        investor_flows_window_fn=_EditedFlowWindow({1: _with_net_values(None, None)}),
    )
    supply = both_blank.supply_snapshot
    assert supply.data_date == "2026-07-27" and supply.foreign_net_buy == 10_000_000.0
    section = both_blank.evidence.section("ownership")
    assert section.health.value == "STALE"
    assert "거래 없음" in section.blank_reason


def test_kr_ownership_snapshot_uses_no_trade_zero_only_without_any_row(tmp_path) -> None:
    sessions_back = range(1, 31)
    only_no_trade = _EditedFlowWindow({1: "NO_TRADE", **{n: None for n in sessions_back if n != 1}})
    analysis = _produce(tmp_path, _FakeQuoteClient(), investor_flows_window_fn=only_no_trade)
    supply = analysis.supply_snapshot
    assert supply.data_date == "2026-07-29"
    assert (supply.foreign_net_buy, supply.institution_net_buy) == (0.0, 0.0)  # 거래 없음 = 사실 0
    assert "거래 없음" in analysis.evidence.section("ownership").blank_reason


def test_kr_producer_isolates_each_research_axis_failure(tmp_path) -> None:
    quote = _FakeQuoteClient()
    original_query = quote.query

    def query(*, tr_id: str, path: str, params: dict[str, str]):
        if path.endswith(("invest-opinion", "invest-opbysec")):
            raise RuntimeError("KIS rate limited")
        if path.endswith("daily-loan-trans"):
            raise RuntimeError("KIS loan transport failed")
        return original_query(tr_id=tr_id, path=path, params=params)

    quote.query = query
    analysis = _produce(tmp_path, quote)

    assert analysis.consensus is None
    assert analysis.evidence.section("consensus").health.value == "BROKEN"
    assert "consensus" in analysis.missing_capabilities
    # 대차만 죽어도 공매도 거래 시계열은 남고, 사유가 영수증에 적힌다.
    assert analysis.short_flow is not None and analysis.short_flow.loan_rows == ()
    assert analysis.short_flow.sources == ("FHPST04830000",)
    assert "대차" in analysis.evidence.section("short_flow").blank_reason
    assert analysis.investor_flow is not None
    assert analysis.market_snapshot is not None


def test_kr_producer_marks_successful_empty_consensus_as_empty_not_unsupported(tmp_path) -> None:
    quote = _FakeQuoteClient()
    original_query = quote.query

    def query(*, tr_id: str, path: str, params: dict[str, str]):
        if path.endswith(("invest-opinion", "invest-opbysec")):
            return {"rt_cd": "0", "msg_cd": "MCA00000", "output": []}
        return original_query(tr_id=tr_id, path=path, params=params)

    quote.query = query
    analysis = _produce(tmp_path, quote)

    evidence = analysis.evidence.section("consensus")
    assert analysis.consensus is None
    assert evidence.health is EvidenceHealth.EMPTY
    assert evidence.blank_reason == "KIS 공식 투자의견 최근 1년 조회 결과 데이터 없음"
    assert "consensus" not in analysis.missing_capabilities


def test_kr_producer_uses_fnspace_aggregate_only_when_kis_is_empty(tmp_path) -> None:
    quote = _FakeQuoteClient()
    original_query = quote.query

    def query(*, tr_id: str, path: str, params: dict[str, str]):
        if path.endswith(("invest-opinion", "invest-opbysec")):
            return {"rt_cd": "0", "msg_cd": "MCA00000", "output": []}
        return original_query(tr_id=tr_id, path=path, params=params)

    quote.query = query
    analysis = _produce(
        tmp_path, quote, fnspace_api_key="paid-key",
        fnspace_fetch_fn=lambda _url, _params: {
            "success": "true", "dataset": [{"DATA": [{
                "DT": "2026-07-30", "E610100": 4.1, "E612500": 99000,
                "E610500": 22, "E610560": 20,
            }]}],
        },
    )

    assert analysis.consensus is not None
    assert analysis.consensus.opinions == ()
    assert analysis.consensus.target_price_avg == 99_000
    assert analysis.consensus.aggregate_opinion_score == 4.1
    assert analysis.evidence.section("consensus").source.startswith("FnGuide FnSpace")


def test_kr_producer_never_calls_fnspace_when_kis_has_consensus(tmp_path) -> None:
    def forbidden(*_args, **_kwargs):
        raise AssertionError("FnSpace must not run while KIS has rows")

    analysis = _produce(
        tmp_path, _FakeQuoteClient(), fnspace_api_key="paid-key", fnspace_fetch_fn=forbidden,
    )
    assert analysis.consensus is not None
    assert analysis.consensus.opinions
    assert analysis.evidence.section("consensus").source == "FHKST663300C0+FHKST663400C0"


def test_kr_producer_marks_research_axes_unsupported_without_a_quote_client(tmp_path) -> None:
    """후보 pin 재분석 경로는 quote_client 가 없다 — 호출 대신 UNSUPPORTED 영수증을 남긴다."""

    def market_loader(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="candidate_pinned_chart_and_mark", section="price_bars",
                revision="pinned-market", member_revisions=("pinned-bars",),
                as_of=request.pit_cutoff, health=EvidenceHealth.LIVE, coverage=1.0,
            ),
            payload=MarketSnapshot(
                price=70100.0, price_as_of=request.pit_cutoff, bar_revision="pinned-bars"
            ),
        )

    analysis = _produce(tmp_path, None, market_loader=market_loader)

    assert analysis.consensus is None
    assert analysis.investor_flow is None and analysis.short_flow is None
    for name in ("consensus", "investor_flow", "short_flow"):
        section = analysis.evidence.section(name)
        assert section.health.value == "UNSUPPORTED"
        assert section.blank_reason is not None
        assert name in analysis.missing_capabilities


def test_kr_analysis_kis_call_budget_is_bounded(tmp_path) -> None:
    """분석 1건의 KIS 콜 수를 계약으로 못박는다 — rate-limit 은 앱키 단위 프로세스 전역이라
    축이 늘 때마다 조용히 콜이 붙으면 가동 중 러너의 스캔이 굶는다.

    2026-08-02 심화 배선의 콜 증분: PBR/BPS·F-Score·순차입금·베타는 **0콜**(이미 받는 응답과
    디스크 캐시에서 파생), 신용잔고만 +1콜이다. 장중 1분 원천 20콜을 빼면 축 콜은 16 = 예산 22 이내.
    """
    quote = _FakeQuoteClient()

    _produce(tmp_path, quote)

    counts = collections.Counter(path.rsplit("/", 1)[-1] for path in quote.calls)
    assert counts == {
        "inquire-price": 1,
        "inquire-daily-itemchartprice": 8,    # 750봉 / 100행 캡
        "inquire-time-dailychartprice": 24,   # KRX 5일 20콜 + 표시 전용 당일 NXT 최대 4콜
        "invest-opinion": 1,                  # 컨센서스 원장
        "invest-opbysec": 1,                  # 컨센서스 보강
        "daily-short-sale": 1,                # 공매도 거래 시계열
        "daily-loan-trans": 1,                # 대차 시계열
        "daily-credit-balance": 1,            # 신용잔고 시계열(2026-08-02 추가)
    }
    assert sum(counts.values()) == 38  # 수급 분해·ownership 스냅샷은 investor_flows 데이터셋(0콜)
    assert quote.minute_market_divs.count("J") == 20
    assert quote.minute_market_divs.count("NX") == 4
    assert sum(counts.values()) - counts["inquire-time-dailychartprice"] <= 22


def test_kr_analysis_dart_call_budget_is_bounded(tmp_path) -> None:
    """DART 콜도 같은 이유로 못박는다(일일 한도 20,000 · 캐시 히트는 콜이 아니다).

    지배구조 4축은 endpoint 7종 = 7콜이고, 그 밖의 DART 조회(회사개황·재무 연간3+분기4·공시목록·
    사업보고서)는 기존 그대로다. 두 번째 분석에서 캐시가 도는지도 같이 잠근다.
    """
    urls: list[str] = []

    def get_json(url: str, params: dict[str, str]) -> dict:
        urls.append(url.rsplit("/", 1)[-1])
        return _dart_get_json(url, params)

    _produce(tmp_path, _FakeQuoteClient(), dart_get_json=get_json)

    counts = collections.Counter(urls)
    governance = {
        "elestock.json", "majorstock.json", "tsstkAqDecsn.json", "tsstkDpDecsn.json",
        "cvbdIsDecsn.json", "bdwtIsDecsn.json", "piicDecsn.json",
    }
    assert {name: counts[name] for name in governance} == dict.fromkeys(governance, 1)
    assert sum(counts[name] for name in governance) == 7

    urls.clear()
    _produce(tmp_path, _FakeQuoteClient(), dart_get_json=get_json)
    # 같은 창의 두 번째 분석은 요청키 캐시가 받아 지배구조 콜이 0 이다(콜 예산의 실효 상한).
    assert [name for name in urls if name in governance] == []


# ---------------------------------------------------------------------------
# Wave 3 — 1·5·15분봉 배선 + 파생 지표(전고 낙폭 · 우선주 괴리 · 시총)
# ---------------------------------------------------------------------------


def _taxonomy_with_preferred() -> KisSectorTaxonomy:
    """005930 보통주 + 005935 우선주(마스터 실물 이름 규칙 그대로)."""
    return KisSectorTaxonomy(
        rows={
            "005930": KisSectorRow(
                code="005930", name="삼성전자", sector="전기·전자",
                sector_code="0013", market="KOSPI",
            ),
            "005935": KisSectorRow(
                code="005935", name="삼성전자우", sector="전기·전자",
                sector_code="0013", market="KOSPI",
            ),
            "000660": KisSectorRow(
                code="000660", name="SK하이닉스", sector="전기·전자",
                sector_code="0013", market="KOSPI",
            ),
        },
        fetched_at_utc="2026-07-30T00:30:00+00:00",
        asof="20260730",
        sector_names_fetched_at_utc="2026-07-30T00:20:00+00:00",
    )


def test_kr_producer_saves_one_five_fifteen_minute_series_pinned_by_the_same_revision(tmp_path) -> None:
    quote = _FakeQuoteClient()

    analysis = _produce(tmp_path, quote)

    snapshot = analysis.market_snapshot
    assert snapshot.price_currency == "KRW"
    assert snapshot.intraday_interval == "15m"
    assert snapshot.intraday_bar_revision is not None
    assert snapshot.intraday_bar_revision != snapshot.bar_revision
    pins = dict(snapshot.intraday_bar_revisions)
    assert tuple(pins) == ("1m", "5m", "15m")
    assert pins["15m"] == snapshot.intraday_bar_revision
    # price_bars 영수증이 일봉·세 분봉 모두를 pin 한다(계약이 요구하는 provenance).
    assert set(pins.values()) <= set(analysis.evidence.section("price_bars").member_revisions)

    store = ChartSeriesStore(tmp_path)
    for interval, revision in pins.items():
        saved = store.load("KR", "005930", interval)
        assert saved is not None and saved.bar_set_id == revision
        assert store.load_by_id(revision) == saved
    series = store.load("KR", "005930", "15m")
    assert series is not None and series.bar_set_id == snapshot.intraday_bar_revision
    assert store.load_by_id(snapshot.intraday_bar_revision) == series
    assert series.source == "kis_daily_minute_history"
    assert series.timezone == "Asia/Seoul"
    # 5 거래일 요청. 마지막 날(분석 PIT 당일 10:00 KST)은 완료 구간만 남는다.
    assert {bar.date[:10] for bar in series.bars} == {
        "2026-07-24", "2026-07-27", "2026-07-28", "2026-07-29", "2026-07-30",
    }
    labels = [bar.date[11:] for bar in series.bars if bar.date.startswith("2026-07-29")]
    assert labels[0] == "09:00"
    assert labels[-1] == "15:30"
    assert len(labels) == 27  # 09:00~15:15 26구간 + 종가단일가 15:30


def test_fifteen_minute_series_never_emits_a_bucket_that_ends_after_the_pit(tmp_path) -> None:
    """PIT = 2026-07-30 10:00 KST → 그날 09:45 구간까지만(10:00 초과 구간은 진행 중)."""
    quote = _FakeQuoteClient()

    analysis = _produce(tmp_path, quote)

    series = ChartSeriesStore(tmp_path).load("KR", "005930", "15m")
    today = [bar.date[11:] for bar in series.bars if bar.date.startswith("2026-07-30")]
    assert today == ["09:00", "09:15", "09:30", "09:45"]
    one = ChartSeriesStore(tmp_path).load("KR", "005930", "1m")
    five = ChartSeriesStore(tmp_path).load("KR", "005930", "5m")
    assert [bar.date[11:] for bar in one.bars if bar.date.startswith("2026-07-30")][-1] == "09:59"
    assert [bar.date[11:] for bar in five.bars if bar.date.startswith("2026-07-30")][-1] == "09:55"
    assert analysis.evidence.section("price_bars").blank_reason is None


def test_kr_analysis_persists_completed_nxt_bars_as_display_only_history(tmp_path) -> None:
    quote = _FakeQuoteClient()
    original_query = quote.query

    def query(*, tr_id: str, path: str, params: dict[str, str]):
        if (
            path.endswith("inquire-time-dailychartprice")
            and params.get("FID_COND_MRKT_DIV_CODE") == "NX"
        ):
            quote.calls.append(path)
            quote.minute_requests.append((params["FID_INPUT_DATE_1"], params["FID_INPUT_HOUR_1"]))
            quote.minute_market_divs.append("NX")
            rows = []
            for minute in range(50):
                label = f"08{minute:02d}00"
                rows.append({
                    "stck_bsop_date": "20260730", "stck_cntg_hour": label,
                    "stck_oprc": "70000", "stck_hgpr": "70100", "stck_lwpr": "69900",
                    "stck_prpr": str(70000 + minute), "cntg_vol": "100",
                })
            return {"status": "000", "output2": list(reversed(rows))}
        return original_query(tr_id=tr_id, path=path, params=params)

    quote.query = query
    _produce(tmp_path, quote)

    saved = read_json_or_none(display_extended_chart_path(tmp_path, "KR", "005930"))
    assert saved["source"] == "kis_daily_minute_history_nxt"
    assert len(saved["bars"]) == 50
    assert saved["bars"][0]["time"].endswith("08:00:00+09:00")
    assert saved["bars"][-1]["time"].endswith("08:49:00+09:00")
    assert all(row["session"] == "NXT" and row["complete"] for row in saved["bars"])


def _minute_dates(quote: _FakeQuoteClient) -> list[str]:
    """이번 실행이 KRX(J) 분봉을 요청한 거래일(중복 앵커 제거 · 최신순)."""
    return sorted(
        {
            date for (date, _anchor), div
            in zip(quote.minute_requests, quote.minute_market_divs, strict=True)
            if div == "J"
        },
        reverse=True,
    )


def test_intraday_fetch_uses_the_tr_id_from_the_broker_config(tmp_path) -> None:
    """TR_ID 는 모듈 리터럴이 아니라 ``TrIds.daily_minute_chart`` 에서 온다(SSOT 1곳)."""
    quote = _FakeQuoteClient()

    _produce(tmp_path, quote)

    assert set(quote.minute_tr_ids) == {"DAILY_MINUTE"}
    assert quote.config.tr_ids.daily_minute_chart == "DAILY_MINUTE"


def test_intraday_backfill_only_fetches_sessions_the_store_lacks(tmp_path) -> None:
    """DK-2⑤ 콜예산 계약: 저장된 과거 세션은 다시 받지 않고 결측 세션만 최신순으로 메운다.

    구 구현은 매 분석이 최근 5세션을 전량 재조회해 심도가 5세션에 갇혔다. 이제 같은 예산으로
    분석을 반복할수록 5·15분봉 심도가 목표 세션까지 쌓인다.
    """
    first = _FakeQuoteClient()
    _produce(tmp_path, first)
    second = _FakeQuoteClient()
    _produce(tmp_path, second)

    # 1회차 = 갱신 2 + 백필 3 (빈 저장소라 최신 5세션).
    assert _minute_dates(first) == [
        "20260730", "20260729", "20260728", "20260727", "20260724",
    ]
    # 2회차 = 마감까지 받지 못한 최신 세션(PIT 당일 07-30 — 07-29 는 15:30 종가 봉까지 저장됐다)
    # + **결측** 3세션. 이미 받은 07-29/28/27/24 는 다시 부르지 않는다.
    assert _minute_dates(second) == [
        "20260730", "20260723", "20260722", "20260721",
    ]

    store = ChartSeriesStore(tmp_path)
    fifteen = {bar.date[:10] for bar in store.load("KR", "005930", "15m").bars}
    five = {bar.date[:10] for bar in store.load("KR", "005930", "5m").bars}
    # 8세션은 5m(10)·15m(20) 두 보관 상한 아래라 두 축이 같은 심도를 갖는다.
    assert fifteen == five == {
        "2026-07-21", "2026-07-22", "2026-07-23", "2026-07-24",
        "2026-07-27", "2026-07-28", "2026-07-29", "2026-07-30",
    }, "받아 둔 세션이 병합으로 승계된다(재조회 없이 심도가 쌓인다)"
    # 1분봉은 보관 계약대로 최근 5세션만 남는다(파일 크기 상한 — 심도는 5·15분이 맡는다).
    assert {bar.date[:10] for bar in store.load("KR", "005930", "1m").bars} == {
        "2026-07-24", "2026-07-27", "2026-07-28", "2026-07-29", "2026-07-30",
    }


def test_intraday_depth_accretes_to_the_retention_contract_inside_the_call_budget(
    tmp_path,
) -> None:
    """콜 예산은 매 분석 (갱신+백필)×페이지 이하로 고정이고, 심도는 반복하며 보관 상한까지 쌓인다."""
    budget_sessions = _INTRADAY_REFRESH_SESSIONS + _INTRADAY_BACKFILL_SESSIONS
    store = ChartSeriesStore(tmp_path)
    depths: list[int] = []
    krx_calls: list[int] = []

    for _ in range(7):
        quote = _FakeQuoteClient()
        _produce(tmp_path, quote)
        assert len(_minute_dates(quote)) <= budget_sessions
        krx_calls.append(quote.minute_market_divs.count("J"))
        assert krx_calls[-1] <= budget_sessions * _INTRADAY_PAGES_PER_DATE
        depths.append(len({bar.date[:10] for bar in store.load("KR", "005930", "15m").bars}))

    # 매 분석 3세션씩 메워 20세션(15분봉 보관 상한)에서 멈춘다.
    assert depths == [5, 8, 11, 14, 17, 20, 20]
    # 세션 5개 × 실측 4페이지(382행/120행) = 20콜. 2회차부터 마감까지 받아 둔 전일은 다시 받지
    # 않아 진행 중인 PIT 당일 1 + 백필 3 = 16콜, 창이 다 차면 당일 1세션만 = 4콜.
    assert krx_calls == [20, 16, 16, 16, 16, 16, 4]
    # 시간축별 보관 상한(파일 크기 계약)이 실제로 트림한다.
    assert len({bar.date[:10] for bar in store.load("KR", "005930", "5m").bars}) == 10
    assert len({bar.date[:10] for bar in store.load("KR", "005930", "1m").bars}) == 5


def test_repeated_analysis_grows_the_intraday_latest_without_tripping_the_downgrade_guard(
    tmp_path,
) -> None:
    """DK-2③ 가드와의 정합: 병합 결과는 항상 기존 latest 이상이라 포인터가 계속 전진한다."""
    store = ChartSeriesStore(tmp_path)

    _produce(tmp_path, _FakeQuoteClient())
    first = store.load("KR", "005930", "15m")
    _produce(tmp_path, _FakeQuoteClient())
    second = store.load("KR", "005930", "15m")

    assert len(second.bars) > len(first.bars)          # 심도 증가
    assert second.bar_set_id != first.bar_set_id       # latest 포인터가 실제로 교체됐다
    assert store.load_by_id(first.bar_set_id) is not None  # 구 revision 은 그대로 보존
    assert second.bars[-1].date.startswith("2026-07-30")   # 최근 끝은 그대로 최신 세션


class _SplitAdjustedQuoteClient(_FakeQuoteClient):
    """액면분할 직후 상태: 일봉(수정주가)은 1/10 로 재산출되고 분봉(원주가)은 새 기준으로만 온다."""

    def _minute_rows(self, date: str, anchor: str) -> list[dict[str, str]]:
        rows = super()._minute_rows(date, anchor)
        for row in rows:
            for key in ("stck_oprc", "stck_hgpr", "stck_lwpr", "stck_prpr"):
                row[key] = str(int(row[key]) // 10)
        return rows

    def _daily_rows(self, start: str, end: str) -> list[dict[str, str]]:
        rows = super()._daily_rows(start, end)
        for row in rows:
            for key in ("stck_oprc", "stck_hgpr", "stck_lwpr", "stck_clpr"):
                row[key] = str(int(row[key]) // 10)
        return rows


def test_history_on_an_old_price_basis_is_dropped_instead_of_merged(tmp_path) -> None:
    """분할·병합이 창 안에서 일어나면 옛 기준 봉을 승계하지 않고 새 기준으로 다시 세운다.

    구 구현은 매 분석이 창 전체를 재조회해 저절로 갈아탔다 — 이력을 승계하는 순간 그 자기치유가
    사라지므로(§3-J) 일봉(수정주가) 대조로 같은 성질을 유지한다.
    """
    store = ChartSeriesStore(tmp_path)
    _produce(tmp_path, _FakeQuoteClient())
    assert max(bar.close for bar in store.load("KR", "005930", "15m").bars) > 60_000

    split = _SplitAdjustedQuoteClient()
    _produce(tmp_path, split)

    after = store.load("KR", "005930", "15m")
    assert max(bar.close for bar in after.bars) < 10_000, "옛 기준 봉이 남으면 차트에 10배 절벽"
    # 이력을 버렸으므로 covered 도 비고 → 이번 조회가 최신 5세션을 **연속으로** 다시 채운다.
    assert _minute_dates(split) == [
        "20260730", "20260729", "20260728", "20260727", "20260724",
    ]
    assert {bar.date[:10] for bar in after.bars} == {
        "2026-07-24", "2026-07-27", "2026-07-28", "2026-07-29", "2026-07-30",
    }


def test_plan_keeps_refreshing_the_newest_sessions_and_backfills_only_gaps() -> None:
    dates = [f"2026073{index}" for index in range(1, 9)]  # 20260731 .. 20260738(합성)

    fresh = _plan_intraday_fetch(dates, covered=set())
    assert fresh == ["20260738", "20260737", "20260736", "20260735", "20260734"]

    # 최신 2세션은 저장돼 있어도 다시 받는다(당일 진행 중 · 장중 실행분의 부분 세션 완성).
    partial = _plan_intraday_fetch(dates, covered={"20260738", "20260737", "20260736"})
    assert partial[:_INTRADAY_REFRESH_SESSIONS] == ["20260738", "20260737"]
    assert "20260736" not in partial[_INTRADAY_REFRESH_SESSIONS:]
    assert partial[_INTRADAY_REFRESH_SESSIONS:] == ["20260735", "20260734", "20260733"]

    # 전부 저장돼 있으면 갱신 2세션만 — 예산이 남아도 없는 것을 만들어 부르지 않는다.
    assert _plan_intraday_fetch(dates, covered=set(dates)) == ["20260738", "20260737"]
    # 백필은 상한을 넘지 않는다.
    assert len(fresh) == _INTRADAY_REFRESH_SESSIONS + _INTRADAY_BACKFILL_SESSIONS
    # 최신 세션이라도 저장본이 장 마감(종가 봉)까지 담고 있으면 다시 받지 않는다.
    assert _plan_intraday_fetch(dates, covered=set(dates), complete={"20260737"}) == ["20260738"]
    assert _plan_intraday_fetch(
        dates, covered=set(dates), complete={"20260738", "20260737"}
    ) == []


def test_complete_sessions_are_the_ones_holding_the_closing_auction_bar() -> None:
    history = [
        [_kst_minute(28, 15, 19, close=100, volume=1), _kst_minute(28, 15, 30, close=101, volume=1)],
        [_kst_minute(29, 10, 0, close=100, volume=1)],  # 장중 실행이 남긴 반쪽 세션
        [_kst_minute(27, 15, 30, close=99, volume=1)],   # 5·15분 축에만 남은 과거 세션
    ]
    assert _complete_intraday_sessions(history) == {"20260728", "20260727"}


def _fake_day_rows(quote: _FakeQuoteClient, date: str) -> list[dict[str, str]]:
    """The whole fake KIS day, paged the way both pagers page it (the day's rows only)."""
    collected: list[dict[str, str]] = []
    anchor = "153000"
    while True:
        rows = quote._minute_rows(date, anchor)
        page = [row for row in rows if row["stck_bsop_date"] == date]
        collected.extend(page)
        labels = sorted(row["stck_cntg_hour"] for row in page)
        if not page or len(page) < len(rows) or labels[0] <= "090000":
            return collected
        anchor = (datetime.strptime(labels[0], "%H%M%S") - timedelta(minutes=1)).strftime("%H%M%S")


def _lake_rows_from(quote: _FakeQuoteClient, date: str, *, available_ns: int) -> list[dict]:
    """The fake KIS day as the minute backfill writes it (``bars.v1`` 14 columns, KRW scale 0)."""
    rows = []
    for row in _fake_day_rows(quote, date):
        label = row["stck_cntg_hour"]
        moment = datetime.strptime(date + label, "%Y%m%d%H%M%S").replace(
            tzinfo=ZoneInfo("Asia/Seoul")
        )
        rows.append({
            "instrument_id": "005930", "market": "KR", "ts_ns": int(moment.timestamp()) * 10**9,
            "open": int(row["stck_oprc"]), "high": int(row["stck_hgpr"]),
            "low": int(row["stck_lwpr"]), "close": int(row["stck_prpr"]), "price_scale": 0,
            "volume": int(row["cntg_vol"]), "turnover": None,
            "pit_available_at_ns": available_ns, "quality": "DEGRADED",
            "source_id": "kis_domestic_minute_history", "revision": 0,
        })
    return rows


def test_intraday_sessions_the_lake_holds_are_read_from_it_with_the_same_bars(tmp_path) -> None:
    """lake 가 완결 세션으로 가진 날은 KIS 분봉을 부르지 않고, 시리즈의 봉은 KIS 로 받은 것과 같다."""
    import stockcore

    lake = tmp_path / "lake"
    available = int(datetime(2026, 7, 29, 12, 0, tzinfo=UTC).timestamp()) * 10**9
    for day, iso in (("20260728", "2026-07-28"), ("20260727", "2026-07-27")):
        # 분봉 백필이 쓰는 행 = 그날 KIS 페이지의 그날 행 전부(쪽 경계 채움 행 제외).
        rows = _lake_rows_from(_FakeQuoteClient(), day, available_ns=available)
        stockcore.lake_commit_bars(
            str(lake), "KR", "M1", iso, rows, writer_id="test.minute_backfill",
            source_revisions=["id-scheme:raw", f"test:{day}"], expected_prev=0,
        )

    kis_only = _FakeQuoteClient()
    _produce(tmp_path / "kis", kis_only)
    with_lake = _FakeQuoteClient()
    analysis = _produce(tmp_path / "lake_run", with_lake, lake_root=lake)

    assert _minute_dates(kis_only) == ["20260730", "20260729", "20260728", "20260727", "20260724"]
    assert _minute_dates(with_lake) == ["20260730", "20260729", "20260724"]
    for interval in ("1m", "5m", "15m"):
        expected = ChartSeriesStore(tmp_path / "kis").load("KR", "005930", interval)
        got = ChartSeriesStore(tmp_path / "lake_run").load("KR", "005930", interval)
        assert got.bars == expected.bars
        assert got.gap_count == expected.gap_count
        assert got.source == expected.source == "kis_daily_minute_history"
    evidence = analysis.evidence.section("price_bars")
    assert evidence.source == "kis_quote_and_daily_history+lake_bars_m1"
    lake_members = [m for m in evidence.member_revisions if m.startswith("lake:")]
    assert lake_members == [
        "lake:bars/market=KR/tf=M1/date=2026-07-27@gen1",
        "lake:bars/market=KR/tf=M1/date=2026-07-28@gen1",
    ]


def test_lake_session_not_yet_available_at_the_cutoff_is_paged_from_kis(tmp_path) -> None:
    import stockcore

    from stockbot.markets.kr.feed.lake_minute_sessions import read_lake_minute_session

    lake = tmp_path / "lake"
    later = int(datetime(2026, 7, 31, 0, 0, tzinfo=UTC).timestamp()) * 10**9  # PIT 뒤에 쓰인 행
    rows = _lake_rows_from(_FakeQuoteClient(), "20260728", available_ns=later)
    stockcore.lake_commit_bars(
        str(lake), "KR", "M1", "2026-07-28", rows, writer_id="test.minute_backfill",
        source_revisions=["id-scheme:raw", "test"], expected_prev=0,
    )
    cutoff = datetime(2026, 7, 30, 1, 0, tzinfo=UTC)
    assert read_lake_minute_session(lake, "005930", "20260728", cutoff=cutoff) is None
    assert read_lake_minute_session(lake, "000660", "20260728", cutoff=cutoff.replace(day=31, hour=1)) is None
    assert read_lake_minute_session(lake, "005930", "20260727", cutoff=cutoff) is None  # 파티션 없음
    served = read_lake_minute_session(lake, "005930", "20260728", cutoff=cutoff.replace(day=31, hour=1))
    assert served is not None and served.bars[-1].timestamp.strftime("%H:%M") == "15:30"

    quote = _FakeQuoteClient()
    _produce(tmp_path / "run", quote, lake_root=lake)
    assert "20260728" in _minute_dates(quote)


def test_second_analysis_pages_only_the_newest_daily_page_when_history_agrees(tmp_path) -> None:
    first = _FakeQuoteClient()
    _produce(tmp_path, first)
    stored = ChartSeriesStore(tmp_path).load("KR", "005930", "1d")
    second = _FakeQuoteClient()
    analysis = _produce(tmp_path, second)

    assert len(first.daily_ranges) == 8          # 750봉 = 8페이지
    assert len(second.daily_ranges) == 1         # 최신 1페이지 + 저장본의 더 오래된 봉
    again = ChartSeriesStore(tmp_path).load("KR", "005930", "1d")
    assert again.bars == stored.bars and len(again.bars) == 750
    assert analysis.market_snapshot.daily_basis.source_bar_revision == again.bar_set_id
    completed = ChartSeriesStore(tmp_path).load_by_id(analysis.market_snapshot.bar_revision)
    assert completed.bars == again.bars[:-1] and completed.bars[-1].date == "2026-07-29"


def test_re_based_daily_history_is_paged_in_full_again(tmp_path) -> None:
    _produce(tmp_path, _FakeQuoteClient())
    split = _SplitAdjustedQuoteClient()
    _produce(tmp_path, split)

    assert len(split.daily_ranges) == 1 + 8      # 최신 페이지가 저장본과 어긋남 → 전부 다시
    fresh = tmp_path / "fresh"
    reference = _SplitAdjustedQuoteClient()
    _produce(fresh, reference)
    assert (
        ChartSeriesStore(tmp_path).load("KR", "005930", "1d").bars
        == ChartSeriesStore(fresh).load("KR", "005930", "1d").bars
    )


def test_nxt_display_query_is_skipped_before_nxt_opens(tmp_path) -> None:
    """PIT 가 NXT 개장(08:00) 전이면 당일 NXT 봉이 있을 수 없다 — 부르지 않는다(쓰는 것도 없다)."""
    quote = _FakeQuoteClient()
    produce_kr_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-29T22:30:00+00:00", generator_revision="git:test",
        ),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=quote,
        dart_api_key="secret",
        corp_code="00126380",
        cache_dir=tmp_path / "cache",
        now=datetime(2026, 7, 29, 22, 30, tzinfo=UTC),  # 07-30 07:30 KST
        dart_get_json=_dart_get_json,
    )
    assert "NX" not in quote.minute_market_divs
    assert read_json_or_none(display_extended_chart_path(tmp_path, "KR", "005930")) is None


def _kst_minute(day: int, hour: int, minute: int, *, close: float, volume: float) -> MinuteBar:
    return MinuteBar(
        timestamp=datetime(2026, 7, day, hour, minute, tzinfo=ZoneInfo("Asia/Seoul")),
        open=close - 5, high=close + 10, low=close - 10, close=close, volume=volume,
    )


def test_merge_lets_the_refetched_bar_win_and_keeps_only_the_recent_sessions() -> None:
    stored = [
        _kst_minute(28, 9, 0, close=100, volume=1),
        _kst_minute(29, 9, 0, close=200, volume=2),
        _kst_minute(30, 9, 0, close=300, volume=3),   # 장중 실행분(부분) — 다시 받아 갱신된다
    ]
    fetched = [
        _kst_minute(30, 9, 0, close=333, volume=9),
        _kst_minute(30, 9, 1, close=334, volume=9),
    ]

    merged = _merge_intraday_bars(stored, fetched, keep_sessions=3)

    stamps = [bar.timestamp for bar in merged]
    assert stamps == sorted(stamps) and len(stamps) == len(set(stamps))
    assert [bar.close for bar in merged] == [100, 200, 333, 334]  # 재조회분이 이긴다

    # 트림 단위는 봉이 아니라 **거래일**이다(최근 2세션 = 07-29·07-30).
    trimmed = _merge_intraday_bars(stored, fetched, keep_sessions=2)
    assert {bar.timestamp.day for bar in trimmed} == {29, 30}
    with pytest.raises(ValueError):
        _merge_intraday_bars(stored, fetched, keep_sessions=0)


def test_merge_trims_by_calendar_sessions_so_a_missing_day_stays_missing() -> None:
    """W3-T3: 창은 **거래일**로 자른다 — 세션 하나가 통째로 결손이면 창이 과거로 늘어나지 않는다.

    구 구현은 "봉이 있는 날짜" 상위 N 개를 남겨서, 07-29 가 통째로 빠지면 07-27 을 끌어와 창을
    채웠다(결번이 메워진 것처럼 보였다). 캘린더 기준이면 07-29 는 결번인 채 창 안에 남는다.
    """
    stored = [
        _kst_minute(27, 9, 0, close=100, volume=1),
        _kst_minute(28, 9, 0, close=200, volume=1),
        # 07-29(수)는 통째로 결손
        _kst_minute(30, 9, 0, close=400, volume=1),
    ]
    weekdays_only = lambda d: datetime.strptime(d, "%Y%m%d").weekday() < 5  # noqa: E731

    calendar_trimmed = _merge_intraday_bars(
        stored, [], keep_sessions=2, is_open_day=weekdays_only
    )
    # 최신 관측일(07-30) 기준 최근 2거래일 = 07-29·07-30 → 07-29 는 없으므로 07-30 만 남는다.
    assert {bar.timestamp.day for bar in calendar_trimmed} == {30}

    # 캘린더가 없으면(폴백) 구 동작 그대로 — 관측 날짜 상위 2개.
    observed_trimmed = _merge_intraday_bars(stored, [], keep_sessions=2)
    assert {bar.timestamp.day for bar in observed_trimmed} == {28, 30}

    # 캘린더가 "모른다"고 하면 폴백한다(휴장으로 접지 않는다).
    unsure_trimmed = _merge_intraday_bars(
        stored, [], keep_sessions=2, is_open_day=lambda _d: None
    )
    assert {bar.timestamp.day for bar in unsure_trimmed} == {28, 30}


def test_price_basis_check_reads_the_oldest_session_close_against_the_daily_bar() -> None:
    stored = [
        _kst_minute(28, 15, 15, close=1000, volume=1),
        _kst_minute(28, 15, 30, close=1010, volume=1),   # 가장 오래된 세션의 마지막 봉 = 종가
        _kst_minute(29, 15, 30, close=2000, volume=1),
    ]

    assert _matches_daily_price_basis(stored, {"20260728": 1010.0}) is True
    assert _matches_daily_price_basis(stored, {"20260728": 1050.0}) is True    # 3.8% — 임계 안
    assert _matches_daily_price_basis(stored, {"20260728": 10100.0}) is False  # 10:1 분할
    assert _matches_daily_price_basis(stored, {"20260728": 1250.0}) is False   # 20% 무상증자
    # 판정 근거가 없으면 이력을 버리지 않는다.
    assert _matches_daily_price_basis(stored, {}) is True
    assert _matches_daily_price_basis(stored, {"20260728": 0.0}) is True
    assert _matches_daily_price_basis([], {"20260728": 1010.0}) is True


def test_stored_series_round_trips_into_merge_input(tmp_path) -> None:
    """저장 라벨(YYYY-MM-DD HH:MM) → 거래소 로컬 시각 왕복이 항등이어야 승계가 성립한다."""
    _produce(tmp_path, _FakeQuoteClient())
    series = ChartSeriesStore(tmp_path).load("KR", "005930", "15m")

    bars = _stored_intraday_bars(series)

    assert len(bars) == len(series.bars)
    assert [bar.timestamp.strftime("%Y-%m-%d %H:%M") for bar in bars] == [
        bar.date for bar in series.bars
    ]
    assert all(bar.timestamp.tzinfo is not None for bar in bars)
    assert _stored_intraday_bars(None) == []
    # 읽을 수 없는 타임존은 시각을 지어내지 않고 승계를 포기한다(이번 조회분만 쓴다).
    assert _stored_intraday_bars(replace(series, timezone="Mars/Olympus")) == []


def test_intraday_failure_keeps_the_daily_series_and_states_the_reason(tmp_path) -> None:
    quote = _FakeQuoteClient()
    original_query = quote.query

    def query(*, tr_id: str, path: str, params: dict[str, str]):
        if path.endswith("inquire-time-dailychartprice"):
            quote.calls.append(path)
            raise RuntimeError("KIS 500")
        return original_query(tr_id=tr_id, path=path, params=params)

    quote.query = query
    analysis = _produce(tmp_path, quote)

    snapshot = analysis.market_snapshot
    assert snapshot.bar_revision is not None          # 일봉은 그대로 산다
    assert snapshot.intraday_bar_revision is None
    assert snapshot.intraday_interval is None
    assert snapshot.intraday_bar_revisions == ()
    price_bars = analysis.evidence.section("price_bars")
    assert price_bars.health.value == "LIVE"
    assert "분봉(1m/5m/15m) 수집 실패" in price_bars.blank_reason  # 조용한 폴백 금지
    assert ChartSeriesStore(tmp_path).load("KR", "005930", "15m") is None
    assert ChartSeriesStore(tmp_path).load("KR", "005930", "1m") is None
    assert ChartSeriesStore(tmp_path).load("KR", "005930", "5m") is None
    assert analysis.derived_metrics is not None       # 파생 지표는 일봉만으로 계속 산출


def test_derived_metrics_report_drawdown_against_the_stated_lookback_window(tmp_path) -> None:
    quote = _FakeQuoteClient()

    analysis = _produce(tmp_path, quote, sector_taxonomy=_taxonomy_with_preferred())

    derived = analysis.derived_metrics
    assert derived is not None
    drawdown = derived.drawdown
    assert drawdown.lookback_bars == 749
    assert drawdown.peak_scope == "LOOKBACK_WINDOW"   # '사상 최고' 아님을 값으로 명시
    assert drawdown.window_end_date == "2026-07-29"
    assert drawdown.price == 70_100.0
    # 현재가는 7/30 관측, 고점은 7/29 완료봉이다. 새 고점이면 음수도 그대로 보존한다.
    assert drawdown.peak_close == 70_099.0
    assert drawdown.peak_close_date == "2026-07-29"
    assert drawdown.drawdown_from_close_pct == pytest.approx(-1 / 70_099 * 100)
    # 장중 고가 기준 고점은 +400 이므로 낙폭이 양수로 남는다(기준별로 다른 값을 둘 다 보관).
    assert drawdown.peak_high == 70_499.0
    assert drawdown.drawdown_from_high_pct == pytest.approx(399 / 70_499 * 100)
    assert derived.bar_revision == analysis.market_snapshot.bar_revision
    assert analysis.evidence.section("derived_metrics").health.value == "LIVE"
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") == analysis


def test_preferred_issuer_code_inverts_the_name_and_code_rule() -> None:
    from stockbot.markets.kr.analysis.produce_kr_company_analysis import preferred_issuer_code

    rows = dict(_taxonomy_with_preferred().rows)
    rows["000665"] = KisSectorRow(  # name rule matches 000660's name but its code is not 005930's
        code="000665", name="삼성전자우", sector="", sector_code="", market="KOSPI", blank_reason="x",
    )
    assert preferred_issuer_code(rows, "005935") == "005930"
    assert preferred_issuer_code(rows, "005930") is None
    assert preferred_issuer_code(rows, "000660") is None
    assert preferred_issuer_code(rows, "000665") is None
    assert preferred_issuer_code(rows, "999999") is None


def test_preferred_spread_uses_the_master_name_rule_and_one_extra_quote_call(tmp_path) -> None:
    quote = _FakeQuoteClient()

    analysis = _produce(tmp_path, quote, sector_taxonomy=_taxonomy_with_preferred())

    spread = analysis.derived_metrics.preferred_spread
    assert spread.preferred_symbol == "005935"
    assert spread.preferred_name == "삼성전자우"
    assert spread.common_price == 70_100.0
    assert spread.preferred_price == 56_080.0
    assert spread.discount_pct == pytest.approx(20.0)
    assert spread.candidate_count == 1
    assert quote.price_symbols == ["005930", "005935"]   # 우선주 조회는 정확히 1콜
    assert collections.Counter(quote.calls)[
        "/uapi/domestic-stock/v1/quotations/inquire-price"
    ] == 2


def test_missing_preferred_and_missing_rank_are_stated_not_zeroed(tmp_path) -> None:
    quote = _FakeQuoteClient()

    analysis = _produce(tmp_path, quote)  # taxonomy 미주입 = 우선주 탐지 불가

    derived = analysis.derived_metrics
    blanks = dict(derived.blank_reasons)
    assert derived.preferred_spread is None
    assert "우선주 괴리" in blanks["preferred_spread"]
    assert quote.price_symbols == ["005930"]            # 없는 종목을 조회하지 않는다
    # 시총도 없다(fake 일봉에 output1.hts_avls 부재) → 사유가 남는다.
    assert derived.market_cap is None
    assert "시총" in blanks["market_cap"]
    assert "derived_metrics" not in analysis.missing_capabilities  # 섹션 자체는 LIVE


def _market_cap_quote() -> _FakeQuoteClient:
    """일봉 output1 에 시가총액(억원)을 실어 주는 fake — 시총 블록 산출 조건."""
    quote = _FakeQuoteClient()
    original_query = quote.query

    def query(*, tr_id: str, path: str, params: dict[str, str]):
        payload = original_query(tr_id=tr_id, path=path, params=params)
        if path.endswith("inquire-daily-itemchartprice"):
            payload["output1"] = {"hts_avls": "4000000"}
        return payload

    quote.query = query
    return quote


def _value_snapshot(asof: str = "20260730") -> KisValueSnapshot:
    """밸류 마스터 3행(같은 업종 0013) — 시총 내림차순 005930 > 000660 > 005935."""

    def row(code: str, name: str, cap: int) -> KisValueRow:
        return KisValueRow(
            code=code, name=name, market="KOSPI", market_cap_100m=cap,
            fiscal_period_end="20260331",
            metrics=ValueMetrics(earnings_yield=0.05, roe_pct=12.0),
        )

    return KisValueSnapshot(
        rows={
            "005930": row("005930", "삼성전자", 4_000_000),
            "000660": row("000660", "SK하이닉스", 3_000_000),
            "005935": row("005935", "삼성전자우", 500_000),
        },
        fetched_at_utc="2026-07-30T00:30:00+00:00",
        asof=asof,
    )


def test_market_cap_block_ranks_within_sector_from_the_value_master(tmp_path) -> None:
    analysis = _produce(
        tmp_path,
        _market_cap_quote(),
        sector_taxonomy=_taxonomy_with_preferred(),
        value_snapshot=_value_snapshot(),
    )

    market_cap = analysis.derived_metrics.market_cap
    assert market_cap.market_cap_krw == 400_000_000_000_000.0
    assert market_cap.sector == "전기·전자"
    # SC-4: 구 "마스터에 시총 금액 필드가 없다" 사유는 폐기됐다 — 실제 순위가 나온다.
    assert (market_cap.sector_rank, market_cap.sector_peer_count) == (1, 3)
    assert market_cap.rank_asof == "20260730"
    assert market_cap.rank_blank_reason is None
    assert market_cap.market_cap_revision in analysis.evidence.section(
        "identity"
    ).member_revisions


def test_market_cap_block_keeps_rank_blank_without_a_value_master(tmp_path) -> None:
    analysis = _produce(
        tmp_path, _market_cap_quote(), sector_taxonomy=_taxonomy_with_preferred()
    )

    market_cap = analysis.derived_metrics.market_cap
    assert market_cap.sector_rank is None and market_cap.sector_peer_count is None
    assert "밸류/업종 마스터 스냅샷이 이 실행에 주입되지 않았습니다" in (
        market_cap.rank_blank_reason
    )


def test_market_cap_rank_refuses_a_value_master_newer_than_the_analysis_pit(tmp_path) -> None:
    analysis = _produce(
        tmp_path,
        _market_cap_quote(),
        sector_taxonomy=_taxonomy_with_preferred(),
        value_snapshot=_value_snapshot(asof="20260805"),  # 분석 PIT(2026-07-30) 이후
    )

    market_cap = analysis.derived_metrics.market_cap
    assert market_cap.sector_rank is None
    assert "분석 PIT 이후" in market_cap.rank_blank_reason


# ---------------------------------------------------------------------------
# Wave 4 — 헤지펀드급 심화축: PBR/BPS · Piotroski · DART 이벤트 · 순차입금 · 베타 · 신용잔고
# ---------------------------------------------------------------------------


def _benchmark_closes(start: str = "2023-01-02", end: str = "2026-07-30") -> dict[str, float]:
    """벤치마크(지수) 일봉 캐시 대역 — 평일마다 1포인트씩 오르는 결정적 시계열."""
    day = datetime.strptime(start, "%Y-%m-%d")
    last = datetime.strptime(end, "%Y-%m-%d")
    closes: dict[str, float] = {}
    value = 2500.0
    while day <= last:
        if day.weekday() < 5:
            closes[day.strftime("%Y-%m-%d")] = value
            value += 1.0
        day += timedelta(days=1)
    return closes


def test_pbr_and_bps_are_computed_from_the_price_response_shares(tmp_path) -> None:
    """P1 — 상장주식수는 이미 부르는 inquire-price 응답에 있다(추가 콜 0)."""
    quote = _FakeQuoteClient()

    analysis = _produce(tmp_path, quote)

    snapshot = analysis.market_snapshot
    assert snapshot.listed_shares == 5_000_000_000.0
    assert snapshot.shares_basis == "COMMON_LISTED"   # 보통주 한정이라는 사실을 값으로 노출
    # cpfn 은 단위 미확정 원값이라 금액으로 쓰지 않는다(계약 주석) — 원값 보존만 검증한다.
    assert snapshot.paid_in_capital_raw == 897_514.0
    assert snapshot.face_value == 100.0

    valuation = analysis.valuation
    # G4: 가격 = 완료 일봉의 마지막 종가(10:00 KST 기준 07-29 = 70,099 — 장중 70,100 이 아님),
    # BPS = 자본 ÷ 상장주식수 = 70,000, PBR = 그 둘의 비. KIS 통상 pbr(fixture 1.00)은 참고.
    assert snapshot.completed_close == pytest.approx(70_099.0)
    own_pbr = 70_099 / (350_000_000_000_000 / 5_000_000_000)
    assert valuation.price == pytest.approx(70_099.0)
    assert valuation.per == pytest.approx(70_099 / 5_900)
    assert valuation.bps == pytest.approx(70_000.0)
    assert valuation.pbr == pytest.approx(own_pbr)
    assert valuation.shares_outstanding == 5_000_000_000.0
    assert valuation.shares_basis == "COMMON_LISTED"
    assert valuation.bps_source == "self" and valuation.pbr_source == "self"
    # 참고 = KIS 통상 1.00, 괴리 = 이 PBR(≈1.0014) 대비. ±10% 안 → mismatch False.
    assert valuation.kis_reference_pbr == pytest.approx(1.0)
    assert valuation.pbr_reference_deviation_pct == pytest.approx((own_pbr - 1.0) * 100)
    assert valuation.pbr_reference_mismatch is False
    assert "valuation_shares_outstanding" not in analysis.missing_capabilities
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930").valuation == valuation


def test_pbr_cross_check_flags_when_self_disagrees_with_kis(tmp_path) -> None:
    quote = _FakeQuoteClient()
    quote.reference_pbr = "1.15"   # 참고 KIS 1.15 · 기준 ≈1.0014 → 약 -12.9%

    analysis = _produce(tmp_path, quote)

    valuation = analysis.valuation
    assert valuation.pbr == pytest.approx(70_099 / 70_000)      # 기준(G4), KIS 아님
    assert valuation.pbr_source == "self"
    assert valuation.kis_reference_pbr == pytest.approx(1.15)   # 참고
    assert valuation.pbr_reference_mismatch is True
    assert valuation.pbr_reference_deviation_pct < -10.0


def test_without_a_completed_close_no_valuation_is_made_and_the_reason_stays(tmp_path) -> None:
    """후보 pin 재분석처럼 일봉 시계열을 받지 않는 경로는 배수의 가격(완료 종가)이 없다 — 장중 표시
    가격으로 나누지 않고(G4) 밸류에이션을 만들지 않으며, 그 사유를 남긴다."""
    def market_loader(inner: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="candidate_pinned_chart_and_mark", section="price_bars",
                revision="candidate_market_rev", member_revisions=("candidate_bar_rev",),
                as_of=inner.pit_cutoff, health=EvidenceHealth.LIVE, coverage=1.0,
            ),
            payload=MarketSnapshot(
                price=70_100.0, price_as_of=inner.pit_cutoff,
                bar_revision="candidate_bar_rev",
            ),
        )

    analysis = _produce(tmp_path, None, market_loader=market_loader)

    assert analysis.valuation is None
    assert "valuation_completed_close" in analysis.missing_capabilities
    assert "valuation_shares_outstanding" not in analysis.missing_capabilities


def test_piotroski_is_projected_from_the_same_scanner_gate(tmp_path) -> None:
    """P2 — 스캐너와 같은 게이트·같은 순수 함수로 계산한 F-Score 가 분석에 실린다(추가 콜 0)."""
    quote = _FakeQuoteClient()

    analysis = _produce(tmp_path, quote)

    piotroski = analysis.piotroski
    assert piotroski is not None
    # 시장 중립 이름 — 같은 게이트·계산이 SEC 연간 쌍에도 쓰인다(test_piotroski_account_periods).
    assert piotroski.source == "financial_annual_pair"
    assert piotroski.current_period == "2025FY" and piotroski.prior_period == "2024FY"
    assert piotroski.coverage == 9                    # 9항목 전부 평가 가능한 fixture
    assert 0 <= piotroski.f_score <= 9
    assert sum(1 for _name, ok in piotroski.components if ok) == piotroski.f_score
    assert piotroski.cfo_proxy_used is False          # DART 는 영업현금흐름 직접 제공
    # 계산 입력이 pin 된 재무 revision 이어야 계약이 통과한다(파생값 provenance).
    assert piotroski.fundamentals_revision in analysis.evidence.section(
        "fundamentals"
    ).member_revisions
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930").piotroski == piotroski


def test_piotroski_states_the_reason_when_the_gate_is_not_met(tmp_path) -> None:
    """연속 2개년이 없으면 점수를 만들지 않고 사유 코드를 남긴다."""
    def get_json(url: str, params: dict[str, str]) -> dict:
        if url.endswith("fnlttSinglAcntAll.json") and params["bsns_year"] != "2025":
            return {"status": "013", "message": "no data"}
        return _dart_get_json(url, params)

    analysis = _produce(tmp_path, _FakeQuoteClient(), dart_get_json=get_json)

    assert analysis.piotroski is None
    assert "piotroski_requires_two_annual_reports" in analysis.missing_capabilities


def test_governance_events_are_persisted_with_typed_axes(tmp_path) -> None:
    """P3 — 내부자·5%·자사주·희석 4축이 DART typed API 에서 정규화돼 저장된다."""
    quote = _FakeQuoteClient()

    analysis = _produce(tmp_path, quote)

    governance = analysis.governance
    assert governance is not None
    assert analysis.evidence.section("governance").health.value == "LIVE"

    insider = governance.insider_trades[0]
    assert insider.filed_date == "2026-07-31"        # elestock 은 YYYY-MM-DD 원문 그대로
    assert insider.reporter == "노태문"
    assert insider.officer_role == "대표사장"
    assert insider.shares_change == 3_045.0
    assert [item.filed_date for item in governance.insider_trades] == [
        "2026-07-31", "2024-08-07",                  # 최신순 정렬(원 응답은 오름차순)
    ]

    holder = governance.major_holders[0]
    assert holder.filed_date == "2026-07-31"         # majorstock 도 YYYY-MM-DD(조사 메모 정정)
    assert holder.reporter == "삼성물산"
    assert holder.shares == 1_151_275_799.0
    assert holder.shares_change == -99_646.0         # 음수 보존
    assert holder.holding_pct == 19.69

    kinds = {item.kind for item in governance.treasury_events}
    assert kinds == {"ACQUISITION", "DISPOSAL"}
    acquisition = next(i for i in governance.treasury_events if i.kind == "ACQUISITION")
    assert acquisition.filed_date == "2026-01-29"    # rcept_dt 부재 → rcept_no 앞 8자리
    assert acquisition.decided_date == "2026-01-28"  # "2026년 01월 28일" 한글 표기 정규화
    assert acquisition.common_shares == 22_000_000.0
    assert acquisition.amount_krw == 3_572_800_000_000.0
    assert acquisition.period_start == "2026-01-30"
    disposal = next(i for i in governance.treasury_events if i.kind == "DISPOSAL")
    assert disposal.method == "기타처분"             # 수량이 실린 열이 처분 경로다

    dilution = governance.dilution_events[0]
    assert dilution.kind == "CONVERTIBLE_BOND"
    assert dilution.conversion_price == 2_981.0
    assert dilution.new_shares == 3_354_579.0
    assert dilution.shares_vs_total_pct == 7.13
    assert dilution.refix is True and dilution.refix_floor_price == 2_087.0
    assert dilution.face_amount_krw == 10_000_000_000.0
    assert "운영자금" in dilution.funding_purpose
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930").governance == governance


def test_governance_axis_failure_is_isolated_and_stated(tmp_path) -> None:
    """한 축(5%)이 죽어도 나머지 축은 살고, 죽은 축은 사유를 갖는다."""
    def get_json(url: str, params: dict[str, str]) -> dict:
        if url.endswith("majorstock.json"):
            raise RuntimeError("DART 500")
        return _dart_get_json(url, params)

    analysis = _produce(tmp_path, _FakeQuoteClient(), dart_get_json=get_json)

    governance = analysis.governance
    assert governance.insider_trades and governance.treasury_events
    assert governance.major_holders == ()
    blanks = dict(governance.blank_reasons)
    assert "majorstock 조회 실패" in blanks["major_holders"]
    assert "majorstock" not in governance.sources
    assert "major_holders" in analysis.evidence.section("governance").blank_reason


def test_net_debt_uses_the_account_name_fallback_for_unmapped_lines(tmp_path) -> None:
    """P4 — 단기차입금은 표준계정코드가 없다(``-표준계정코드 미사용-``) → 계정명 폴백 경로."""
    quote = _FakeQuoteClient()

    analysis = _produce(tmp_path, quote)

    latest = next(p for p in analysis.financial_periods if p.period == "2025FY")
    assert latest.short_term_borrowings == 10_000_000_000_000.0   # 코드 아닌 이름으로 집힌 값
    assert latest.cash_and_equivalents == 40_000_000_000_000.0
    assert latest.short_term_financial_assets == 20_000_000_000_000.0
    assert latest.bonds_payable == 5_000_000_000_000.0
    assert latest.long_term_borrowings == 15_000_000_000_000.0
    assert latest.interest_paid == 1_000_000_000_000.0
    # 순차입금 = (10+5+15)조 차입 - (40+20)조 현금성 = -30조(순현금)
    assert latest.net_debt == pytest.approx(-30_000_000_000_000.0)
    assert analysis.valuation.net_debt == pytest.approx(-30_000_000_000_000.0)
    assert analysis.valuation.interest_coverage == pytest.approx(45.0)  # 영업이익 45조 / 이자 1조
    # coverage 분모는 핵심 17지표 그대로다 — 차입/현금 계정을 6개 더 읽어도 분모가 늘지 않는다
    # (무차입 회사가 '재무 결손'으로 보이면 안 된다). fixture 는 capex 2행이 없어 16/17.
    assert latest.coverage == pytest.approx(16 / 17)


def test_beta_and_volatility_come_from_the_pinned_bars_and_index_cache(tmp_path) -> None:
    """P5 — 종목 일봉 x 보드 지수 일봉(디스크 캐시) → 베타·변동성. 추가 조회 0."""
    quote = _FakeQuoteClient()

    analysis = _produce(
        tmp_path, quote, benchmark_label="KOSPI", benchmark_closes=_benchmark_closes()
    )

    technicals = analysis.technicals
    assert technicals.beta is not None
    assert technicals.beta_benchmark == "KOSPI"
    assert technicals.beta_window_days == 60
    assert 30 <= technicals.beta_sample <= 60
    assert technicals.realized_vol_annual_pct >= 0.0
    assert technicals.residual_vol_annual_pct >= 0.0
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930").technicals == technicals


def test_beta_is_absent_without_a_benchmark_rather_than_guessed(tmp_path) -> None:
    analysis = _produce(tmp_path, _FakeQuoteClient())

    technicals = analysis.technicals
    assert technicals.beta is None and technicals.beta_benchmark is None
    assert technicals.realized_vol_annual_pct is None
    assert technicals.atr14 is not None      # 나머지 기술지표는 그대로 산다


def test_credit_balance_series_is_persisted_with_one_extra_call(tmp_path) -> None:
    """P6 — 신용잔고 30행(융자·대주)이 1콜로 실린다. 잔고율과 공여율을 뒤섞지 않는다."""
    quote = _FakeQuoteClient()

    analysis = _produce(tmp_path, quote)

    series = analysis.credit_balance
    assert series is not None
    assert series.source == "FHPST04760000"
    assert series.amount_unit == "KIS_RAW"
    assert [row.date for row in series.rows] == ["2026-07-28", "2026-07-29"]  # 오름차순
    latest = series.rows[-1]
    assert latest.loan_balance_qty == 21_607_489.0
    assert latest.loan_balance_ratio_pct == 0.36      # rmnd_rate = 잔고율
    assert latest.loan_offer_ratio_pct == 10.09       # gvrt = 공여율(잔고 아님)
    assert latest.loan_balance_amount == 446_445_107.0
    assert latest.settlement_date == "2026-07-31"     # 결제일(T+2) 그대로 보존
    assert latest.short_loan_balance_qty == 5_665.0
    assert analysis.evidence.section("credit_balance").health.value == "LIVE"
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930").credit_balance == series


def test_credit_balance_failure_does_not_break_the_analysis(tmp_path) -> None:
    quote = _FakeQuoteClient()
    original_query = quote.query

    def query(*, tr_id: str, path: str, params: dict[str, str]):
        if path.endswith("daily-credit-balance"):
            quote.calls.append(path)
            raise RuntimeError("KIS 500")
        return original_query(tr_id=tr_id, path=path, params=params)

    quote.query = query
    analysis = _produce(tmp_path, quote)

    assert analysis.credit_balance is None
    assert analysis.evidence.section("credit_balance").health.value == "BROKEN"
    assert "credit_balance" in analysis.missing_capabilities
    assert analysis.short_flow is not None      # 다른 축은 살아 있다
