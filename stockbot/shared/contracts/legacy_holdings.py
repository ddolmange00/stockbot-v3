"""Readers of the legacy holdings ledgers (counterfactual shadow book, core book, target set) and
the ACCUMULATE review schedule derived from the target set.

Moved 2026-10-03 (STR-25 S2) from ``portfolio.equity_curve`` (``read_shadow_book_equity``),
``portfolio.core_rebalance`` (``held_and_target_symbols``) and ``portfolio.portfolio_rebalance``
(``accumulate_review_schedule``) so the desk job's holding-event axis
(``analysis.holding_events``) reads them without importing the retired portfolio/position graph
(``core_rebalance`` is a fenced module under Rust authority: the axis failed with
``LegacyAuthorityRetired`` on every run since the cutover). The bodies are unchanged; the old
modules re-export every name. Pure reads — no ledger is written here.

These ledgers are the retired Python runner's; nothing writes them after the Rust cutover, so a
reader that publishes from them must say how old they are (``ledger_files_as_of``).
"""
from __future__ import annotations

import math
from collections.abc import Iterable
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.core_book import load_core_book
from stockbot.shared.contracts.portfolio_ledger import load_target_set
from stockbot.shared.paths import shadow_book_path
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)


def _finite(value: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None(bool·비수치·NaN/inf 는 값이 아니다)."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    out = float(value)
    return out if math.isfinite(out) else None


def _calendar_date(value: object, name: str) -> date:
    """``YYYY-MM-DD`` → :class:`datetime.date` (0-padding 강제 — ``2026-8-3`` 거부)."""
    if (
        not isinstance(value, str)
        or len(value) != 10
        or value[4] != "-"
        or value[7] != "-"
        or not (value[:4] + value[5:7] + value[8:]).isdigit()
    ):
        raise ValueError(f"{name} must be a calendar date (YYYY-MM-DD), got {value!r}")
    try:
        return date.fromisoformat(value)
    except ValueError as exc:
        raise ValueError(f"{name} must be a calendar date (YYYY-MM-DD), got {value!r}") from exc


def ledger_files_as_of(*, mode: str, ledger_dir: str | Path | None) -> str | None:
    """The newest modification time (UTC ISO) of the three legacy ledgers, ``None`` if none exists."""
    if ledger_dir is None:
        return None
    from stockbot.shared.paths import core_book_path, portfolio_targets_path

    stamps = []
    for path in (
        shadow_book_path(Path(ledger_dir) / mode),
        core_book_path(ledger_dir, mode=mode),
        portfolio_targets_path(ledger_dir, mode=mode),
    ):
        try:
            stamps.append(Path(path).stat().st_mtime)
        except OSError:
            continue
    if not stamps:
        return None
    return datetime.fromtimestamp(max(stamps), tz=UTC).isoformat()


@dataclass(frozen=True)
class ShadowBookEquityRead:
    """shadow_book.json 에서 자본곡선 산출에 필요한 것만 뽑은 결과. ``error`` 면 나머지는 무효."""

    realized_net_total_krw: float | None = None
    # 보유 1건 = (symbol, last_seen_price, entry_price, qty_open). 심볼은 종목별 비중 분해(KP-2b)에만
    # 쓰이고 미실현 산식에는 들어가지 않는다.
    positions: tuple[tuple[str, float | None, float, int], ...] = ()
    unmarked_position_count: int = 0
    mark_asof: str | None = None
    error: str | None = None

    @property
    def marks(self) -> tuple[tuple[float | None, float, int], ...]:
        """(last_seen_price, entry_price, qty_open) — ``portfolio_gates.unrealized_mark_krw`` 입력
        계약 그대로. :attr:`positions` 에서 파생하므로 두 목록이 어긋날 수 없다(병렬 배열 금지)."""
        return tuple((mark, entry, qty) for _symbol, mark, entry, qty in self.positions)


def read_shadow_book_equity(book_path: str | Path) -> ShadowBookEquityRead:
    """ShadowBook 영속 파일 → (실현 net 누적, 보유 마크 목록, book 영속 시각). never raises.

    파싱 불가 포지션이 **하나라도** 있으면 error 다: 그 보유의 가치를 모르는 채 합계를 내면 자본이
    조용히 과소계상된다(unknown → 0 강등 금지, 원칙 D). 마크(``last_seen_price``)만 없는 것은 다르다 —
    그건 "가격 미관측"이라는 알려진 상태이고 취득가 평가 + 카운트로 정직하게 표시된다.
    """
    path = Path(book_path)
    raw = read_json_state(path)
    if raw is JsonStateRead.MISSING:
        return ShadowBookEquityRead(error=f"shadow_book 부재({path}) — 봇 미가동 또는 첫 진입 전.")
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        return ShadowBookEquityRead(error=f"shadow_book 손상/판독 불가({path}).")

    equity = raw.get("equity")
    realized = _finite(equity.get("realized_net_total_krw")) if isinstance(equity, dict) else None
    if realized is None:
        return ShadowBookEquityRead(
            error="shadow_book equity.realized_net_total_krw 결손 — 실현 누적을 0 으로 가정하지 않는다."
        )

    positions = raw.get("positions")
    if positions is not None and not isinstance(positions, dict):
        return ShadowBookEquityRead(error="shadow_book positions 블록이 JSON object 가 아니다.")
    parsed_positions: list[tuple[str, float | None, float, int]] = []
    unmarked = 0
    for key, record in (positions or {}).items():
        parsed = _parse_position_mark(record)
        if parsed is None:
            return ShadowBookEquityRead(
                error=f"shadow_book 포지션 레코드 판독 불가(key={key!r}) — 자본 합계를 낼 수 없다."
            )
        parsed_positions.append(parsed)
        if parsed[1] is None:
            unmarked += 1
    return ShadowBookEquityRead(
        realized_net_total_krw=realized,
        positions=tuple(parsed_positions),
        unmarked_position_count=unmarked,
        mark_asof=_file_mtime_utc(path),
    )


def _parse_position_mark(record: Any) -> tuple[str, float | None, float, int] | None:
    """book 의 포지션 1건 → (심볼, 마크, 진입가, 잔량). 하나라도 유효하지 않으면 None(= 판독 불가).

    필드 이름은 ``shadow_lifecycle._serialize_position`` 산출 계약(``position.symbol``·
    ``position.entry_price``·``position.qty_open``) + 레코드 레벨 ``last_seen_price``(매 priced 틱
    갱신·D7 영속). 심볼이 없으면 그 보유가 무엇인지 모르는 것이므로 다른 결손과 같이 판독 불가다.
    """
    if not isinstance(record, dict):
        return None
    position = record.get("position")
    if not isinstance(position, dict):
        return None
    symbol = position.get("symbol")
    if not isinstance(symbol, str) or not symbol.strip():
        return None
    entry = _finite(position.get("entry_price"))
    qty = position.get("qty_open")
    if entry is None or entry <= 0.0:
        return None
    if isinstance(qty, bool) or not isinstance(qty, int) or qty < 0:
        return None
    last_seen = _finite(record.get("last_seen_price"))
    return (
        symbol,
        last_seen if last_seen is not None and last_seen > 0.0 else None,
        entry,
        qty,
    )


def _file_mtime_utc(path: Path) -> str | None:
    try:
        return datetime.fromtimestamp(path.stat().st_mtime, tz=UTC).isoformat()
    except OSError:
        return None


def held_and_target_symbols(
    *, mode: str, ledger_dir: str | Path | None, limit: int | None = None
) -> tuple[str, ...]:
    """보유(satellite + core) + 목표 종목 코드(중복 제거·우선순위 순). **never raises.**

    쓰이는 곳 = 실적 캘린더 대상 집합(§KP ④ "보유 종목 실적발표일 강제 재평가"의 **데이터 전제**).
    후보 파일만 대상으로 삼으면 스캔에서 빠진 보유·목표 종목의 실적일을 영원히 모른다 — 정작 재평가가
    필요한 것은 그 종목들이다.

    순서 = 보유 → 목표(둘 다 심볼 오름차순). 상한이 있는 소비자가 앞에서 자르므로 우선순위가 곧 순서다.
    """
    symbols: list[str] = []
    seen: set[str] = set()

    def _add(symbol: object) -> None:
        if isinstance(symbol, str) and symbol and symbol not in seen:
            seen.add(symbol)
            symbols.append(symbol)

    try:
        if ledger_dir is not None:
            book = read_shadow_book_equity(shadow_book_path(Path(ledger_dir) / mode))
            for symbol in sorted({p[0] for p in book.positions}):
                _add(symbol)
    except Exception as exc:      # 보유 판독 실패가 캘린더 갱신을 죽이지 않는다
        log.debug("held_symbols_shadow_failed", extra={"error": repr(exc)[:160]})
    try:
        core = load_core_book(mode=mode, ledger_dir=ledger_dir)
        if core.book is not None:
            for holding in core.book.holdings:
                _add(holding.symbol)
    except Exception as exc:
        log.debug("held_symbols_core_failed", extra={"error": repr(exc)[:160]})
    try:
        targets = load_target_set(mode=mode, ledger_dir=ledger_dir)
        if targets.target_set is not None:
            for target in sorted(targets.target_set.targets, key=lambda t: t.symbol):
                _add(target.symbol)
    except Exception as exc:
        log.debug("held_symbols_targets_failed", extra={"error": repr(exc)[:160]})
    if limit is not None and limit >= 0:
        return tuple(symbols[:limit])
    return tuple(symbols)


#: 편입 시 기본 재평가 시계(달력일). ``ExitThesis.review_horizon_days`` 가 있으면 그 값이 이긴다.
ACCUMULATE_REVIEW_HORIZON_DAYS = 90
#: 보유 상한 강제 재심사 시계(달력일 = 12개월). §7-2 청산 사유 ④.
ACCUMULATE_HARD_REVIEW_DAYS = 365


@dataclass(frozen=True)
class AccumulateReview:
    """ACCUMULATE 1종목의 재평가 기한 + 만료 여부(순수 파생·시계열 미판독)."""

    symbol: str
    added_date: str
    horizon_days: int
    next_review_at: str
    hard_review_at: str
    due: bool
    hard_due: bool
    days_until_review: int

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "added_date": self.added_date,
            "horizon_days": self.horizon_days,
            "next_review_at": self.next_review_at,
            "hard_review_at": self.hard_review_at,
            "due": self.due,
            "hard_due": self.hard_due,
            "days_until_review": self.days_until_review,
        }


def accumulate_review_schedule(
    targets: Iterable[Any], *, today: str
) -> tuple[AccumulateReview, ...]:
    """편입 목표 집합 → 종목별 재평가 기한 행(symbol 오름차순).

    ``targets`` = :class:`~stockbot.shared.contracts.portfolio_ledger.PortfolioTarget` 들.
    ``added_date`` 를 못 읽는 행은 **건너뛴다** — 기한을 오늘로 지어내면 매주 만료로 뜬다.
    """
    today_date = _calendar_date(today, "today")
    rows: list[AccumulateReview] = []
    for target in targets:
        added_raw = getattr(target, "added_date", None)
        symbol = getattr(target, "symbol", None)
        if not isinstance(symbol, str) or not symbol or not isinstance(added_raw, str):
            continue
        try:
            added = _calendar_date(added_raw, "target.added_date")
        except ValueError:
            continue
        thesis = getattr(target, "exit_thesis", None)
        horizon = getattr(thesis, "review_horizon_days", None) if thesis is not None else None
        if not isinstance(horizon, int) or isinstance(horizon, bool) or horizon <= 0:
            horizon = ACCUMULATE_REVIEW_HORIZON_DAYS
        next_review = added + timedelta(days=horizon)
        hard_review = added + timedelta(days=ACCUMULATE_HARD_REVIEW_DAYS)
        rows.append(AccumulateReview(
            symbol=symbol,
            added_date=added.isoformat(),
            horizon_days=horizon,
            next_review_at=next_review.isoformat(),
            hard_review_at=hard_review.isoformat(),
            due=today_date >= next_review,
            hard_due=today_date >= hard_review,
            days_until_review=(next_review - today_date).days,
        ))
    rows.sort(key=lambda row: row.symbol)
    return tuple(rows)


__all__ = [
    "ACCUMULATE_HARD_REVIEW_DAYS",
    "ACCUMULATE_REVIEW_HORIZON_DAYS",
    "AccumulateReview",
    "ShadowBookEquityRead",
    "accumulate_review_schedule",
    "held_and_target_symbols",
    "ledger_files_as_of",
    "read_shadow_book_equity",
]
