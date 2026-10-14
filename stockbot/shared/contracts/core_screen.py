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

## 시장 2종(US-1 · 2026-08-23 additive 확장)

같은 스냅샷 계약이 **KR 과 US** 를 담는다. 저장은 시장·거래일별이고(2026-10-04 까지 ``core_screen/<market>_<date>.json``,
이후 분석 lake ``core_screen``/``core_screen_rows`` — §3)
축·family 이름표만 시장마다 다르다(:func:`axes_for_market`·:func:`families_for_market`) — KR 1층은
연환산·역산 **프록시**(``quality_proxy``)이고 US 는 SEC companyfacts **TTM 정본**(``quality``)이라,
같은 이름을 공유하면 "무엇을 잰 값인가"가 화면에서 뭉개지기 때문이다. 행의 시장 축 3필드
(``market``·``exchange``·``market_cap_usd``)는 전부 기본값이 KR 이라 **KR 생성·판독 경로는 바뀌지
않고 KR 행의 to_dict 는 확장 이전과 byte-identical** 이다(회귀 락 = ``tests/unit/test_core_screen.py``).
US 산출물은 Rust ``stock-analysis core-screen --market US``(``rust/stock-analysis/src/us_core_screen.rs``)가 만든다 —
2026-10-14 이관 전 Python 이 쓰던 텍스트와 바이트 그대로(골든 ``rust/stock-analysis/tests/fixtures/us_core_screen_parity.json``).
"""
from __future__ import annotations

import math
import re
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from itertools import pairwise
from pathlib import Path
from typing import Any

from stockbot.shared.paths import DATA_OBSERVE_DIR, analysis_lake_dir
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state

CORE_SCREEN_SCHEMA = "core_screen.v1"

# 시장 축 — 한 계약이 두 시장을 담는다(US-1 additive 확장 2026-08-23). 스냅샷 파일은 시장별로
# 나뉘고(``<market>_<date>.json``) **축·family 이름표가 시장마다 다르다**: KR 은 1층 프록시
# (ROE 역산 B/P·OP/P)라 ``quality_proxy`` 지만, US 는 SEC 정본 TTM 이라 ``quality`` 다. 같은 이름을
# 억지로 공유하면 "무엇을 잰 값인가"가 화면에서 뭉개진다 — 그래서 이름을 나누고,
# :func:`axes_for_market`/:func:`families_for_market` 가 시장→축 매핑의 단일 SSOT 다.
MARKET_KR = "KR"
MARKET_US = "US"

# percentile 기준 — 행마다 어느 모집단에서 잰 값인지 각인한다(같은 숫자의 다른 의미 방지).
BASIS_SECTOR = "SECTOR"   # 산업(중분류) 내 percentile
BASIS_MARKET = "MARKET"   # 산업 표본 부족/업종 미부여 → 전시장 percentile
# 혼합 basis — 행의 **일부 축**만 섹터 분포가 변별 불가라 전시장으로 폴백한 상태(축별 폴백 사유는
# ``blank_reasons`` 의 ``axis_market_fallback:<axis>``). ``SECTOR`` 로 표기하면 "이 행은 전부
# 산업내에서 쟀다"는 거짓이 되고, ``MARKET`` 으로 표기하면 산업내로 잰 축까지 지워진다 — 그래서
# 제3의 값으로 정직하게 나눈다(2026-08-23 quant 감사 A14).
BASIS_SECTOR_WITH_MARKET_FALLBACK = "SECTOR_WITH_MARKET_FALLBACK"
ALL_BASES: tuple[str, ...] = (
    BASIS_SECTOR,
    BASIS_MARKET,
    BASIS_SECTOR_WITH_MARKET_FALLBACK,
)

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
FLAG_TTM_INCOMPLETE = "ttm_incomplete"                  # TTM 이 4분기를 못 채움(연간 단독 대체 등)
# B/P 의 자기자본 as-of 가 TTM 앵커 기간末보다 **뒤**다 = 손익(앵커)과 재무상태표(자기자본)의 시점이
# 어긋난 채 한 행에 섞였다는 사실. 값을 지우지 않고 의심으로 표시한다(2026-08-23 quant 감사 A3).
FLAG_BP_EQUITY_NEWER = "bp_equity_newer_than_anchor"
ALL_FLAGS: tuple[str, ...] = (
    FLAG_ANNUALIZATION_TAIL,
    FLAG_BP_EQUITY_NEWER,
    FLAG_CONSOLIDATED_SCALE,
    FLAG_STALE_FISCAL,
    FLAG_THIN_LIQUIDITY,
    FLAG_TTM_INCOMPLETE,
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

# ── US 축(US-1) — SEC companyfacts TTM 정본 기반이라 KR 1층과 이름을 나눈다 ─────────────
# KR 1층의 E/P 는 "분기 실적 ×4 연환산"이고 B/P 는 ROE 역산 추정이지만, US 는 SEC 가 공시받은
# 분기/연간 사실로 TTM 을 직접 구성하고 자기자본도 재무상태표 실측이다. 같은 ``earnings_yield``
# 이름을 공유하면 두 시장의 값이 같은 성격인 것처럼 읽히므로, 정본 TTM 축은 KR **2층**
# (``core_screen_deep``)의 이름표(``earnings_yield_ttm``·``gross_profit_to_assets``)를 따른다.
US_AXIS_EARNINGS_YIELD = "earnings_yield_ttm"                      # TTM 순이익 / 시가총액(USD)
US_AXIS_BOOK_TO_PRICE = "book_to_price"                            # 자기자본 / 시가총액(USD)
US_AXIS_GROSS_PROFIT_TO_ASSETS = "gross_profit_to_assets"          # TTM 매출총이익 / 총자산
US_AXIS_OPERATING_CASH_FLOW_TO_ASSETS = "operating_cash_flow_to_assets"  # TTM 영업현금흐름 / 총자산
US_AXIS_MOMENTUM = "momentum_12_1"                                 # 12-1 중간 모멘텀(skip-month)

# US 퀄리티는 프록시가 아니라 정본 GP/A 라 family 이름이 ``quality`` 다(KR 1층 = ``quality_proxy``).
US_FAMILY_QUALITY = "quality"

US_VALUE_AXES: tuple[str, ...] = (US_AXIS_EARNINGS_YIELD, US_AXIS_BOOK_TO_PRICE)
US_QUALITY_AXES: tuple[str, ...] = (
    US_AXIS_GROSS_PROFIT_TO_ASSETS,
    US_AXIS_OPERATING_CASH_FLOW_TO_ASSETS,
)
US_MOMENTUM_AXES: tuple[str, ...] = (US_AXIS_MOMENTUM,)
US_ALL_AXES: tuple[str, ...] = (*US_VALUE_AXES, *US_QUALITY_AXES, *US_MOMENTUM_AXES)
US_ALL_FAMILIES: tuple[str, ...] = (FAMILY_VALUE, US_FAMILY_QUALITY, FAMILY_MOMENTUM)

# 시장 → 축/family SSOT. 모르는 시장은 KR 로 강등하지 않고 **거부**한다 — 조용한 폴백은 축 이름표가
# 어긋난 채로 스냅샷이 저장되게 만들고, 그 파일은 나중에 어느 쪽으로도 읽히지 않는다.
_MARKET_AXES: Mapping[str, tuple[str, ...]] = {MARKET_KR: ALL_AXES, MARKET_US: US_ALL_AXES}
_MARKET_FAMILIES: Mapping[str, tuple[str, ...]] = {
    MARKET_KR: ALL_FAMILIES,
    MARKET_US: US_ALL_FAMILIES,
}

_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
_YYYYMMDD_RE = re.compile(r"^\d{8}$")


class CoreScreenError(ValueError):
    """core 스크린 계약 위반. 조용한 강등 대신 항상 fail-loud."""


def axes_for_market(market: str) -> tuple[str, ...]:
    """그 시장의 축 이름표(순서 고정). 등록되지 않은 시장은 :class:`CoreScreenError`."""
    axes = _MARKET_AXES.get(market)
    if axes is None:
        raise CoreScreenError(
            f"unknown market {market!r} — known markets: {sorted(_MARKET_AXES)}"
        )
    return axes


def families_for_market(market: str) -> tuple[str, ...]:
    """그 시장의 family 이름표(순서 고정). 등록되지 않은 시장은 :class:`CoreScreenError`."""
    families = _MARKET_FAMILIES.get(market)
    if families is None:
        raise CoreScreenError(
            f"unknown market {market!r} — known markets: {sorted(_MARKET_FAMILIES)}"
        )
    return families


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
    다른 축이므로 이름을 나눈다. 미장 행은 그 자리에 ``exchange``(NASDAQ|NYSE|AMEX|…)를 쓰고
    시가총액은 ``market_cap_usd``(USD)에 싣는다 — **KR 의 ``board``/``market_cap_100m``(억원)과
    병존**하며 서로를 덮지 않는다(같은 필드에 두 통화를 섞으면 화면이 단위를 잃는다).

    **재무 vintage 는 행마다 다르다**: ``fiscal_period_end`` = 그 종목 손익의 기준일(누적 마감일),
    ``months_accumulated`` = 그 손익이 몇 개월치인지(연환산 계수 = 12/이 값). 두 값 없이 E/P 만
    보면 "1분기 실적 ×4"와 "연간 확정 실적"이 같은 숫자로 보인다(US TTM 은 12). ``flags`` 는 값이
    있으나 의심할 이유(:data:`ALL_FLAGS`)를 담는다.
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
    # ── 시장 축(US-1 additive) — 기본값 = KR 이라 기존 KR 생성부는 한 글자도 바뀌지 않는다 ──
    market: str = MARKET_KR
    exchange: str = ""              # US 상장 거래소(KR 행은 빈 문자열)
    market_cap_usd: float | None = None  # US 시가총액(USD · KR 행은 None)
    # US 일봉 원장의 최근 창 ``close × volume`` 중앙값. KR 의 원화 거래대금과 단위를 섞지
    # 않기 위해 별도 필드로 둔다. 값이 없으면 구 US/KR 스냅샷 직렬화에는 키가 생기지 않는다.
    median_dollar_volume_usd: float | None = None
    # ── 재무상태표 as-of(2026-08-23 quant 감사 A3 additive) ──────────────────────────────
    # ``fiscal_period_end`` 는 **손익 앵커 기간**의 기말이고, 자기자본·주식수는 그와 다른 시점의
    # 재무상태표에서 온다(SEC 는 최신 instant 를 쓴다). B/P 가 "언제의 자본인가"를 행이 스스로
    # 말하지 못하면 앵커보다 새 자본이 섞인 행을 화면·측정이 구분할 수 없다.
    total_equity_asof: str = ""     # YYYYMMDD — B/P 분자(자기자본)의 재무상태표 기준일
    shares_asof: str = ""           # YYYYMMDD — 주식수 기준일(발행주식·희석 가중 평균)

    def __post_init__(self) -> None:
        axes = axes_for_market(self.market)
        families = families_for_market(self.market)
        _text(self.symbol, "symbol")
        _optional_text(self.name, "name")
        if self.market == MARKET_KR:
            _text(self.board, "board")          # KR: 보드(KOSPI|KOSDAQ)는 필수
            _optional_text(self.exchange, "exchange")
        else:
            _optional_text(self.board, "board")
            _text(self.exchange, "exchange")    # US: 상장 거래소는 필수
        _optional_text(self.sector, "sector")
        _optional_text(self.sector_code, "sector_code")
        if self.percentile_basis not in ALL_BASES:
            raise CoreScreenError(f"percentile_basis must be one of {list(ALL_BASES)}")
        _non_negative_int(self.sector_group_size, "sector_group_size")
        score = _finite(self.composite_score, "composite_score")
        if not 0.0 <= score <= 100.0:
            raise CoreScreenError("composite_score must be within [0, 100]")
        if set(self.family_scores) != set(families):
            raise CoreScreenError(f"family_scores keys must be exactly {list(families)}")
        for key, value in self.family_scores.items():
            _percentile(value, f"family_scores.{key}")
        if set(self.axis_percentiles) != set(axes):
            raise CoreScreenError(f"axis_percentiles keys must be exactly {list(axes)}")
        for key, value in self.axis_percentiles.items():
            _percentile(value, f"axis_percentiles.{key}")
        if set(self.axis_values) != set(axes):
            raise CoreScreenError(f"axis_values keys must be exactly {list(axes)}")
        for key, value in self.axis_values.items():
            _optional_finite(value, f"axis_values.{key}")
        if self.market_cap_100m is not None:
            _non_negative_int(self.market_cap_100m, "market_cap_100m")
        if self.market_cap_usd is not None and _finite(
            self.market_cap_usd, "market_cap_usd"
        ) < 0:
            raise CoreScreenError("market_cap_usd must be >= 0 when present")
        if self.median_dollar_volume_usd is not None and _finite(
            self.median_dollar_volume_usd, "median_dollar_volume_usd"
        ) < 0:
            raise CoreScreenError("median_dollar_volume_usd must be >= 0 when present")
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
        if self.total_equity_asof:
            _yyyymmdd(self.total_equity_asof, "total_equity_asof")
        if self.shares_asof:
            _yyyymmdd(self.shares_asof, "shares_asof")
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
        """행 dict. **KR 행은 US-1 확장 이전과 byte-identical** 이다 — 시장 축 3필드는 기본값이
        아닐 때만 실린다(KR 스냅샷 2,400행 × 3키를 매일 영구 축적시키지 않기 위함)."""
        payload: dict[str, Any] = {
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
        if self.market != MARKET_KR:
            payload["market"] = self.market
        if self.exchange:
            payload["exchange"] = self.exchange
        if self.market_cap_usd is not None:
            payload["market_cap_usd"] = self.market_cap_usd
        if self.median_dollar_volume_usd is not None:
            payload["median_dollar_volume_usd"] = _round_or_none(
                self.median_dollar_volume_usd, 0
            )
        if self.total_equity_asof:
            payload["total_equity_asof"] = self.total_equity_asof
        if self.shares_asof:
            payload["shares_asof"] = self.shares_asof
        return payload

    @classmethod
    def from_dict(cls, raw: object, *, market: str = MARKET_KR) -> CoreScreenRow:
        """행 dict → 행. ``market`` = 행에 시장 키가 없을 때 쓰는 기본값(스냅샷이 넘긴다).

        구 KR 파일에는 ``market`` 키가 없다 — 기본값 ``KR`` 이 그 파일들을 그대로 읽는다.
        """
        if not isinstance(raw, Mapping):
            raise CoreScreenError("row must be a mapping")
        mcap = raw.get("market_cap_100m")
        row_market = _optional_text(raw.get("market"), "market") or market
        axes = axes_for_market(row_market)
        families = families_for_market(row_market)
        usd_cap = raw.get("market_cap_usd")
        return cls(
            symbol=_text(raw.get("symbol"), "symbol"),
            name=_optional_text(raw.get("name"), "name"),
            board=_optional_text(raw.get("board"), "board"),
            sector=_optional_text(raw.get("sector"), "sector"),
            sector_code=_optional_text(raw.get("sector_code"), "sector_code"),
            percentile_basis=_text(raw.get("percentile_basis"), "percentile_basis"),
            sector_group_size=_non_negative_int(
                raw.get("sector_group_size"), "sector_group_size"
            ),
            composite_score=_finite(raw.get("composite_score"), "composite_score"),
            family_scores=_axis_map(
                raw.get("family_scores"), "family_scores",
                keys=families, validator=_percentile,
            ),
            axis_percentiles=_axis_map(
                raw.get("axis_percentiles"), "axis_percentiles",
                keys=axes, validator=_percentile,
            ),
            axis_values=_axis_map(
                raw.get("axis_values"), "axis_values",
                keys=axes, validator=_optional_finite,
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
            market=row_market,
            exchange=_optional_text(raw.get("exchange"), "exchange"),
            market_cap_usd=(
                None if usd_cap is None else _finite(usd_cap, "market_cap_usd")
            ),
            median_dollar_volume_usd=_optional_finite(
                raw.get("median_dollar_volume_usd"), "median_dollar_volume_usd"
            ),
            total_equity_asof=_optional_text(
                raw.get("total_equity_asof"), "total_equity_asof"
            ),
            shares_asof=_optional_text(raw.get("shares_asof"), "shares_asof"),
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
    # ── 실현 노출(2026-08-23 quant 감사 A4 additive) ────────────────────────────────────
    # ``effective_axis_exposure`` 는 **설계 가중이 전부 살아 있을 때**의 노출이다. 실제 단면에서는
    # family 마다 등재 수가 다르므로(예: 모멘텀은 원장 축적 전 전량 결측) 그 값이 실현 노출과
    # 크게 갈린다 — 설계값만 실으면 "모멘텀 22%"가 실제로는 0% 인 단면을 화면이 22% 로 읽는다.
    # ``realized_axis_exposure`` = 등재 행들의 실제 기여 가중 평균 · ``family_row_counts`` =
    # family 별 실제 등재(비결측) 행 수. 둘 다 비면 직렬화에서 빠진다(구 KR 파일 byte-identical).
    realized_axis_exposure: Mapping[str, float] = field(default_factory=dict)
    family_row_counts: Mapping[str, int] = field(default_factory=dict)

    def __post_init__(self) -> None:
        _text(self.market, "market")
        families = families_for_market(self.market)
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
        if set(self.weights) != set(families):
            raise CoreScreenError(f"weights keys must be exactly {list(families)}")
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
        if self.realized_axis_exposure:
            if set(self.realized_axis_exposure) != set(ALL_EXPOSURES):
                raise CoreScreenError(
                    f"realized_axis_exposure keys must be exactly {list(ALL_EXPOSURES)}"
                )
            for key, value in self.realized_axis_exposure.items():
                if not 0.0 <= _finite(value, f"realized_axis_exposure.{key}") <= 1.0:
                    raise CoreScreenError(f"realized_axis_exposure.{key} must be within [0, 1]")
        unknown_families = set(self.family_row_counts) - set(families)
        if unknown_families:
            raise CoreScreenError(
                f"family_row_counts keys must be within {list(families)} "
                f"(got {sorted(unknown_families)})"
            )
        for family, count in self.family_row_counts.items():
            _non_negative_int(count, f"family_row_counts.{family}")
        for period, count in self.fiscal_vintage_counts.items():
            _text(period, "fiscal_vintage_counts key")
            _non_negative_int(count, f"fiscal_vintage_counts.{period}")
        _reasons(self.notes, "notes")
        scores = [row.composite_score for row in self.rows]
        if any(a < b for a, b in pairwise(scores)):
            raise CoreScreenError("rows must be sorted by composite_score descending")
        if len({row.symbol for row in self.rows}) != len(self.rows):
            raise CoreScreenError("rows must not repeat a symbol")
        # 시장이 어긋난 행은 축 이름표가 다르므로 조용히 섞이면 판독 불가 파일이 된다.
        mismatched = {row.market for row in self.rows} - {self.market}
        if mismatched:
            raise CoreScreenError(
                f"rows must all carry market {self.market!r} (got {sorted(mismatched)})"
            )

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
        payload: dict[str, Any] = {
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
        if self.realized_axis_exposure:
            payload["realized_axis_exposure"] = {
                k: round(v, 6) for k, v in self.realized_axis_exposure.items()
            }
        if self.family_row_counts:
            payload["family_row_counts"] = dict(sorted(self.family_row_counts.items()))
        return payload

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
        market = _text(raw.get("market"), "market")
        return cls(
            market=market,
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
            rows=tuple(CoreScreenRow.from_dict(row, market=market) for row in rows_raw),
            exclusions=tuple(
                CoreScreenExclusion.from_dict(item) for item in exclusions_raw
            ),
            notes=_reasons(raw.get("notes"), "notes"),
            realized_axis_exposure={
                str(k): _finite(v, f"realized_axis_exposure.{k}")
                for k, v in (raw.get("realized_axis_exposure") or {}).items()
            },
            family_row_counts={
                str(k): _non_negative_int(v, f"family_row_counts.{k}")
                for k, v in (raw.get("family_row_counts") or {}).items()
            },
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 영속 — 분석 lake (판독은 부재/손상을 구분한다)
# ══════════════════════════════════════════════════════════════════════════════════════
#
# 2026-10-04(CLEAN-5)부터 스냅샷은 거래일별 JSON 파일(``<observe>/core_screen/<M>_<date>.json``, KR 2.5MB ·
# US 4.7MB)이 아니라 분석 lake 의 두 데이터셋이다(Rust ``stock_analysis::core_screen``, ``stockcore.core_screen_*``):
# ``core_screen``(머리 1행/거래일 — 스칼라는 열, 작은 맵·제외 목록은 JSON 텍스트) + ``core_screen_rows``(랭킹 행 —
# 전 필드가 열, 그 거래일 파티션을 통째로 교체). 두 커밋은 문서 sha256 으로 묶여, 둘째 커밋이 안 된 반쪽
# 스크린은 UNREADABLE 이다. 판독은 ``to_dict()`` 와 같은 문서를 되돌려 :meth:`CoreScreenSnapshot.from_dict` 를
# 그대로 탄다. 남은 옛 파일의 이관 = ``scripts/ops/migrate_core_screens.py``(기본 dry-run).


@dataclass(frozen=True)
class CoreScreenRead:
    """스크린 판독 결과 — 부재(MISSING)와 손상(UNREADABLE)을 절대 섞지 않는다.

    ``path`` = 판독 위치(lake 위치 표기 ``<analysis root>/core_screen market=<M> date=<D>`` 또는 옛 파일 경로).
    """

    status: str
    path: Path | str
    snapshot: CoreScreenSnapshot | None = None
    error: str = ""

    @property
    def present(self) -> bool:
        return self.status == CORE_SCREEN_PRESENT and self.snapshot is not None


def core_screen_lake_root(observe_dir: str | Path | None = None) -> Path:
    """스크린이 사는 분석 lake 루트. ``<data>/observe`` → ``<data>/lake/analysis`` 이고, 미장 관측 루트
    ``<data>/us/observe`` 도 **같은** ``<data>/lake/analysis`` 다(시장은 파티션 ``market=<M>`` 이 가른다).
    그 밖의 관측 폴더(테스트·도구)는 자기 안에 ``lake/analysis`` 를 둔다(:func:`analysis_lake_dir` 규약)."""
    base = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    if base.name == Path(DATA_OBSERVE_DIR).name and base.parent.name == "us":
        return base.parent.parent / "lake" / "analysis"
    return analysis_lake_dir(base)


def core_screen_locator(root: str | Path, market: str, trading_date: str) -> str:
    """한 스크린의 lake 위치 표기(로그·등록부 ``snapshot_file`` 에 남기는 문자열)."""
    return f"{root}/core_screen market={market} date={trading_date}"


def _root(observe_dir: str | Path | None, analysis_root: str | Path | None) -> Path:
    return Path(analysis_root) if analysis_root is not None else core_screen_lake_root(observe_dir)


def save_core_screen_snapshot(
    snapshot: CoreScreenSnapshot,
    *,
    observe_dir: str | Path | None = None,
    analysis_root: str | Path | None = None,
) -> str:
    """스냅샷 → 분석 lake(랭킹 행 파티션 교체 뒤 머리 upsert) → 위치 표기. 같은 거래일 재실행은 그날을 바꾼다."""
    import json

    import stockcore

    root = _root(observe_dir, analysis_root)
    stockcore.core_screen_put(str(root), json.dumps(snapshot.to_dict(), ensure_ascii=False))
    return core_screen_locator(root, snapshot.market, snapshot.trading_date)


def read_core_screen(
    market: str,
    trading_date: str,
    *,
    observe_dir: str | Path | None = None,
    analysis_root: str | Path | None = None,
) -> CoreScreenRead:
    """한 시장·거래일(``YYYY-MM-DD``) 판독. raise 하지 않는다(부재/손상은 status 로 말한다)."""
    import json

    import stockcore

    root = _root(observe_dir, analysis_root)
    where = core_screen_locator(root, market, trading_date)
    try:
        text = stockcore.core_screen_get(str(root), market, trading_date)
    except (RuntimeError, ValueError, OSError) as exc:
        return CoreScreenRead(
            status=CORE_SCREEN_UNREADABLE, path=where,
            error=f"core 스크린 판독 불가({where}): {exc}",
        )
    if text is None:
        return CoreScreenRead(status=CORE_SCREEN_MISSING, path=where)
    try:
        snapshot = CoreScreenSnapshot.from_dict(json.loads(text))
    except (CoreScreenError, ValueError) as exc:
        return CoreScreenRead(
            status=CORE_SCREEN_UNREADABLE, path=where,
            error=f"core 스크린 스냅샷 계약 위반({where}): {exc}",
        )
    return CoreScreenRead(status=CORE_SCREEN_PRESENT, path=where, snapshot=snapshot)


def core_screen_dates(
    observe_dir: str | Path | None = None,
    *,
    market: str = "KR",
    analysis_root: str | Path | None = None,
) -> list[str]:
    """저장된 등재일(``YYYY-MM-DD``, 오름차순). lake 를 읽지 못하면 예외(빈 목록으로 위장하지 않는다)."""
    import stockcore

    return list(stockcore.core_screen_dates(str(_root(observe_dir, analysis_root)), market))


def iter_core_screens(
    observe_dir: str | Path | None = None,
    *,
    market: str = "KR",
    analysis_root: str | Path | None = None,
) -> list[CoreScreenRead]:
    """저장된 전 등재일 판독(오름차순) — 한 날이 손상이어도 나머지는 읽고 그 날은 UNREADABLE 로 남는다."""
    return [
        read_core_screen(market, day, observe_dir=observe_dir, analysis_root=analysis_root)
        for day in core_screen_dates(observe_dir, market=market, analysis_root=analysis_root)
    ]


def load_latest_core_screen(
    observe_dir: str | Path | None = None,
    *,
    market: str = "KR",
    analysis_root: str | Path | None = None,
) -> CoreScreenRead:
    """최신 등재일 스냅샷 판독. 하나도 없으면 MISSING(빈 스냅샷으로 위장하지 않는다)."""
    root = _root(observe_dir, analysis_root)
    try:
        days = core_screen_dates(market=market, analysis_root=root)
    except (RuntimeError, ValueError, OSError) as exc:
        return CoreScreenRead(
            status=CORE_SCREEN_UNREADABLE, path=f"{root}/core_screen market={market}",
            error=f"core 스크린 목록 판독 불가: {exc}",
        )
    if not days:
        return CoreScreenRead(status=CORE_SCREEN_MISSING, path=f"{root}/core_screen market={market}")
    return read_core_screen(market, days[-1], analysis_root=root)


def read_core_screen_snapshot(path: str | Path) -> CoreScreenRead:
    """**옛 파일**(2026-10-04 전 ``core_screen/<M>_<date>.json``) 한 개 판독 — 이관 도구 전용.

    유효 경로에 대해 raise 하지 않는다(부재/손상은 status 로 말한다).
    """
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


__all__ = [
    "ALL_AXES",
    "ALL_BASES",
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
    "BASIS_SECTOR_WITH_MARKET_FALLBACK",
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
    "FLAG_BP_EQUITY_NEWER",
    "FLAG_CONSOLIDATED_SCALE",
    "FLAG_STALE_FISCAL",
    "FLAG_THIN_LIQUIDITY",
    "FLAG_TTM_INCOMPLETE",
    "MARKET_KR",
    "MARKET_US",
    "MOMENTUM_AXES",
    "QUALITY_AXES",
    "US_ALL_AXES",
    "US_ALL_FAMILIES",
    "US_AXIS_BOOK_TO_PRICE",
    "US_AXIS_EARNINGS_YIELD",
    "US_AXIS_GROSS_PROFIT_TO_ASSETS",
    "US_AXIS_MOMENTUM",
    "US_AXIS_OPERATING_CASH_FLOW_TO_ASSETS",
    "US_FAMILY_QUALITY",
    "US_MOMENTUM_AXES",
    "US_QUALITY_AXES",
    "US_VALUE_AXES",
    "VALUE_AXES",
    "CoreScreenError",
    "CoreScreenExclusion",
    "CoreScreenRead",
    "CoreScreenRow",
    "CoreScreenSnapshot",
    "axes_for_market",
    "core_screen_dates",
    "core_screen_lake_root",
    "core_screen_locator",
    "families_for_market",
    "iter_core_screens",
    "load_latest_core_screen",
    "read_core_screen",
    "read_core_screen_snapshot",
    "save_core_screen_snapshot",
]
