"""flow/10 exit_attribution — 수익 학습 루프 (청산 → attribution → 04 랭킹 환류).

순수 레이어(이 패키지):
  - :func:`map_exit_reason` — position_manager 실 reason 문자열 → :class:`ExitReason`/tier (순수·테스트핀).
  - :func:`build_closed_trades` — TradeEvent 원장 → ClosedTrade[] (순수·멱등·OPEN 제외·페어링).
  - :func:`build_cohort_report` / :func:`read_trade_events` — trade_events → setup별 net-R 코호트
    측정 리포트 (flow/10 D3·prior-first: 이론 prior 를 shadow 성과로 조정하는 입력).

order-path 배선(order_loop 4-phase 가산 emit = sink)은 별도 attended slice. 이 패키지는 order_loop
무접촉(byte-identity)·순수·단위테스트 가능. 스키마 컨테이너 = ``trade.shared.contracts.trade_journal``.
"""

from __future__ import annotations

from stockbot.learning.exit_attribution.closed_trade_builder import build_closed_trades
from stockbot.learning.exit_attribution.cohort_report import (
    COHORT_REPORT_VERSION,
    build_cohort_report,
    read_trade_events,
    read_trade_events_span,
    trade_event_partition_paths,
)
from stockbot.learning.exit_attribution.exit_reason_map import ExitClassification, map_exit_reason
from stockbot.learning.exit_attribution.journal_writer import (
    TRADE_EVENTS_GLOB,
    TRADE_EVENTS_LOG,
    TRADE_EVENTS_STEM,
    TradeJournalWriter,
    trade_events_filename,
)

__all__ = [
    "COHORT_REPORT_VERSION",
    "TRADE_EVENTS_GLOB",
    "TRADE_EVENTS_LOG",
    "TRADE_EVENTS_STEM",
    "ExitClassification",
    "TradeJournalWriter",
    "build_closed_trades",
    "build_cohort_report",
    "map_exit_reason",
    "read_trade_events",
    "read_trade_events_span",
    "trade_event_partition_paths",
    "trade_events_filename",
]
