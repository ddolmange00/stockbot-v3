"""과거 백필의 호출 예산·진행 원장(``ca_backfill_ledger.v1``) — DAT-13 기업행위 이력.

한 원천(``dart_ds005`` · ``kis_ksd`` · ``tiingo_actions``)의 백필 하나 = 파일 하나(``data/state/ca_backfill/<원천>.json``).
두 가지를 기록한다:

* **호출 예산** — UTC 날짜별 사용량. 호출 **전에** 하나를 예약하고 파일에 쓴다(reserve-then-call, Alpha Vantage 원장과 같은
  규약): 실행이 죽어도 쓴 것으로 남는다 — 예산 원장에서 안전한 쪽은 "덜 부르는" 쪽이다. 날짜가 바뀌면 0 부터.
* **진행** — 단위(기간 창 · 종류) 별 상태. ``DONE`` 단위는 다시 부르지 않는다(재개). 실패·예산 소진으로 끝나지 못한 단위는
  사유와 함께 남고 다음 실행이 처음부터 다시 한다(커밋은 멱등 — 같은 행은 재관측).

원장에 URL·키·응답을 싣지 않는다 — 단위 이름, 건수, generation, 사유뿐. 동시 실행은 data_jobs 래퍼의 잠금이 막는다.
"""

from __future__ import annotations

import time
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from .fsio import atomic_write_json, read_json
from .providers.base import CallBudget

SCHEMA = "ca_backfill_ledger.v1"
DONE = "DONE"
FAILED = "FAILED"
#: 원장의 단위 하나에 남기는 사유 줄 수.
MAX_NOTES = 20


class LedgerError(RuntimeError):
    """원장이 다른 원천·범위의 것이거나 읽을 수 없다."""


def _utc_day(at_ns: int) -> str:
    return datetime.fromtimestamp(at_ns / 1_000_000_000, UTC).date().isoformat()


class BackfillLedger:
    """원장 파일 하나. 바꿀 때마다 원자적으로 쓴다."""

    def __init__(
        self,
        path: Path,
        *,
        source: str,
        daily_cap: int,
        now_ns: Callable[[], int] = time.time_ns,
    ) -> None:
        if daily_cap < 1:
            raise LedgerError(f"일 호출 상한은 1 이상: {daily_cap}")
        self.path = Path(path)
        self.source = source
        self.daily_cap = daily_cap
        self._now_ns = now_ns
        document = read_json(self.path) if self.path.exists() else None
        if self.path.exists() and not isinstance(document, dict):
            raise LedgerError(f"원장을 읽을 수 없다: {self.path}")
        document = document or {}
        if document and (document.get("schema") != SCHEMA or document.get("source") != source):
            raise LedgerError(
                f"원장이 다른 원천의 것이다: {document.get('schema')}/{document.get('source')} ≠ {SCHEMA}/{source}"
            )
        self.units: dict[str, dict[str, Any]] = dict(document.get("units") or {})
        self.calls_by_day: dict[str, int] = {
            str(k): int(v) for k, v in (document.get("calls_by_utc_day") or {}).items()
        }

    # ── 예산 ───────────────────────────────────────────────────────────────
    def used_today(self) -> int:
        return self.calls_by_day.get(_utc_day(int(self._now_ns())), 0)

    def reserve(self) -> bool:
        """오늘 상한 안이면 하나를 쓰고 파일에 남긴 뒤 True. 넘으면 아무것도 쓰지 않고 False."""
        day = _utc_day(int(self._now_ns()))
        used = self.calls_by_day.get(day, 0)
        if used + 1 > self.daily_cap:
            return False
        self.calls_by_day[day] = used + 1
        self._write()
        return True

    # ── 진행 ───────────────────────────────────────────────────────────────
    def done(self, unit: str) -> bool:
        return self.units.get(unit, {}).get("status") == DONE

    def record(self, unit: str, status: str, **facts: Any) -> None:
        notes = [str(n) for n in facts.pop("notes", [])][:MAX_NOTES]
        entry = {
            **self.units.get(unit, {}),
            **facts,
            "status": status,
            "notes": notes,
            "updated_at_utc": datetime.fromtimestamp(int(self._now_ns()) / 1e9, UTC).isoformat(),
        }
        entry["attempts"] = int(self.units.get(unit, {}).get("attempts", 0)) + 1
        self.units[unit] = entry
        self._write()

    def pending(self, units: list[str]) -> list[str]:
        return [unit for unit in units if not self.done(unit)]

    def _write(self) -> None:
        atomic_write_json(
            self.path,
            {
                "schema": SCHEMA,
                "source": self.source,
                "daily_cap": self.daily_cap,
                "calls_by_utc_day": dict(sorted(self.calls_by_day.items())),
                "units": dict(sorted(self.units.items())),
            },
        )


class LedgerBudget(CallBudget):
    """실행 한도(``limit``) + 원장의 일 한도를 함께 보는 :class:`CallBudget`."""

    def __init__(self, ledger: BackfillLedger, run_limit: int) -> None:
        super().__init__(run_limit)
        self.ledger = ledger
        #: 일 한도에 막혔다(실행 한도가 아니라) — 오늘은 더 부르지 않는다.
        self.daily_exhausted = False

    def take(self) -> bool:
        if self.used >= self.limit:
            return False
        if not self.ledger.reserve():
            self.daily_exhausted = True
            return False
        self.used += 1
        return True

    @property
    def exhausted(self) -> bool:
        return self.daily_exhausted or self.used >= self.limit


__all__ = [
    "DONE",
    "FAILED",
    "SCHEMA",
    "BackfillLedger",
    "LedgerBudget",
    "LedgerError",
]
