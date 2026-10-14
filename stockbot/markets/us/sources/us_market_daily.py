"""US market daily collection — what the retired US display scan kept as side effects, on the lake.

STR-25 S4 (2026-10-03) retired the legacy US display scan; this job kept what other producers read.
Since 2026-10-04 (``plan/DAT.md``, per-date JSON ledgers → lake) it no longer downloads a yfinance
bulk or writes per-date JSON:

* the NASDAQ screener cache (``<US observe>/universe/nasdaq_screener.json`` — ``us_sector_provider``,
  one document, same-day cached): the US core screen, the atlas and the analysis universe read it for
  sector and market cap;
* the daily OHLCV the core screen and its settlement read is the lake's US ``D1``
  (``STOCK Ingest D1 US atlas``: ~6,100 symbols of KIS exchange prints) — read by Rust
  (``stock-analysis core-screen --market US``), nothing to collect here;
* the market internals the session briefs read are derived from that lake into ``features``
  ``MKT:US`` (``stockbot_io.derive.us_breadth``, ``us_breadth_<field>``) for every recent completed
  session the lake already holds as a cross-section.

A session the atlas has not collected yet is **not** computed (the lake's ``D1`` would hold only the
runner's 135 symbols that day — a "market breadth" of 135 names is not the fact); the next run picks
it up.

**Recomputed while the D1 can still change** (2026-10-07): the 07:15 KST atlas pass reads the last
session during US after-hours (exchange-only running totals); its final values land later as
same-source revisions (the 20:20 KST final pass, the next mornings' 5-session window). So every run
recomputes each session of the catch-up window from the D1 known now and compares the result with
the session's current value (its highest method version): equal = nothing written; different = the
whole set written again under the next patch version (``us_breadth.restatement_version``; a field the
newer panel leaves blank is written ``MISSING``), the earlier rows untouched (append-only; a reader at
an earlier instant still reads them). Each written set names the D1 partitions/generations it was read
from in the partition lineage (``us_breadth:<session>:<version>:d1:<partition>@<generation>:<sha16>``).
A recomputation is one Rust kernel call (~1.2 s per session on the 6,256-symbol lake, 2026-10-07).

This module collects and derives; it does not rank, grade or select anything.
"""
from __future__ import annotations

import hashlib
import json
import logging
import math
from collections import Counter
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from types import SimpleNamespace
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.us_lake_daily import UsLakeDailyBars
from stockbot.markets.us.sources.us_sector_provider import (
    UsSectorMap,
    UsSectorParseError,
    UsSectorScreenerError,
)
from stockbot.markets.us.us_market_clock import latest_completed_session

logger = logging.getLogger(__name__)

#: The US corporate-action jump the breadth guard injects (``ca_log_return_limit``): an adjacent-session
#: ``|ln(close / previous)| ≥ 0.4`` (+49 % / −33 % in one session) in raw exchange prints is read as a basis
#: discontinuity (a split) rather than a move — 2:1 (ln 0.69), 3:1 and 4:1 splits are caught, an
#: earnings-sized ±30 % gap passes; a smaller split or a special-dividend drop is not. An unmeasured starting
#: point, the same value as the Rust US core screen's (``stock_analysis::us_core_screen::
#: CORPORATE_ACTION_LOG_RETURN_LIMIT``); the Rust breadth kernel = ``stock_data::breadth::log_return_jump``.
CORPORATE_ACTION_LOG_RETURN_LIMIT = 0.4

#: Recent completed sessions recomputed each run — the atlas pass re-fetches 5 sessions, so a D1
#: revision can land that far back (older gaps are a backfill,
#: ``scripts/ops/migrate_us_ledgers.py --breadth-since``).
CATCH_UP_SESSIONS = 5
#: Trading-day axis of one breadth reading: the longest window (52 weeks = 252) + the prior session.
BREADTH_AXIS_SESSIONS = 253
WRITER_ID = "stockbot.us_market_daily"
FEATURES_DATASET = "features"
_NY = ZoneInfo("America/New_York")


@dataclass
class UsMarketDailySummary:
    """What one pass did."""

    session: date | None = None
    sectors: int | None = None
    available: list[str] = field(default_factory=list)
    already: list[str] = field(default_factory=list)
    computed: dict[str, dict[str, Any]] = field(default_factory=dict)
    #: Sessions written again under a newer version: ``{session: {"from", "to", "changed"}}``.
    restated: dict[str, dict[str, Any]] = field(default_factory=dict)
    #: Sessions recomputed whose value did not change (nothing written).
    unchanged: list[str] = field(default_factory=list)
    rows_added: int = 0
    generations: dict[str, int] = field(default_factory=dict)
    notes: list[str] = field(default_factory=list)
    drop_reasons: Counter = field(default_factory=Counter)


def _features_partitions(sessions: Sequence[date]) -> list[str]:
    import stockcore

    months = sorted({datetime(d.year, d.month, 1, tzinfo=UTC) for d in sessions})
    return [
        stockcore.market_features_partition("US", int(month.timestamp()) * 1_000_000_000)
        for month in months
    ]


def committed_breadth(features_root: Path, sessions: Sequence[date]) -> dict[str, dict[str, Any]]:
    """Per session (``YYYYMMDD``) the current value of this method: ``{"version": <highest method
    version>, "rows": {feature_id: row}}`` — only sessions with a committed method row. The migrated
    ledger version (``us_breadth.LEDGER_VERSION``) is not this method and is not counted."""
    import stockcore
    from stockbot_io.derive.us_breadth import FEATURE_PREFIX, is_method_version, version_key

    by_session: dict[str, dict[str, dict[str, dict[str, Any]]]] = {}
    for partition in _features_partitions(sessions):
        current = stockcore.lake_current_generation(str(features_root), FEATURES_DATASET, partition)
        if current is None:
            continue
        read = stockcore.lake_read_features(str(features_root), partition)
        if read["quarantined"] or read["generation"] != current:
            raise RuntimeError(f"{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다")
        for row in read["rows"]:
            if not str(row["feature_id"]).startswith(FEATURE_PREFIX):
                continue
            if not is_method_version(row["feature_version"]):
                continue
            at = datetime.fromtimestamp(row["ts_ns"] / 1e9, UTC)
            key = at.astimezone(_NY).strftime("%Y%m%d")
            by_session.setdefault(key, {}).setdefault(row["feature_version"], {})[row["feature_id"]] = row
    out: dict[str, dict[str, Any]] = {}
    for key, versions in by_session.items():
        latest = max(versions, key=version_key)
        out[key] = {"version": latest, "rows": versions[latest]}
    return out


def recorded_sessions(features_root: Path, sessions: Sequence[date]) -> set[str]:
    """Sessions (``YYYYMMDD``) with a committed ``us_breadth_*`` row of this method (any restatement)."""
    return set(committed_breadth(features_root, sessions))


#: The value columns that make two feature rows "the same value" (the features merge's rule).
_VALUE_COLUMNS = ("value_kind", "value", "value_raw", "value_scale", "quality")


def _values(rows: Any) -> dict[str, tuple[Any, ...]]:
    return {row["feature_id"]: tuple(row.get(c) for c in _VALUE_COLUMNS) for row in rows}


def _d1_lineage(key: str, version: str, generations: Sequence[tuple[str, int]]) -> str:
    """The partition-lineage line naming the D1 panel a written breadth set was read from."""
    pairs = sorted((str(p), int(g)) for p, g in generations)
    digest = hashlib.sha256(json.dumps(pairs, separators=(",", ":")).encode("utf-8")).hexdigest()[:16]
    last = f"{pairs[-1][0]}@{pairs[-1][1]}" if pairs else "none"
    return f"us_breadth:{key}:{version}:d1:{last}:{digest}"


def collect_us_market_daily(
    *,
    now: datetime,
    bars_root: Path,
    features_root: Path,
    load_sectors: Callable[[], UsSectorMap] | None = None,
    calendar: UsTradingCalendar | None = None,
    catch_up: int = CATCH_UP_SESSIONS,
    dry_run: bool = False,
) -> UsMarketDailySummary:
    """One pass at ``now`` (tz-aware): screener cache, then breadth for the due sessions."""
    if now.tzinfo is None:
        raise ValueError("now must be timezone-aware")
    from stockbot_io.derive.us_breadth import (
        FEATURE_PREFIX,
        FEATURE_VERSION,
        FIELD_KINDS,
        derive_rows,
        restatement_version,
    )
    from stockbot_io.jobs._open_commit import REV_KEY, commit_partition
    from stockbot_io.normalize.features import feature_row

    calendar = calendar or UsTradingCalendar()
    summary = UsMarketDailySummary()
    now_ns = int(now.timestamp() * 1_000_000_000)

    if load_sectors is not None:
        try:
            summary.sectors = len(load_sectors().rows)
        except (UsSectorScreenerError, UsSectorParseError, OSError, ValueError) as exc:
            summary.drop_reasons["sector_screener_unavailable"] += 1
            logger.warning("us_market_daily: screener cache not refreshed: %s", exc)

    latest = latest_completed_session(now, calendar)
    if latest is None:
        summary.drop_reasons["no_completed_session_in_window"] += 1
        return summary
    summary.session = latest
    history = calendar.trading_days_between(latest - timedelta(days=420), latest)
    recent = history[-max(catch_up, 1):]
    reader = UsLakeDailyBars(bars_root, calendar=calendar, known_at_ns=now_ns, today=latest)
    available = set(
        reader.load_cached_trading_days(
            since=recent[0].strftime("%Y%m%d"), end_date=latest.strftime("%Y%m%d")
        )
    )
    summary.available = sorted(available)
    committed = committed_breadth(features_root, recent)
    summary.already = sorted(set(committed) & {d.strftime("%Y%m%d") for d in recent})
    groups: dict[str, list[dict[str, Any]]] = {}
    import stockcore

    for day in recent:
        key = day.strftime("%Y%m%d")
        if key not in available:
            if key not in committed:
                summary.notes.append(f"{day}: lake US D1 이 아직 시장 단면이 아니다(아틀라스 미수집) — 다음 실행")
            continue
        held = committed.get(key)
        version = FEATURE_VERSION if held is None else restatement_version(held["version"])
        index = history.index(day)
        axis = [d.isoformat() for d in history[max(0, index + 1 - BREADTH_AXIS_SESSIONS) : index + 1]]
        report, counts = derive_rows(
            bars_root, axis, now_ns, ca_log_return_limit=CORPORATE_ACTION_LOG_RETURN_LIMIT, version=version
        )
        generations = counts.pop("d1_generations", [])
        summary.computed[key] = {**counts, "rows": len(report.rows), "axis": len(axis)}
        summary.notes.extend(report.skipped)
        rows = list(report.rows)
        if held is not None:
            if not rows:
                summary.notes.append(
                    f"{day}: 다시 계산한 시장 폭이 비었다 — {held['version']} 을 그대로 둔다(빈 값으로 정정하지 않음)"
                )
                continue
            ts_ns = rows[0]["ts_ns"]
            fresh = {row["feature_id"] for row in rows}
            for feature in held["rows"]:
                name = feature[len(FEATURE_PREFIX):]
                if feature in fresh or name not in FIELD_KINDS:
                    continue
                # Blank in the newer panel: MISSING under the new version, else the older value shows through
                # (a field already MISSING stays MISSING, so an unchanged blank compares equal).
                rows.append(feature_row("US", feature, ts_ns, now_ns, kind=FIELD_KINDS[name], version=version))
            before, after = _values(held["rows"].values()), _values(rows)
            if after == before:
                summary.unchanged.append(key)
                continue
            changed = sorted(f for f in set(before) | set(after) if before.get(f) != after.get(f))
            summary.restated[key] = {"from": held["version"], "to": version, "changed": changed}
        if rows:
            rows[0] = {**rows[0], REV_KEY: _d1_lineage(key, version, generations)}
        for row in rows:
            partition = stockcore.market_features_partition("US", row["ts_ns"])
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
            label="us_market_daily",
        )
        summary.rows_added += len(outcome.added)
        summary.notes.extend(outcome.notes)
        if outcome.generation is not None:
            summary.generations[partition] = outcome.generation
    return summary


def has_corporate_action_jump(
    series: Sequence[tuple[str, float]],
    *,
    max_abs_log_return: float = CORPORATE_ACTION_LOG_RETURN_LIMIT,
) -> bool:
    """The same guard as a Python ``ca_jump`` for ``BreadthInternalsAccumulator``: is there an adjacent-session
    move ``|ln(close / previous)| ≥ max_abs_log_return`` in ``series`` (``(YYYYMMDD, close)`` ascending)?

    A non-positive close breaks the chain (the next positive close has no previous one); the whole window is
    judged, never the stretch after a jump.
    """
    previous: float | None = None
    for _date, close in series:
        if close <= 0:
            previous = None
            continue
        if previous is not None and abs(math.log(close / previous)) >= max_abs_log_return:
            return True
        previous = close
    return False


__all__ = [
    "BREADTH_AXIS_SESSIONS",
    "CATCH_UP_SESSIONS",
    "CORPORATE_ACTION_LOG_RETURN_LIMIT",
    "UsMarketDailySummary",
    "collect_us_market_daily",
    "committed_breadth",
    "has_corporate_action_jump",
    "recorded_sessions",
]
