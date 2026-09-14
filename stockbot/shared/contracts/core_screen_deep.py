"""SC-3 — core 스크린 **2층 심화(DART 정본 재무)** 스냅샷 계약.

## 이 스냅샷이 답하는 질문

1층(:mod:`trade.shared.contracts.core_screen`)이 전 유니버스를 KIS 마스터의 **누적 손익 연환산**으로
줄 세운 뒤, 그 상위 N 에 대해 "**그 숫자가 진짜인가**"를 DART 정식 재무로 다시 재는 것이 2층이다.
1층이 스스로 붙였던 의심 태그 세 가지가 여기서 정본으로 해소된다.

======================================  ==================================================
1층 근사(태그)                            2층 정본
======================================  ==================================================
분기 실적 ×4 (``annualization_tail``)     **TTM** = 당기 누적 + 직전 연간 - 전년 동기 누적
``B/P ≡ E/P ÷ (ROE/100)`` 역산            **지배주주지분**(``EquityAttributableToOwnersOfParent``)
연결매출 스케일(``consolidated_scale``)    **지배주주 귀속 순이익 비율**로 소수주주 누수를 실측
퀄리티 = ROE·OP/P 프록시                   **GP/A**(매출총이익/총자산 — Novy-Marx)
투자 축 부재(설계 가중 0.10 누락)           **자산성장 역**(연간 총자산 YoY)
======================================  ==================================================

그래서 2층의 가중 합은 설계 §KP ② 의 **1.00 전부**다(1층은 0.90).

## 1층을 덮어쓰지 않는다

2층은 별도 파일(``data/observe/core_screen_deep/<market>_<date>.json``)이고 1층 스냅샷은 그대로
남는다. 이유 둘: ①"정본화 전후"가 화면에서 대조돼야 태그 해소가 **증명**된다(신구 병기) ②1층은
forward 측정의 등재 근거라 소급 수정하면 그날의 판정 기준이 사라진다.

## percentile 모집단 — 왜 1층 분포에 삽입하나

상위 100 끼리만 재면 "좋은 종목이 서로를 나쁘게 만든다"(전원이 상위인 집합에서 percentile 은
정보가 아니다). 그래서 1층과 **같은 축**(E/P·S/P·B/P)은 2층 값을 그 종목의 1층 모집단(산업내 또는
전시장)에 **삽입해** 재고, 1층에 없는 축(GP/A·CF/P·자산성장)만 2층 집합 안에서 잰다. 행마다 어느
모집단이었는지와 표본 수를 :attr:`CoreScreenDeepRow.axis_basis`·``axis_population`` 이 각인한다.

⚠️ **삽입의 한계도 각인한다**: 1층 분포는 ×4 연환산 값들로 만들어졌고 삽입되는 값은 TTM 이라
단위는 같아도 **분포의 성격이 다르다**. 편향의 방향은 알려져 있다 — 외삽으로 부풀었던 종목일수록
TTM 이 낮아 percentile 이 내려간다(그것이 이 슬라이스가 노린 교정이다). 정확한 동종 비교는 전
유니버스가 TTM 으로 바뀌어야 가능하고, 그건 이 슬라이스의 콜 예산 밖이다.

## 실주문 0

수량·가격·주문 필드가 없다. 2층은 "누구를 **더 깊게 분석할지**"의 목록이고, 편입은 데스크의
분석·편입 게이트(``CompanyAnalysis`` → ``portfolio_admission_jobs``)만 한다.
"""
from __future__ import annotations

import math
import re
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from itertools import pairwise
from pathlib import Path
from typing import Any

from stockbot.shared.paths import core_screen_deep_dir, core_screen_deep_snapshot_path
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json

CORE_SCREEN_DEEP_SCHEMA = "core_screen_deep.v1"

# 판독 상태 — 1층 관례와 동일(부재와 손상을 섞지 않는다).
DEEP_PRESENT = "PRESENT"
DEEP_MISSING = "MISSING"
DEEP_UNREADABLE = "UNREADABLE"

# ── 2층 축(파일 키 = 이 상수) ────────────────────────────────────────────────
# 1층과 이름이 다른 이유: 같은 "E/P" 라도 1층은 ×4 연환산이고 2층은 TTM 이라 **다른 값**이다.
# 같은 이름을 쓰면 두 층을 합칠 때 어느 쪽 정의인지 알 수 없다(라벨 이원화 방지).
DEEP_AXIS_EARNINGS_YIELD = "earnings_yield_ttm"        # TTM 지배주주순이익 / 시가총액
DEEP_AXIS_CASH_FLOW_YIELD = "cash_flow_yield_ttm"      # TTM 영업활동현금흐름 / 시가총액
DEEP_AXIS_SALES_YIELD = "sales_yield_ttm"              # TTM 매출액 / 시가총액
DEEP_AXIS_BOOK_TO_PRICE = "book_to_price_controlling"  # 지배주주지분 / 시가총액
DEEP_AXIS_GROSS_PROFIT_TO_ASSETS = "gross_profit_to_assets"  # TTM 매출총이익 / 총자산
DEEP_AXIS_ASSET_GROWTH_INVERSE = "asset_growth_inverse"      # -(연간 총자산 성장률)
DEEP_AXIS_MOMENTUM = "momentum_12_7"                   # 1층 값·1층 percentile 그대로 재사용

DEEP_VALUE_AXES: tuple[str, ...] = (
    DEEP_AXIS_EARNINGS_YIELD,
    DEEP_AXIS_CASH_FLOW_YIELD,
    DEEP_AXIS_SALES_YIELD,
    DEEP_AXIS_BOOK_TO_PRICE,
)
DEEP_QUALITY_AXES: tuple[str, ...] = (DEEP_AXIS_GROSS_PROFIT_TO_ASSETS,)
DEEP_MOMENTUM_AXES: tuple[str, ...] = (DEEP_AXIS_MOMENTUM,)
DEEP_INVESTMENT_AXES: tuple[str, ...] = (DEEP_AXIS_ASSET_GROWTH_INVERSE,)
DEEP_ALL_AXES: tuple[str, ...] = (
    *DEEP_VALUE_AXES, *DEEP_QUALITY_AXES, *DEEP_MOMENTUM_AXES, *DEEP_INVESTMENT_AXES
)

DEEP_FAMILY_VALUE = "value"
DEEP_FAMILY_QUALITY = "quality"          # 1층은 ``quality_proxy`` — 2층은 프록시가 아니라 GP/A 정본
DEEP_FAMILY_MOMENTUM = "momentum"
DEEP_FAMILY_INVESTMENT = "investment"
DEEP_ALL_FAMILIES: tuple[str, ...] = (
    DEEP_FAMILY_VALUE, DEEP_FAMILY_QUALITY, DEEP_FAMILY_MOMENTUM, DEEP_FAMILY_INVESTMENT
)

# ── percentile 모집단 라벨 ───────────────────────────────────────────────────
BASIS_L1_SECTOR = "L1_SECTOR"   # 1층 같은 산업(중분류) 분포에 삽입
BASIS_L1_MARKET = "L1_MARKET"   # 1층 전시장 분포에 삽입(산업 표본 부족·업종 미부여)
BASIS_L2_SET = "L2_SET"         # 1층에 없는 축 → 2층 대상 집합 안에서만 잰다
BASIS_L1_REUSED = "L1_REUSED"   # 1층이 이미 잰 값을 그대로 승계(모멘텀)
ALL_DEEP_BASES: tuple[str, ...] = (
    BASIS_L1_SECTOR, BASIS_L1_MARKET, BASIS_L2_SET, BASIS_L1_REUSED
)

# ── 행 태그 — 2층이 **무엇을 바꿨나/무엇이 아직 의심스럽나** ────────────────────
DEEP_FLAG_ANNUALIZATION_CORRECTED = "annualization_corrected"  # TTM 이 1층 연환산과 크게 다름
DEEP_FLAG_BOOK_VALUE_CANONICAL = "book_value_canonical"        # B/P 가 역산 추정 → 실측 장부가
DEEP_FLAG_MINORITY_HEAVY = "minority_interest_heavy"           # 지배주주 귀속 이익 비율이 낮음
DEEP_FLAG_TTM_UNAVAILABLE = "ttm_unavailable"                  # TTM 미구성 → 연간 단독 대체
DEEP_FLAG_SEPARATE_STATEMENT = "separate_statement"            # 연결(CFS) 부재 → 별도(OFS) 사용
DEEP_FLAG_STALE_FISCAL = "stale_fiscal_deep"                   # 최신 정본 재무 기준일이 오래됨
ALL_DEEP_FLAGS: tuple[str, ...] = (
    DEEP_FLAG_ANNUALIZATION_CORRECTED,
    DEEP_FLAG_BOOK_VALUE_CANONICAL,
    DEEP_FLAG_MINORITY_HEAVY,
    DEEP_FLAG_TTM_UNAVAILABLE,
    DEEP_FLAG_SEPARATE_STATEMENT,
    DEEP_FLAG_STALE_FISCAL,
)

_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
_YYYYMMDD_RE = re.compile(r"^\d{8}$")


class CoreScreenDeepError(ValueError):
    """2층 계약 위반. 조용한 강등 대신 항상 fail-loud."""


# ══════════════════════════════════════════════════════════════════════════════════════
# 0. 검증기 (1층 계약과 같은 규약 — 값의 의미가 같으면 검사도 같아야 한다)
# ══════════════════════════════════════════════════════════════════════════════════════


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise CoreScreenDeepError(f"{name} must be a non-empty string")
    return value


def _optional_text(value: object, name: str) -> str:
    if value is None:
        return ""
    if not isinstance(value, str):
        raise CoreScreenDeepError(f"{name} must be a string when present")
    return value


def _finite(value: object, name: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise CoreScreenDeepError(f"{name} must be finite")
    return float(value)


def _optional_finite(value: object, name: str) -> float | None:
    return None if value is None else _finite(value, name)


def _percentile(value: object, name: str) -> float | None:
    if value is None:
        return None
    number = _finite(value, name)
    if not 0.0 <= number <= 100.0:
        raise CoreScreenDeepError(f"{name} must be within [0, 100] (got {number})")
    return number


def _non_negative_int(value: object, name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        raise CoreScreenDeepError(f"{name} must be a non-negative integer")
    return value


def _trading_date(value: object, name: str) -> str:
    text = _text(value, name)
    if not _DATE_RE.match(text):
        raise CoreScreenDeepError(f"{name} must be YYYY-MM-DD (got {text!r})")
    return text


def _yyyymmdd(value: object, name: str) -> str:
    text = _text(value, name)
    if not _YYYYMMDD_RE.match(text):
        raise CoreScreenDeepError(f"{name} must be YYYYMMDD (got {text!r})")
    return text


def _reasons(value: object, name: str) -> tuple[str, ...]:
    if value is None:
        return ()
    if isinstance(value, str) or not isinstance(value, Iterable):
        raise CoreScreenDeepError(f"{name} must be a sequence of strings")
    return tuple(_text(item, f"{name}[]") for item in value)


def _keyed_map(
    value: object,
    name: str,
    *,
    keys: Sequence[str],
    validator,
) -> dict[str, Any]:
    """축 이름 allowlist 강제 판독 — 오타 키가 조용히 사라지는 것을 막는다(1층 동형)."""
    if value is None:
        return {key: validator(None, f"{name}.{key}") for key in keys}
    if not isinstance(value, Mapping):
        raise CoreScreenDeepError(f"{name} must be a mapping")
    unknown = set(value) - set(keys)
    if unknown:
        raise CoreScreenDeepError(f"{name} has unknown keys: {sorted(unknown)}")
    return {key: validator(value.get(key), f"{name}.{key}") for key in keys}


def _basis(value: object, name: str) -> str:
    """모집단 라벨. **빈 문자열은 유효**하다 — "이 축은 percentile 을 못 냈다"는 뜻이라 라벨이 없다.

    없는 라벨을 만들어 붙이면(예: 기본값 ``L2_SET``) 화면이 재지 못한 축을 잰 것처럼 읽는다.
    """
    if value is None:
        return ""
    if not isinstance(value, str):
        raise CoreScreenDeepError(f"{name} must be a string when present")
    if value and value not in ALL_DEEP_BASES:
        raise CoreScreenDeepError(f"{name} must be one of {list(ALL_DEEP_BASES)} (got {value!r})")
    return value


def _round_or_none(value: float | None, digits: int) -> float | None:
    return None if value is None else round(value, digits)


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 정본 재무 사실 (어느 보고서·어느 계정에서 왔는지까지)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class DeepFinancialProvenance:
    """이 행의 숫자가 **어느 공시에서** 왔는지. 근거 없는 정본은 정본이 아니다.

    ``ttm_method`` 는 사람이 읽는 산식 문자열이다(예:
    ``"YTD(2026 11013, 3M) + FY2025 - prior YTD(3M)"``) — 같은 TTM 이라도 어느 조합으로 만들었는지에
    따라 신뢰도가 다르므로 숫자 옆에 항상 붙어 다닌다. ``statement_scope`` 는 연결(CFS)/별도(OFS)다.

    ``latest_period_label`` 은 **DART 원문 표기 그대로**(예: ``제 57 기 3분기말``)다. 결산월이
    12월이 아닌 회사가 있어 보고서 코드에서 달력 기준일을 역산하면 틀릴 수 있으므로, 날짜를
    지어내는 대신 공시가 쓴 라벨을 싣는다. 신선도 판정의 1차 사실은 ``latest_receipt_no`` 앞
    8자리(접수일)다.
    """

    statement_scope: str = ""
    currency: str = ""
    latest_receipt_no: str = ""
    latest_report_code: str = ""
    latest_period_label: str = ""
    latest_months_accumulated: int | None = None
    annual_receipt_no: str = ""
    annual_fiscal_year: int | None = None
    ttm_method: str = ""
    account_ids: Mapping[str, str] = field(default_factory=dict)

    def __post_init__(self) -> None:
        _optional_text(self.statement_scope, "statement_scope")
        _optional_text(self.currency, "currency")
        _optional_text(self.latest_receipt_no, "latest_receipt_no")
        _optional_text(self.latest_report_code, "latest_report_code")
        _optional_text(self.latest_period_label, "latest_period_label")
        if self.latest_months_accumulated is not None and not (
            1 <= self.latest_months_accumulated <= 12
        ):
            raise CoreScreenDeepError("latest_months_accumulated must be within [1, 12]")
        _optional_text(self.annual_receipt_no, "annual_receipt_no")
        if self.annual_fiscal_year is not None:
            _non_negative_int(self.annual_fiscal_year, "annual_fiscal_year")
        _optional_text(self.ttm_method, "ttm_method")
        for key, value in self.account_ids.items():
            _text(key, "account_ids key")
            _text(value, f"account_ids.{key}")

    def to_dict(self) -> dict[str, Any]:
        return {
            "statement_scope": self.statement_scope,
            "currency": self.currency,
            "latest_receipt_no": self.latest_receipt_no,
            "latest_report_code": self.latest_report_code,
            "latest_period_label": self.latest_period_label,
            "latest_months_accumulated": self.latest_months_accumulated,
            "annual_receipt_no": self.annual_receipt_no,
            "annual_fiscal_year": self.annual_fiscal_year,
            "ttm_method": self.ttm_method,
            "account_ids": dict(sorted(self.account_ids.items())),
        }

    @classmethod
    def from_dict(cls, raw: object) -> DeepFinancialProvenance:
        if raw is None:
            return cls()
        if not isinstance(raw, Mapping):
            raise CoreScreenDeepError("provenance must be a mapping")
        year = raw.get("annual_fiscal_year")
        months = raw.get("latest_months_accumulated")
        accounts = raw.get("account_ids") or {}
        if not isinstance(accounts, Mapping):
            raise CoreScreenDeepError("account_ids must be a mapping")
        return cls(
            statement_scope=_optional_text(raw.get("statement_scope"), "statement_scope"),
            currency=_optional_text(raw.get("currency"), "currency"),
            latest_receipt_no=_optional_text(raw.get("latest_receipt_no"), "latest_receipt_no"),
            latest_report_code=_optional_text(raw.get("latest_report_code"), "latest_report_code"),
            latest_period_label=_optional_text(
                raw.get("latest_period_label"), "latest_period_label"
            ),
            latest_months_accumulated=(
                None if months is None else _non_negative_int(months, "latest_months_accumulated")
            ),
            annual_receipt_no=_optional_text(raw.get("annual_receipt_no"), "annual_receipt_no"),
            annual_fiscal_year=(
                None if year is None else _non_negative_int(year, "annual_fiscal_year")
            ),
            ttm_method=_optional_text(raw.get("ttm_method"), "ttm_method"),
            account_ids={str(k): str(v) for k, v in accounts.items()},
        )


# 정본 재무 원값 필드(원 단위 KRW). 결측은 None 이고 0 으로 채우지 않는다.
DEEP_FUNDAMENTAL_FIELDS: tuple[str, ...] = (
    "ttm_revenue",
    "ttm_gross_profit",
    "ttm_net_income",
    "ttm_net_income_controlling",
    "ttm_operating_cash_flow",
    "total_assets",
    "annual_total_assets",
    "prior_total_assets",
    "controlling_equity",
    "total_equity",
)


@dataclass(frozen=True)
class CoreScreenDeepRow:
    """2층에 등재된 종목 1건 — 정본 지표 + 축 분해 + 1층 대비 무엇이 바뀌었나.

    ``layer1_*`` 필드가 **신구 병기**의 핵심이다: 1층이 무슨 값을 줬는지 지우지 않고 나란히 둔다.
    그래야 "다우데이타 E/P 2.70 → 0.62"처럼 교정 자체가 화면에서 검증된다.
    """

    symbol: str
    name: str
    board: str
    sector: str
    sector_code: str
    composite_score: float
    family_scores: Mapping[str, float | None]
    axis_percentiles: Mapping[str, float | None]
    axis_values: Mapping[str, float | None]
    axis_basis: Mapping[str, str]
    axis_population: Mapping[str, int]
    fundamentals: Mapping[str, float | None] = field(default_factory=dict)
    provenance: DeepFinancialProvenance = field(default_factory=DeepFinancialProvenance)
    market_cap_100m: int | None = None
    layer1_score: float | None = None
    layer1_rank: int | None = None
    layer1_earnings_yield: float | None = None
    layer1_book_to_price: float | None = None
    layer1_sales_yield: float | None = None
    layer1_flags: tuple[str, ...] = ()
    controlling_interest_ratio: float | None = None
    asset_growth_pct: float | None = None
    flags: tuple[str, ...] = ()
    blank_reasons: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        _text(self.symbol, "symbol")
        _optional_text(self.name, "name")
        _optional_text(self.board, "board")
        _optional_text(self.sector, "sector")
        _optional_text(self.sector_code, "sector_code")
        score = _finite(self.composite_score, "composite_score")
        if not 0.0 <= score <= 100.0:
            raise CoreScreenDeepError("composite_score must be within [0, 100]")
        if set(self.family_scores) != set(DEEP_ALL_FAMILIES):
            raise CoreScreenDeepError(
                f"family_scores keys must be exactly {list(DEEP_ALL_FAMILIES)}"
            )
        for key, value in self.family_scores.items():
            _percentile(value, f"family_scores.{key}")
        for label, mapping in (
            ("axis_percentiles", self.axis_percentiles),
            ("axis_values", self.axis_values),
            ("axis_basis", self.axis_basis),
            ("axis_population", self.axis_population),
        ):
            if set(mapping) != set(DEEP_ALL_AXES):
                raise CoreScreenDeepError(f"{label} keys must be exactly {list(DEEP_ALL_AXES)}")
        for key, value in self.axis_percentiles.items():
            _percentile(value, f"axis_percentiles.{key}")
        for key, value in self.axis_values.items():
            _optional_finite(value, f"axis_values.{key}")
        for key, value in self.axis_basis.items():
            _basis(value or None, f"axis_basis.{key}")
        for key, value in self.axis_population.items():
            _non_negative_int(value, f"axis_population.{key}")
        unknown_fundamentals = set(self.fundamentals) - set(DEEP_FUNDAMENTAL_FIELDS)
        if unknown_fundamentals:
            raise CoreScreenDeepError(f"unknown fundamentals: {sorted(unknown_fundamentals)}")
        for key, value in self.fundamentals.items():
            _optional_finite(value, f"fundamentals.{key}")
        if not isinstance(self.provenance, DeepFinancialProvenance):
            raise CoreScreenDeepError("provenance must be DeepFinancialProvenance")
        if self.market_cap_100m is not None:
            _non_negative_int(self.market_cap_100m, "market_cap_100m")
        _percentile(self.layer1_score, "layer1_score")
        if self.layer1_rank is not None and self.layer1_rank < 1:
            raise CoreScreenDeepError("layer1_rank must be >= 1 when present")
        for value, name in (
            (self.layer1_earnings_yield, "layer1_earnings_yield"),
            (self.layer1_book_to_price, "layer1_book_to_price"),
            (self.layer1_sales_yield, "layer1_sales_yield"),
            (self.controlling_interest_ratio, "controlling_interest_ratio"),
            (self.asset_growth_pct, "asset_growth_pct"),
        ):
            _optional_finite(value, name)
        _reasons(self.layer1_flags, "layer1_flags")
        unknown_flags = set(self.flags) - set(ALL_DEEP_FLAGS)
        if unknown_flags:
            raise CoreScreenDeepError(f"unknown flags: {sorted(unknown_flags)}")
        _reasons(self.blank_reasons, "blank_reasons")
        if not any(value is not None for value in self.family_scores.values()):
            raise CoreScreenDeepError("a ranked deep row must have at least one family score")

    @property
    def families_available(self) -> int:
        return sum(1 for value in self.family_scores.values() if value is not None)

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "name": self.name,
            "board": self.board,
            "sector": self.sector,
            "sector_code": self.sector_code,
            "composite_score": round(self.composite_score, 2),
            "family_scores": {k: _round_or_none(v, 2) for k, v in self.family_scores.items()},
            "axis_percentiles": {
                k: _round_or_none(v, 2) for k, v in self.axis_percentiles.items()
            },
            "axis_values": {k: _round_or_none(v, 6) for k, v in self.axis_values.items()},
            "axis_basis": dict(self.axis_basis),
            "axis_population": dict(self.axis_population),
            "fundamentals": {
                key: self.fundamentals.get(key) for key in DEEP_FUNDAMENTAL_FIELDS
            },
            "provenance": self.provenance.to_dict(),
            "market_cap_100m": self.market_cap_100m,
            "layer1_score": _round_or_none(self.layer1_score, 2),
            "layer1_rank": self.layer1_rank,
            "layer1_earnings_yield": _round_or_none(self.layer1_earnings_yield, 6),
            "layer1_book_to_price": _round_or_none(self.layer1_book_to_price, 6),
            "layer1_sales_yield": _round_or_none(self.layer1_sales_yield, 6),
            "layer1_flags": list(self.layer1_flags),
            "controlling_interest_ratio": _round_or_none(self.controlling_interest_ratio, 4),
            "asset_growth_pct": _round_or_none(self.asset_growth_pct, 4),
            "flags": list(self.flags),
            "blank_reasons": list(self.blank_reasons),
        }

    @classmethod
    def from_dict(cls, raw: object) -> CoreScreenDeepRow:
        if not isinstance(raw, Mapping):
            raise CoreScreenDeepError("deep row must be a mapping")
        mcap = raw.get("market_cap_100m")
        rank = raw.get("layer1_rank")
        fundamentals_raw = raw.get("fundamentals") or {}
        if not isinstance(fundamentals_raw, Mapping):
            raise CoreScreenDeepError("fundamentals must be a mapping")
        return cls(
            symbol=_text(raw.get("symbol"), "symbol"),
            name=_optional_text(raw.get("name"), "name"),
            board=_optional_text(raw.get("board"), "board"),
            sector=_optional_text(raw.get("sector"), "sector"),
            sector_code=_optional_text(raw.get("sector_code"), "sector_code"),
            composite_score=_finite(raw.get("composite_score"), "composite_score"),
            family_scores=_keyed_map(
                raw.get("family_scores"), "family_scores",
                keys=DEEP_ALL_FAMILIES, validator=_percentile,
            ),
            axis_percentiles=_keyed_map(
                raw.get("axis_percentiles"), "axis_percentiles",
                keys=DEEP_ALL_AXES, validator=_percentile,
            ),
            axis_values=_keyed_map(
                raw.get("axis_values"), "axis_values",
                keys=DEEP_ALL_AXES, validator=_optional_finite,
            ),
            axis_basis=_keyed_map(
                raw.get("axis_basis"), "axis_basis",
                keys=DEEP_ALL_AXES, validator=_basis,
            ),
            axis_population=_keyed_map(
                raw.get("axis_population"), "axis_population",
                keys=DEEP_ALL_AXES,
                validator=lambda value, name: _non_negative_int(value or 0, name),
            ),
            fundamentals={
                key: _optional_finite(fundamentals_raw.get(key), f"fundamentals.{key}")
                for key in DEEP_FUNDAMENTAL_FIELDS
            },
            provenance=DeepFinancialProvenance.from_dict(raw.get("provenance")),
            market_cap_100m=None if mcap is None else _non_negative_int(mcap, "market_cap_100m"),
            layer1_score=_optional_finite(raw.get("layer1_score"), "layer1_score"),
            layer1_rank=None if rank is None else _non_negative_int(rank, "layer1_rank"),
            layer1_earnings_yield=_optional_finite(
                raw.get("layer1_earnings_yield"), "layer1_earnings_yield"
            ),
            layer1_book_to_price=_optional_finite(
                raw.get("layer1_book_to_price"), "layer1_book_to_price"
            ),
            layer1_sales_yield=_optional_finite(
                raw.get("layer1_sales_yield"), "layer1_sales_yield"
            ),
            layer1_flags=_reasons(raw.get("layer1_flags"), "layer1_flags"),
            controlling_interest_ratio=_optional_finite(
                raw.get("controlling_interest_ratio"), "controlling_interest_ratio"
            ),
            asset_growth_pct=_optional_finite(raw.get("asset_growth_pct"), "asset_growth_pct"),
            flags=_reasons(raw.get("flags"), "flags"),
            blank_reasons=_reasons(raw.get("blank_reasons"), "blank_reasons"),
        )


@dataclass(frozen=True)
class CoreScreenDeepFailure:
    """2층 대상이었으나 등재하지 못한 종목 1건 + 사유(수집 실패·계정 결손·family 부족).

    "상위 100 을 심화했다"고 말하려면 **못 한 것도 세어야** 한다 — 조용히 빠지면 커버리지가
    실제보다 높아 보인다.
    """

    symbol: str
    name: str
    reasons: tuple[str, ...]

    def __post_init__(self) -> None:
        _text(self.symbol, "symbol")
        _optional_text(self.name, "name")
        if not self.reasons:
            raise CoreScreenDeepError("a failure must carry at least one reason")
        _reasons(self.reasons, "reasons")

    def to_dict(self) -> dict[str, Any]:
        return {"symbol": self.symbol, "name": self.name, "reasons": list(self.reasons)}

    @classmethod
    def from_dict(cls, raw: object) -> CoreScreenDeepFailure:
        if not isinstance(raw, Mapping):
            raise CoreScreenDeepError("failure must be a mapping")
        return cls(
            symbol=_text(raw.get("symbol"), "symbol"),
            name=_optional_text(raw.get("name"), "name"),
            reasons=_reasons(raw.get("reasons"), "reasons"),
        )


# ── 자동 분석 트리거 기록 ────────────────────────────────────────────────────
TRIGGER_CREATED = "CREATED"
TRIGGER_SKIPPED = "SKIPPED"
ALL_TRIGGER_STATES: tuple[str, ...] = (TRIGGER_CREATED, TRIGGER_SKIPPED)


@dataclass(frozen=True)
class DeepAnalysisTrigger:
    """2층 상위가 자동으로 받은(또는 못 받은) ``ANALYZE_SYMBOL`` job 1건.

    생성뿐 아니라 **건너뛴 사유도 남긴다** — "왜 이 종목은 분석이 안 걸렸나"가 화면에서 답해지지
    않으면 자동 트리거는 블랙박스가 된다(예산 소진·최근 분석 존재·이미 PENDING).
    """

    symbol: str
    name: str
    state: str
    reason: str
    request_id: str = ""

    def __post_init__(self) -> None:
        _text(self.symbol, "symbol")
        _optional_text(self.name, "name")
        if self.state not in ALL_TRIGGER_STATES:
            raise CoreScreenDeepError(f"state must be one of {list(ALL_TRIGGER_STATES)}")
        _text(self.reason, "reason")
        _optional_text(self.request_id, "request_id")
        if self.state == TRIGGER_CREATED and not self.request_id:
            raise CoreScreenDeepError("CREATED trigger must carry a request_id")

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "name": self.name,
            "state": self.state,
            "reason": self.reason,
            "request_id": self.request_id,
        }

    @classmethod
    def from_dict(cls, raw: object) -> DeepAnalysisTrigger:
        if not isinstance(raw, Mapping):
            raise CoreScreenDeepError("trigger must be a mapping")
        return cls(
            symbol=_text(raw.get("symbol"), "symbol"),
            name=_optional_text(raw.get("name"), "name"),
            state=_text(raw.get("state"), "state"),
            reason=_text(raw.get("reason"), "reason"),
            request_id=_optional_text(raw.get("request_id"), "request_id"),
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 스냅샷
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class CoreScreenDeepSnapshot:
    """한 거래일의 2층 심화. ``rows`` 는 2층 복합점수 내림차순으로 **이미 정렬**돼 있다.

    ``requested_symbols`` = 2층 대상(1층 상위 N 와  현 포폴 목표) · ``rows`` = 그중 등재 성공분 ·
    ``failures`` = 실패분. 셋의 합이 맞아야 커버리지를 정직하게 말할 수 있다.

    ``budget_*`` 는 DART 콜 예산 소비 기록이다. 일 한도에 걸려 **부분 수집**으로 끝났으면
    ``partial=True`` 와 사유가 남고, 다음 실행이 남은 종목부터 이어받는다(중단이 아니다).
    """

    market: str
    trading_date: str
    generated_at_utc: str
    price_asof: str
    layer1_trading_date: str
    weights: Mapping[str, float]
    requested_symbols: tuple[str, ...] = ()
    rows: tuple[CoreScreenDeepRow, ...] = ()
    failures: tuple[CoreScreenDeepFailure, ...] = ()
    triggers: tuple[DeepAnalysisTrigger, ...] = ()
    budget_calls_used: int = 0
    budget_call_cap: int = 0
    partial: bool = False
    partial_reason: str = ""
    notes: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        _text(self.market, "market")
        _trading_date(self.trading_date, "trading_date")
        _text(self.generated_at_utc, "generated_at_utc")
        _yyyymmdd(self.price_asof, "price_asof")
        _trading_date(self.layer1_trading_date, "layer1_trading_date")
        if set(self.weights) != set(DEEP_ALL_FAMILIES):
            raise CoreScreenDeepError(f"weights keys must be exactly {list(DEEP_ALL_FAMILIES)}")
        for key, value in self.weights.items():
            if _finite(value, f"weights.{key}") <= 0:
                raise CoreScreenDeepError(f"weights.{key} must be > 0")
        _reasons(self.requested_symbols, "requested_symbols")
        _non_negative_int(self.budget_calls_used, "budget_calls_used")
        _non_negative_int(self.budget_call_cap, "budget_call_cap")
        if not isinstance(self.partial, bool):
            raise CoreScreenDeepError("partial must be a boolean")
        if self.partial and not self.partial_reason:
            raise CoreScreenDeepError("partial snapshot must carry a reason")
        _optional_text(self.partial_reason, "partial_reason")
        _reasons(self.notes, "notes")
        scores = [row.composite_score for row in self.rows]
        if any(a < b for a, b in pairwise(scores)):
            raise CoreScreenDeepError("rows must be sorted by composite_score descending")
        symbols = [row.symbol for row in self.rows]
        if len(set(symbols)) != len(symbols):
            raise CoreScreenDeepError("rows must not repeat a symbol")

    @property
    def ranked_count(self) -> int:
        return len(self.rows)

    @property
    def design_weight_covered(self) -> float:
        """설계 §KP ② 가중 1.00 중 이 층이 실제로 배분한 몫(2층은 1.00 전부)."""
        return sum(self.weights.values())

    def score_by_symbol(self) -> dict[str, float]:
        return {row.symbol: row.composite_score for row in self.rows}

    def row_for(self, symbol: str) -> CoreScreenDeepRow | None:
        for row in self.rows:
            if row.symbol == symbol:
                return row
        return None

    def failure_reason_counts(self) -> dict[str, int]:
        counts: dict[str, int] = {}
        for failure in self.failures:
            for reason in failure.reasons:
                counts[reason] = counts.get(reason, 0) + 1
        return dict(sorted(counts.items(), key=lambda kv: (-kv[1], kv[0])))

    def flag_counts(self) -> dict[str, int]:
        counts: dict[str, int] = {}
        for row in self.rows:
            for flag in row.flags:
                counts[flag] = counts.get(flag, 0) + 1
        return dict(sorted(counts.items(), key=lambda kv: (-kv[1], kv[0])))

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": CORE_SCREEN_DEEP_SCHEMA,
            "market": self.market,
            "trading_date": self.trading_date,
            "generated_at_utc": self.generated_at_utc,
            "price_asof": self.price_asof,
            "layer1_trading_date": self.layer1_trading_date,
            "weights": {k: round(v, 6) for k, v in self.weights.items()},
            "design_weight_covered": round(self.design_weight_covered, 6),
            "requested_count": len(self.requested_symbols),
            "requested_symbols": list(self.requested_symbols),
            "ranked_count": self.ranked_count,
            "failure_count": len(self.failures),
            "failure_reason_counts": self.failure_reason_counts(),
            "flag_counts": self.flag_counts(),
            "budget_calls_used": self.budget_calls_used,
            "budget_call_cap": self.budget_call_cap,
            "partial": self.partial,
            "partial_reason": self.partial_reason,
            "notes": list(self.notes),
            "rows": [row.to_dict() for row in self.rows],
            "failures": [failure.to_dict() for failure in self.failures],
            "triggers": [trigger.to_dict() for trigger in self.triggers],
        }

    @classmethod
    def from_dict(cls, raw: object) -> CoreScreenDeepSnapshot:
        if not isinstance(raw, Mapping):
            raise CoreScreenDeepError("deep snapshot must be a mapping")
        schema = raw.get("schema")
        if schema != CORE_SCREEN_DEEP_SCHEMA:
            raise CoreScreenDeepError(
                f"unsupported schema {schema!r} (want {CORE_SCREEN_DEEP_SCHEMA!r})"
            )
        weights_raw = raw.get("weights")
        if not isinstance(weights_raw, Mapping):
            raise CoreScreenDeepError("weights must be a mapping")
        rows_raw = raw.get("rows") or []
        failures_raw = raw.get("failures") or []
        triggers_raw = raw.get("triggers") or []
        for value, name in (
            (rows_raw, "rows"), (failures_raw, "failures"), (triggers_raw, "triggers")
        ):
            if not isinstance(value, list):
                raise CoreScreenDeepError(f"{name} must be a list")
        return cls(
            market=_text(raw.get("market"), "market"),
            trading_date=_trading_date(raw.get("trading_date"), "trading_date"),
            generated_at_utc=_text(raw.get("generated_at_utc"), "generated_at_utc"),
            price_asof=_yyyymmdd(raw.get("price_asof"), "price_asof"),
            layer1_trading_date=_trading_date(
                raw.get("layer1_trading_date"), "layer1_trading_date"
            ),
            weights={str(k): _finite(v, f"weights.{k}") for k, v in weights_raw.items()},
            requested_symbols=_reasons(raw.get("requested_symbols"), "requested_symbols"),
            rows=tuple(CoreScreenDeepRow.from_dict(row) for row in rows_raw),
            failures=tuple(CoreScreenDeepFailure.from_dict(item) for item in failures_raw),
            triggers=tuple(DeepAnalysisTrigger.from_dict(item) for item in triggers_raw),
            budget_calls_used=_non_negative_int(
                raw.get("budget_calls_used") or 0, "budget_calls_used"
            ),
            budget_call_cap=_non_negative_int(raw.get("budget_call_cap") or 0, "budget_call_cap"),
            partial=bool(raw.get("partial")),
            partial_reason=_optional_text(raw.get("partial_reason"), "partial_reason"),
            notes=_reasons(raw.get("notes"), "notes"),
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 영속 (부재와 손상을 구분한다 — 1층 규약 동형)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class CoreScreenDeepRead:
    status: str
    path: Path
    snapshot: CoreScreenDeepSnapshot | None = None
    error: str = ""

    @property
    def present(self) -> bool:
        return self.status == DEEP_PRESENT and self.snapshot is not None


def save_core_screen_deep_snapshot(
    snapshot: CoreScreenDeepSnapshot, *, observe_dir: str | Path | None = None
) -> Path:
    """2층 스냅샷 atomic write → 실제 기록 경로. 같은 거래일 재실행은 그날 파일을 덮어쓴다.

    1층과 달리 ``indent=2`` 로 쓴다 — 행이 상위 N(기본 100)이라 파일이 작고, 이 파일은 사람이
    "이 숫자가 어느 공시에서 나왔나"를 직접 열어 확인하는 근거 문서이기 때문이다.
    """
    path = core_screen_deep_snapshot_path(
        observe_dir, market=snapshot.market, trading_date=snapshot.trading_date
    )
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, snapshot.to_dict())
    return path


def read_core_screen_deep_snapshot(path: str | Path) -> CoreScreenDeepRead:
    target = Path(path)
    raw = read_json_state(target)
    if raw is JsonStateRead.MISSING:
        return CoreScreenDeepRead(status=DEEP_MISSING, path=target)
    if raw is JsonStateRead.UNREADABLE:
        return CoreScreenDeepRead(
            status=DEEP_UNREADABLE, path=target,
            error=f"2층 심화 스냅샷 손상/판독 불가({target}).",
        )
    try:
        snapshot = CoreScreenDeepSnapshot.from_dict(raw)
    except CoreScreenDeepError as exc:
        return CoreScreenDeepRead(
            status=DEEP_UNREADABLE, path=target,
            error=f"2층 심화 스냅샷 계약 위반({target}): {exc}",
        )
    return CoreScreenDeepRead(status=DEEP_PRESENT, path=target, snapshot=snapshot)


def core_screen_deep_snapshot_files(
    observe_dir: str | Path | None = None, *, market: str = "KR"
) -> list[Path]:
    directory = core_screen_deep_dir(observe_dir)
    if not directory.exists():
        return []
    return sorted(directory.glob(f"{market}_{'[0-9]' * 4}-*.json"))


def load_core_screen_deep(
    observe_dir: str | Path | None = None,
    *,
    market: str = "KR",
    trading_date: str | None = None,
) -> CoreScreenDeepRead:
    """특정 거래일(또는 최신) 2층 스냅샷 판독. 디렉토리가 비면 MISSING(빈 스냅샷 위장 금지)."""
    if trading_date:
        return read_core_screen_deep_snapshot(
            core_screen_deep_snapshot_path(
                observe_dir, market=market, trading_date=trading_date
            )
        )
    files = core_screen_deep_snapshot_files(observe_dir, market=market)
    if not files:
        return CoreScreenDeepRead(
            status=DEEP_MISSING, path=core_screen_deep_dir(observe_dir)
        )
    return read_core_screen_deep_snapshot(files[-1])


def load_deep_scores_by_date(
    observe_dir: str | Path | None = None, *, market: str = "KR"
) -> dict[str, dict[str, float]]:
    """전 등재일의 ``{trading_date: {symbol: 2층 점수}}`` — forward 측정의 2층 컬럼 입력.

    손상 파일은 **건너뛰되 조용히 0 으로 만들지 않는다**(그 날짜 키 자체가 없으면 forward 는 그날
    2층 컬럼을 ``PENDING`` 이 아니라 '2층 없음'으로 낸다). 판독 불가 파일 목록이 필요하면
    :func:`core_screen_deep_snapshot_files` 로 직접 순회한다.
    """
    out: dict[str, dict[str, float]] = {}
    for path in core_screen_deep_snapshot_files(observe_dir, market=market):
        read = read_core_screen_deep_snapshot(path)
        if read.present and read.snapshot is not None:
            out[read.snapshot.trading_date] = read.snapshot.score_by_symbol()
    return out


__all__ = [
    "ALL_DEEP_BASES",
    "ALL_DEEP_FLAGS",
    "ALL_TRIGGER_STATES",
    "BASIS_L1_MARKET",
    "BASIS_L1_REUSED",
    "BASIS_L1_SECTOR",
    "BASIS_L2_SET",
    "CORE_SCREEN_DEEP_SCHEMA",
    "DEEP_ALL_AXES",
    "DEEP_ALL_FAMILIES",
    "DEEP_AXIS_ASSET_GROWTH_INVERSE",
    "DEEP_AXIS_BOOK_TO_PRICE",
    "DEEP_AXIS_CASH_FLOW_YIELD",
    "DEEP_AXIS_EARNINGS_YIELD",
    "DEEP_AXIS_GROSS_PROFIT_TO_ASSETS",
    "DEEP_AXIS_MOMENTUM",
    "DEEP_AXIS_SALES_YIELD",
    "DEEP_FAMILY_INVESTMENT",
    "DEEP_FAMILY_MOMENTUM",
    "DEEP_FAMILY_QUALITY",
    "DEEP_FAMILY_VALUE",
    "DEEP_FLAG_ANNUALIZATION_CORRECTED",
    "DEEP_FLAG_BOOK_VALUE_CANONICAL",
    "DEEP_FLAG_MINORITY_HEAVY",
    "DEEP_FLAG_SEPARATE_STATEMENT",
    "DEEP_FLAG_STALE_FISCAL",
    "DEEP_FLAG_TTM_UNAVAILABLE",
    "DEEP_FUNDAMENTAL_FIELDS",
    "DEEP_INVESTMENT_AXES",
    "DEEP_MISSING",
    "DEEP_MOMENTUM_AXES",
    "DEEP_PRESENT",
    "DEEP_QUALITY_AXES",
    "DEEP_UNREADABLE",
    "DEEP_VALUE_AXES",
    "TRIGGER_CREATED",
    "TRIGGER_SKIPPED",
    "CoreScreenDeepError",
    "CoreScreenDeepFailure",
    "CoreScreenDeepRead",
    "CoreScreenDeepRow",
    "CoreScreenDeepSnapshot",
    "DeepAnalysisTrigger",
    "DeepFinancialProvenance",
    "core_screen_deep_snapshot_files",
    "load_core_screen_deep",
    "load_deep_scores_by_date",
    "read_core_screen_deep_snapshot",
    "save_core_screen_deep_snapshot",
]
