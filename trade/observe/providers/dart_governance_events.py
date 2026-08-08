"""OpenDART 지배구조·자본거래 이벤트 provider — 내부자·5%·자사주·희석 4축.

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
from collections.abc import Callable
from dataclasses import dataclass, replace
from pathlib import Path

from trade.observe.providers.dart_client import DartApiError
from trade.shared.contracts.company_analysis import (
    DilutionEvent,
    InsiderTrade,
    MajorHolderChange,
    TreasuryEvent,
)
from trade.shared.utils.atomic_json import read_json_or_none, write_json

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

# 기간 파라미터를 받지 않는 두 API 는 전체 이력을 돌려준다(005930 내부자 실측 3371행) — 리포트가
# 쓰는 것은 최근 몇 건이므로 캡을 둔다. 캡은 '잘랐다'는 사실과 함께 소비된다(행 수로 드러난다).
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
        cached = read_json_or_none(cache_path)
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
        write_json(cache_path, {"request": request_key, "payload": payload})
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
) -> GovernanceEventLoad:
    """4축 = 7콜(내부자 1 · 5% 1 · 자사주 2 · 희석 3). 축별로 실패를 가둔다.

    ``bgn_de``/``end_de`` 는 **결정공시 4종(자사주·CB·BW·유증)에만** 적용된다 — 내부자·5% API 는
    기간 파라미터를 받지 않아 전체 이력을 돌려주므로 최신 N건 캡만 건다.
    """
    if not isinstance(api_key, str) or not api_key.strip():
        raise ValueError("api_key is required")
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
        for endpoint, params, parser in endpoints:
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


__all__ = [
    "CONVERTIBLE_BOND_ENDPOINT",
    "DEFAULT_INSIDER_LIMIT",
    "DEFAULT_MAJOR_HOLDER_LIMIT",
    "INSIDER_ENDPOINT",
    "MAJOR_HOLDER_ENDPOINT",
    "RIGHTS_OFFERING_ENDPOINT",
    "TREASURY_ACQUIRE_ENDPOINT",
    "TREASURY_DISPOSE_ENDPOINT",
    "WARRANT_BOND_ENDPOINT",
    "GovernanceEventLoad",
    "load_governance_events",
    "parse_convertible_bonds",
    "parse_insider_trades",
    "parse_major_holder_changes",
    "parse_rights_offerings",
    "parse_treasury_acquisitions",
    "parse_treasury_disposals",
    "parse_warrant_bonds",
]
