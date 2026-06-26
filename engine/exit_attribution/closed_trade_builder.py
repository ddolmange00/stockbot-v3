"""TradeEvent 원장 → ClosedTrade[] 조립 (순수·멱등·flow/10 §5).

append-only ``trade_events.jsonl`` 의 이벤트들을 1 logical trade = 1 :class:`ClosedTrade` 행으로 페어링.
order_loop 무접촉(이 함수는 offline/batch 분석기). 출력 ClosedTrade[] → ``build_cohort_stats``(④) → 04 환류.

계약(payload = 해당 record 의 ``to_dict()`` — sink/builder 공유):
  - ENTRY_SNAPSHOT  → ``EntrySnapshot.from_dict(payload)``  (1 trade 의 진입 동결, 필수)
  - FILL / PARTIAL_FILL → ``TradeFill.from_dict(payload)``   (부분체결 이력)
  - TRADE_CLOSED    → ``ClosedOutcome.from_dict(payload)``   (완전 청산 — 없으면 status=OPEN)
  - STOP_MOVED / EXIT_SIGNAL / ORDER_* → round-trip 조립엔 미사용(경로 분석용으로 원장에 보존).

불변식:
  - **멱등**: 같은 ``event_id`` 재수신 = no-op(첫 occurrence 채택). research §5.1.
  - **정정**: ``correction_of`` 가 가리키는 event 는 superseded(제외).
  - **OPEN 포함·라벨**: TRADE_CLOSED 없는 trade 는 status=OPEN(outcome=None)으로 포함 → cohort(④)가
    ``alpha_eligible`` 로 제외(round-trip 오염 차단, research §7-2). 여기서 버리지 않는다(미청산 관측 보존).
  - **honest skip**: ENTRY_SNAPSHOT 없는 trade_id(진입 동결 불가)·malformed entry payload 는 조립 불가 →
    경고 로그 후 skip(날조 금지). 전체 배치를 죽이지 않는다(per-trade 격리).
"""

from __future__ import annotations

import logging
from collections.abc import Iterable

from engine.shared.contracts.trade_journal import (
    ClosedOutcome,
    ClosedTrade,
    EntrySnapshot,
    TradeEvent,
    TradeEventType,
    TradeFill,
    TradeStatus,
)

logger = logging.getLogger(__name__)

_FILL_TYPES = frozenset({TradeEventType.FILL, TradeEventType.PARTIAL_FILL})


def build_closed_trades(events: Iterable[TradeEvent]) -> list[ClosedTrade]:
    """TradeEvent 원장 → ClosedTrade[] (멱등·페어링·OPEN 포함·malformed honest-skip).

    출력은 (entry_decision_ts, trade_id) 오름차순(결정론). 같은 입력 = 같은 출력.
    """
    # 1) 멱등 dedup: 같은 event_id 첫 occurrence만(재수신/재시작 no-op). 입력 순서 보존.
    deduped: dict[str, TradeEvent] = {}
    for ev in events:
        if ev.event_id not in deduped:
            deduped[ev.event_id] = ev

    # 2) 정정 supersede: 다른 이벤트가 correction_of 로 가리키는 event_id 는 제외.
    superseded: set[str] = {
        ev.correction_of for ev in deduped.values() if ev.correction_of is not None
    }

    # 3) trade_id 그룹 (입력/dedup 순서 보존 → fills 순서 안정).
    groups: dict[str, list[TradeEvent]] = {}
    for ev in deduped.values():
        if ev.event_id in superseded:
            continue
        groups.setdefault(ev.trade_id, []).append(ev)

    trades: list[ClosedTrade] = []
    for trade_id, evs in groups.items():
        trade = _assemble_one(trade_id, evs)
        if trade is not None:
            trades.append(trade)

    trades.sort(key=lambda t: (t.entry.entry_decision_ts, t.entry.trade_id))
    return trades


def _assemble_one(trade_id: str, evs: list[TradeEvent]) -> ClosedTrade | None:
    """한 trade_id 의 이벤트들 → ClosedTrade. 진입 동결 없거나 malformed 면 honest-skip(None)."""
    entry_ev: TradeEvent | None = None
    closed_ev: TradeEvent | None = None
    fills: list[TradeFill] = []

    for ev in evs:
        if ev.event_type is TradeEventType.ENTRY_SNAPSHOT:
            if entry_ev is None:  # 첫 ENTRY_SNAPSHOT 채택(중복 방어)
                entry_ev = ev
        elif ev.event_type is TradeEventType.TRADE_CLOSED:
            if closed_ev is None:  # 첫 TRADE_CLOSED 채택(1회 청산)
                closed_ev = ev
        elif ev.event_type in _FILL_TYPES:
            try:
                fills.append(TradeFill.from_dict(ev.payload))
            except (ValueError, TypeError) as exc:
                logger.warning(
                    "build_closed_trades: trade_id=%s dropping malformed fill event_id=%s: %s",
                    trade_id, ev.event_id, exc,
                )

    if entry_ev is None:
        logger.warning(
            "build_closed_trades: trade_id=%s has no ENTRY_SNAPSHOT — skip(진입 동결 불가)", trade_id
        )
        return None

    try:
        entry = EntrySnapshot.from_dict(entry_ev.payload)
    except (ValueError, TypeError) as exc:
        # required 누락·look-ahead leak 등 구조 위반(sink 버그) — 배치 보호 위해 skip + 경고(silent 금지).
        logger.warning(
            "build_closed_trades: trade_id=%s malformed EntrySnapshot — skip: %s", trade_id, exc
        )
        return None

    outcome: ClosedOutcome | None = None
    status = TradeStatus.OPEN
    if closed_ev is not None:
        try:
            outcome = ClosedOutcome.from_dict(closed_ev.payload)
            status = TradeStatus.CLOSED
        except (ValueError, TypeError) as exc:
            logger.warning(
                "build_closed_trades: trade_id=%s malformed ClosedOutcome — OPEN 유지: %s",
                trade_id, exc,
            )

    return ClosedTrade(entry=entry, status=status, outcome=outcome, fills=tuple(fills))


__all__ = ["build_closed_trades"]
