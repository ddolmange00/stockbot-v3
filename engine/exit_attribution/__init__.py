"""flow/10 exit_attribution — 수익 학습 루프 (청산 → attribution → 04 랭킹 환류).

순수 레이어(이 패키지):
  - :func:`map_exit_reason` — position_manager 실 reason 문자열 → :class:`ExitReason`/tier (순수·테스트핀).
  - :func:`build_closed_trades` — TradeEvent 원장 → ClosedTrade[] (순수·멱등·OPEN 제외·페어링).

order-path 배선(order_loop 4-phase 가산 emit = sink)은 별도 attended slice. 이 패키지는 order_loop
무접촉(byte-identity)·순수·단위테스트 가능. 스키마 컨테이너 = ``engine.shared.contracts.trade_journal``.
"""

from __future__ import annotations

from engine.exit_attribution.closed_trade_builder import build_closed_trades
from engine.exit_attribution.exit_reason_map import ExitClassification, map_exit_reason
from engine.exit_attribution.journal_writer import TRADE_EVENTS_LOG, TradeJournalWriter

__all__ = [
    "TRADE_EVENTS_LOG",
    "ExitClassification",
    "TradeJournalWriter",
    "build_closed_trades",
    "map_exit_reason",
]
