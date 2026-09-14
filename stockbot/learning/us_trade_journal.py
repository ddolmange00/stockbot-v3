"""US trade-event 원장 라이터 (U4) — KR TradeJournalWriter(trade.learn·경계 밖)의 얇은 미러.

같은 shared 규약을 조립만 한다: 파일명 = ``dated_log_filename("trade_events", date)``(KR 과 동일
stem — KR-side 리더/빌더가 그대로 소비 가능한 형상), append = shared ``append_jsonl``, 멱등 =
세션 내 event_id set. 경로 = ``data/us/ledger/counterfactual/``(KR counterfactual 파티션 규약 동형·
루트만 US — 물리 분리라 KR 측정과 섞이지 않는다).

통화 규약: TradeEvent payload 의 ``*_krw`` 필드명은 KR 유산이며 US 원장에서는 **값 = USD**
(EntrySnapshot.market ∈ {NASDAQ,NYSE,AMEX} 가 도메인 구분 — us_flow/entry/research.md §2).
"""
from __future__ import annotations

from pathlib import Path

from stockbot.shared.contracts.trade_journal import TradeEvent
from stockbot.shared.us_paths import US_DATA_LEDGER_DIR
from stockbot.shared.utils.atomic_json import append_jsonl
from stockbot.shared.utils.log_partition import dated_log_filename

TRADE_EVENTS_STEM = "trade_events"  # KR journal_writer 와 동일 stem(리더 호환)


def us_counterfactual_dir(ledger_root: str | Path | None = None) -> Path:
    """US shadow(counterfactual) 원장 디렉토리 — KR run_mode 파티션 이름 규약 동형."""
    root = Path(ledger_root) if ledger_root is not None else Path(US_DATA_LEDGER_DIR)
    return root / "counterfactual"


class UsTradeJournalWriter:
    """TradeEvent → ``<dir>/trade_events-<date>.jsonl`` append(멱등·fail-loud I/O)."""

    def __init__(self, log_dir: str | Path, *, session_date: str) -> None:
        self._path = Path(log_dir) / dated_log_filename(TRADE_EVENTS_STEM, session_date)
        self._seen: set[str] = set()

    @property
    def path(self) -> Path:
        return self._path

    def emit(self, event: TradeEvent) -> bool:
        if event.event_id in self._seen:
            return False
        self._path.parent.mkdir(parents=True, exist_ok=True)
        append_jsonl(self._path, event.to_dict())
        self._seen.add(event.event_id)
        return True
