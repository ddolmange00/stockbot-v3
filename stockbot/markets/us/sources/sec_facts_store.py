"""US-1 — SEC companyfacts **compact 정규화 캐시**(횡단면 스크린의 재무 SSOT).

## 왜 raw 를 저장하지 않나

``data.sec.gov`` companyfacts 응답은 회사당 200KB~10MB 다(AAPL 실측 수 MB). 유니버스 6,175 종을
매일 raw 로 남기면 수 GB/일이 쌓이고, 그럼에도 스크린이 쓰는 값은 **여덟 개**뿐이다. 그래서 이
store 는 받은 즉시 정규화해 심볼당 ~2KB 만 남긴다 — TTM 매출·매출총이익·순이익·영업현금흐름 +
총자산·자기자본·발행주식수 + 각 값의 as-of·기간 basis·구성 기간 provenance.

## 무엇을 재사용하나 (신규 클라이언트 0)

수집·파싱·회계달력 정규화는 전부 기존
:mod:`us_trade.observe.providers.sec_edgar_client` 다 — ``SecEdgarClient``(티커→CIK 일 캐시 +
companyfacts 1콜 · UA 필수 · 10 req/s 프로세스 공용 스로틀)와 ``normalize_sec_financials``
(분기 3개월/연간 시계열 · 현금흐름 YTD 차분 · fy/fp relabel 오염 차단)를 그대로 쓴다. 이 모듈이
추가하는 것은 **TTM 합성 + compact 영속**뿐이다.

## TTM 합성 규칙 (분기 ×4 외삽 금지 · KR 2층 ``dart_deep_financials`` 와 같은 회계 사실)

US 10-Q 는 Q4 를 제출하지 않으므로 "최근 4분기 단순합"이 그대로 성립하지 않는다. 대신 KR 2층과
같은 항등식을 쓴다::

    TTM = 직전 사업연도(FY) + 당기 누적(Q1..Qk) - 전년 동기 누적(Q1..Qk)

* ``ttm_method = "ANNUAL_PLUS_YTD_DIFF"`` — 위 식이 성립(당기 분기와 전년 동기 분기가 전부 존재).
* ``ttm_method = "ANNUAL"`` — 아직 새 분기가 없거나 차분에 필요한 형제 분기가 결손이라 **연간
  확정 실적 단독**. 이 경우 새 분기가 실제로 존재했다면 :attr:`UsSecFacts.newer_quarter_available`
  가 True 이고, 스크린이 그 행에 ``ttm_incomplete`` 태그를 붙인다(값을 지우지 않고 의심을 표시).
* 어느 축이든 구성 요소가 하나라도 없으면 그 축만 ``None`` 이다(0 으로 채우지 않는다 · §D).

매출총이익은 ``normalize_sec_financials`` 가 ``gross_margin_pct``(= 매출총이익/매출×100)로 내므로
기간별로 ``revenue × gross_margin_pct / 100`` 으로 되돌려 합산한다 — 같은 filing 값의 항등 변환이라
새 추정이 아니다. 마진을 못 낸 기간(``GrossProfit`` 미공시 · 금융업 다수)은 그 기간이 결측이다.

## PIT — 이 재무가 "언제부터 공개된 것인가"

:attr:`UsSecFacts.period_filed` = **TTM 앵커 기간(가장 최근 회계기간)의 사실이 처음 접수된 날**
(= 그 기간의 숫자가 공개된 최초 시점)이다. 스크린은 이 날짜가 등재 세션보다 **늦으면 그 행의 재무
축을 쓰지 않는다** — 그날 알 수 없었던 실적으로 순위를 매기면 forward 측정이 통째로 오염된다
(look-ahead). "가장 늦은 접수일"이 아니라 **최초**인 이유는 :func:`_first_filed` 참조(비교표시
재수록이 공개 시점을 밀어올려 실적시즌 코호트를 계통 배제하던 결함 수리 — 감사 A2). 접수일을 못
구하면(구 filing 에 ``filed`` 결손) ``fetched_at_utc`` 로 대체하지 않고 빈 문자열 + 사유로 남긴다.

## 경계

read-only · 주문 무관 · ``us_trade`` → ``trade.shared`` 단방향. 수집 CLI 는 하루 1회 워커 슬롯
(``desk-us-facts-bulk``)이 호출하고, 스크린(Rust ``stock-analysis core-screen --market US`` —
``rust/stock-analysis/src/us_core_screen.rs``)은 이 캐시를
**읽기만** 한다(네트워크 0). SEC transport의 파일락 스로틀은 워커 본체와 이 벌크 자식 프로세스가
같은 OS 임시 슬롯을 공유하므로, 둘이 겹쳐도 합산 요청 시작률이 10 req/s를 넘지 않는다.

실행::

    .venv/bin/python -m us_trade.observe.providers.sec_facts_store --limit 20
"""
from __future__ import annotations

import argparse
import logging
import math
import re
import sys
import time
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, replace
from datetime import UTC, date, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.markets.us.sources.sec_edgar_client import (
    SecCompanyFacts,
    SecEdgarClient,
    latest_book_value_inputs,
    normalize_sec_financials,
    sec_financial_period_end,
)
from stockbot.shared.contracts.company_analysis import (
    PERIOD_BASIS_ANNUAL,
    PERIOD_BASIS_QUARTER_3M,
    FinancialPeriod,
)
from stockbot.shared.paths import (
    us_cik_map_cache_path,
    us_sec_facts_dir,
    us_sec_facts_path,
    us_universe_master_cache_path,
)
from stockbot.shared.us_paths import US_DATA_OBSERVE_DIR, US_DATA_STATE_DIR
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

logger = logging.getLogger(__name__)

US_SEC_FACTS_SCHEMA = "us_sec_facts.v1"
RECEIPT_SCHEMA = "us_sec_facts_receipt.v1"

# 영수증은 심볼 파일과 같은 자리에 둔다. 심볼은 항상 영숫자로 시작하므로(아래 정규식) 밑줄 접두
# 이름과 절대 충돌하지 않는다 — 판독은 glob 이 아니라 심볼별 정확 경로 조회다.
RECEIPT_FILENAME = "_receipt.json"

TTM_METHOD_ANNUAL = "ANNUAL"
TTM_METHOD_ANNUAL_PLUS_YTD_DIFF = "ANNUAL_PLUS_YTD_DIFF"

# 파일명으로 안전한 상장 심볼(NASDAQ 심볼 디렉터리가 이미 걸러낸 형태의 재확인).
_SAFE_SYMBOL_RE = re.compile(r"^[A-Z0-9][A-Z0-9.\-]*$")

# TTM 차분에 필요한 깊이: 당기 3분기 + 전년 3분기 = 6. 회계연도 경계와 재수록을 흡수해 12 로 둔다.
_MAX_QUARTERS = 12
_MAX_ANNUALS = 4

_KST = ZoneInfo("Asia/Seoul")


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 계약
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class UsSecFacts:
    """한 심볼의 compact 정규화 재무 + provenance. 값이 없으면 ``None`` 이고 사유가 남는다."""

    symbol: str
    cik: int
    entity_name: str
    currency: str
    refresh_date: str          # 수집 사이클 키(KST YYYY-MM-DD) — 같은 날 재수집 skip 판정
    fetched_at_utc: str
    fiscal_period_end: str     # YYYYMMDD — TTM 앵커 기간의 회계기말
    period_filed: str          # YYYY-MM-DD — 그 기간이 처음 접수된 날(PIT 바인딩 · _first_filed)
    ttm_method: str
    ttm_components: tuple[str, ...] = ()   # 구성 기간의 source_revision(sec:<cik>:<fy>:<fp>)
    newer_quarter_available: bool = False  # 연간 단독인데 더 최근 분기가 실제로 있었다
    ttm_revenue: float | None = None
    ttm_gross_profit: float | None = None
    ttm_net_income: float | None = None
    ttm_operating_cash_flow: float | None = None
    total_assets: float | None = None
    total_assets_asof: str = ""      # YYYYMMDD
    total_equity: float | None = None
    total_equity_asof: str = ""      # YYYYMMDD
    shares_outstanding: float | None = None
    shares_basis: str = ""           # SEC_DILUTED_WAVG | SEC_COMMON_OUTSTANDING
    shares_asof: str = ""            # YYYYMMDD
    blank_reasons: tuple[str, ...] = ()

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": US_SEC_FACTS_SCHEMA,
            "symbol": self.symbol,
            "cik": self.cik,
            "entity_name": self.entity_name,
            "currency": self.currency,
            "refresh_date": self.refresh_date,
            "fetched_at_utc": self.fetched_at_utc,
            "fiscal_period_end": self.fiscal_period_end,
            "period_filed": self.period_filed,
            "ttm_method": self.ttm_method,
            "ttm_components": list(self.ttm_components),
            "newer_quarter_available": self.newer_quarter_available,
            "ttm_revenue": self.ttm_revenue,
            "ttm_gross_profit": self.ttm_gross_profit,
            "ttm_net_income": self.ttm_net_income,
            "ttm_operating_cash_flow": self.ttm_operating_cash_flow,
            "total_assets": self.total_assets,
            "total_assets_asof": self.total_assets_asof,
            "total_equity": self.total_equity,
            "total_equity_asof": self.total_equity_asof,
            "shares_outstanding": self.shares_outstanding,
            "shares_basis": self.shares_basis,
            "shares_asof": self.shares_asof,
            "blank_reasons": list(self.blank_reasons),
        }

    @classmethod
    def from_dict(cls, raw: object) -> UsSecFacts | None:
        """캐시 dict → 사실. 스키마 불일치·형태 미준수는 ``None``(빈 값으로 위장하지 않는다)."""
        if not isinstance(raw, Mapping) or raw.get("schema") != US_SEC_FACTS_SCHEMA:
            return None
        symbol = raw.get("symbol")
        cik = raw.get("cik")
        if not isinstance(symbol, str) or not symbol or not isinstance(cik, int):
            return None

        def number(key: str) -> float | None:
            value = raw.get(key)
            if isinstance(value, bool) or not isinstance(value, (int, float)):
                return None
            return float(value)

        def text(key: str) -> str:
            value = raw.get(key)
            return value if isinstance(value, str) else ""

        reasons = raw.get("blank_reasons")
        components = raw.get("ttm_components")
        return cls(
            symbol=symbol,
            cik=cik,
            entity_name=text("entity_name"),
            currency=text("currency"),
            refresh_date=text("refresh_date"),
            fetched_at_utc=text("fetched_at_utc"),
            fiscal_period_end=text("fiscal_period_end"),
            period_filed=text("period_filed"),
            ttm_method=text("ttm_method"),
            ttm_components=tuple(
                str(item) for item in components if isinstance(item, str)
            ) if isinstance(components, list) else (),
            newer_quarter_available=bool(raw.get("newer_quarter_available")),
            ttm_revenue=number("ttm_revenue"),
            ttm_gross_profit=number("ttm_gross_profit"),
            ttm_net_income=number("ttm_net_income"),
            ttm_operating_cash_flow=number("ttm_operating_cash_flow"),
            total_assets=number("total_assets"),
            total_assets_asof=text("total_assets_asof"),
            total_equity=number("total_equity"),
            total_equity_asof=text("total_equity_asof"),
            shares_outstanding=number("shares_outstanding"),
            shares_basis=text("shares_basis"),
            shares_asof=text("shares_asof"),
            blank_reasons=tuple(
                str(item) for item in reasons if isinstance(item, str)
            ) if isinstance(reasons, list) else (),
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 정규화 (순수 — 네트워크 0)
# ══════════════════════════════════════════════════════════════════════════════════════


def _gross_profit(period: FinancialPeriod) -> float | None:
    """기간 매출총이익 = 매출 × 매출총이익률/100. 둘 중 하나라도 없으면 None(추정 금지)."""
    if period.revenue is None or period.gross_margin_pct is None:
        return None
    return period.revenue * period.gross_margin_pct / 100.0


_METRIC_GETTERS = {
    "ttm_revenue": lambda p: p.revenue,
    "ttm_gross_profit": _gross_profit,
    "ttm_net_income": lambda p: p.net_income,
    "ttm_operating_cash_flow": lambda p: p.operating_cash_flow,
}


def _sum_or_none(values: Sequence[float | None]) -> float | None:
    if not values or any(v is None for v in values):
        return None
    try:
        value = math.fsum(v for v in values if v is not None)
    except OverflowError:
        return None
    return value if math.isfinite(value) else None


def _first_filed(facts: SecCompanyFacts, period_end: date | None) -> str:
    """``period_end`` 로 끝나는 사실들의 **최초** 접수일(YYYY-MM-DD). 없으면 빈 문자열.

    구하는 것은 "이 TTM 앵커 기간의 숫자가 **언제부터 공개됐나**" 하나다. 그래서 최신이 아니라
    **최소** 접수일을 쓴다(2026-08-23 quant 감사 A2 수리 — 구 ``_latest_filed`` 는 최댓값이었다).

    왜 최신이 틀렸나: 같은 기말의 사실은 나중 filing 에 **비교표시로 재수록**된다(10-Q 재무상태표는
    직전 회계연도末 잔액을 나란히 싣고, 이듬해 같은 분기 10-Q 는 전년 동기를 싣는다). 재수록은 새
    정보가 아닌데도 최댓값을 밀어올려, PIT 게이트(``period_filed ≤ 등재 세션``)가 **이미 몇 달 전에
    공개된 실적**을 "오늘 공개된 것"으로 보고 그 종목의 재무 축을 통째로 버렸다. 그 배제는
    무작위가 아니라 **막 filing 을 낸 실적시즌 코호트**에 몰려, 단면이 계통적으로 기울었다.

    잔여(정직): ①companyfacts 파서가 (start,end) 키마다 **filed 최신** 1건만 남기므로, 어떤 기말의
    사실이 오직 instant 태그로만 존재하면(그 키가 나중 filing 으로 덮임) 최초 접수일을 복원할 수
    없다 — 다만 앵커 기간에는 그 기간을 처음 보고한 duration 태그(매출·순이익)가 함께 있어 실무상
    최초일이 남는다. ②그 기말을 담은 **예비 공시**(8-K 실적발표)가 있으면 최초일이 정식 filing 보다
    앞설 수 있는데, 그것도 그날 공개된 사실이므로 PIT 상 옳다.
    """
    if period_end is None:
        return ""
    best = ""
    for units in facts.us_gaap.values():
        for rows in units.values():
            for fact in rows:
                if fact.end != period_end:
                    continue
                filed = fact.filed or ""
                if filed and (not best or filed < best):
                    best = filed
    return best


def build_us_sec_facts(
    symbol: str,
    facts: SecCompanyFacts,
    *,
    refresh_date: str,
    fetched_at: datetime,
) -> UsSecFacts:
    """companyfacts → compact TTM 사실(순수). 재무를 못 만들어도 사유를 담아 **항상 반환**한다.

    빈 결과를 파일로 남기는 이유: 다음 사이클이 "이미 봤고 없었다"를 알아야 6,175 콜을 반복하지
    않는다(재수집 예산). 값이 없다는 사실 자체가 관측물이다.
    """
    reasons: list[str] = []
    periods = normalize_sec_financials(
        facts, max_quarters=_MAX_QUARTERS, max_annuals=_MAX_ANNUALS
    )
    annuals: dict[int, FinancialPeriod] = {}
    quarters: dict[tuple[int, int], FinancialPeriod] = {}
    for period in periods:
        if period.period_type == "ANNUAL":
            annuals[period.fiscal_year] = period
        elif period.fiscal_quarter is not None:
            quarters[(period.fiscal_year, period.fiscal_quarter)] = period

    base = _empty_facts(
        symbol, facts, refresh_date=refresh_date, fetched_at=fetched_at
    )
    if not annuals:
        return _with_reasons(base, [*reasons, "annual_period_unavailable"])

    annual_fy = max(annuals)
    annual_period = annuals[annual_fy]
    annual_end = sec_financial_period_end(facts, fiscal_year=annual_fy, fiscal_quarter=None)

    latest_quarter_key = max(quarters) if quarters else None
    quarter_end = (
        sec_financial_period_end(
            facts,
            fiscal_year=latest_quarter_key[0],
            fiscal_quarter=latest_quarter_key[1],
        )
        if latest_quarter_key is not None
        else None
    )
    newer_quarter = bool(
        quarter_end is not None and annual_end is not None and quarter_end > annual_end
    )

    method = TTM_METHOD_ANNUAL
    anchor_period = annual_period
    anchor_end = annual_end
    ytd_keys: list[tuple[int, int]] = []
    prior_keys: list[tuple[int, int]] = []
    if newer_quarter and latest_quarter_key is not None:
        fy_now, q_now = latest_quarter_key
        wanted_now = [(fy_now, i) for i in range(1, q_now + 1)]
        wanted_prior = [(annual_fy, i) for i in range(1, q_now + 1)]
        if (
            fy_now == annual_fy + 1
            and all(key in quarters for key in wanted_now)
            and all(key in quarters for key in wanted_prior)
        ):
            method = TTM_METHOD_ANNUAL_PLUS_YTD_DIFF
            anchor_period = quarters[latest_quarter_key]
            anchor_end = quarter_end
            ytd_keys, prior_keys = wanted_now, wanted_prior
        else:
            reasons.append("ttm_ytd_quarters_missing")

    values: dict[str, float | None] = {}
    field_names = {"ttm_revenue": "revenue", "ttm_gross_profit": "gross_profit",
                   "ttm_net_income": "net_income", "ttm_operating_cash_flow": "operating_cash_flow"}
    # The compact consumer must not sum an unresolved 6/9-month source as a 3-month
    # quarter. This changes no S04 weight or eligibility rule; it preserves unknown data.
    def checked_value(period: FinancialPeriod, name: str, getter) -> float | None:
        if period.flow_receipt is None:
            return getter(period)  # Unmodified legacy shape; no source receipt is invented.
        field = period.flow_receipt.field(field_names[name])
        expected = PERIOD_BASIS_ANNUAL if period.period_type == "ANNUAL" else PERIOD_BASIS_QUARTER_3M
        if field["basis"] != expected:
            reasons.append(f"{name}_flow_basis_unverified:{period.period}")
            return None
        return field["value"]

    for name, getter in _METRIC_GETTERS.items():
        if method == TTM_METHOD_ANNUAL:
            values[name] = checked_value(annual_period, name, getter)
        else:
            values[name] = _ttm_delta(
                checked_value(annual_period, name, getter),
                _sum_or_none([checked_value(quarters[k], name, getter) for k in ytd_keys]),
                _sum_or_none([checked_value(quarters[k], name, getter) for k in prior_keys]),
            )
        if values[name] is None:
            reasons.append(f"{name}_unavailable")

    book = latest_book_value_inputs(facts)
    if book is None:
        reasons.append("book_value_inputs_unavailable")
    if anchor_period.total_assets is None:
        reasons.append("total_assets_unavailable")

    components = [annual_period.source_revision]
    components += [quarters[k].source_revision for k in ytd_keys]
    components += [quarters[k].source_revision for k in prior_keys]

    period_filed = _first_filed(facts, anchor_end)
    if not period_filed:
        reasons.append("period_filed_unavailable")

    return UsSecFacts(
        symbol=symbol,
        cik=facts.cik,
        entity_name=facts.entity_name,
        currency=anchor_period.currency,
        refresh_date=refresh_date,
        fetched_at_utc=fetched_at.astimezone(UTC).isoformat(),
        fiscal_period_end=anchor_end.strftime("%Y%m%d") if anchor_end is not None else "",
        period_filed=period_filed,
        ttm_method=method,
        ttm_components=tuple(dict.fromkeys(components)),
        newer_quarter_available=newer_quarter and method == TTM_METHOD_ANNUAL,
        ttm_revenue=values["ttm_revenue"],
        ttm_gross_profit=values["ttm_gross_profit"],
        ttm_net_income=values["ttm_net_income"],
        ttm_operating_cash_flow=values["ttm_operating_cash_flow"],
        total_assets=anchor_period.total_assets,
        total_assets_asof=anchor_end.strftime("%Y%m%d") if anchor_end is not None else "",
        total_equity=book.equity if book is not None else None,
        total_equity_asof=book.equity_end.strftime("%Y%m%d") if book is not None else "",
        shares_outstanding=book.shares if book is not None else None,
        shares_basis=book.shares_basis if book is not None else "",
        shares_asof=book.shares_end.strftime("%Y%m%d") if book is not None else "",
        blank_reasons=tuple(dict.fromkeys(reasons)),
    )


def _ttm_delta(
    annual: float | None, current_ytd: float | None, prior_ytd: float | None
) -> float | None:
    if annual is None or current_ytd is None or prior_ytd is None:
        return None
    try:
        value = math.fsum((annual, current_ytd, -prior_ytd))
    except OverflowError:
        return None
    return value if math.isfinite(value) else None


def _empty_facts(
    symbol: str,
    facts: SecCompanyFacts,
    *,
    refresh_date: str,
    fetched_at: datetime,
) -> UsSecFacts:
    return UsSecFacts(
        symbol=symbol,
        cik=facts.cik,
        entity_name=facts.entity_name,
        currency="USD",
        refresh_date=refresh_date,
        fetched_at_utc=fetched_at.astimezone(UTC).isoformat(),
        fiscal_period_end="",
        period_filed="",
        ttm_method="",
    )


def _with_reasons(facts: UsSecFacts, reasons: Sequence[str]) -> UsSecFacts:
    return replace(facts, blank_reasons=tuple(dict.fromkeys(reasons)))


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 영속
# ══════════════════════════════════════════════════════════════════════════════════════


def save_us_sec_facts(facts: UsSecFacts, *, observe_dir: str | Path) -> Path:
    path = us_sec_facts_path(observe_dir, facts.symbol)
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, facts.to_dict(), indent=None)
    return path


def load_us_sec_facts(symbol: str, *, observe_dir: str | Path) -> UsSecFacts | None:
    """한 심볼의 compact 재무. 부재·손상·스키마 불일치는 전부 ``None``(사유는 호출자가 센다)."""
    try:
        raw = read_json_or_none(us_sec_facts_path(observe_dir, symbol))
    except (OSError, ValueError, TypeError):
        return None
    return UsSecFacts.from_dict(raw)


def receipt_path(observe_dir: str | Path) -> Path:
    return us_sec_facts_dir(observe_dir) / RECEIPT_FILENAME


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 수집 (CLI — 하루 1회 워커 슬롯 ``desk-us-facts-bulk``)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass
class CollectionCounts:
    """수집 1회의 영수증 — "무엇이 왜 안 됐나"까지 전부 센다(조용한 소멸 금지)."""

    universe: int = 0
    already_fresh: int = 0     # 같은 refresh_date 파일 보유 → 콜 0(재개의 근거)
    no_cik: int = 0            # CIK 맵에 없다(신규 상장·외국계 ADR 등)
    invalid_symbol: int = 0    # 파일명 규칙 위반(경로 조립 거부)
    fetched: int = 0           # companyfacts 콜 성공
    fetch_failed: int = 0      # 콜 실패/형태 미준수
    written: int = 0
    with_earnings: int = 0     # TTM 순이익이 실제로 나온 심볼
    with_equity: int = 0
    with_gross_profit: int = 0
    budget_stopped: int = 0    # 예산(콜 수·시간)에 걸려 이번 사이클에 못 본 심볼

    def as_dict(self) -> dict[str, int]:
        return dict(vars(self))

    @property
    def complete(self) -> bool:
        """전 유니버스를 이번 사이클에 소화했나(하루 스탬프의 전제)."""
        return self.budget_stopped == 0


def _load_universe_symbols(path: Path) -> list[str]:
    raw = read_json_or_none(path)
    if not isinstance(raw, dict):
        return []
    rows = raw.get("symbols")
    if not isinstance(rows, list):
        return []
    out: list[str] = []
    for row in rows:
        if isinstance(row, dict) and isinstance(row.get("symbol"), str):
            out.append(row["symbol"].strip().upper())
    return sorted(dict.fromkeys(out))


def collect_us_sec_facts(
    *,
    observe_dir: str | Path,
    universe_path: Path,
    cik_map_path: Path,
    refresh_date: str,
    now: datetime,
    max_calls: int = 0,
    max_seconds: float = 0.0,
    limit: int = 0,
    client: SecEdgarClient | None = None,
) -> CollectionCounts:
    """유니버스 ∩ CIK 를 훑어 compact 재무를 채운다. 같은 ``refresh_date`` 파일은 건너뛴다.

    **crash-safe 재개**: 심볼 단위로 즉시 영속하므로 중단돼도 이미 쓴 것은 남고, 다음 사이클이
    ``refresh_date`` 가 같은 파일을 건너뛰어 미수집 심볼부터 이어간다. 예산(``max_calls``·
    ``max_seconds``)에 걸리면 남은 심볼을 ``budget_stopped`` 로 세고 **스탬프 없이** 끝낸다 —
    호출자(워커 슬롯)는 미완료를 완료로 기록하지 않는다.
    """
    counts = CollectionCounts()
    symbols = _load_universe_symbols(universe_path)
    if limit > 0:
        symbols = symbols[:limit]
    counts.universe = len(symbols)
    if not symbols:
        return counts

    edgar = client or SecEdgarClient(cik_map_path=cik_map_path, now=now)
    started = time.monotonic()
    for index, symbol in enumerate(symbols):
        if (max_calls > 0 and counts.fetched + counts.fetch_failed >= max_calls) or (
            max_seconds > 0 and time.monotonic() - started >= max_seconds
        ):
            counts.budget_stopped = len(symbols) - index
            break
        if not _SAFE_SYMBOL_RE.match(symbol):
            counts.invalid_symbol += 1
            continue
        cached = load_us_sec_facts(symbol, observe_dir=observe_dir)
        if cached is not None and cached.refresh_date == refresh_date:
            counts.already_fresh += 1
            continue
        cik = edgar.cik_for(symbol)
        if cik is None:
            counts.no_cik += 1
            continue
        company = edgar.fetch_companyfacts(cik)
        if company is None:
            counts.fetch_failed += 1
            continue
        counts.fetched += 1
        record = build_us_sec_facts(
            symbol, company, refresh_date=refresh_date, fetched_at=now
        )
        save_us_sec_facts(record, observe_dir=observe_dir)
        counts.written += 1
        if record.ttm_net_income is not None:
            counts.with_earnings += 1
        if record.total_equity is not None:
            counts.with_equity += 1
        if record.ttm_gross_profit is not None:
            counts.with_gross_profit += 1
    return counts


def write_receipt(
    counts: CollectionCounts,
    *,
    observe_dir: str | Path,
    refresh_date: str,
    now: datetime,
    elapsed_sec: float,
) -> Path:
    path = receipt_path(observe_dir)
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, {
        "schema": RECEIPT_SCHEMA,
        "refresh_date": refresh_date,
        "completed_at_utc": now.astimezone(UTC).isoformat(),
        "elapsed_sec": round(elapsed_sec, 1),
        "complete": counts.complete,
        "counts": counts.as_dict(),
    })
    return path


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="US-1 SEC companyfacts → compact TTM 재무 캐시(하루 1회 전량 스윕)"
    )
    parser.add_argument("--observe-dir", default=US_DATA_OBSERVE_DIR)
    parser.add_argument("--us-state-dir", default=US_DATA_STATE_DIR)
    parser.add_argument(
        "--universe-path", default=None,
        help="기본 = data/state/us_universe_master.json(SU-1 마스터)",
    )
    parser.add_argument(
        "--refresh-date", default=None, help="수집 사이클 키(KST YYYY-MM-DD · 기본 = 오늘)"
    )
    parser.add_argument("--limit", type=int, default=0, help="선두 N 심볼만(스모크)")
    parser.add_argument("--max-calls", type=int, default=0, help="0=무제한")
    parser.add_argument(
        "--max-seconds", type=float, default=5400.0,
        help="이 시간을 넘기면 남은 심볼은 다음 사이클로(0=무제한)",
    )
    args = parser.parse_args(argv)

    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")
    now = datetime.now(tz=UTC)
    refresh_date = args.refresh_date or now.astimezone(_KST).date().isoformat()
    universe_path = (
        Path(args.universe_path)
        if args.universe_path
        else us_universe_master_cache_path()
    )
    if not universe_path.exists():
        print(
            f"US 유니버스 마스터 부재({universe_path}) — 분석 워커의 일 1회 갱신 뒤 재실행.",
            file=sys.stderr,
        )
        return 1

    started = time.monotonic()
    counts = collect_us_sec_facts(
        observe_dir=args.observe_dir,
        universe_path=universe_path,
        cik_map_path=us_cik_map_cache_path(args.us_state_dir),
        refresh_date=refresh_date,
        now=now,
        max_calls=args.max_calls,
        max_seconds=args.max_seconds,
        limit=args.limit,
    )
    elapsed = time.monotonic() - started
    path = write_receipt(
        counts, observe_dir=args.observe_dir, refresh_date=refresh_date,
        now=now, elapsed_sec=elapsed,
    )
    print(f"us sec facts {refresh_date}: {counts.as_dict()} ({elapsed:.1f}s) -> {path}")
    # 미완료(예산 중단)는 exit 1 — 호출자가 하루 스탬프를 찍지 않고 다음 주기에 이어간다.
    return 0 if counts.complete else 1


__all__ = [
    "RECEIPT_FILENAME",
    "TTM_METHOD_ANNUAL",
    "TTM_METHOD_ANNUAL_PLUS_YTD_DIFF",
    "US_SEC_FACTS_SCHEMA",
    "CollectionCounts",
    "UsSecFacts",
    "build_us_sec_facts",
    "collect_us_sec_facts",
    "load_us_sec_facts",
    "receipt_path",
    "save_us_sec_facts",
    "write_receipt",
]


if __name__ == "__main__":
    raise SystemExit(main())
