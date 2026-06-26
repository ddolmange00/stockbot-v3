"""TradeEvent append-only 원장 writer (flow/10 sink 인프라·order_loop 무접촉).

``order_loop`` 의 fill/manage/exit 경로가 :class:`TradeEvent` 를 ``trade_events.jsonl`` 로 흘리는 sink.
:class:`engine.measurement.event_logs.EventLogWriter` 패턴 + ``engine.shared.utils.atomic_json.append_jsonl``
재사용(원칙 D·신규 I/O 미발명). 단일 writer = order_loop 프로세스(research §5).

멱등(2층):
  - **세션 내**: 같은 ``event_id`` 재emit = no-op(first-wins·set). fail-soft 재시도 flood 방어
    (event_logs ``missed_winner`` first-wins 선례).
  - **재시작/durable**: append_jsonl 은 upsert 불가 → 파일에 중복 라인이 남을 수 있으나
    :func:`build_closed_trades` 가 read 시점에 ``event_id`` dedup(원천 멱등은 ``make_event_id``).

fail-soft 경계: 이 writer 는 I/O 오류를 **정직히 raise**(삼키지 않음). order tick 보호(emit 실패가
틱을 죽이지 않게)는 **호출부(order_loop)가 try/except 로 감싸 honest 로그+skip**(flow/10 §7) — writer
가 아니라 call-site 의 책임(주문 경로 무변경 가산성과 정합).
"""

from __future__ import annotations

from pathlib import Path

from engine.shared.contracts.trade_journal import TradeEvent
from engine.shared.utils.atomic_json import append_jsonl

TRADE_EVENTS_LOG = "trade_events.jsonl"


class TradeJournalWriter:
    """TradeEvent 를 ``<log_dir>/trade_events.jsonl`` 로 append. 세션 내 event_id 멱등."""

    def __init__(self, log_dir: str | Path) -> None:
        self._path = Path(log_dir) / TRADE_EVENTS_LOG
        self._seen: set[str] = set()

    def emit(self, event: TradeEvent) -> bool:
        """append event(없던 event_id면). 반환 True=기록·False=세션 내 중복 no-op.

        I/O 오류는 raise(call-site fail-soft 책임). 기록 성공 후에만 seen 등록(부분 실패 시 재시도 가능).
        """
        if event.event_id in self._seen:
            return False
        append_jsonl(self._path, event.to_dict())
        self._seen.add(event.event_id)
        return True


__all__ = ["TRADE_EVENTS_LOG", "TradeJournalWriter"]
