"""리포트 심화 3축(컨센서스·수급 분해·공매도/대차)의 KIS 어댑터 — 조회 전용.

**목적**(owner 2026-08-01): *"raoni보다 훨씬 디테일하게 종목 정보 최대한 많이"*. 분석 리포트가
애널리스트 컨센서스·투자자별 일별 수급·공매도/대차 시계열을 갖게 하는 producer 계층이다.

## 실응답 확정 (2026-08-02 · ``scripts/probe_kis_research_axes.py`` · 005930 · 추측 0)

### ① 컨센서스   TR ``FHKST663300C0`` / ``FHKST663400C0``
``/uapi/domestic-stock/v1/quotations/invest-opinion``      params ``FID_COND_SCR_DIV_CODE=16633``
``/uapi/domestic-stock/v1/quotations/invest-opbysec``      params ``FID_COND_SCR_DIV_CODE=16634``
+ ``FID_COND_MRKT_DIV_CODE=J``·``FID_INPUT_ISCD``·``FID_INPUT_DATE_1``·``FID_INPUT_DATE_2``
(opbysec 는 ``FID_DIV_CLS_CODE=0`` 전체 추가) → ``output`` **100행 상한 · NEWEST-FIRST**::

    {'stck_bsop_date': '20260731', 'invt_opnn': 'BUY', 'invt_opnn_cls_code': '2',
     'rgbf_invt_opnn': 'BUY', 'rgbf_invt_opnn_cls_code': '3', 'mbcr_name': '삼성',
     'hts_goal_prc': '400000', 'stck_prdy_clpr': '207000', 'stck_nday_esdg': '-193000',
     'nday_dprt': '-48.25', 'stft_esdg': '-137500', 'dprt': '-34.38'}

두 TR 의 행 집합은 실측상 같은 원장이었다(005930 · 같은 증권사·목표가). ``invest-opbysec`` 만
``stck_prpr``·``prdy_ctrt`` 같은 **종목 단위** 현재가 칼럼을 덧붙이고, ``invest-opinion`` 만
``nday_dprt``(N일 괴리율)를 준다. 그래서 **행 SSOT = invest-opinion**, opbysec 는 창 밖/누락 행을
메우는 **합집합 보강**으로만 쓴다(같은 (일자·증권사·의견·목표가) 는 한 건으로 접는다).

### ② 수급 일별 분해   TR ``FHPTJ04160001``
``/uapi/domestic-stock/v1/quotations/investor-trade-by-stock-daily``
params ``{FID_COND_MRKT_DIV_CODE: "J", FID_INPUT_ISCD, FID_INPUT_DATE_1: <거래일>,
FID_ORG_ADJ_PRC: "", FID_ETC_CLS_CODE: ""}`` → ``output2`` **30행 NEWEST-FIRST**.

⚠️ ``FID_INPUT_DATE_1`` 은 **거래일이어야 한다** — 일요일(20260802)로 호출하면
``rt_cd=2 msg_cd=OPSQ2001`` 로 실패한다(실측). 호출자가 마지막 거래일을 넘긴다.

기관 분해가 실린다: 증권(scrt)·투신(ivtr)·사모(pe_fund)·은행(bank)·보험(insu)·종금(mrbn)·
연기금등(fund)·기타법인(etc_corp)·기타금융(etc_orgt) + 외국인 등록(frgn_reg)/비등록(frgn_nreg).
현행 ``FHKST01010900``(외국인·기관·개인 3분류)의 **상위 호환**이라 이 TR 을 1차로 쓰고,
실패 시에만 3분류로 폴백한다(폴백 사실은 ``decomposed=False`` 로 표면에 드러난다).

단위 실측: ``*_ntby_tr_pbmn`` = **백만원**(8,359,011주 x 262,500원 = 2,194,240 vs 필드 2,099,936 —
평균단가 차이 범위 내 정합), ``acml_tr_pbmn`` = **원**(14,924,241,538,350 = 58,478,873주 x 약
255,000원). 한 행 안에 두 단위가 섞이면 "순매수/거래대금" 같은 비율이 백만배 틀리므로,
어댑터가 ``acml_tr_pbmn`` 을 백만원으로 환산해 **행 전체를 한 단위로 통일**한다.

### ③ 대차거래   TR ``HHPST074500C0``
``/uapi/domestic-stock/v1/quotations/daily-loan-trans``
params ``{MRKT_DIV_CLS_CODE: "3"(종목), MKSC_SHRN_ISCD, START_DATE, END_DATE, CTS: ""}``
→ ``output1`` **NEWEST-FIRST**(1콜 최대 100건)::

    {'bsop_date': '20260731', 'stck_prpr': '262500.00', 'new_stcn': '5241643',
     'rdmp_stcn': '936771', 'prdy_rmnd_vrss': '4304872', 'rmnd_stcn': '94663584',
     'rmnd_amt': '24849190'}

날짜 키가 ``bsop_date``(다른 TR 은 ``stck_bsop_date``)라 파서를 공유하지 않는다.
``rmnd_amt`` 단위 = **백만원**(94,663,584주 x 262,500원 = 24,849,190 정합).

공매도 **거래**(``FHPST04830000``)는 이미 ``kis_supply_short_providers`` 가 fetch 를 소유하므로
여기서는 **리포트용 전체 필드 투영**만 더한다(호출·상수 사본 금지 — 상수를 import 한다).

## 설계
순수 파서 + thin fetch 래퍼(같은 디렉터리 provider 동형) → 무네트워크 테스트. 반환 타입은
``trade.shared.contracts.company_analysis`` 의 행 계약을 그대로 쓴다 — 같은 값을 담는 병렬
dataclass 를 새로 만들면 매핑이 두 벌이 되고 곧 갈라진다(원칙 3). fail-loud: 컨테이너 자체가
없으면 스키마 드리프트로 예외, 개별 행 결측은 행 단위로 버린다(0 강등 금지 — 원칙 D).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from typing import Any

from stockbot.markets.kr.sources.kis_supply_short_providers import (
    INVESTOR_PATH,
    INVESTOR_TR_ID,
    SHORT_SALE_PATH,
    SHORT_SALE_TR_ID,
    extract_kis_rows,
    require_kis_row_keys,
)
from stockbot.shared.contracts.company_analysis import (
    ConsensusOpinion,
    CreditBalanceRow,
    InvestorFlowRow,
    LoanBalanceRow,
    ShortSaleRow,
)
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

INVEST_OPINION_TR_ID = "FHKST663300C0"
INVEST_OPINION_PATH = "/uapi/domestic-stock/v1/quotations/invest-opinion"
INVEST_OPINION_SCR_DIV = "16633"
INVEST_OPBYSEC_TR_ID = "FHKST663400C0"
INVEST_OPBYSEC_PATH = "/uapi/domestic-stock/v1/quotations/invest-opbysec"
INVEST_OPBYSEC_SCR_DIV = "16634"
INVESTOR_DAILY_TR_ID = "FHPTJ04160001"
INVESTOR_DAILY_PATH = "/uapi/domestic-stock/v1/quotations/investor-trade-by-stock-daily"
LOAN_TRANS_TR_ID = "HHPST074500C0"
LOAN_TRANS_PATH = "/uapi/domestic-stock/v1/quotations/daily-loan-trans"
CREDIT_BALANCE_TR_ID = "FHPST04760000"
CREDIT_BALANCE_PATH = "/uapi/domestic-stock/v1/quotations/daily-credit-balance"
_CREDIT_BALANCE_SCR_DIV = "20476"
_MARKET_DIV = "J"
# 실측 페이지 상한(005930 · 1년 창에서 정확히 100행). 이 수에 닿으면 과거 구간이 잘렸을 수 있다.
CONSENSUS_ROW_CAP = 100
# 순매수 대금(백만원)과 단위를 맞추기 위한 거래대금(원) 환산 계수.
_KRW_PER_PBMN = 1_000_000.0

# 순매수 지표 매핑: 계약 필드 → (수량 KIS 키, 금액 KIS 키). 실응답 키 이름이 축마다 다르다
# (``_ntby_qty`` vs ``_ntby_vol``, ``_ntby_tr_pbmn`` vs ``_ntby_pbmn``) — 실측 그대로 못박는다.
_INVESTOR_DAILY_KEYS: tuple[tuple[str, str, str], ...] = (
    ("foreign", "frgn_ntby_qty", "frgn_ntby_tr_pbmn"),
    ("foreign_registered", "frgn_reg_ntby_qty", "frgn_reg_ntby_pbmn"),
    ("foreign_unregistered", "frgn_nreg_ntby_qty", "frgn_nreg_ntby_pbmn"),
    ("individual", "prsn_ntby_qty", "prsn_ntby_tr_pbmn"),
    ("institution", "orgn_ntby_qty", "orgn_ntby_tr_pbmn"),
    ("securities", "scrt_ntby_qty", "scrt_ntby_tr_pbmn"),
    ("investment_trust", "ivtr_ntby_qty", "ivtr_ntby_tr_pbmn"),
    ("private_fund", "pe_fund_ntby_vol", "pe_fund_ntby_tr_pbmn"),
    ("bank", "bank_ntby_qty", "bank_ntby_tr_pbmn"),
    ("insurance", "insu_ntby_qty", "insu_ntby_tr_pbmn"),
    ("merchant_bank", "mrbn_ntby_qty", "mrbn_ntby_tr_pbmn"),
    ("pension", "fund_ntby_qty", "fund_ntby_tr_pbmn"),
    ("other_corporation", "etc_corp_ntby_vol", "etc_corp_ntby_tr_pbmn"),
    ("other_financial", "etc_orgt_ntby_vol", "etc_orgt_ntby_tr_pbmn"),
)
# 3분류 폴백(``FHKST01010900``)에서 채울 수 있는 축만. 나머지는 None 으로 남는다(0 강등 금지).
_INVESTOR_SIMPLE_KEYS: tuple[tuple[str, str, str], ...] = (
    ("foreign", "frgn_ntby_qty", "frgn_ntby_tr_pbmn"),
    ("individual", "prsn_ntby_qty", "prsn_ntby_tr_pbmn"),
    ("institution", "orgn_ntby_qty", "orgn_ntby_tr_pbmn"),
)


def _number(value: Any) -> float | None:
    """KIS 문자열 숫자 → float. 빈/비수치/비유한 → None(0 으로 강등하지 않는다 — 원칙 D)."""
    try:
        number = float(str(value).replace(",", "").strip())
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) else None


def _positive(value: Any) -> float | None:
    number = _number(value)
    return number if number is not None and number > 0 else None


def _iso_date(raw: Any) -> str | None:
    """``YYYYMMDD`` → ``YYYY-MM-DD``. 8자리를 못 만들면 None(행을 버린다)."""
    digits = "".join(ch for ch in str(raw or "") if ch.isdigit())
    if len(digits) < 8:
        return None
    return f"{digits[:4]}-{digits[4:6]}-{digits[6:8]}"


def _text(value: Any) -> str | None:
    text = str(value or "").strip()
    return text or None


def parse_consensus_opinions(payload: Any, *, source_tr: str) -> list[ConsensusOpinion]:
    """invest-opinion / invest-opbysec envelope → ``ConsensusOpinion`` 리스트(**날짜 오름차순**).

    일자·증권사·의견 중 하나라도 없는 행은 버린다(신원 없는 의견은 표시할 수 없다). 목표가 0 은
    "목표가 미제시"라 None 으로 남긴다 — 0원 목표가를 평균에 넣으면 컨센서스가 무너진다.
    """
    rows = extract_kis_rows(payload, "output")
    require_kis_row_keys(rows, ("stck_bsop_date", "mbcr_name", "invt_opnn"), "output")

    out: list[ConsensusOpinion] = []
    for row in rows:
        date = _iso_date(row.get("stck_bsop_date"))
        firm = _text(row.get("mbcr_name"))
        opinion = _text(row.get("invt_opnn"))
        if date is None or firm is None or opinion is None:
            continue
        prior = _text(row.get("rgbf_invt_opnn"))
        if prior is None:
            change = "NEW"
        elif prior == opinion:
            change = "MAINTAINED"
        else:
            change = "CHANGED"
        out.append(
            ConsensusOpinion(
                date=date,
                firm=firm,
                opinion=opinion,
                change=change,
                opinion_code=_text(row.get("invt_opnn_cls_code")),
                prior_opinion=prior,
                prior_opinion_code=(
                    _text(row.get("rgbf_invt_opnn_cls_code")) if prior is not None else None
                ),
                target_price=_positive(row.get("hts_goal_prc")),
                close_price=_positive(row.get("stck_prdy_clpr")),
                divergence_pct=_number(row.get("dprt")),
                nday_divergence_pct=_number(row.get("nday_dprt")),
                source_tr=source_tr,
            )
        )
    out.sort(key=lambda item: item.date)
    return out


def merge_consensus_opinions(
    *groups: Sequence[ConsensusOpinion],
) -> tuple[ConsensusOpinion, ...]:
    """여러 TR 산출을 합집합으로 접는다(날짜 오름차순 · 같은 의견 1건).

    동일성 키 = (일자, 증권사, 의견, 목표가). 두 TR 이 같은 원장을 주므로 그대로 이으면 100행이
    200행으로 부풀어 컨센서스 통계가 왜곡된다. 필드가 더 채워진 행(예: ``nday_dprt`` 보유)을
    남겨 정보 손실 없이 접는다.
    """
    best: dict[tuple[str, str, str, float | None], ConsensusOpinion] = {}
    for group in groups:
        for item in group:
            key = (item.date, item.firm, item.opinion, item.target_price)
            current = best.get(key)
            if current is None or _filled_fields(item) > _filled_fields(current):
                best[key] = item
    return tuple(sorted(best.values(), key=lambda item: (item.date, item.firm)))


def _filled_fields(opinion: ConsensusOpinion) -> int:
    return sum(1 for value in opinion.to_dict().values() if value is not None)


def _investor_row(
    row: dict[str, Any], keys: tuple[tuple[str, str, str], ...]
) -> InvestorFlowRow | None:
    date = _iso_date(row.get("stck_bsop_date"))
    if date is None:
        return None
    metrics: dict[str, float | None] = {}
    for name, qty_key, value_key in keys:
        metrics[f"{name}_net_qty"] = _number(row.get(qty_key))
        metrics[f"{name}_net_value"] = _number(row.get(value_key))
    if all(value is None for value in metrics.values()):
        return None  # 정보 0인 행(0.0 으로 채우면 "전 주체 중립"이라는 거짓 신호가 된다)
    traded = _number(row.get("acml_tr_pbmn"))
    return InvestorFlowRow(
        date=date,
        close=_positive(row.get("stck_clpr")),
        volume=_number(row.get("acml_vol")),
        # 원 → 백만원. 행 안의 순매수 대금과 단위를 통일한다(모듈 docstring §②).
        trade_value=(traded / _KRW_PER_PBMN) if traded is not None else None,
        **metrics,
    )


def parse_investor_daily(payload: Any) -> list[InvestorFlowRow]:
    """investor-trade-by-stock-daily envelope → 기관 분해 포함 ``InvestorFlowRow``(오름차순)."""
    rows = extract_kis_rows(payload, "output2")
    require_kis_row_keys(rows, ("stck_bsop_date", "frgn_ntby_qty", "orgn_ntby_qty"), "output2")
    out = [row for row in (_investor_row(item, _INVESTOR_DAILY_KEYS) for item in rows) if row]
    out.sort(key=lambda item: item.date)
    return out


def parse_investor_simple(payload: Any) -> list[InvestorFlowRow]:
    """inquire-investor(``FHKST01010900``) envelope → 3분류 ``InvestorFlowRow``(오름차순).

    ``parse_kis_investor_flow`` 와 같은 응답을 읽지만 투영이 다르다 — 그쪽은 스캐너 신호용
    (외국인·기관 2필드), 여기는 리포트용(개인·종가 포함 행 계약). 분해 TR 실패 시의 폴백이다.
    """
    rows = extract_kis_rows(payload, "output")
    require_kis_row_keys(rows, ("stck_bsop_date", "frgn_ntby_tr_pbmn", "orgn_ntby_tr_pbmn"), "output")
    out = [row for row in (_investor_row(item, _INVESTOR_SIMPLE_KEYS) for item in rows) if row]
    out.sort(key=lambda item: item.date)
    return out


def parse_market_investor_daily(payload: Any) -> list[InvestorFlowRow]:
    """시장별 투자자매매동향(일별 · ``FHPTJ04040000``) envelope → 분해 포함 ``InvestorFlowRow``(오름차순).

    종목 TR 과 같은 순매수 키 이름(``frgn_ntby_qty`` · ``frgn_ntby_tr_pbmn`` … — KIS open-trading-api
    ``inquire_investor_daily_by_market`` 컬럼 표)을 같은 행 계약으로 읽는다. 종가·거래량 칸은 시장 행에
    없어 ``None``. 단위 = 금액 백만원 · 수량 **천주**(종목 TR 은 주) — 근거는 ``investor_flow.UNIT_NOTE``
    (scripts/ops/data_jobs, 전 종목 합 대조 2026-10-25).
    """
    rows = extract_kis_rows(payload, "output")
    require_kis_row_keys(rows, ("stck_bsop_date", "frgn_ntby_qty", "orgn_ntby_qty"), "output")
    out = [row for row in (_investor_row(item, _INVESTOR_DAILY_KEYS) for item in rows) if row]
    out.sort(key=lambda item: item.date)
    return out


def parse_loan_balances(payload: Any) -> list[LoanBalanceRow]:
    """daily-loan-trans envelope → ``LoanBalanceRow``(오름차순). 날짜 키는 ``bsop_date``."""
    rows = extract_kis_rows(payload, "output1")
    require_kis_row_keys(rows, ("bsop_date", "rmnd_stcn"), "output1")

    out: list[LoanBalanceRow] = []
    for row in rows:
        date = _iso_date(row.get("bsop_date"))
        balance = _number(row.get("rmnd_stcn"))
        if date is None or balance is None or balance < 0:
            continue  # 잔고가 핵심 측정치 — 없으면 행을 버린다(0 강등은 "대차 없음" 거짓말)
        out.append(
            LoanBalanceRow(
                date=date,
                new_qty=_non_negative(row.get("new_stcn")),
                redeem_qty=_non_negative(row.get("rdmp_stcn")),
                balance_qty=balance,
                balance_change_qty=_number(row.get("prdy_rmnd_vrss")),
                balance_value=_non_negative(row.get("rmnd_amt")),
                close=_positive(row.get("stck_prpr")),
            )
        )
    out.sort(key=lambda item: item.date)
    return out


def _non_negative(value: Any) -> float | None:
    number = _number(value)
    return number if number is not None and number >= 0 else None


def parse_short_sale_rows(payload: Any) -> list[ShortSaleRow]:
    """daily-short-sale envelope → 리포트용 **전체 필드** ``ShortSaleRow``(오름차순).

    ``parse_kis_short_sale``(스캐너용 3필드 요약)과 같은 TR·같은 컨테이너를 읽지만 투영이 넓다 —
    금액·평균가·누적까지 리포트가 쓴다. 두 투영이 같은 파일에서 갈라지지 않도록 컨테이너·키는
    ``kis_supply_short_providers`` 의 실측 문서(§②)와 같은 근거를 쓴다.
    """
    rows = extract_kis_rows(payload, "output2")
    require_kis_row_keys(rows, ("stck_bsop_date", "ssts_cntg_qty"), "output2")

    out: list[ShortSaleRow] = []
    for row in rows:
        date = _iso_date(row.get("stck_bsop_date"))
        if date is None:
            continue
        short_qty = _non_negative(row.get("ssts_cntg_qty"))
        ratio = _non_negative(row.get("ssts_vol_rlim"))
        if short_qty is None and ratio is None:
            continue
        out.append(
            ShortSaleRow(
                date=date,
                close=_positive(row.get("stck_clpr")),
                short_qty=short_qty,
                short_value=_non_negative(row.get("ssts_tr_pbmn")),
                short_volume_ratio_pct=ratio,
                short_value_ratio_pct=_non_negative(row.get("ssts_tr_pbmn_rlim")),
                short_avg_price=_positive(row.get("avrg_prc")),
                accum_short_qty=_non_negative(row.get("acml_ssts_cntg_qty")),
                accum_short_ratio_pct=_non_negative(row.get("acml_ssts_cntg_qty_rlim")),
                volume=_non_negative(row.get("acml_vol")),
                trade_value=_non_negative(row.get("acml_tr_pbmn")),
            )
        )
    out.sort(key=lambda item: item.date)
    return out


def fetch_consensus_opinions(
    client: KisReadOnlyClient,
    symbol: str,
    start: str,
    end: str,
    *,
    include_by_securities: bool = True,
) -> tuple[tuple[ConsensusOpinion, ...], tuple[str, ...], bool]:
    """컨센서스 의견 원장 조회 → (의견 합집합, 기여 TR, 페이지 상한 도달 여부).

    ``invest-opinion`` 1콜이 기본이고 ``include_by_securities`` 면 ``invest-opbysec`` 1콜을 더해
    합집합한다(최대 2콜). 두 번째 TR 이 실패해도 첫 산출은 그대로 살린다 — 보강 실패가 축 전체를
    죽이지 않는다. 상한(100행) 도달은 반환값으로 올려 계약이 ``row_cap_reached`` 로 표기한다.
    """
    base_params = {
        "FID_COND_MRKT_DIV_CODE": _MARKET_DIV,
        "FID_INPUT_ISCD": symbol,
        "FID_INPUT_DATE_1": start,
        "FID_INPUT_DATE_2": end,
    }
    primary_payload = client.query(
        tr_id=INVEST_OPINION_TR_ID,
        path=INVEST_OPINION_PATH,
        params={**base_params, "FID_COND_SCR_DIV_CODE": INVEST_OPINION_SCR_DIV},
    )
    primary = parse_consensus_opinions(primary_payload, source_tr=INVEST_OPINION_TR_ID)
    sources = [INVEST_OPINION_TR_ID]
    cap_reached = len(extract_kis_rows(primary_payload, "output")) >= CONSENSUS_ROW_CAP
    secondary: list[ConsensusOpinion] = []
    if include_by_securities:
        try:
            secondary_payload = client.query(
                tr_id=INVEST_OPBYSEC_TR_ID,
                path=INVEST_OPBYSEC_PATH,
                params={
                    **base_params,
                    "FID_COND_SCR_DIV_CODE": INVEST_OPBYSEC_SCR_DIV,
                    "FID_DIV_CLS_CODE": "0",
                },
            )
        except Exception as exc:
            # 보강 1콜의 실패(권한·rate-limit·스키마)로 이미 받은 원장을 버리지 않는다. 대신
            # 조용히 넘기지 않고 사유를 남긴다 — sources 에 opbysec 가 빠진 사실이 계약에 남는다.
            log.warning(
                "consensus enrichment call failed for %s: %s: %s",
                symbol, type(exc).__name__, str(exc)[:200],
            )
            secondary_payload = None
        if secondary_payload is not None:
            secondary = parse_consensus_opinions(
                secondary_payload, source_tr=INVEST_OPBYSEC_TR_ID
            )
            sources.append(INVEST_OPBYSEC_TR_ID)
            cap_reached = cap_reached or (
                len(extract_kis_rows(secondary_payload, "output")) >= CONSENSUS_ROW_CAP
            )
    return merge_consensus_opinions(primary, secondary), tuple(sources), cap_reached


def fetch_investor_flow_rows(
    client: KisReadOnlyClient,
    symbol: str,
    trading_date: str,
) -> tuple[tuple[InvestorFlowRow, ...], str, bool]:
    """일별 수급 시계열 조회 → (행, 소스 TR, 기관분해 여부). 분해 TR 1차 · 3분류 폴백.

    ``trading_date``(YYYYMMDD)는 **거래일**이어야 한다 — 휴장일이면 분해 TR 이 실패하므로
    호출자가 마지막 완료 거래일을 넘긴다. 실패하면 날짜 파라미터가 없는 3분류 TR 로 폴백해
    수급 축 자체가 사라지지 않게 한다(조용한 폴백이 아니라 ``decomposed=False`` 로 표기).
    """
    try:
        payload = client.query(
            tr_id=INVESTOR_DAILY_TR_ID,
            path=INVESTOR_DAILY_PATH,
            params={
                "FID_COND_MRKT_DIV_CODE": _MARKET_DIV,
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_DATE_1": trading_date,
                "FID_ORG_ADJ_PRC": "",
                "FID_ETC_CLS_CODE": "",
            },
        )
        rows = parse_investor_daily(payload)
    except Exception as exc:
        # 분해 TR 은 거래일·권한에 민감하다(휴장일 rt_cd=2 실측). 폴백은 하되 사유를 남기고,
        # 폴백했다는 사실 자체는 반환값(decomposed=False)으로 소비자에게 전달된다.
        log.warning(
            "decomposed investor flow failed for %s@%s: %s: %s",
            symbol, trading_date, type(exc).__name__, str(exc)[:200],
        )
        rows = []
    if rows:
        return tuple(rows), INVESTOR_DAILY_TR_ID, True
    fallback_payload = client.query(
        tr_id=INVESTOR_TR_ID,
        path=INVESTOR_PATH,
        params={"FID_COND_MRKT_DIV_CODE": _MARKET_DIV, "FID_INPUT_ISCD": symbol},
    )
    return tuple(parse_investor_simple(fallback_payload)), INVESTOR_TR_ID, False


def fetch_short_sale_rows(
    client: KisReadOnlyClient,
    symbol: str,
    start: str,
    end: str,
) -> list[ShortSaleRow]:
    """일별 공매도 거래 1콜 → ``[start, end]`` 구간 리포트용 ``ShortSaleRow``(오름차순).

    ``fetch_kis_short_sale``(스캐너용 3필드 요약)과 같은 TR·같은 파라미터를 쓰되 투영만 넓다 —
    TR/path 상수는 ``kis_supply_short_providers`` 것을 import 해 정의가 두 벌이 되지 않게 한다.
    """
    payload = client.query(
        tr_id=SHORT_SALE_TR_ID,
        path=SHORT_SALE_PATH,
        params={
            "FID_COND_MRKT_DIV_CODE": _MARKET_DIV,
            "FID_INPUT_ISCD": symbol,
            "FID_INPUT_DATE_1": start,
            "FID_INPUT_DATE_2": end,
        },
    )
    return [row for row in parse_short_sale_rows(payload) if _in_window(row.date, start, end)]


def _in_window(date: str, start: str, end: str) -> bool:
    return f"{start[:4]}-{start[4:6]}-{start[6:8]}" <= date <= f"{end[:4]}-{end[4:6]}-{end[6:8]}"


def parse_credit_balances(payload: Any) -> list[CreditBalanceRow]:
    """daily-credit-balance envelope → ``CreditBalanceRow``(오름차순 · 융자 + 대주 전체 필드).

    ⚠️ 실측(2026-08-02 · 005930)으로 확정한 의미 대응이 이 파서의 핵심이다 —
    ``whol_loan_rmnd_rate`` 가 **잔고율**, ``whol_loan_gvrt`` 는 **공여율**(신규/거래량)이다.
    이름이 비슷해 뒤집어 매핑하면 화면의 '잔고율'이 사실은 공여율이 된다(실제 발생했던 오류).
    금액 열은 원값 그대로 싣는다 — 단위 배수가 확정되지 않았다(계약 주석 참조).
    """
    rows = extract_kis_rows(payload, "output")
    require_kis_row_keys(rows, ("deal_date", "whol_loan_rmnd_stcn"), "output")

    out: list[CreditBalanceRow] = []
    for row in rows:
        date = _iso_date(row.get("deal_date"))
        if date is None:
            continue  # 날짜 없는 행은 시계열에 놓을 자리가 없다
        out.append(
            CreditBalanceRow(
                date=date,
                settlement_date=_iso_date(row.get("stlm_date")),
                close=_positive(row.get("stck_prpr")),
                loan_new_qty=_non_negative(row.get("whol_loan_new_stcn")),
                loan_redeem_qty=_non_negative(row.get("whol_loan_rdmp_stcn")),
                loan_balance_qty=_non_negative(row.get("whol_loan_rmnd_stcn")),
                loan_new_amount=_non_negative(row.get("whol_loan_new_amt")),
                loan_redeem_amount=_non_negative(row.get("whol_loan_rdmp_amt")),
                loan_balance_amount=_non_negative(row.get("whol_loan_rmnd_amt")),
                loan_balance_ratio_pct=_non_negative(row.get("whol_loan_rmnd_rate")),
                loan_offer_ratio_pct=_non_negative(row.get("whol_loan_gvrt")),
                short_loan_new_qty=_non_negative(row.get("whol_stln_new_stcn")),
                short_loan_redeem_qty=_non_negative(row.get("whol_stln_rdmp_stcn")),
                short_loan_balance_qty=_non_negative(row.get("whol_stln_rmnd_stcn")),
                short_loan_balance_ratio_pct=_non_negative(row.get("whol_stln_rmnd_rate")),
                short_loan_offer_ratio_pct=_non_negative(row.get("whol_stln_gvrt")),
            )
        )
    out.sort(key=lambda item: item.date)
    return out


def fetch_credit_balances(
    client: KisReadOnlyClient,
    symbol: str,
    settlement_date: str,
) -> list[CreditBalanceRow]:
    """일별 신용잔고 1콜(30행) → ``CreditBalanceRow``(오름차순).

    ``settlement_date``(``FID_INPUT_DATE_1``)는 **결제일 기준**이다 — 실측에서 20260731 을 넣으면
    최신 행의 거래일이 20260729(T+2)였다. 즉 이 축은 구조적으로 2 거래일 늦다(신선도 사실이므로
    소비자가 as-of 를 표시해야 한다).
    """
    payload = client.query(
        tr_id=CREDIT_BALANCE_TR_ID,
        path=CREDIT_BALANCE_PATH,
        params={
            "FID_COND_MRKT_DIV_CODE": _MARKET_DIV,
            "FID_COND_SCR_DIV_CODE": _CREDIT_BALANCE_SCR_DIV,
            "FID_INPUT_ISCD": symbol,
            "FID_INPUT_DATE_1": settlement_date,
        },
    )
    return parse_credit_balances(payload)


def fetch_loan_balances(
    client: KisReadOnlyClient,
    symbol: str,
    start: str,
    end: str,
) -> list[LoanBalanceRow]:
    """일별 대차거래추이 1콜 → ``[start, end]`` 구간 ``LoanBalanceRow``(오름차순)."""
    payload = client.query(
        tr_id=LOAN_TRANS_TR_ID,
        path=LOAN_TRANS_PATH,
        params={
            "MRKT_DIV_CLS_CODE": "3",
            "MKSC_SHRN_ISCD": symbol,
            "START_DATE": start,
            "END_DATE": end,
            "CTS": "",
        },
    )
    return [row for row in parse_loan_balances(payload) if _in_window(row.date, start, end)]


__all__ = [
    "CONSENSUS_ROW_CAP",
    "CREDIT_BALANCE_PATH",
    "CREDIT_BALANCE_TR_ID",
    "INVESTOR_DAILY_PATH",
    "INVESTOR_DAILY_TR_ID",
    "INVEST_OPBYSEC_PATH",
    "INVEST_OPBYSEC_TR_ID",
    "INVEST_OPINION_PATH",
    "INVEST_OPINION_TR_ID",
    "LOAN_TRANS_PATH",
    "LOAN_TRANS_TR_ID",
    "fetch_consensus_opinions",
    "fetch_credit_balances",
    "fetch_investor_flow_rows",
    "fetch_loan_balances",
    "fetch_short_sale_rows",
    "merge_consensus_opinions",
    "parse_consensus_opinions",
    "parse_credit_balances",
    "parse_investor_daily",
    "parse_investor_simple",
    "parse_loan_balances",
    "parse_market_investor_daily",
    "parse_short_sale_rows",
]
