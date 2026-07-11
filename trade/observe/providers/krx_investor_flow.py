"""KRX 투자자별 순매수 → InvestorFlowDay 어댑터 (Phase 1-B P2).

데이터: pykrx `get_market_trading_value_by_date(fromdate, todate, ticker)` —
종목·일자별 투자자 **순매수 거래대금(KRW, 부호有)**. 컬럼은 라이브 실측 확정
(2026-05-31, authed 세션):
    ['기관합계', '기타법인', '개인', '외국인합계', '전체']   index=날짜(오름차순)
→ 외국인합계 = foreign_net, 기관합계 = inst_net (동일 단위 KRW). supply_flow 의
InvestorFlowDay 계약 그대로.

설계(코드베이스 패턴): **순수 파서 + thin 라이브 래퍼** 분리(kis_order_records 동형).
파서는 주입 DataFrame 으로 휴장·무네트워크 테스트 가능. 래퍼만 pykrx 호출(네트워크).

honest/fail-loud: 필수 컬럼 부재 = 스키마 깨짐 → KrxFlowParseError(조용한 0 금지=V2
필드명 사고 방지). 빈 프레임 = [](정상, supply_flow 가 빈 streak 처리). 단일 NaN 값은
통과(supply_flow `_net` 가 0=보수적 단절 처리, 날조 안 함).
"""
from __future__ import annotations

import math
from collections.abc import Callable
from typing import Any

from trade.strategy.signals.flow_signals.supply_flow import InvestorFlowDay

# 라이브 실측 컬럼명(2026-05-31 authed probe). 추정 아님.
_COL_FOREIGN = "외국인합계"
_COL_INST = "기관합계"


class KrxFlowParseError(RuntimeError):
    """KRX 투자자 순매수 프레임 스키마 깨짐 — 컬럼 부재 등. fail-loud."""


def _to_date_str(idx_value: Any) -> str:
    """index 값(Timestamp 또는 str)을 YYYYMMDD 로. 둘 다 안전 처리."""
    if hasattr(idx_value, "strftime"):
        return idx_value.strftime("%Y%m%d")
    s = str(idx_value).strip()
    # '2025-05-23' / '2025-05-23 00:00:00' → 숫자만 앞 8자리
    digits = "".join(ch for ch in s if ch.isdigit())
    if len(digits) >= 8:
        return digits[:8]
    raise KrxFlowParseError(f"unparseable date index value: {idx_value!r}")


def _to_float(v: Any) -> float:
    try:
        return float(v)
    except (TypeError, ValueError):
        return math.nan


def parse_investor_flow_frame(df: Any) -> list[InvestorFlowDay]:
    """pykrx 투자자 순매수 DataFrame → InvestorFlowDay 리스트(날짜 오름차순).

    필수 컬럼: '외국인합계', '기관합계'. 부재 → KrxFlowParseError.
    빈 프레임 → []. index 가 정렬돼 있지 않아도 오름차순 정렬(supply_flow 계약 보장).
    """
    # 빈 프레임(컬럼조차 없을 수 있음) → 정상 빈 결과
    if getattr(df, "empty", False):
        return []

    columns = list(getattr(df, "columns", []))
    missing = [c for c in (_COL_FOREIGN, _COL_INST) if c not in columns]
    if missing:
        raise KrxFlowParseError(
            f"KRX investor-flow frame missing required column(s) {missing}; "
            f"got columns {columns}"
        )

    # 오름차순(오래된→최신) 보장 — supply_flow 의 trailing streak 계약.
    df_sorted = df.sort_index()

    out: list[InvestorFlowDay] = []
    foreign_series = df_sorted[_COL_FOREIGN]
    inst_series = df_sorted[_COL_INST]
    for idx_value in df_sorted.index:
        out.append(
            InvestorFlowDay(
                date=_to_date_str(idx_value),
                foreign_net=_to_float(foreign_series[idx_value]),
                inst_net=_to_float(inst_series[idx_value]),
            )
        )
    return out


def fetch_investor_flow(
    ticker: str,
    fromdate: str,
    todate: str,
    fetch_fn: Callable[[str, str, str], Any] | None = None,
) -> list[InvestorFlowDay]:
    """라이브 투자자 순매수 fetch → InvestorFlowDay 리스트.

    fromdate/todate = YYYYMMDD. authed KRX 세션 선행 필요(krx_session.authenticate_krx).
    fetch_fn 주입 시 pykrx 우회(테스트). 기본 = pykrx
    get_market_trading_value_by_date(fromdate, todate, ticker).

    네트워크/인증 실패로 pykrx 가 빈 프레임을 반환하면 [](honest, 무날조).
    """
    if fetch_fn is None:
        from pykrx import stock

        fetch_fn = stock.get_market_trading_value_by_date

    df = fetch_fn(fromdate, todate, ticker)
    return parse_investor_flow_frame(df)


__all__ = [
    "KrxFlowParseError",
    "fetch_investor_flow",
    "parse_investor_flow_frame",
]
