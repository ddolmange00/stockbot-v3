"""KRX 공매도 잔고 → ShortBalanceDay 어댑터 (Phase 1-B P2).

데이터: pykrx `get_shorting_balance_by_date(fromdate, todate, ticker)`. 컬럼은 라이브
실측 확정(2026-05-31 authed probe):
    ['공매도잔고', '상장주식수', '공매도금액', '시가총액', '비중']   index=날짜(오름차순)
→ 비중 = short_ratio_pct(공매도잔고/상장주식수, % 단위), 공매도잔고 = balance_qty.

설계(코드베이스 패턴): 순수 파서 + thin 라이브 래퍼 분리(kis_supply_short_providers 동형).
fail-loud: 필수 컬럼 부재 → KrxShortParseError(조용한 0 금지=V2 필드명 사고 방지).
빈 프레임 → []. NaN 비중은 통과(short_interest 가 honest-None 처리).
"""
from __future__ import annotations

import math
from collections.abc import Callable
from typing import Any

from trade.strategy.signals.flow_signals.short_interest import ShortBalanceDay

# 라이브 실측 컬럼명(2026-05-31 authed probe). 추정 아님.
_COL_RATIO = "비중"
_COL_BALANCE = "공매도잔고"


class KrxShortParseError(RuntimeError):
    """KRX 공매도 잔고 프레임 스키마 깨짐 — 컬럼 부재 등. fail-loud."""


def _to_date_str(idx_value: Any) -> str:
    if hasattr(idx_value, "strftime"):
        return idx_value.strftime("%Y%m%d")
    s = str(idx_value).strip()
    digits = "".join(ch for ch in s if ch.isdigit())
    if len(digits) >= 8:
        return digits[:8]
    raise KrxShortParseError(f"unparseable date index value: {idx_value!r}")


def _to_float(v: Any) -> float:
    try:
        return float(v)
    except (TypeError, ValueError):
        return math.nan


def parse_short_balance_frame(df: Any) -> list[ShortBalanceDay]:
    """pykrx 공매도 잔고 DataFrame → ShortBalanceDay 리스트(날짜 오름차순).

    필수 컬럼: '비중', '공매도잔고'. 부재 → KrxShortParseError.
    빈 프레임 → []. 미정렬 index 는 오름차순 정렬(short_interest 계약 보장).
    """
    if getattr(df, "empty", False):
        return []

    columns = list(getattr(df, "columns", []))
    missing = [c for c in (_COL_RATIO, _COL_BALANCE) if c not in columns]
    if missing:
        raise KrxShortParseError(
            f"KRX short-balance frame missing required column(s) {missing}; "
            f"got columns {columns}"
        )

    df_sorted = df.sort_index()
    ratio_series = df_sorted[_COL_RATIO]
    balance_series = df_sorted[_COL_BALANCE]

    out: list[ShortBalanceDay] = []
    for idx_value in df_sorted.index:
        out.append(
            ShortBalanceDay(
                date=_to_date_str(idx_value),
                short_ratio_pct=_to_float(ratio_series[idx_value]),
                balance_qty=_to_float(balance_series[idx_value]),
            )
        )
    return out


def fetch_short_balance(
    ticker: str,
    fromdate: str,
    todate: str,
    fetch_fn: Callable[[str, str, str], Any] | None = None,
) -> list[ShortBalanceDay]:
    """라이브 공매도 잔고 fetch → ShortBalanceDay 리스트.

    fromdate/todate = YYYYMMDD. authed KRX 세션 선행 필요(krx_session.authenticate_krx).
    fetch_fn 주입 시 pykrx 우회(테스트). 기본 = pykrx
    get_shorting_balance_by_date(fromdate, todate, ticker).
    """
    if fetch_fn is None:
        from pykrx import stock

        fetch_fn = stock.get_shorting_balance_by_date

    df = fetch_fn(fromdate, todate, ticker)
    return parse_short_balance_frame(df)


__all__ = [
    "KrxShortParseError",
    "fetch_short_balance",
    "parse_short_balance_frame",
]
