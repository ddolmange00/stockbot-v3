"""시총 universe 빌더 — KR 종목 universe 의 진입점 (Phase 1-B L1).

설계서 §1 펀넬 L1: Universe → DataQualityGate → ... 의 **Universe 단계 데이터 소스**.
시총·거래대금·가격으로 "후보가 될 자격"만 본다(품질·매력도 판단 금지, §0 책임경계 A).

데이터: pykrx `get_market_cap_by_ticker(date, market)`. 컬럼은 라이브 실측 확정
(2026-05-31 authed probe):
    ['종가', '시가총액', '거래량', '거래대금', '상장주식수']   index=티커(6자리)
→ 종가=close, 시가총액=market_cap_krw, 거래대금=turnover_krw, 거래량=volume,
  상장주식수=shares.

이 모듈은 KR universe 임계값·predicate 의 **단일 소스**다 — universe_filter.py(주입된
BarData post-indicator 필터)도 여기 `passes_kr_universe` 를 재사용(중복 로직 금지, 원칙 D).
"""
from __future__ import annotations

import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import Any

# KR universe 임계값 — V2 kr_universe_selector 정렬. **단일 소스**(universe_filter 도 import).
KR_MIN_MARKET_CAP_KRW = 100_000_000_000  # 1000억 KRW
KR_MIN_TURNOVER_KRW = 5_000_000_000  # 50억 KRW 일거래대금
KR_MIN_PRICE = 500  # 500 KRW
KR_MAX_PRICE = 500_000  # 50만 KRW

# 측정-전용(M-INTAKE) 소형주 하한 — 거래 universe(위)와 별개·trade-inert. **단일 소스**: scan_runner의
# WATCH_UNIVERSE가 인라인 매직 대신 이 상수를 참조(P3-4). 거래 하한은 절대 안 낮추고 측정 펀넬만 넓힌다.
KR_MEASUREMENT_MIN_MARKET_CAP_KRW = 30_000_000_000  # 300억 KRW
KR_MEASUREMENT_MIN_TURNOVER_KRW = 1_000_000_000  # 10억 KRW

# 라이브 실측 컬럼명(2026-05-31 authed probe). 추정 아님.
_COL_CLOSE = "종가"
_COL_MCAP = "시가총액"
_COL_TURNOVER = "거래대금"
_COL_VOLUME = "거래량"
_COL_SHARES = "상장주식수"


class KrxUniverseParseError(RuntimeError):
    """KRX 시총 프레임 스키마 깨짐 — 컬럼 부재 등. fail-loud."""


@dataclass(frozen=True)
class UniverseRow:
    """universe 후보 1종목(지표 계산 전 경량). 결손은 NaN(필터가 honest 제외)."""

    ticker: str
    close: float
    market_cap_krw: float
    turnover_krw: float
    volume: float = math.nan
    shares: float = math.nan


@dataclass(frozen=True)
class UniverseParams:
    """universe 필터 임계값 — KR 기본값(단일 소스 상수)."""

    min_market_cap: float = KR_MIN_MARKET_CAP_KRW
    min_turnover: float = KR_MIN_TURNOVER_KRW
    min_price: float = KR_MIN_PRICE
    max_price: float = KR_MAX_PRICE

    def __post_init__(self) -> None:
        # P3-4: env-tunable이므로 boot에서 범위검증한다(기본값은 통과). 하한은 finite >=0, max_price는
        # finite이고 min_price 초과여야 한다(역전이면 가격 밴드 공집합 → universe 0종목).
        for _name, _val in (
            ("min_market_cap", self.min_market_cap),
            ("min_turnover", self.min_turnover),
            ("min_price", self.min_price),
        ):
            if not (math.isfinite(_val) and _val >= 0):
                raise ValueError(f"UniverseParams.{_name} must be a finite number >= 0, got {_val!r}")
        if not (math.isfinite(self.max_price) and self.max_price > self.min_price):
            raise ValueError(
                f"UniverseParams.max_price must be finite and > min_price "
                f"({self.min_price}), got {self.max_price!r}"
            )


def _finite(x: object) -> bool:
    return isinstance(x, (int, float)) and math.isfinite(x)


def _to_float(v: Any) -> float:
    try:
        return float(v)
    except (TypeError, ValueError):
        return math.nan


def passes_kr_universe(
    *,
    market_cap_krw: float,
    close: float,
    turnover_krw: float,
    min_market_cap: float = KR_MIN_MARKET_CAP_KRW,
    min_turnover: float = KR_MIN_TURNOVER_KRW,
    min_price: float = KR_MIN_PRICE,
    max_price: float = KR_MAX_PRICE,
) -> bool:
    """KR universe 통과 predicate(단일 소스). 비유한 값은 제외(honest, 날조 아님).

    universe_filter.py(BarData) 와 krx_universe(UniverseRow) 가 공유 — 중복 로직 금지.
    """
    return (
        _finite(market_cap_krw)
        and market_cap_krw >= min_market_cap
        and _finite(turnover_krw)
        and turnover_krw >= min_turnover
        and _finite(close)
        and min_price <= close <= max_price
    )


def filter_universe_rows(
    rows: Sequence[UniverseRow], params: UniverseParams | None = None
) -> list[UniverseRow]:
    """시총/거래대금/가격 임계값을 통과하는 행만(비유한·미달은 제외)."""
    p = params or UniverseParams()
    return [
        r
        for r in rows
        if passes_kr_universe(
            market_cap_krw=r.market_cap_krw,
            close=r.close,
            turnover_krw=r.turnover_krw,
            min_market_cap=p.min_market_cap,
            min_turnover=p.min_turnover,
            min_price=p.min_price,
            max_price=p.max_price,
        )
    ]


def parse_market_cap_frame(df: Any) -> list[UniverseRow]:
    """pykrx 시총 DataFrame → UniverseRow 리스트(index=티커).

    필수 컬럼: 종가/시가총액/거래대금/거래량/상장주식수. 부재 → KrxUniverseParseError.
    빈 프레임 → []. 결손 셀은 NaN 보존(필터가 제외, 날조 금지).
    """
    if getattr(df, "empty", False):
        return []

    columns = list(getattr(df, "columns", []))
    required = (_COL_CLOSE, _COL_MCAP, _COL_TURNOVER, _COL_VOLUME, _COL_SHARES)
    missing = [c for c in required if c not in columns]
    if missing:
        raise KrxUniverseParseError(
            f"KRX market-cap frame missing required column(s) {missing}; "
            f"got columns {columns}"
        )

    close_s = df[_COL_CLOSE]
    mcap_s = df[_COL_MCAP]
    turnover_s = df[_COL_TURNOVER]
    volume_s = df[_COL_VOLUME]
    shares_s = df[_COL_SHARES]

    out: list[UniverseRow] = []
    for ticker in df.index:
        out.append(
            UniverseRow(
                ticker=str(ticker).strip(),
                close=_to_float(close_s[ticker]),
                market_cap_krw=_to_float(mcap_s[ticker]),
                turnover_krw=_to_float(turnover_s[ticker]),
                volume=_to_float(volume_s[ticker]),
                shares=_to_float(shares_s[ticker]),
            )
        )
    return out


def fetch_universe(
    date: str,
    market: str = "KOSPI",
    fetch_fn: Callable[[str, str], Any] | None = None,
) -> list[UniverseRow]:
    """라이브 시총 테이블 fetch → UniverseRow 리스트(미필터).

    date = YYYYMMDD, market ∈ {KOSPI, KOSDAQ, ...}. authed KRX 세션 선행 필요
    (krx_session.authenticate_krx). fetch_fn 주입 시 pykrx 우회(테스트). 기본 = pykrx
    get_market_cap_by_ticker(date, market).
    """
    if fetch_fn is None:
        from pykrx import stock

        fetch_fn = stock.get_market_cap_by_ticker

    df = fetch_fn(date, market)
    return parse_market_cap_frame(df)


__all__ = [
    "KR_MAX_PRICE",
    "KR_MIN_MARKET_CAP_KRW",
    "KR_MIN_PRICE",
    "KR_MIN_TURNOVER_KRW",
    "KrxUniverseParseError",
    "UniverseParams",
    "UniverseRow",
    "fetch_universe",
    "filter_universe_rows",
    "parse_market_cap_frame",
    "passes_kr_universe",
]
