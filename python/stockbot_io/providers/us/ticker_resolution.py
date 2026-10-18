"""US 기업행위 원천의 티커 → 영구 id 판정 — **사건 날짜**에 먼저, 안 되면 **받은 순간**에(`plan/DAT.md` DAT-13).

Tiingo(`tiingo_actions`)가 쓰는 규칙이다 — Massive 수집기(2026-10-18 에 멈춤, 저장 행은 남는다)도 같은 규칙으로 판정했다:

* 사건 날짜(효력일·배당락일)의 정오(미 동부)에 symbol master 로 판정한다.
* US master 의 이력은 bootstrap(2026-10-02) 부터라 과거 날짜는 ``UNKNOWN`` 이다 — 그때만 받은 순간으로 다시 판정하고, 그렇게
  붙인 행은 호출자가 ``DEGRADED`` + payload ``resolved_at = "RECEIPT"`` 로 표시한다(티커 재사용이면 다른 증권일 수 있다).
* 그래도 판정 못 한 티커는 행 없음 + 건수(호출자 몫).
* 두 원천 모두 과거 행에 **오늘의** 티커를 찍는다(DAT-30 실측 10-07 — Tiingo: Barrick 의 2010 배당이 ``B``(그때는 Barnes
  Group 의 티커), Massive: BNY 의 2024 배당이 ``BNY``(그때 ``BK``)). 그래서 호출자는 받은 순간으로도 **항상** 판정하고, 사건
  날짜의 판정이 다른 증권을 가리키면(원장에 이력이 들어간 뒤의 재사용 티커) 받은 순간 쪽을 쓴다(``RECEIPT`` + ``DEGRADED``,
  건수 ``receipt_over_event``). 둘이 같거나 한쪽만 판정되면 예전과 같다.

판단 권한 0.
"""

from __future__ import annotations

from datetime import datetime
from zoneinfo import ZoneInfo

import stockcore

ET = ZoneInfo("America/New_York")


def event_instant(day: str) -> int:
    """사건 날짜의 정오(미 동부) — 그날의 티커 판정 시각."""
    local = datetime.fromisoformat(day).replace(hour=12, tzinfo=ET)
    return int(local.timestamp()) * 1_000_000_000


class TickerResolver:
    """symbol master 하나(``None`` = 판정 없음 — dry-run)."""

    def __init__(self, symbol_master: str | None, symbol_provider: str = "kis") -> None:
        self.symbol_master = symbol_master
        self.symbol_provider = symbol_provider

    def batch(self, symbols: list[str], at_ns: int) -> dict[str, str]:
        if not self.symbol_master or not symbols:
            return {}
        verdicts = stockcore.symbol_resolve(
            self.symbol_master, "US", symbols, provider=self.symbol_provider, at_ns=at_ns
        )
        if len(verdicts) != len(symbols):
            raise RuntimeError("symbol_resolve 가 요청과 다른 개수를 돌려줬다")
        out = {}
        for symbol, verdict in zip(symbols, verdicts, strict=True):
            instrument = verdict.get("instrument_id")
            if verdict.get("status") == "RESOLVED" and isinstance(instrument, str):
                if not instrument.startswith("US-"):
                    raise ValueError("symbol master 가 canonical US id 가 아닌 값을 돌려줬다")
                out[symbol] = instrument
        return out

    def by_day(self, pairs: set[tuple[str, str]]) -> dict[tuple[str, str], str]:
        """``{(사건 날짜, 티커)}`` → 영구 id(판정된 것만)."""
        grouped: dict[str, list[str]] = {}
        for day, ticker in pairs:
            grouped.setdefault(day, []).append(ticker)
        out: dict[tuple[str, str], str] = {}
        for day in sorted(grouped):
            tickers = sorted(set(grouped[day]))
            for ticker, instrument in self.batch(tickers, event_instant(day)).items():
                out[(day, ticker)] = instrument
        return out

    def by_instant(self, pairs: set[tuple[int, str]]) -> dict[tuple[int, str], str]:
        """``{(받은 순간 ns, 티커)}`` → 영구 id(판정된 것만)."""
        grouped: dict[int, list[str]] = {}
        for at_ns, ticker in pairs:
            grouped.setdefault(at_ns, []).append(ticker)
        out: dict[tuple[int, str], str] = {}
        for at_ns in sorted(grouped):
            tickers = sorted(set(grouped[at_ns]))
            for ticker, instrument in self.batch(tickers, at_ns).items():
                out[(at_ns, ticker)] = instrument
        return out


__all__ = ["ET", "TickerResolver", "event_instant"]
