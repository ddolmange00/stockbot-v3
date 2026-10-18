"""OpenDART 지배구조·자본거래 이벤트 provider — 내부자·5%·자사주·희석 4축.

소비처는 둘이다: ①종목분석 ``governance`` 섹션(7콜 전량) ②스캔 후보 태그(S12-e — 표제 사전선별로
필요한 endpoint 만 부분 조회, 가중 0 관측축). 두 소비처는 **같은 요청키 캐시 파일**을 공유한다
(파일 하단 "스캔 태그 레인" 절).

per-symbol typed API 7종을 정규화한다(전부 read-only GET · ``get_json`` 주입 = 무네트워크 테스트).
``dart_client``/``dart_company_fundamentals`` 와 같은 규약을 따른다: status ``000``=정상,
``013``=조회 데이터 없음(진짜 '없음'), 그 외는 :class:`DartApiError`(오류를 '없음'으로 중화 금지).

**필드는 전부 라이브 실측으로 확정했다**(2026-08-02 · ``scripts/probe_dart_governance.py``).
문서 추정으로 파서를 짜면 스키마가 어긋났을 때 조용히 빈 축이 되므로, 각 API 마다 실제 응답의
키를 확인한 뒤 매핑을 고정했다. 확인에 쓴 종목: 005930(내부자·5%·자사주 취득/처분) ·
267320 나인테크(CB·유증) · 011370 서한(BW).

⚠️ **날짜 포맷이 API 마다 다르다** — 이것이 이 축의 가장 큰 함정이다::

    elestock / majorstock      rcept_dt = "2026-07-31"      (YYYY-MM-DD · 실측 3371행/40행 100%)
    list.json(전종목 스윕)      rcept_dt = "20260731"        (YYYYMMDD)
    주요사항보고 4종            rcept_dt 필드 자체가 **없다** → 접수일은 rcept_no 앞 8자리
    결의일·기간(bddd/aq_dd/…)  "2026년 01월 28일"           (한글 표기)

조사 메모의 "majorstock 은 YYYYMMDD" 서술은 실응답과 어긋났다 — 실측이 이긴다(원칙 A).

⚠️ 주요사항보고 typed API 는 **원 결정공시 기준**으로 색인된다. list.json 에 ``[첨부정정]``
주요사항보고서가 최근 날짜로 보이더라도 typed API 의 해당 창에서는 안 나올 수 있다(실측:
011370 서한의 2026-07-28 첨부정정 BW 는 2026 창에서 013, 원 결의 2021-07-26 은 조회됨).
따라서 조회창은 넉넉히 잡고, 비어 있으면 '없음'을 사유와 함께 남긴다.
"""
from __future__ import annotations

import math
import re
from collections.abc import Callable, Collection, Sequence
from dataclasses import dataclass, replace
from datetime import datetime, timedelta
from pathlib import Path

from stockbot.markets.kr.calendar.market_session import TradingDayCalendar
from stockbot.markets.kr.signals.dart_disclosure import DisclosureRecord
from stockbot.markets.kr.sources.dart_client import DartApiError
from stockbot.shared.analysis_lake import cached_json, store_cached_json
from stockbot.shared.contracts.company_analysis import (
    DilutionEvent,
    InsiderTrade,
    MajorHolderChange,
    TreasuryEvent,
)
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

_BASE_URL = "https://opendart.fss.or.kr/api"
_STATUS_OK = "000"
_STATUS_NO_DATA = "013"

INSIDER_ENDPOINT = "elestock"
MAJOR_HOLDER_ENDPOINT = "majorstock"
TREASURY_ACQUIRE_ENDPOINT = "tsstkAqDecsn"
TREASURY_DISPOSE_ENDPOINT = "tsstkDpDecsn"
CONVERTIBLE_BOND_ENDPOINT = "cvbdIsDecsn"
WARRANT_BOND_ENDPOINT = "bdwtIsDecsn"
RIGHTS_OFFERING_ENDPOINT = "piicDecsn"

# 이 모듈이 아는 endpoint 전부(부분 조회 선택자 검증의 1차 출처).
GOVERNANCE_ENDPOINTS: tuple[str, ...] = (
    INSIDER_ENDPOINT,
    MAJOR_HOLDER_ENDPOINT,
    TREASURY_ACQUIRE_ENDPOINT,
    TREASURY_DISPOSE_ENDPOINT,
    CONVERTIBLE_BOND_ENDPOINT,
    WARRANT_BOND_ENDPOINT,
    RIGHTS_OFFERING_ENDPOINT,
)

# 기간 파라미터를 받지 않는 두 API 는 전체 이력을 돌려준다(005930 내부자 실측 3371행) — 리포트가
# 쓰는 것은 최근 몇 건이므로 캡을 둔다. 캡은 '잘랐다'는 사실과 함께 소비된다(행 수로 드러난다).
# 스캔 태그 레인도 이 캡 안에서 안전하다: 캡은 **최신순**으로 남기므로 최근 창의 행은 잘리지 않는다.
DEFAULT_INSIDER_LIMIT = 30
DEFAULT_MAJOR_HOLDER_LIMIT = 20

_KOREAN_DATE = re.compile(r"^\s*(\d{4})년\s*(\d{1,2})월\s*(\d{1,2})일\s*$")
_ISO_DATE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
_PLAIN_DATE = re.compile(r"^\d{8}$")
# 유상증자·사채 발행의 자금 사용목적 열(라벨은 DART 공시 서식 그대로).
_FUNDING_PURPOSES: tuple[tuple[str, str], ...] = (
    ("fdpp_fclt", "시설자금"),
    ("fdpp_bsninh", "영업양수자금"),
    ("fdpp_op", "운영자금"),
    ("fdpp_dtrp", "채무상환자금"),
    ("fdpp_ocsa", "타법인증권취득자금"),
    ("fdpp_etc", "기타자금"),
)
# 자기주식 처분 방법 열(수량이 실린 열이 곧 처분 경로다).
_DISPOSAL_CHANNELS: tuple[tuple[str, str], ...] = (
    ("dp_m_mkt", "장내처분"),
    ("dp_m_ovtm", "시간외대량"),
    ("dp_m_otc", "장외처분"),
    ("dp_m_etc", "기타처분"),
)


def _text(value: object) -> str | None:
    """DART 의 '값 없음' 표기('-'·''·None)를 전부 None 으로 정규화한다."""
    if value is None:
        return None
    text = str(value).strip()
    if not text or text == "-":
        return None
    return text


def _number(value: object, name: str) -> float | None:
    text = _text(value)
    if text is None:
        return None
    negative = text.startswith("(") and text.endswith(")")
    normalized = (text[1:-1] if negative else text).replace(",", "").replace("%", "").strip()
    if not normalized:
        return None
    try:
        number = float(normalized)
    except ValueError:
        # 자유 서술이 섞이는 열이 있다(예: 수량 칸에 '주주총회 결의'). 숫자로 못 읽으면 그 값만
        # 비우고 나머지 필드는 살린다 — 행 전체를 버리면 이벤트 자체가 사라진다.
        return None
    if not math.isfinite(number):
        raise DartApiError(f"DART {name} is not finite")
    return number


def _iso_date(value: object, name: str) -> str | None:
    """``YYYY-MM-DD`` · ``YYYYMMDD`` · ``YYYY년 MM월 DD일`` 셋 다 ISO 로 정규화한다."""
    text = _text(value)
    if text is None:
        return None
    if _ISO_DATE.match(text):
        return text
    if _PLAIN_DATE.match(text):
        return f"{text[:4]}-{text[4:6]}-{text[6:8]}"
    match = _KOREAN_DATE.match(text)
    if match is not None:
        year, month, day = match.groups()
        return f"{year}-{int(month):02d}-{int(day):02d}"
    raise DartApiError(f"DART {name} has an unsupported date format")


def _receipt_date(receipt_no: str, name: str) -> str:
    """접수번호 앞 8자리 = 접수일. ``rcept_dt`` 가 아예 없는 주요사항보고 4종의 유일한 날짜원이다."""
    if len(receipt_no) < 8 or not receipt_no[:8].isdigit():
        raise DartApiError(f"DART {name} receipt number has no receipt date")
    return f"{receipt_no[:4]}-{receipt_no[4:6]}-{receipt_no[6:8]}"


def _rows(payload: object, endpoint: str) -> list[dict]:
    if not isinstance(payload, dict):
        raise DartApiError(f"DART {endpoint} payload is not an object")
    status = payload.get("status")
    if status == _STATUS_NO_DATA:
        return []
    if status != _STATUS_OK:
        raise DartApiError(f"DART {endpoint} status={status}: {payload.get('message')}")
    items = payload.get("list")
    if not isinstance(items, list):
        raise DartApiError(f"DART {endpoint} status=000 but 'list' missing/invalid")
    return [item for item in items if isinstance(item, dict)]


def _receipt_no(row: dict, endpoint: str) -> str:
    value = _text(row.get("rcept_no"))
    if value is None:
        raise DartApiError(f"DART {endpoint} row has no receipt number")
    return value


def _funding_purpose(row: dict) -> str | None:
    parts = [
        f"{label} {value}"
        for key, label in _FUNDING_PURPOSES
        if (value := _text(row.get(key))) is not None
    ]
    return " · ".join(parts) or None


def parse_insider_trades(payload: object, *, limit: int = DEFAULT_INSIDER_LIMIT) -> list[InsiderTrade]:
    """``elestock`` → 최신순 내부자 소유상황보고. 원 응답은 **오름차순**이라 뒤집어 자른다."""
    rows = _rows(payload, INSIDER_ENDPOINT)
    parsed = [
        InsiderTrade(
            filed_date=_iso_date(row.get("rcept_dt"), "elestock rcept_dt"),
            receipt_no=_receipt_no(row, INSIDER_ENDPOINT),
            reporter=_text(row.get("repror")) or "미상",
            officer_role=_text(row.get("isu_exctv_ofcps")),
            registration=_text(row.get("isu_exctv_rgist_at")),
            major_shareholder=_text(row.get("isu_main_shrholdr")),
            shares_after=_number(row.get("sp_stock_lmp_cnt"), "sp_stock_lmp_cnt"),
            shares_change=_number(row.get("sp_stock_lmp_irds_cnt"), "sp_stock_lmp_irds_cnt"),
            ownership_pct=_number(row.get("sp_stock_lmp_rate"), "sp_stock_lmp_rate"),
            ownership_change_pct=_number(
                row.get("sp_stock_lmp_irds_rate"), "sp_stock_lmp_irds_rate"
            ),
        )
        for row in rows
        if _text(row.get("rcept_dt")) is not None
    ]
    parsed.sort(key=lambda item: (item.filed_date, item.receipt_no), reverse=True)
    return parsed[:limit]


def parse_major_holder_changes(
    payload: object, *, limit: int = DEFAULT_MAJOR_HOLDER_LIMIT
) -> list[MajorHolderChange]:
    """``majorstock`` → 최신순 대량보유(5%) 변동보고."""
    rows = _rows(payload, MAJOR_HOLDER_ENDPOINT)
    parsed = [
        MajorHolderChange(
            filed_date=_iso_date(row.get("rcept_dt"), "majorstock rcept_dt"),
            receipt_no=_receipt_no(row, MAJOR_HOLDER_ENDPOINT),
            reporter=_text(row.get("repror")) or "미상",
            report_type=_text(row.get("report_tp")),
            shares=_number(row.get("stkqy"), "stkqy"),
            shares_change=_number(row.get("stkqy_irds"), "stkqy_irds"),
            holding_pct=_number(row.get("stkrt"), "stkrt"),
            holding_pct_change=_number(row.get("stkrt_irds"), "stkrt_irds"),
            contract_shares=_number(row.get("ctr_stkqy"), "ctr_stkqy"),
            contract_pct=_number(row.get("ctr_stkrt"), "ctr_stkrt"),
            reason=_text(row.get("report_resn")),
        )
        for row in rows
        if _text(row.get("rcept_dt")) is not None
    ]
    parsed.sort(key=lambda item: (item.filed_date, item.receipt_no), reverse=True)
    return parsed[:limit]


def parse_treasury_acquisitions(payload: object) -> list[TreasuryEvent]:
    """``tsstkAqDecsn`` → 자기주식 취득 결정. 금액은 보통주+우선주 예정금액의 합이다."""
    events = []
    for row in _rows(payload, TREASURY_ACQUIRE_ENDPOINT):
        receipt_no = _receipt_no(row, TREASURY_ACQUIRE_ENDPOINT)
        amounts = [
            value
            for key in ("aqpln_prc_ostk", "aqpln_prc_estk")
            if (value := _number(row.get(key), key)) is not None
        ]
        events.append(TreasuryEvent(
            kind="ACQUISITION",
            filed_date=_receipt_date(receipt_no, TREASURY_ACQUIRE_ENDPOINT),
            receipt_no=receipt_no,
            common_shares=_number(row.get("aqpln_stk_ostk"), "aqpln_stk_ostk"),
            preferred_shares=_number(row.get("aqpln_stk_estk"), "aqpln_stk_estk"),
            amount_krw=sum(amounts) if amounts else None,
            decided_date=_iso_date(row.get("aq_dd"), "aq_dd"),
            period_start=_iso_date(row.get("aqexpd_bgd"), "aqexpd_bgd"),
            period_end=_iso_date(row.get("aqexpd_edd"), "aqexpd_edd"),
            purpose=_text(row.get("aq_pp")),
            method=_text(row.get("aq_mth")),
        ))
    events.sort(key=lambda item: (item.filed_date, item.receipt_no), reverse=True)
    return events


def parse_treasury_disposals(payload: object) -> list[TreasuryEvent]:
    """``tsstkDpDecsn`` → 자기주식 처분 결정. 처분방법은 **수량이 실린 열**이 알려준다."""
    events = []
    for row in _rows(payload, TREASURY_DISPOSE_ENDPOINT):
        receipt_no = _receipt_no(row, TREASURY_DISPOSE_ENDPOINT)
        amounts = [
            value
            for key in ("dppln_prc_ostk", "dppln_prc_estk")
            if (value := _number(row.get(key), key)) is not None
        ]
        channels = [
            label for key, label in _DISPOSAL_CHANNELS if _text(row.get(key)) is not None
        ]
        events.append(TreasuryEvent(
            kind="DISPOSAL",
            filed_date=_receipt_date(receipt_no, TREASURY_DISPOSE_ENDPOINT),
            receipt_no=receipt_no,
            common_shares=_number(row.get("dppln_stk_ostk"), "dppln_stk_ostk"),
            preferred_shares=_number(row.get("dppln_stk_estk"), "dppln_stk_estk"),
            amount_krw=sum(amounts) if amounts else None,
            decided_date=_iso_date(row.get("dp_dd"), "dp_dd"),
            period_start=_iso_date(row.get("dpprpd_bgd"), "dpprpd_bgd"),
            period_end=_iso_date(row.get("dpprpd_edd"), "dpprpd_edd"),
            purpose=_text(row.get("dp_pp")),
            method=" · ".join(channels) or None,
        ))
    events.sort(key=lambda item: (item.filed_date, item.receipt_no), reverse=True)
    return events


def _bond_dilution(row: dict, *, kind: str, endpoint: str, price_key: str,
                   shares_key: str, ratio_key: str) -> DilutionEvent:
    receipt_no = _receipt_no(row, endpoint)
    floor_price = _number(
        row.get("act_mktprcfl_cvprc_lwtrsprc"), "act_mktprcfl_cvprc_lwtrsprc"
    )
    return DilutionEvent(
        kind=kind,
        filed_date=_receipt_date(receipt_no, endpoint),
        receipt_no=receipt_no,
        new_shares=_number(row.get(shares_key), shares_key),
        shares_vs_total_pct=_number(row.get(ratio_key), ratio_key),
        conversion_price=_number(row.get(price_key), price_key),
        # 시가하락 조정 최저가가 적혀 있다는 것 자체가 리픽싱 조항의 존재다(추가 희석 위험).
        refix=floor_price is not None,
        refix_floor_price=floor_price,
        face_amount_krw=_number(row.get("bd_fta"), "bd_fta"),
        decided_date=_iso_date(row.get("bddd"), "bddd"),
        issue_method=_text(row.get("bdis_mthn")),
        security_kind=_text(row.get("bd_knd")),
        funding_purpose=_funding_purpose(row),
    )


def parse_convertible_bonds(payload: object) -> list[DilutionEvent]:
    """``cvbdIsDecsn`` → 전환사채 발행결정(전환가액·전환시 발행주식수·총수대비·리픽싱)."""
    return [
        _bond_dilution(
            row, kind="CONVERTIBLE_BOND", endpoint=CONVERTIBLE_BOND_ENDPOINT,
            price_key="cv_prc", shares_key="cvisstk_cnt", ratio_key="cvisstk_tisstk_vs",
        )
        for row in _rows(payload, CONVERTIBLE_BOND_ENDPOINT)
    ]


def parse_warrant_bonds(payload: object) -> list[DilutionEvent]:
    """``bdwtIsDecsn`` → 신주인수권부사채 발행결정. 가격 키가 CB 와 다르다(``ex_prc`` = 행사가액).

    분리형 여부(``bdwt_div_atn``)는 유통 신주인수권의 존재를 뜻해 희석 성격이 달라지므로
    ``security_kind`` 뒤에 붙여 보존한다(별도 필드를 늘리지 않고 원문 표기를 유지)."""
    events = []
    for row in _rows(payload, WARRANT_BOND_ENDPOINT):
        event = _bond_dilution(
            row, kind="WARRANT_BOND", endpoint=WARRANT_BOND_ENDPOINT,
            price_key="ex_prc", shares_key="nstk_isstk_cnt",
            ratio_key="nstk_isstk_tisstk_vs",
        )
        separable = _text(row.get("bdwt_div_atn"))
        if separable is not None:
            event = replace(
                event,
                security_kind=(
                    f"{event.security_kind} ({separable})"
                    if event.security_kind
                    else separable
                ),
            )
        events.append(event)
    return events


def parse_rights_offerings(payload: object) -> list[DilutionEvent]:
    """``piicDecsn`` → 유상증자 결정.

    ⚠️ **발행가액 필드가 응답에 없다**(2026-08-02 실측 19키 — ``fv_ps`` 는 액면가다). 그래서
    ``conversion_price`` 는 항상 None 이고, 규모는 신주수와 증자 전 총수 대비 비율로만 말한다.
    ``shares_vs_total_pct`` 는 원문에 없어 신주(보통+기타) / 증자전 발행주식총수(보통+기타)로
    계산한다 — 분모가 없으면 계산하지 않는다(지어내지 않는다).
    """
    events = []
    for row in _rows(payload, RIGHTS_OFFERING_ENDPOINT):
        receipt_no = _receipt_no(row, RIGHTS_OFFERING_ENDPOINT)
        new_shares = [
            value
            for key in ("nstk_ostk_cnt", "nstk_estk_cnt")
            if (value := _number(row.get(key), key)) is not None
        ]
        before = [
            value
            for key in ("bfic_tisstk_ostk", "bfic_tisstk_estk")
            if (value := _number(row.get(key), key)) is not None
        ]
        new_total = sum(new_shares) if new_shares else None
        before_total = sum(before) if before else None
        events.append(DilutionEvent(
            kind="RIGHTS_OFFERING",
            filed_date=_receipt_date(receipt_no, RIGHTS_OFFERING_ENDPOINT),
            receipt_no=receipt_no,
            new_shares=new_total,
            shares_vs_total_pct=(
                new_total / before_total * 100.0
                if new_total is not None and before_total
                else None
            ),
            conversion_price=None,
            refix=False,
            refix_floor_price=None,
            face_amount_krw=None,
            decided_date=None,
            issue_method=_text(row.get("ic_mthn")),
            security_kind=None,
            funding_purpose=_funding_purpose(row),
        ))
    events.sort(key=lambda item: (item.filed_date, item.receipt_no), reverse=True)
    return events


@dataclass(frozen=True)
class GovernanceEventLoad:
    """4축 정규화 결과 + 축별 사유. 축 하나의 실패가 나머지를 지우지 않는다(부분 실패 격리)."""

    insider_trades: tuple[InsiderTrade, ...] = ()
    major_holders: tuple[MajorHolderChange, ...] = ()
    treasury_events: tuple[TreasuryEvent, ...] = ()
    dilution_events: tuple[DilutionEvent, ...] = ()
    sources: tuple[str, ...] = ()
    blank_reasons: tuple[tuple[str, str], ...] = ()
    call_count: int = 0

    @property
    def is_empty(self) -> bool:
        return not (
            self.insider_trades
            or self.major_holders
            or self.treasury_events
            or self.dilution_events
        )


def _cached_payload(
    get_json: Callable[[str, dict[str, str]], dict],
    api_key: str,
    endpoint: str,
    params: dict[str, str],
    cache_path: Path | None,
) -> dict:
    """엔드포인트 1콜 = 요청키로 고정된 캐시 1개. 같은 날 같은 창은 다시 부르지 않는다."""
    request_key = {"endpoint": endpoint, **params}
    if cache_path is not None:
        cached = cached_json(cache_path)
        if (
            isinstance(cached, dict)
            and cached.get("request") == request_key
            and isinstance(cached.get("payload"), dict)
        ):
            return cached["payload"]
    payload = get_json(f"{_BASE_URL}/{endpoint}.json", {"crtfc_key": api_key, **params})
    if not isinstance(payload, dict):
        raise DartApiError(f"DART {endpoint} payload is not an object")
    if cache_path is not None and payload.get("status") in {_STATUS_OK, _STATUS_NO_DATA}:
        store_cached_json(cache_path, {"request": request_key, "payload": payload})
    return payload


def load_governance_events(
    get_json: Callable[[str, dict[str, str]], dict],
    api_key: str,
    corp_code: str,
    *,
    bgn_de: str,
    end_de: str,
    cache_dir: str | Path | None = None,
    insider_limit: int = DEFAULT_INSIDER_LIMIT,
    major_holder_limit: int = DEFAULT_MAJOR_HOLDER_LIMIT,
    endpoints: Collection[str] | None = None,
) -> GovernanceEventLoad:
    """4축 = 7콜(내부자 1 · 5% 1 · 자사주 2 · 희석 3). 축별로 실패를 가둔다.

    ``bgn_de``/``end_de`` 는 **결정공시 4종(자사주·CB·BW·유증)에만** 적용된다 — 내부자·5% API 는
    기간 파라미터를 받지 않아 전체 이력을 돌려주므로 최신 N건 캡만 건다.

    ``endpoints`` 는 **부분 조회 선택자**(S12-e 스캔 태그 레인). ``None``(기본) = 7종 전부 =
    종전 동작 그대로. 값을 주면 그 endpoint 만 부르고, 한 축의 endpoint 가 전부 빠지면 그 축은
    "조회 안 함"을 사유로 남긴다 — **조회하지 않은 것을 '해당 공시 없음'으로 적으면 거짓**이다.
    """
    if not isinstance(api_key, str) or not api_key.strip():
        raise ValueError("api_key is required")
    if endpoints is not None:
        selected = frozenset(endpoints)
        unknown = selected - frozenset(GOVERNANCE_ENDPOINTS)
        if unknown:
            raise ValueError(f"unknown governance endpoints: {sorted(unknown)}")
    else:
        selected = frozenset(GOVERNANCE_ENDPOINTS)
    if len(corp_code) != 8 or not corp_code.isdigit():
        raise ValueError("corp_code must be eight digits")
    for value, name in ((bgn_de, "bgn_de"), (end_de, "end_de")):
        if len(value) != 8 or not value.isdigit():
            raise ValueError(f"{name} must be YYYYMMDD")
    if bgn_de > end_de:
        raise ValueError("bgn_de cannot exceed end_de")
    root = Path(cache_dir) if cache_dir is not None else None
    window = {"bgn_de": bgn_de, "end_de": end_de}
    calls = 0
    sources: list[str] = []
    blank_reasons: list[tuple[str, str]] = []

    def fetch(endpoint: str, params: dict[str, str], parser):
        nonlocal calls
        cache_path = (
            root / f"governance_{corp_code}_{endpoint}_{bgn_de}_{end_de}.json"
            if root is not None
            else None
        )
        calls += 1
        payload = _cached_payload(
            get_json, api_key, endpoint, {"corp_code": corp_code, **params}, cache_path
        )
        return parser(payload)

    def axis(name: str, endpoints: tuple[tuple[str, dict[str, str], object], ...]) -> list:
        """한 축을 이루는 endpoint 들을 모아 실패는 그 축의 사유로만 남긴다."""
        rows: list = []
        failures: list[str] = []
        queried = tuple(item for item in endpoints if item[0] in selected)
        if not queried:
            blank_reasons.append((name, "미조회(endpoint 선택자에서 제외)"))
            return rows
        for endpoint, params, parser in queried:
            try:
                parsed = fetch(endpoint, params, parser)
            except Exception as exc:
                failures.append(f"{endpoint} 조회 실패({type(exc).__name__})")
                continue
            sources.append(endpoint)
            rows.extend(parsed)
        if failures:
            blank_reasons.append((name, "; ".join(failures)))
        elif not rows:
            blank_reasons.append((name, f"조회창({bgn_de}~{end_de})에 해당 공시 없음"))
        return rows

    insiders = axis(
        "insider_trades",
        ((INSIDER_ENDPOINT, {}, lambda p: parse_insider_trades(p, limit=insider_limit)),),
    )
    holders = axis(
        "major_holders",
        ((
            MAJOR_HOLDER_ENDPOINT, {},
            lambda p: parse_major_holder_changes(p, limit=major_holder_limit),
        ),),
    )
    treasury = axis(
        "treasury_events",
        (
            (TREASURY_ACQUIRE_ENDPOINT, window, parse_treasury_acquisitions),
            (TREASURY_DISPOSE_ENDPOINT, window, parse_treasury_disposals),
        ),
    )
    dilution = axis(
        "dilution_events",
        (
            (CONVERTIBLE_BOND_ENDPOINT, window, parse_convertible_bonds),
            (WARRANT_BOND_ENDPOINT, window, parse_warrant_bonds),
            (RIGHTS_OFFERING_ENDPOINT, window, parse_rights_offerings),
        ),
    )

    def newest_first(rows: list) -> tuple:
        return tuple(sorted(rows, key=lambda item: item.filed_date, reverse=True))

    return GovernanceEventLoad(
        insider_trades=newest_first(insiders),
        major_holders=newest_first(holders),
        treasury_events=newest_first(treasury),
        dilution_events=newest_first(dilution),
        sources=tuple(dict.fromkeys(sources)),
        blank_reasons=tuple(blank_reasons),
        call_count=calls,
    )



# -- 스캔 태그 레인(S12-e) — 같은 DART 소스·같은 캐시로 후보에 거버넌스 사실을 부착 --------------
#
# 분석탭(지금은 Rust 조립기 ``stock-analysis company-kr``)이 쓰던 이 4축을 스캔 후보에도 붙인다. 계약 3가지:
#
# (1) **콜 예산**: 스캔의 공시 enrich 는 scout 통과 전 종목을 돈다(실측 2026-09-04 프리마켓 후보
#   193). 7콜x193 = 1,351콜/스캔은 감당할 수 없다. 그래서 disclosure provider 가 **이미 받아
#   캐시해 둔 list.json 표제**로 먼저 걸러(0콜) 실제로 그 공시가 있는 종목·endpoint 만 구조화
#   조회한다. 같은 원장으로 실측한 결과 20영업일 창에서 82/193 종목 · 113콜(약 -92%)이다.
# (2) **진실의 출처는 표제가 아니라 구조화 행**이다. 표제는 recall 용 사전선별일 뿐이고, 태그는
#   구조화 endpoint 가 돌려준 이벤트 행이 창 안에 있을 때만 붙는다(표제 오탐 -> 빈 조회 -> 무태그).
# (3) **PIT**: 접수일(``filed_date``)이 [창 시작, 스캔 컷오프] 안인 행만 센다. 구조화 조회창은
#   분석 producer 와 같은 1095일이라 같은 요청키 캐시 파일을 공유하고(``governance_{corp}_
#   {endpoint}_{bgn}_{end}.json``), 이벤트 신선도 창은 그보다 짧게 로컬에서 자른다.
#
# 방향(호재/악재)은 **여기서 판정하지 않는다** — 태그는 사실의 존재만 말하고 방향은 forward
# 측정(day-stratified edge)에서 읽는다. 태그 문자열은 enrich 층이 소유하고 이 모듈은 종류 코드만
# 낸다(생산자=사실, 태그=신호층 — 기존 ``_POSITIVE_CATEGORY_TAGS`` 규약과 동형).

# 분석 조립기(``stock-analysis company-kr``, ``company_kr/governance.rs`` ``WINDOW_DAYS``)와 같은 조회창.
# 같은 값이어야 캐시 파일을 공유한다 — 드리프트는 ``test_dart_governance_events`` 가 잠근다.
DEFAULT_GOVERNANCE_LOOKBACK_DAYS = 1095
# 이벤트 신선도 창(영업일). UNMEASURED_PRIOR — 자사주 처분·유증·CB/BW 결정은 결의 후 수 주에
# 걸쳐 수급에 반영되고 5%·내부자 보고는 거래일 기준 5영업일 내 보고 의무라 한 달 미만 창이면
# '최근 사건'을 놓치지 않는다는 제도 근거로 잡은 시작값이며, 측정 전까지 검증된 값이 아니다.
DEFAULT_EVENT_WINDOW_TRADING_DAYS = 20
# 스캔 1회(=provider 1개 수명)당 거버넌스 endpoint 질의 상한. 캐시 히트도 세는 **보수적 상한**
# (실측 113/스캔). 소진하면 조용히 빈 태그를 내지 않고 omit + 경고 1회(정직한 degrade).
DEFAULT_SCAN_CALL_BUDGET = 400

# 이벤트 종류 코드 = 축 + 각 dataclass 의 ``kind`` 1:1. 새 종류를 여기서 발명하지 않는다.
KIND_INSIDER_TRADE = "INSIDER_TRADE"
KIND_MAJOR_HOLDER_CHANGE = "MAJOR_HOLDER_CHANGE"
KIND_TREASURY_ACQUISITION = "TREASURY_ACQUISITION"
KIND_TREASURY_DISPOSAL = "TREASURY_DISPOSAL"
KIND_DILUTION_CONVERTIBLE_BOND = "DILUTION_CONVERTIBLE_BOND"
KIND_DILUTION_WARRANT_BOND = "DILUTION_WARRANT_BOND"
KIND_DILUTION_RIGHTS_OFFERING = "DILUTION_RIGHTS_OFFERING"

# ``TreasuryEvent.kind`` / ``DilutionEvent.kind`` 리터럴(parse_* 가 세팅하는 값) -> 종류 코드.
_TREASURY_KINDS: dict[str, str] = {
    "ACQUISITION": KIND_TREASURY_ACQUISITION,
    "DISPOSAL": KIND_TREASURY_DISPOSAL,
}
_DILUTION_KINDS: dict[str, str] = {
    "CONVERTIBLE_BOND": KIND_DILUTION_CONVERTIBLE_BOND,
    "WARRANT_BOND": KIND_DILUTION_WARRANT_BOND,
    "RIGHTS_OFFERING": KIND_DILUTION_RIGHTS_OFFERING,
}

# 스캔 레인이 조회하는 endpoint -> 표제 사전선별 키워드(실 ``report_nm`` 부분문자열).
# 문자열은 캐시된 실 공시 4,213 파일의 표제 1,444종을 세어 확정했다(2026-09-05 read-only probe) —
# ``[기재정정]``·``[첨부정정]`` 접두는 부분매칭으로 자연히 포함되고, 이 모듈의 기존 규약대로
# 정정공시는 사건을 되돌리지 않으므로 그대로 통과시킨다.
# 주의: ``tsstkAqDecsn``(자기주식취득결정)은 **일부러 뺐다** — 같은 사건을 표제축이 이미
# ``DISCLOSURE_BUYBACK`` 으로 태깅한다(2026-09-04 실측 27/193). 같은 사건에 상관 1.0 인 태그를
# 하나 더 만들면 day-stratified 2x2 의 treatment 가 공선이 돼 측정이 오염된다.
GOVERNANCE_TITLE_PREFILTER: dict[str, tuple[str, ...]] = {
    # 접두 "임원<U+318D>" 를 뺀 부분문자열 — 구분자 코드포인트에 의존하지 않고 실측 2변형
    # (원본 33,931건 + "[기재정정]" 399건)을 모두 잡는다. "거래계획보고서"(사전 신고)는 elestock
    # (소유상황보고) 소관이 아니라 일부러 매칭하지 않는다.
    INSIDER_ENDPOINT: ("주요주주특정증권등소유상황보고서",),
    MAJOR_HOLDER_ENDPOINT: ("주식등의대량보유상황보고서",),
    TREASURY_DISPOSE_ENDPOINT: ("자기주식처분결정",),
    CONVERTIBLE_BOND_ENDPOINT: ("전환사채권발행결정",),
    WARRANT_BOND_ENDPOINT: ("신주인수권부사채권발행결정",),
    RIGHTS_OFFERING_ENDPOINT: ("유상증자결정",),
}
# 자회사·종속회사의 결정 공시는 **모회사 corp_code 로는 구조화 조회에 잡히지 않는다** — 표제만
# 보고 조회하면 매번 빈 응답에 콜만 쓴다(실측 표제: "유상증자결정(종속회사의주요경영사항)" 317건).
_SUBSIDIARY_TITLE_MARKERS: tuple[str, ...] = (
    "자회사의 주요경영사항",
    "종속회사의주요경영사항",
)


def _compact(iso_or_compact: str | None) -> str:
    """``YYYY-MM-DD``/``YYYYMMDD`` -> ``YYYYMMDD``. 그 외(None/형식위반) -> ""(불명)."""
    text = (iso_or_compact or "").strip()
    if _ISO_DATE.match(text):
        return text.replace("-", "")
    if _PLAIN_DATE.match(text):
        return text
    return ""


def event_window_begin(
    end_yyyymmdd: str,
    *,
    trading_days: int = DEFAULT_EVENT_WINDOW_TRADING_DAYS,
    calendar: TradingDayCalendar | None = None,
) -> str:
    """스캔 컷오프에서 개장일 ``trading_days`` 개를 거슬러 올라간 창 시작일(포함, YYYYMMDD).

    캘린더가 없거나 판정을 모르면(``is_open_day`` -> None) 달력일 근사(주 5/7)로 폴백한다 —
    휴장 인지 실패를 '창 0일'로 만들지 않는다(결손을 빈 결과로 강등 금지).
    """
    if len(end_yyyymmdd) != 8 or not end_yyyymmdd.isdigit():
        raise ValueError("end_yyyymmdd must be YYYYMMDD")
    if trading_days < 1:
        raise ValueError("trading_days must be >= 1")
    end = datetime.strptime(end_yyyymmdd, "%Y%m%d").date()
    fallback = (end - timedelta(days=math.ceil(trading_days * 7 / 5))).strftime("%Y%m%d")
    if calendar is None:
        return fallback
    cursor = end
    counted = 0
    # 상한 = 요청 영업일의 3배 + 30일(연휴 최장 구간 여유). 넘으면 캘린더가 이상한 것이라 폴백.
    for _ in range(trading_days * 3 + 30):
        opened = calendar.is_open_day(cursor.strftime("%Y%m%d"))
        if opened is None:
            return fallback
        if opened:
            counted += 1
            if counted >= trading_days:
                return cursor.strftime("%Y%m%d")
        cursor -= timedelta(days=1)
    return fallback


def select_governance_endpoints(
    records: Sequence[DisclosureRecord], *, begin: str, as_of: str
) -> frozenset[str]:
    """창 안 공시 표제로 '구조화 조회가 의미 있는 endpoint' 만 고른다(0콜 사전선별).

    표제는 **판정이 아니라 recall 필터**다. 여기서 고른 endpoint 가 빈 응답을 주면 태그도 없다.
    """
    selected: set[str] = set()
    for record in records:
        filed = _compact(record.rcept_dt)
        if not filed or not begin <= filed <= as_of:
            continue
        title = record.report_nm
        if any(marker in title for marker in _SUBSIDIARY_TITLE_MARKERS):
            continue
        for endpoint, keywords in GOVERNANCE_TITLE_PREFILTER.items():
            if endpoint not in selected and any(keyword in title for keyword in keywords):
                selected.add(endpoint)
    return frozenset(selected)


def governance_event_kinds(
    load: GovernanceEventLoad, *, begin: str, as_of: str
) -> tuple[str, ...]:
    """조회 결과 -> 창 [begin, as_of] 안 접수분의 **이벤트 종류 코드** 집합(결정론 정렬).

    접수일이 없거나 창 밖이면 센 것에서 뺀다 — 3년 조회창의 옛 사건이 '오늘의 이벤트'가 되면
    태그가 상시 켜져 측정이 무의미해진다(PIT).
    """
    kinds: set[str] = set()

    def fresh(filed_date: str | None) -> bool:
        filed = _compact(filed_date)
        return bool(filed) and begin <= filed <= as_of

    if any(fresh(row.filed_date) for row in load.insider_trades):
        kinds.add(KIND_INSIDER_TRADE)
    if any(fresh(row.filed_date) for row in load.major_holders):
        kinds.add(KIND_MAJOR_HOLDER_CHANGE)
    for treasury in load.treasury_events:
        kind = _TREASURY_KINDS.get(treasury.kind)
        if kind is not None and fresh(treasury.filed_date):
            kinds.add(kind)
    for dilution in load.dilution_events:
        kind = _DILUTION_KINDS.get(dilution.kind)
        if kind is not None and fresh(dilution.filed_date):
            kinds.add(kind)
    return tuple(sorted(kinds))


class GovernanceScanTagLoader:
    """스캔 1회 수명의 거버넌스 사실 조회기 — 심볼 -> 이벤트 종류 코드.

    ``corp_codes``/``records_for`` 를 주입받는 이유는 **이원화 금지**다: 종목->corp_code 매핑과
    list.json 원본은 이미 disclosure provider 가 가진 것을 그대로 넘겨받고, 이 클래스는 2차
    매핑도 2차 캐시도 만들지 않는다. 구조화 조회만 자기 몫이고 그 캐시도 분석 producer 와 같은
    ``governance_*`` 요청키 파일이다.
    """

    def __init__(
        self,
        get_json: Callable[[str, dict[str, str]], dict],
        api_key: str,
        *,
        corp_codes: Callable[[], dict[str, str]],
        records_for: Callable[[str], Sequence[DisclosureRecord]],
        cache_dir: str | Path | None,
        as_of_yyyymmdd: str,
        event_begin_yyyymmdd: str,
        lookback_days: int = DEFAULT_GOVERNANCE_LOOKBACK_DAYS,
        call_budget: int = DEFAULT_SCAN_CALL_BUDGET,
    ) -> None:
        if len(as_of_yyyymmdd) != 8 or not as_of_yyyymmdd.isdigit():
            raise ValueError("as_of_yyyymmdd must be YYYYMMDD")
        if len(event_begin_yyyymmdd) != 8 or not event_begin_yyyymmdd.isdigit():
            raise ValueError("event_begin_yyyymmdd must be YYYYMMDD")
        if event_begin_yyyymmdd > as_of_yyyymmdd:
            raise ValueError("event_begin_yyyymmdd cannot exceed as_of_yyyymmdd")
        self._get_json = get_json
        self._key = api_key
        self._corp_codes = corp_codes
        self._records_for = records_for
        self._cache_dir = cache_dir
        self._as_of = as_of_yyyymmdd
        self._event_begin = event_begin_yyyymmdd
        self._query_begin = (
            datetime.strptime(as_of_yyyymmdd, "%Y%m%d").date() - timedelta(days=lookback_days)
        ).strftime("%Y%m%d")
        self._call_budget = int(call_budget)
        self._calls = 0
        self._budget_logged = False

    @property
    def calls_spent(self) -> int:
        return self._calls

    @property
    def query_window(self) -> tuple[str, str]:
        """구조화 조회창(분석 producer 와 공유하는 캐시 요청키)."""
        return self._query_begin, self._as_of

    def get_event_kinds(self, symbol: str) -> tuple[str, ...] | None:
        """한 종목의 창 내 거버넌스 이벤트 종류. None = 미평가(매핑/조회 실패/예산 소진)."""
        try:
            corp = self._corp_codes().get(symbol)
        except Exception:
            return None
        if not corp:
            return None   # 매핑 실패/비상장 -> omit(honest, '이벤트 없음'과 구분)
        try:
            records = self._records_for(corp)
        except Exception:
            return None   # list.json 조회 실패 -> omit(사전선별 자체가 불가)
        endpoints = select_governance_endpoints(
            records, begin=self._event_begin, as_of=self._as_of
        )
        if not endpoints:
            return ()     # 평가됨 + 창 안 거버넌스 공시 없음
        if self._calls + len(endpoints) > self._call_budget:
            if not self._budget_logged:
                self._budget_logged = True
                log.warning(
                    "dart_governance_scan_budget_exhausted",
                    extra={"spent": self._calls, "budget": self._call_budget,
                           "note": "governance tags omitted for the rest of this scan"},
                )
            return None
        try:
            load = load_governance_events(
                self._get_json,
                self._key,
                corp,
                bgn_de=self._query_begin,
                end_de=self._as_of,
                cache_dir=self._cache_dir,
                endpoints=endpoints,
            )
        except Exception:
            return None
        self._calls += load.call_count
        kinds = governance_event_kinds(load, begin=self._event_begin, as_of=self._as_of)
        if not kinds and not frozenset(endpoints) <= frozenset(load.sources):
            # 축별 실패 격리(load 는 raise 하지 않는다) 때문에 '조회 실패'가 여기서 '이벤트 없음'
            # 으로 강등될 수 있다. 붙은 태그는 그대로 참이지만 **부재는 신뢰할 수 없으므로**,
            # 아무것도 못 얻었는데 조회한 endpoint 가 빠져 있으면 미평가(None)로 낸다.
            return None
        return kinds


__all__ = [
    "CONVERTIBLE_BOND_ENDPOINT",
    "DEFAULT_EVENT_WINDOW_TRADING_DAYS",
    "DEFAULT_GOVERNANCE_LOOKBACK_DAYS",
    "DEFAULT_INSIDER_LIMIT",
    "DEFAULT_MAJOR_HOLDER_LIMIT",
    "DEFAULT_SCAN_CALL_BUDGET",
    "GOVERNANCE_ENDPOINTS",
    "GOVERNANCE_TITLE_PREFILTER",
    "INSIDER_ENDPOINT",
    "KIND_DILUTION_CONVERTIBLE_BOND",
    "KIND_DILUTION_RIGHTS_OFFERING",
    "KIND_DILUTION_WARRANT_BOND",
    "KIND_INSIDER_TRADE",
    "KIND_MAJOR_HOLDER_CHANGE",
    "KIND_TREASURY_ACQUISITION",
    "KIND_TREASURY_DISPOSAL",
    "MAJOR_HOLDER_ENDPOINT",
    "RIGHTS_OFFERING_ENDPOINT",
    "TREASURY_ACQUIRE_ENDPOINT",
    "TREASURY_DISPOSE_ENDPOINT",
    "WARRANT_BOND_ENDPOINT",
    "GovernanceEventLoad",
    "GovernanceScanTagLoader",
    "event_window_begin",
    "governance_event_kinds",
    "load_governance_events",
    "parse_convertible_bonds",
    "parse_insider_trades",
    "parse_major_holder_changes",
    "parse_rights_offerings",
    "parse_treasury_acquisitions",
    "parse_treasury_disposals",
    "parse_warrant_bonds",
    "select_governance_endpoints",
]
