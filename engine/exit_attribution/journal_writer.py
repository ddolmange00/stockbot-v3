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

import re
from pathlib import Path

from engine.shared.contracts.trade_journal import TradeEvent
from engine.shared.utils.atomic_json import append_jsonl

# 날짜파티션(D4): 활성 jsonl 을 `<stem>-YYYY-MM-DD.jsonl` 로 써 닫힌 날짜=immutable → 안전 압축/cutoff.
# 파일명 규약을 여기 1소스로 두어(원칙 A) writer 와 reader span-glob 이 어긋나지 않게 한다.
TRADE_EVENTS_STEM = "trade_events"
TRADE_EVENTS_LOG = f"{TRADE_EVENTS_STEM}.jsonl"  # legacy 단일 누적 파일(session_date=None default)
TRADE_EVENTS_GLOB = f"{TRADE_EVENTS_STEM}-*.jsonl"  # 날짜파티션 span-glob(legacy 미매칭=하이픈 리터럴)
_DATE_RE = re.compile(r"\d{4}-\d{2}-\d{2}")


def trade_events_filename(session_date: str | None) -> str:
    """trade_events 파일명을 해석. ``None`` → legacy 단일 파일(전환 前 byte-identical default);
    ``YYYY-MM-DD`` → 날짜파티션 ``trade_events-<date>.jsonl``(D4·닫힌 날짜 immutable).

    잘못된 date(경로 주입·오포맷)는 fail-loud(파일명 무결성·hidden-clock 금지)."""
    if session_date is None:
        return TRADE_EVENTS_LOG
    d = session_date.strip()
    if not _DATE_RE.fullmatch(d):
        raise ValueError(f"session_date must be YYYY-MM-DD, got {session_date!r}")
    return f"{TRADE_EVENTS_STEM}-{d}.jsonl"


class TradeJournalWriter:
    """TradeEvent 를 ``<log_dir>/trade_events[-<date>].jsonl`` 로 append. 세션 내 event_id 멱등.

    ``session_date`` (KST·주입·hidden-clock 금지): None=legacy 단일 파일(byte-identical), YYYY-MM-DD=
    날짜파티션(D4). order_loop/observe 가 run context 의 trading_date 를 주입한다(call-site 무변경 시그니처
    아님 — 키워드 default None 이라 미주입=legacy 유지로 전환-안전)."""

    def __init__(self, log_dir: str | Path, *, session_date: str | None = None) -> None:
        self._path = Path(log_dir) / trade_events_filename(session_date)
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


__all__ = [
    "TRADE_EVENTS_GLOB",
    "TRADE_EVENTS_LOG",
    "TRADE_EVENTS_STEM",
    "TradeJournalWriter",
    "trade_events_filename",
]
