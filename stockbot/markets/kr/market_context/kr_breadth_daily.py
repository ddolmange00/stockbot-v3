"""KR market breadth into the lake — what the per-date JSON ledger's readers computed on every desk refresh.

Until 2026-10-04 the desk's market-context fallback rebuilt the KR market internals from
``data/state/market_ohlcv_history/KR_<date>.json`` and the value-master file every refresh (~4.6 s). Now
they are computed once per completed session from the lake (``stockbot_io.derive.kr_breadth``: Rust over
the KR ``D1`` board, each lane's corporate-action view, the reference rows' boards and caps) and committed
to ``features`` ``MKT:KR`` (``kr_breadth_<board|all>_<field>_close``); the desk reads those rows
(``krx_breadth_provider.build_breadth_from_features``).

One pass computes every recent completed KRX session (the last :data:`CATCH_UP_SESSIONS`) that the lake
holds as a board cross-section and the features do not hold yet; a session the board ingest has not
collected (``STOCK Ingest D1 KR evening`` 18:30, morning retry 08:15) is left for the next run. Rows are
append-only (first receipt wins in the features merge). Runs inside the ``market_context`` job's ``krx``
phase (same KR features lock); keyless — it reads lakes only.

This module derives; it does not rank, grade or select anything.
"""
from __future__ import annotations

import logging
from collections import Counter
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta, timezone
from pathlib import Path
from types import SimpleNamespace
from typing import Any

logger = logging.getLogger(__name__)

#: Recent completed sessions re-checked each run.
CATCH_UP_SESSIONS = 5
#: Trading-day axis of one reading: the longest window (52 weeks = 252) + the prior session.
BREADTH_AXIS_SESSIONS = 253
#: A session counts as completed this long after its close (the board publication and ingest lag).
SETTLE = timedelta(minutes=30)
WRITER_ID = "stockbot.kr_breadth_daily"
FEATURES_DATASET = "features"
_KST = timezone(timedelta(hours=9))

Sessions = Callable[[str, date, date], list[tuple[date, int]]]


@dataclass
class KrBreadthDailySummary:
    """What one pass did."""

    session: date | None = None
    available: list[str] = field(default_factory=list)
    already: list[str] = field(default_factory=list)
    computed: dict[str, dict[str, Any]] = field(default_factory=dict)
    rows_added: int = 0
    generations: dict[str, int] = field(default_factory=dict)
    notes: list[str] = field(default_factory=list)
    drop_reasons: Counter = field(default_factory=Counter)


def _features_partitions(sessions: Sequence[date]) -> list[str]:
    import stockcore

    months = sorted({datetime(d.year, d.month, 1, tzinfo=UTC) for d in sessions})
    return [
        stockcore.market_features_partition("KR", int(month.timestamp()) * 1_000_000_000)
        for month in months
    ]


def recorded_sessions(features_root: Path, sessions: Sequence[date], version: str) -> set[str]:
    """Sessions (``YYYYMMDD``) whose ``kr_breadth_all_member_count_close`` row of ``version`` is committed."""
    import stockcore
    from stockbot_io.derive.kr_breadth import MARKER_FIELD, MARKER_SCOPE, feature_id

    wanted = feature_id(MARKER_SCOPE, MARKER_FIELD)
    out: set[str] = set()
    for partition in _features_partitions(sessions):
        current = stockcore.lake_current_generation(str(features_root), FEATURES_DATASET, partition)
        if current is None:
            continue
        read = stockcore.lake_read_features(str(features_root), partition)
        if read["quarantined"] or read["generation"] != current:
            raise RuntimeError(f"{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다")
        for row in read["rows"]:
            if row["feature_id"] == wanted and row["feature_version"] == version:
                at = datetime.fromtimestamp(row["ts_ns"] / 1e9, UTC)
                out.add(at.astimezone(_KST).strftime("%Y%m%d"))
    return out


def completed_sessions(now: datetime, *, sessions: Sessions | None = None, days: int = 420) -> list[date]:
    """KRX sessions whose close + :data:`SETTLE` is not after ``now`` (ascending, ``days`` back)."""
    if sessions is None:
        from stockbot.shared.calendar_sessions import exchange_sessions as sessions
    today = now.astimezone(_KST).date()
    now_ns = int(now.timestamp() * 1_000_000_000)
    settle = int(SETTLE.total_seconds() * 1_000_000_000)
    return [
        day for day, close_ns in sessions("KR", today - timedelta(days=days), today)
        if close_ns + settle <= now_ns
    ]


def collect_kr_breadth(
    *,
    now: datetime,
    bars_root: Path,
    analysis_root: Path,
    features_root: Path,
    catch_up: int = CATCH_UP_SESSIONS,
    dry_run: bool = False,
    sessions: Sessions | None = None,
) -> KrBreadthDailySummary:
    """One pass at ``now`` (tz-aware): KR breadth of the due sessions → features ``MKT:KR``."""
    if now.tzinfo is None:
        raise ValueError("now must be timezone-aware")
    import stockcore
    from stockbot_io.derive.kr_breadth import FEATURE_VERSION, derive_rows
    from stockbot_io.jobs._open_commit import commit_partition

    from stockbot.markets.kr.sources.kr_lake_daily import KrLakeDailyBars

    summary = KrBreadthDailySummary()
    now_ns = int(now.timestamp() * 1_000_000_000)
    history = completed_sessions(now, sessions=sessions)
    if not history:
        summary.drop_reasons["no_completed_session_in_window"] += 1
        return summary
    summary.session = history[-1]
    recent = history[-max(catch_up, 1):]
    reader = KrLakeDailyBars(bars_root, known_at_ns=now_ns, today=history[-1])
    available = set(
        reader.load_cached_trading_days(
            since=recent[0].strftime("%Y%m%d"), end_date=history[-1].strftime("%Y%m%d")
        )
    )
    summary.available = sorted(available)
    done = recorded_sessions(features_root, recent, FEATURE_VERSION)
    summary.already = sorted(done & {d.strftime("%Y%m%d") for d in recent})
    groups: dict[str, list[dict[str, Any]]] = {}
    for day in recent:
        key = day.strftime("%Y%m%d")
        if key in done:
            continue
        if key not in available:
            summary.notes.append(f"{day}: lake KR D1 이 아직 보드 단면이 아니다(보드 적재 전) — 다음 실행")
            summary.drop_reasons["board_not_collected"] += 1
            continue
        index = history.index(day)
        axis = [d.isoformat() for d in history[max(0, index + 1 - BREADTH_AXIS_SESSIONS) : index + 1]]
        report, counts = derive_rows(bars_root, analysis_root, axis, now_ns)
        summary.computed[key] = {**counts, "rows": len(report.rows), "axis": len(axis)}
        summary.notes.extend(report.skipped)
        for row in report.rows:
            partition = stockcore.market_features_partition("KR", row["ts_ns"])
            groups.setdefault(partition, []).append(row)
    gc_args = SimpleNamespace(
        no_gc=False, gc_grace_hours=None, pin_registry=None, pin_evidence=None,
        pin_binding_sha256=None, pin_authority_db=None,
    )
    for partition, rows in sorted(groups.items()):
        outcome = commit_partition(
            features_root,
            FEATURES_DATASET,
            partition,
            rows,
            writer_id=WRITER_ID,
            dry_run=dry_run,
            gc_args=gc_args,
            now_ns=lambda: int(datetime.now(UTC).timestamp() * 1_000_000_000),
            label="kr_breadth_daily",
        )
        summary.rows_added += len(outcome.added)
        summary.notes.extend(outcome.notes)
        if outcome.generation is not None:
            summary.generations[partition] = outcome.generation
    return summary


__all__ = [
    "BREADTH_AXIS_SESSIONS",
    "CATCH_UP_SESSIONS",
    "KrBreadthDailySummary",
    "collect_kr_breadth",
    "completed_sessions",
    "recorded_sessions",
]
