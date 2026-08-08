"""SC-2 — core(장기 편입) 후보 **횡단면 스크린 스냅샷** 계약.

## 이 스냅샷이 답하는 질문

"전 유니버스 2,700 종목 중 **누구를 깊게 볼 것인가**". 밸류·수익성·중간 모멘텀을 **산업(중분류)
안에서** percentile 로 재고, 설계 §KP ② 가중으로 합쳐 한 줄로 세운다. 산출은 **표시·발굴 전용**이며
그 경계는 :mod:`trade.strategy.ranking.core_screen` 의 docstring 이 소유한다(랭킹 주입 0).

## 계약이 강제하는 정직성 3가지

1. **결측은 결측으로 남는다.** 축 하나가 비면 그 축만 빠지고(가중 재정규화) 0 으로 채우지 않는다.
   왜 비었는지는 :attr:`CoreScreenRow.blank_reasons` 에 그대로 실린다(밸류 스냅샷의
   ``value_blank_reasons`` 를 승계 + 스크린이 추가한 사유).
2. **percentile 은 기준을 밝힌다.** 같은 점수라도 산업내(:data:`BASIS_SECTOR`)에서 잰 것과 표본이
   모자라 전시장(:data:`BASIS_MARKET`)으로 잰 것은 의미가 다르다 — 행마다 어느 기준이었는지와
   그때 산업 표본이 몇이었는지를 함께 싣는다.
3. **점수는 as-of 없이 존재하지 않는다.** 가격 축(:attr:`CoreScreenSnapshot.price_asof`)과 재무 축
   (:attr:`CoreScreenSnapshot.value_asof`)의 기준일이 다르므로 둘을 따로 각인한다. 하나로 뭉치면
   "오늘 재무"라는 거짓말이 된다.

## 왜 전 종목을 담나

상위 N 만 저장하면 forward 측정의 **대조군**(중위 N)을 나중에 재구성할 수 없다 — 그날의 순위는
그날의 cross-section 에서만 나오기 때문이다. 그래서 랭킹된 전 종목 행을 담고, 상위 N 은
:attr:`CoreScreenSnapshot.top_n` 이 가리키는 접두부일 뿐이다(별도 목록을 만들지 않는다).

## 실주문 0

이 계약은 수량·가격·주문 필드를 갖지 않는다. 이것은 "누구를 분석할지"의 목록이고, 편입은 데스크의
분석·편입 게이트(``CompanyAnalysis`` → ``portfolio_admission_jobs``)를 통해서만 일어난다.
"""
from __future__ import annotations

import math
import re
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from itertools import pairwise
from pathlib import Path
from typing import Any

from trade.shared.paths import core_screen_dir, core_screen_snapshot_path
from trade.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json

CORE_SCREEN_SCHEMA = "core_screen.v1"

# percentile 기준 — 행마다 어느 모집단에서 잰 값인지 각인한다(같은 숫자의 다른 의미 방지).
BASIS_SECTOR = "SECTOR"   # 산업(중분류) 내 percentile
BASIS_MARKET = "MARKET"   # 산업 표본 부족/업종 미부여 → 전시장 percentile

# 판독 상태 — ``core_book`` 관례(부재와 손상을 구분하고 어느 쪽도 빈 정상으로 강등하지 않는다).
CORE_SCREEN_PRESENT = "PRESENT"
CORE_SCREEN_MISSING = "MISSING"
CORE_SCREEN_UNREADABLE = "UNREADABLE"

# 축 이름(파일 키 = 이 상수). 값 축과 family 축을 분리해 둔다 — family 는 축들의 묶음이다.
AXIS_EARNINGS_YIELD = "earnings_yield"
AXIS_SALES_YIELD = "sales_yield"
AXIS_BOOK_TO_PRICE = "book_to_price"
AXIS_ROE = "roe_pct"
AXIS_OPERATING_YIELD = "operating_yield"
AXIS_MOMENTUM = "momentum_12_7"

FAMILY_VALUE = "value"
FAMILY_QUALITY = "quality_proxy"
FAMILY_MOMENTUM = "momentum"

# 행 태그(:attr:`CoreScreenRow.flags`) — **값이 있지만 그대로 믿으면 안 되는 이유**를 표시한다.
# ``blank_reasons``(왜 비었나)와 성격이 다르므로 필드를 나눈다: 이쪽은 "왜 의심스러운가"다.
FLAG_ANNUALIZATION_TAIL = "annualization_tail"          # 1분기 실적을 4배 한 극단 yield(외삽 꼬리)
FLAG_CONSOLIDATED_SCALE = "consolidated_scale_suspect"  # S/P 가 비정상적으로 큼(연결매출·지주 의심)
FLAG_STALE_FISCAL = "stale_fiscal_vintage"              # 재무 기준일이 오래됨(미갱신 종목)
FLAG_THIN_LIQUIDITY = "thin_liquidity"                  # 일 거래대금 중앙값이 얇음(체결 난이도)
ALL_FLAGS: tuple[str, ...] = (
    FLAG_ANNUALIZATION_TAIL,
    FLAG_CONSOLIDATED_SCALE,
    FLAG_STALE_FISCAL,
    FLAG_THIN_LIQUIDITY,
)

# :attr:`CoreScreenSnapshot.effective_axis_exposure` 의 키 — 설계 가중(family)과 **실제로 무엇에
# 노출됐나**는 다르다(§F7/F8): OP/P 는 퀄리티 family 에 있지만 분모가 시총인 **가격 yield** 라
# 밸류처럼 움직이고, B/P 는 E/P 와 ROE 로 역산돼 독립 정보가 없다.
EXPOSURE_PRICE_YIELD = "price_yield"              # E/P·S/P·B/P·OP/P (분모 = 시가총액)
EXPOSURE_QUALITY_NON_PRICE = "quality_non_price"  # ROE (가격 무관 수익성)
EXPOSURE_MOMENTUM = "momentum"                    # 12-7
ALL_EXPOSURES: tuple[str, ...] = (
    EXPOSURE_PRICE_YIELD,
    EXPOSURE_QUALITY_NON_PRICE,
    EXPOSURE_MOMENTUM,
)

VALUE_AXES: tuple[str, ...] = (AXIS_EARNINGS_YIELD, AXIS_SALES_YIELD, AXIS_BOOK_TO_PRICE)
QUALITY_AXES: tuple[str, ...] = (AXIS_ROE, AXIS_OPERATING_YIELD)
MOMENTUM_AXES: tuple[str, ...] = (AXIS_MOMENTUM,)
ALL_AXES: tuple[str, ...] = (*VALUE_AXES, *QUALITY_AXES, *MOMENTUM_AXES)
ALL_FAMILIES: tuple[str, ...] = (FAMILY_VALUE, FAMILY_QUALITY, FAMILY_MOMENTUM)

_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
_YYYYMMDD_RE = re.compile(r"^\d{8}$")


class CoreScreenError(ValueError):
    """core 스크린 계약 위반. 조용한 강등 대신 항상 fail-loud."""


# ══════════════════════════════════════════════════════════════════════════════════════
# 0. 검증기
# ══════════════════════════════════════════════════════════════════════════════════════


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise CoreScreenError(f"{name} must be a non-empty string")
    return value


def _optional_text(value: object, name: str) -> str:
    if value is None:
        return ""
    if not isinstance(value, str):
        raise CoreScreenError(f"{name} must be a string when present")
    return value


def _finite(value: object, name: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise CoreScreenError(f"{name} must be finite")
    return float(value)


def _optional_finite(value: object, name: str) -> float | None:
    return None if value is None else _finite(value, name)


def _percentile(value: object, name: str) -> float | None:
    """0~100 percentile(또는 None). 범위 밖은 계산 사고이므로 거부한다."""
    if value is None:
        return None
    number = _finite(value, name)
    if not 0.0 <= number <= 100.0:
        raise CoreScreenError(f"{name} must be within [0, 100] (got {number})")
    return number


def _non_negative_int(value: object, name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        raise CoreScreenError(f"{name} must be a non-negative integer")
    return value


def _trading_date(value: object, name: str) -> str:
    text = _text(value, name)
    if not _DATE_RE.match(text):
        raise CoreScreenError(f"{name} must be YYYY-MM-DD (got {text!r})")
    return text


def _yyyymmdd(value: object, name: str) -> str:
    text = _text(value, name)
    if not _YYYYMMDD_RE.match(text):
        raise CoreScreenError(f"{name} must be YYYYMMDD (got {text!r})")
    return text


def _reasons(value: object, name: str) -> tuple[str, ...]:
    if value is None:
        return ()
    if isinstance(value, str) or not isinstance(value, Iterable):
        raise CoreScreenError(f"{name} must be a sequence of strings")
    return tuple(_text(item, f"{name}[]") for item in value)


def _axis_map(
    value: object,
    name: str,
    *,
    keys: Sequence[str],
    validator: Callable[[object, str], float | None],
) -> dict[str, float | None]:
    """축 이름 allowlist 를 강제하는 매핑 판독 — 오타 키가 조용히 사라지는 것을 막는다."""
    if value is None:
        return dict.fromkeys(keys)
    if not isinstance(value, Mapping):
        raise CoreScreenError(f"{name} must be a mapping")
    unknown = set(value) - set(keys)
    if unknown:
        raise CoreScreenError(f"{name} has unknown keys: {sorted(unknown)}")
    return {key: validator(value.get(key), f"{name}.{key}") for key in keys}


def _round_or_none(value: float | None, digits: int) -> float | None:
    return None if value is None else round(value, digits)


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 행
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class CoreScreenRow:
    """스크린에 등재된 종목 1건 — 복합 점수 + 축별 분해 + 왜 비었는지.

    ``axis_values`` 는 percentile 이전의 **원값**(E/P 0.08 = PER 12.5배)이라 화면이 "몇 등"만이
    아니라 "얼마"를 함께 보여줄 수 있다. ``composite_score`` 는 family percentile 의 가중평균이므로
    단위 없는 0~100 이고, **기대수익률이 아니다**(감쇠·사이징 논의는 이 값과 무관 — 모듈 docstring).

    ``board`` 는 소속 보드(KOSPI|KOSDAQ)다 — 스냅샷의 ``market``(candidate-schema 시장 = KR)과
    다른 축이므로 이름을 나눈다.

    **재무 vintage 는 행마다 다르다**: ``fiscal_period_end`` = 그 종목 손익의 기준일(누적 마감일),
    ``months_accumulated`` = 그 손익이 몇 개월치인지(연환산 계수 = 12/이 값). 두 값 없이 E/P 만
    보면 "1분기 실적 ×4"와 "연간 확정 실적"이 같은 숫자로 보인다. ``flags`` 는 값이 있으나 의심할
    이유(:data:`ALL_FLAGS`)를 담는다.
    """

    symbol: str
    name: str
    board: str
    sector: str
    sector_code: str
    percentile_basis: str
    sector_group_size: int
    composite_score: float
    family_scores: Mapping[str, float | None]
    axis_percentiles: Mapping[str, float | None]
    axis_values: Mapping[str, float | None]
    market_cap_100m: int | None = None
    median_turnover_krw: float | None = None
    close: float | None = None
    close_date: str = ""
    fiscal_period_end: str = ""
    months_accumulated: int | None = None
    flags: tuple[str, ...] = ()
    blank_reasons: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        _text(self.symbol, "symbol")
        _optional_text(self.name, "name")
        _text(self.board, "board")
        _optional_text(self.sector, "sector")
        _optional_text(self.sector_code, "sector_code")
        if self.percentile_basis not in (BASIS_SECTOR, BASIS_MARKET):
            raise CoreScreenError(
                f"percentile_basis must be {BASIS_SECTOR!r} or {BASIS_MARKET!r}"
            )
        _non_negative_int(self.sector_group_size, "sector_group_size")
        score = _finite(self.composite_score, "composite_score")
        if not 0.0 <= score <= 100.0:
            raise CoreScreenError("composite_score must be within [0, 100]")
        if set(self.family_scores) != set(ALL_FAMILIES):
            raise CoreScreenError(f"family_scores keys must be exactly {list(ALL_FAMILIES)}")
        for key, value in self.family_scores.items():
            _percentile(value, f"family_scores.{key}")
        if set(self.axis_percentiles) != set(ALL_AXES):
            raise CoreScreenError(f"axis_percentiles keys must be exactly {list(ALL_AXES)}")
        for key, value in self.axis_percentiles.items():
            _percentile(value, f"axis_percentiles.{key}")
        if set(self.axis_values) != set(ALL_AXES):
            raise CoreScreenError(f"axis_values keys must be exactly {list(ALL_AXES)}")
        for key, value in self.axis_values.items():
            _optional_finite(value, f"axis_values.{key}")
        if self.market_cap_100m is not None:
            _non_negative_int(self.market_cap_100m, "market_cap_100m")
        if self.median_turnover_krw is not None:
            turnover = _finite(self.median_turnover_krw, "median_turnover_krw")
            if turnover < 0:
                raise CoreScreenError("median_turnover_krw must be >= 0")
        if self.close is not None and _finite(self.close, "close") <= 0:
            raise CoreScreenError("close must be > 0 when present")
        if self.close_date:
            _yyyymmdd(self.close_date, "close_date")
        if self.fiscal_period_end:
            _yyyymmdd(self.fiscal_period_end, "fiscal_period_end")
        if self.months_accumulated is not None and not 1 <= self.months_accumulated <= 12:
            raise CoreScreenError("months_accumulated must be within [1, 12] when present")
        unknown_flags = set(self.flags) - set(ALL_FLAGS)
        if unknown_flags:
            raise CoreScreenError(f"unknown flags: {sorted(unknown_flags)}")
        _reasons(self.blank_reasons, "blank_reasons")
        if not any(v is not None for v in self.family_scores.values()):
            raise CoreScreenError("a ranked row must have at least one family score")

    @property
    def families_available(self) -> int:
        return sum(1 for v in self.family_scores.values() if v is not None)

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "name": self.name,
            "board": self.board,
            "sector": self.sector,
            "sector_code": self.sector_code,
            "percentile_basis": self.percentile_basis,
            "sector_group_size": self.sector_group_size,
            "composite_score": round(self.composite_score, 2),
            "family_scores": {
                k: _round_or_none(v, 2) for k, v in self.family_scores.items()
            },
            "axis_percentiles": {
                k: _round_or_none(v, 2) for k, v in self.axis_percentiles.items()
            },
            "axis_values": {k: _round_or_none(v, 6) for k, v in self.axis_values.items()},
            "market_cap_100m": self.market_cap_100m,
            "median_turnover_krw": _round_or_none(self.median_turnover_krw, 0),
            "close": self.close,
            "close_date": self.close_date,
            "fiscal_period_end": self.fiscal_period_end,
            "months_accumulated": self.months_accumulated,
            "flags": list(self.flags),
            "blank_reasons": list(self.blank_reasons),
        }

    @classmethod
    def from_dict(cls, raw: object) -> CoreScreenRow:
        if not isinstance(raw, Mapping):
            raise CoreScreenError("row must be a mapping")
        mcap = raw.get("market_cap_100m")
        return cls(
            symbol=_text(raw.get("symbol"), "symbol"),
            name=_optional_text(raw.get("name"), "name"),
            board=_text(raw.get("board"), "board"),
            sector=_optional_text(raw.get("sector"), "sector"),
            sector_code=_optional_text(raw.get("sector_code"), "sector_code"),
            percentile_basis=_text(raw.get("percentile_basis"), "percentile_basis"),
            sector_group_size=_non_negative_int(
                raw.get("sector_group_size"), "sector_group_size"
            ),
            composite_score=_finite(raw.get("composite_score"), "composite_score"),
            family_scores=_axis_map(
                raw.get("family_scores"), "family_scores",
                keys=ALL_FAMILIES, validator=_percentile,
            ),
            axis_percentiles=_axis_map(
                raw.get("axis_percentiles"), "axis_percentiles",
                keys=ALL_AXES, validator=_percentile,
            ),
            axis_values=_axis_map(
                raw.get("axis_values"), "axis_values",
                keys=ALL_AXES, validator=_optional_finite,
            ),
            market_cap_100m=None if mcap is None else _non_negative_int(mcap, "market_cap_100m"),
            median_turnover_krw=_optional_finite(
                raw.get("median_turnover_krw"), "median_turnover_krw"
            ),
            close=_optional_finite(raw.get("close"), "close"),
            close_date=_optional_text(raw.get("close_date"), "close_date"),
            fiscal_period_end=_optional_text(raw.get("fiscal_period_end"), "fiscal_period_end"),
            months_accumulated=(
                None if raw.get("months_accumulated") is None
                else _non_negative_int(raw.get("months_accumulated"), "months_accumulated")
            ),
            flags=_reasons(raw.get("flags"), "flags"),
            blank_reasons=_reasons(raw.get("blank_reasons"), "blank_reasons"),
        )


@dataclass(frozen=True)
class CoreScreenExclusion:
    """랭킹에서 빠진 종목 1건 + 사유. 조용히 사라지는 종목을 만들지 않기 위한 필수 산출물."""

    symbol: str
    name: str
    reasons: tuple[str, ...]

    def __post_init__(self) -> None:
        _text(self.symbol, "symbol")
        _optional_text(self.name, "name")
        if not self.reasons:
            raise CoreScreenError("an exclusion must carry at least one reason")
        _reasons(self.reasons, "reasons")

    def to_dict(self) -> dict[str, Any]:
        return {"symbol": self.symbol, "name": self.name, "reasons": list(self.reasons)}

    @classmethod
    def from_dict(cls, raw: object) -> CoreScreenExclusion:
        if not isinstance(raw, Mapping):
            raise CoreScreenError("exclusion must be a mapping")
        return cls(
            symbol=_text(raw.get("symbol"), "symbol"),
            name=_optional_text(raw.get("name"), "name"),
            reasons=_reasons(raw.get("reasons"), "reasons"),
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 스냅샷
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class CoreScreenSnapshot:
    """한 거래일의 전 유니버스 스크린. ``rows`` 는 복합점수 내림차순으로 **이미 정렬**돼 있다.

    ``weights`` 는 이 스냅샷을 만든 실제 family 가중이고 ``missing_design_axes`` 는 설계 §KP ② 에는
    있으나 1층 데이터에 없어 빠진 축이다. **``design_weight_covered`` 는 "설계 가중 1.00 중 몇이
    배분됐나"일 뿐 "설계 의도의 몇 %가 반영됐나"가 아니다** — 실제로 무엇에 노출됐는지는
    ``effective_axis_exposure`` 가 말한다(OP/P 는 퀄리티 family 에 있어도 가격 yield 라 밸류처럼
    움직인다 · B/P 는 E/P 와 ROE 의 함수라 독립 정보가 없다).

    **날짜 3종은 서로 다른 것이다**: ``price_asof`` = 가격 기준 거래일 · ``value_asof`` =
    **밸류 마스터 파일 취득일**(재무제표 기준일이 아니다 — 그건 행마다 다르고
    :attr:`CoreScreenRow.fiscal_period_end` 에 있다) · ``sector_asof`` = 업종 마스터 취득일.
    ``fiscal_vintage_counts`` 는 랭킹된 행들의 재무 기준일 분포다(같은 cross-section 에 몇 분기가
    섞였는지 = 이 점수를 얼마나 믿을지의 1차 근거).
    """

    market: str
    trading_date: str
    generated_at_utc: str
    price_asof: str
    value_asof: str
    sector_asof: str
    momentum_window: tuple[str, str]
    weights: Mapping[str, float]
    missing_design_axes: tuple[str, ...]
    universe_count: int
    top_n: int
    effective_axis_exposure: Mapping[str, float] = field(default_factory=dict)
    fiscal_vintage_counts: Mapping[str, int] = field(default_factory=dict)
    rows: tuple[CoreScreenRow, ...] = ()
    exclusions: tuple[CoreScreenExclusion, ...] = ()
    notes: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        _text(self.market, "market")
        _trading_date(self.trading_date, "trading_date")
        _text(self.generated_at_utc, "generated_at_utc")
        _yyyymmdd(self.price_asof, "price_asof")
        _optional_text(self.value_asof, "value_asof")
        _optional_text(self.sector_asof, "sector_asof")
        if len(self.momentum_window) != 2:
            raise CoreScreenError("momentum_window must be a (start, end) pair")
        start, end = self.momentum_window
        _yyyymmdd(start, "momentum_window[0]")
        _yyyymmdd(end, "momentum_window[1]")
        if start >= end:
            raise CoreScreenError("momentum_window start must precede end")
        if set(self.weights) != set(ALL_FAMILIES):
            raise CoreScreenError(f"weights keys must be exactly {list(ALL_FAMILIES)}")
        for key, value in self.weights.items():
            if _finite(value, f"weights.{key}") <= 0:
                raise CoreScreenError(f"weights.{key} must be > 0")
        _reasons(self.missing_design_axes, "missing_design_axes")
        _non_negative_int(self.universe_count, "universe_count")
        _non_negative_int(self.top_n, "top_n")
        if self.effective_axis_exposure:
            if set(self.effective_axis_exposure) != set(ALL_EXPOSURES):
                raise CoreScreenError(
                    f"effective_axis_exposure keys must be exactly {list(ALL_EXPOSURES)}"
                )
            for key, value in self.effective_axis_exposure.items():
                if not 0.0 <= _finite(value, f"effective_axis_exposure.{key}") <= 1.0:
                    raise CoreScreenError(f"effective_axis_exposure.{key} must be within [0, 1]")
        for period, count in self.fiscal_vintage_counts.items():
            _text(period, "fiscal_vintage_counts key")
            _non_negative_int(count, f"fiscal_vintage_counts.{period}")
        _reasons(self.notes, "notes")
        scores = [row.composite_score for row in self.rows]
        if any(a < b for a, b in pairwise(scores)):
            raise CoreScreenError("rows must be sorted by composite_score descending")
        if len({row.symbol for row in self.rows}) != len(self.rows):
            raise CoreScreenError("rows must not repeat a symbol")

    @property
    def ranked_count(self) -> int:
        return len(self.rows)

    @property
    def design_weight_covered(self) -> float:
        """이 스냅샷의 가중 합 = 설계 §KP ② 1.00 중 실제로 반영된 몫(나머지는 결측 축)."""
        return sum(self.weights.values())

    def top(self, count: int | None = None) -> tuple[CoreScreenRow, ...]:
        return self.rows[: (self.top_n if count is None else count)]

    def exclusion_reason_counts(self) -> dict[str, int]:
        counts: dict[str, int] = {}
        for exclusion in self.exclusions:
            for reason in exclusion.reasons:
                counts[reason] = counts.get(reason, 0) + 1
        return dict(sorted(counts.items(), key=lambda kv: (-kv[1], kv[0])))

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": CORE_SCREEN_SCHEMA,
            "market": self.market,
            "trading_date": self.trading_date,
            "generated_at_utc": self.generated_at_utc,
            "price_asof": self.price_asof,
            "value_asof": self.value_asof,
            "sector_asof": self.sector_asof,
            "momentum_window": list(self.momentum_window),
            "weights": {k: round(v, 6) for k, v in self.weights.items()},
            "design_weight_covered": round(self.design_weight_covered, 6),
            "effective_axis_exposure": {
                k: round(v, 6) for k, v in self.effective_axis_exposure.items()
            },
            "fiscal_vintage_counts": dict(
                sorted(self.fiscal_vintage_counts.items(), key=lambda kv: (-kv[1], kv[0]))
            ),
            "missing_design_axes": list(self.missing_design_axes),
            "universe_count": self.universe_count,
            "ranked_count": self.ranked_count,
            "top_n": self.top_n,
            "notes": list(self.notes),
            "exclusion_reason_counts": self.exclusion_reason_counts(),
            "rows": [row.to_dict() for row in self.rows],
            "exclusions": [exclusion.to_dict() for exclusion in self.exclusions],
        }

    @classmethod
    def from_dict(cls, raw: object) -> CoreScreenSnapshot:
        if not isinstance(raw, Mapping):
            raise CoreScreenError("snapshot must be a mapping")
        schema = raw.get("schema")
        if schema != CORE_SCREEN_SCHEMA:
            raise CoreScreenError(f"unsupported schema {schema!r} (want {CORE_SCREEN_SCHEMA!r})")
        window = raw.get("momentum_window")
        if not isinstance(window, Sequence) or isinstance(window, str) or len(window) != 2:
            raise CoreScreenError("momentum_window must be a (start, end) pair")
        weights_raw = raw.get("weights")
        if not isinstance(weights_raw, Mapping):
            raise CoreScreenError("weights must be a mapping")
        rows_raw = raw.get("rows") or []
        exclusions_raw = raw.get("exclusions") or []
        if not isinstance(rows_raw, list) or not isinstance(exclusions_raw, list):
            raise CoreScreenError("rows/exclusions must be lists")
        return cls(
            market=_text(raw.get("market"), "market"),
            trading_date=_trading_date(raw.get("trading_date"), "trading_date"),
            generated_at_utc=_text(raw.get("generated_at_utc"), "generated_at_utc"),
            price_asof=_yyyymmdd(raw.get("price_asof"), "price_asof"),
            value_asof=_optional_text(raw.get("value_asof"), "value_asof"),
            sector_asof=_optional_text(raw.get("sector_asof"), "sector_asof"),
            momentum_window=(str(window[0]), str(window[1])),
            weights={
                str(k): _finite(v, f"weights.{k}") for k, v in weights_raw.items()
            },
            missing_design_axes=_reasons(
                raw.get("missing_design_axes"), "missing_design_axes"
            ),
            universe_count=_non_negative_int(raw.get("universe_count"), "universe_count"),
            top_n=_non_negative_int(raw.get("top_n"), "top_n"),
            effective_axis_exposure={
                str(k): _finite(v, f"effective_axis_exposure.{k}")
                for k, v in (raw.get("effective_axis_exposure") or {}).items()
            },
            fiscal_vintage_counts={
                str(k): _non_negative_int(v, f"fiscal_vintage_counts.{k}")
                for k, v in (raw.get("fiscal_vintage_counts") or {}).items()
            },
            rows=tuple(CoreScreenRow.from_dict(row) for row in rows_raw),
            exclusions=tuple(
                CoreScreenExclusion.from_dict(item) for item in exclusions_raw
            ),
            notes=_reasons(raw.get("notes"), "notes"),
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 영속 (판독은 부재/손상을 구분한다)
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class CoreScreenRead:
    """스크린 판독 결과 — 부재(MISSING)와 손상(UNREADABLE)을 절대 섞지 않는다."""

    status: str
    path: Path
    snapshot: CoreScreenSnapshot | None = None
    error: str = ""

    @property
    def present(self) -> bool:
        return self.status == CORE_SCREEN_PRESENT and self.snapshot is not None


def save_core_screen_snapshot(
    snapshot: CoreScreenSnapshot, *, observe_dir: str | Path | None = None
) -> Path:
    """스냅샷 atomic write → 실제 기록 경로. 같은 거래일 재실행은 그날 파일을 덮어쓴다.

    ``indent=None`` 인 이유: 전 유니버스 2,400여 행 × 축 12개라 들여쓰기가 파일의 32%(실측
    2.5MB→1.7MB)를 차지한다. 등재일마다 한 파일이 영구히 쌓이므로(forward 측정의 근거) 사람이
    읽는 편의보다 축적 비용이 크다 — 사람이 볼 자리는 데스크 카드와 스크립트 출력이다.
    """
    path = core_screen_snapshot_path(
        observe_dir, market=snapshot.market, trading_date=snapshot.trading_date
    )
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, snapshot.to_dict(), indent=None)
    return path


def read_core_screen_snapshot(path: str | Path) -> CoreScreenRead:
    """한 파일 판독. 유효 경로에 대해 raise 하지 않는다(부재/손상은 status 로 말한다)."""
    target = Path(path)
    raw = read_json_state(target)
    if raw is JsonStateRead.MISSING:
        return CoreScreenRead(status=CORE_SCREEN_MISSING, path=target)
    if raw is JsonStateRead.UNREADABLE:
        return CoreScreenRead(
            status=CORE_SCREEN_UNREADABLE, path=target,
            error=f"core 스크린 스냅샷 손상/판독 불가({target}).",
        )
    try:
        snapshot = CoreScreenSnapshot.from_dict(raw)
    except CoreScreenError as exc:
        return CoreScreenRead(
            status=CORE_SCREEN_UNREADABLE, path=target,
            error=f"core 스크린 스냅샷 계약 위반({target}): {exc}",
        )
    return CoreScreenRead(status=CORE_SCREEN_PRESENT, path=target, snapshot=snapshot)


def core_screen_snapshot_files(
    observe_dir: str | Path | None = None, *, market: str = "KR"
) -> list[Path]:
    """등재일 오름차순 스냅샷 파일 목록(파일명이 곧 날짜라 이름 정렬 = 날짜 정렬)."""
    directory = core_screen_dir(observe_dir)
    if not directory.exists():
        return []
    return sorted(directory.glob(f"{market}_*.json"))


def load_latest_core_screen(
    observe_dir: str | Path | None = None, *, market: str = "KR"
) -> CoreScreenRead:
    """최신 등재일 스냅샷 판독. 디렉터리가 비면 MISSING(빈 스냅샷으로 위장하지 않는다)."""
    files = core_screen_snapshot_files(observe_dir, market=market)
    if not files:
        return CoreScreenRead(
            status=CORE_SCREEN_MISSING, path=core_screen_dir(observe_dir)
        )
    return read_core_screen_snapshot(files[-1])


__all__ = [
    "ALL_AXES",
    "ALL_EXPOSURES",
    "ALL_FAMILIES",
    "ALL_FLAGS",
    "AXIS_BOOK_TO_PRICE",
    "AXIS_EARNINGS_YIELD",
    "AXIS_MOMENTUM",
    "AXIS_OPERATING_YIELD",
    "AXIS_ROE",
    "AXIS_SALES_YIELD",
    "BASIS_MARKET",
    "BASIS_SECTOR",
    "CORE_SCREEN_MISSING",
    "CORE_SCREEN_PRESENT",
    "CORE_SCREEN_SCHEMA",
    "CORE_SCREEN_UNREADABLE",
    "EXPOSURE_MOMENTUM",
    "EXPOSURE_PRICE_YIELD",
    "EXPOSURE_QUALITY_NON_PRICE",
    "FAMILY_MOMENTUM",
    "FAMILY_QUALITY",
    "FAMILY_VALUE",
    "FLAG_ANNUALIZATION_TAIL",
    "FLAG_CONSOLIDATED_SCALE",
    "FLAG_STALE_FISCAL",
    "FLAG_THIN_LIQUIDITY",
    "MOMENTUM_AXES",
    "QUALITY_AXES",
    "VALUE_AXES",
    "CoreScreenError",
    "CoreScreenExclusion",
    "CoreScreenRead",
    "CoreScreenRow",
    "CoreScreenSnapshot",
    "core_screen_snapshot_files",
    "load_latest_core_screen",
    "read_core_screen_snapshot",
    "save_core_screen_snapshot",
]
