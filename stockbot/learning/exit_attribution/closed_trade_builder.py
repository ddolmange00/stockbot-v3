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
    경고 로그 후 skip(날조 금지). 전체 배치를 죽이지 않는다(per-trade 격리). additive
    ``build_closed_trades_with_diagnostics``는 이 손실을 typed 진단과 그룹 보존식으로 함께 반환한다.
"""

from __future__ import annotations

import logging
from collections.abc import Iterable
from dataclasses import dataclass, replace
from enum import StrEnum

from stockbot.shared.contracts.trade_journal import (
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


class ClosedTradeDiagnosticCode(StrEnum):
    """원장 조립 중 관측된 표본 보존성 위반(문자열 로그 대신 기계 판독 가능한 코드)."""

    MISSING_ENTRY_SNAPSHOT = "missing_entry_snapshot"
    MALFORMED_ENTRY_SNAPSHOT = "malformed_entry_snapshot"
    MALFORMED_FILL = "malformed_fill"
    MALFORMED_CLOSED_OUTCOME = "malformed_closed_outcome"
    CONFLICTING_EVENT_ID = "conflicting_event_id"


@dataclass(frozen=True)
class ClosedTradeDiagnostic:
    code: ClosedTradeDiagnosticCode
    trade_id: str
    event_id: str | None
    event_types: tuple[str, ...]
    detail: str


@dataclass(frozen=True)
class ClosedTradeBuildResult:
    """조립 결과와 보존성 진단을 한 묶음으로 반환하는 additive API."""

    trades: tuple[ClosedTrade, ...]
    diagnostics: tuple[ClosedTradeDiagnostic, ...]
    group_total: int
    assembled_trade_total: int
    skipped_trade_total: int

    def __post_init__(self) -> None:
        if self.assembled_trade_total != len(self.trades):
            raise ValueError("assembled_trade_total must equal len(trades)")
        if (
            self.group_total < 0
            or self.assembled_trade_total < 0
            or self.skipped_trade_total < 0
            or self.group_total != self.assembled_trade_total + self.skipped_trade_total
        ):
            raise ValueError(
                "group conservation requires group_total == "
                "assembled_trade_total + skipped_trade_total"
            )

    def integrity_counts(self) -> dict[str, int]:
        counts = {
            "skipped_trade_group_total": self.skipped_trade_total,
            "missing_entry_snapshot_total": 0,
            "malformed_entry_snapshot_total": 0,
            "malformed_fill_total": 0,
            "malformed_closed_outcome_total": 0,
            "conflicting_event_id_total": 0,
        }
        for item in self.diagnostics:
            counts[f"{item.code.value}_total"] += 1
        return counts


def build_closed_trades(events: Iterable[TradeEvent]) -> list[ClosedTrade]:
    """TradeEvent 원장 → ClosedTrade[] (멱등·페어링·OPEN 포함·malformed honest-skip).

    출력은 (entry_decision_ts, trade_id) 오름차순(결정론). 같은 입력 = 같은 출력.
    """
    return list(build_closed_trades_with_diagnostics(events).trades)


def build_closed_trades_with_diagnostics(
    events: Iterable[TradeEvent],
) -> ClosedTradeBuildResult:
    """TradeEvent 원장 조립 + 손실 진단·그룹 보존식.

    기존 :func:`build_closed_trades`의 결과를 바꾸지 않는 additive API다. ``group_total ==
    assembled_trade_total + skipped_trade_total`` 을 항상 만족해 ENTRY가 유실된 EXIT 그룹도 숫자에서
    사라지지 않는다.
    """
    diagnostics: list[ClosedTradeDiagnostic] = []
    raw_trade_ids: set[str] = set()
    # 1) 멱등 dedup: byte-equivalent 같은 event_id는 replay no-op. 내용이 다르면 first occurrence 계약은
    # 보존하되 충돌을 무결성 위반으로 계측한다(조용한 fill/exit 유실 금지).
    deduped: dict[str, TradeEvent] = {}
    for ev in events:
        raw_trade_ids.add(ev.trade_id)
        prior = deduped.get(ev.event_id)
        if prior is None:
            deduped[ev.event_id] = ev
        elif prior != ev:
            diagnostics.append(ClosedTradeDiagnostic(
                ClosedTradeDiagnosticCode.CONFLICTING_EVENT_ID,
                ev.trade_id,
                ev.event_id,
                (prior.event_type.value, ev.event_type.value),
                "same event_id has conflicting event content; first occurrence retained",
            ))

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
        trade = _assemble_one(trade_id, evs, diagnostics)
        if trade is not None:
            trades.append(trade)

    trades.sort(key=lambda t: (t.entry.entry_decision_ts, t.entry.trade_id))
    return ClosedTradeBuildResult(
        trades=tuple(trades),
        diagnostics=tuple(diagnostics),
        group_total=len(raw_trade_ids),
        assembled_trade_total=len(trades),
        skipped_trade_total=len(raw_trade_ids) - len(trades),
    )


def _assemble_one(
    trade_id: str,
    evs: list[TradeEvent],
    diagnostics: list[ClosedTradeDiagnostic],
) -> ClosedTrade | None:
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
                diagnostics.append(ClosedTradeDiagnostic(
                    ClosedTradeDiagnosticCode.MALFORMED_FILL,
                    trade_id,
                    ev.event_id,
                    tuple(item.event_type.value for item in evs),
                    str(exc)[:300],
                ))
                logger.warning(
                    "build_closed_trades: trade_id=%s dropping malformed fill event_id=%s: %s",
                    trade_id, ev.event_id, exc,
                )

    if entry_ev is None:
        diagnostics.append(ClosedTradeDiagnostic(
            ClosedTradeDiagnosticCode.MISSING_ENTRY_SNAPSHOT,
            trade_id,
            None,
            tuple(ev.event_type.value for ev in evs),
            "trade group has no ENTRY_SNAPSHOT",
        ))
        logger.warning(
            "build_closed_trades: trade_id=%s has no ENTRY_SNAPSHOT — skip(진입 동결 불가)", trade_id
        )
        return None

    try:
        entry = EntrySnapshot.from_dict(entry_ev.payload)
    except (ValueError, TypeError) as exc:
        diagnostics.append(ClosedTradeDiagnostic(
            ClosedTradeDiagnosticCode.MALFORMED_ENTRY_SNAPSHOT,
            trade_id,
            entry_ev.event_id,
            tuple(ev.event_type.value for ev in evs),
            str(exc)[:300],
        ))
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
            # D0 구형 원장은 payload.exit_decision_ts를 None으로 쓰지만, 같은
            # TRADE_CLOSED 이벤트의 외부 ts는 청산 순간을 영속한 권위 타임스탬프다.
            # 이걸 조립 시 복원해 월별 수익·MDD·청산 순서가 None으로 소실되지 않게 한다.
            if outcome.exit_decision_ts is None:
                outcome = replace(outcome, exit_decision_ts=closed_ev.ts)
            status = TradeStatus.CLOSED
        except (ValueError, TypeError) as exc:
            diagnostics.append(ClosedTradeDiagnostic(
                ClosedTradeDiagnosticCode.MALFORMED_CLOSED_OUTCOME,
                trade_id,
                closed_ev.event_id,
                tuple(ev.event_type.value for ev in evs),
                str(exc)[:300],
            ))
            logger.warning(
                "build_closed_trades: trade_id=%s malformed ClosedOutcome — OPEN 유지: %s",
                trade_id, exc,
            )

    return ClosedTrade(entry=entry, status=status, outcome=outcome, fills=tuple(fills))


__all__ = [
    "ClosedTradeBuildResult",
    "ClosedTradeDiagnostic",
    "ClosedTradeDiagnosticCode",
    "build_closed_trades",
    "build_closed_trades_with_diagnostics",
]
