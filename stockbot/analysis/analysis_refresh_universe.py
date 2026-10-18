"""Which deep analyses the batch refresh runs, in which order — from the sources that are current.

Until 2026-10-04 the batch (`scripts/ops/data_jobs/company_analysis.py`) refreshed the watchlist and the
newest unexpired scan-candidate file. KR candidate files stopped on 09-25 with the legacy scan, so the
KR batch saw ~16-24 watchlist names; 645 of the 684 stored KR analyses were left as the retired
producer made them (09-09..09-23, consensus / investor flow / credit balance / short flow sections
"provider not configured"), and large caps (NAVER, LG화학 · META, GOOGL) had none.

The refresh population now comes from (tier order — a symbol counts under its first tier):

1. ``HOLDING``          the Rust runner's held lots (``open_positions`` with ``qty_raw != 0``, oldest first)
2. ``RUNNER_CANDIDATE`` the runner's open candidates (not ``CLOSED``; ``SCENARIO_READY`` first, newest first)
3. ``DESK_DEMAND``      instruments the owner asked the desk to analyse (``analysis_requests.sqlite``,
                        last :data:`DESK_DEMAND_DAYS` days, newest first)
4. ``WATCHLIST``        the active watchlist
5. ``COVERAGE``         a ranked coverage set — KR: the KOSPI200 + KOSDAQ150 constituents of the
                        newest KIS stock-master index-flag snapshot received at the decision time
                        (lake ``relations`` ``source=kis_master_index``), US: common stocks of the US
                        master by mean 20-session turnover (lake D1); both ranked by that turnover
6. ``STORED``           every other stored analysis (the backlog the retired producer left)

Tiers 1-2 are the runner's own statement (``stockbot.analysis.holding_events.read_runner_interest``,
``runtime.sqlite`` read-only, with its heartbeat as-of); the scan-candidate files are not read and nothing
stands in for them (lead 6e 2026-10-14).

A symbol is *due* when its stored analysis is ``MISSING``, was made by the retired path
(``RETIRED_PATH`` — a section the current producer supplies was stored as "provider not configured"),
or is ``STALE`` (``pit_cutoff`` older than the tier's age limit — 1-4 use the short limit, 5-6 the long
one). Order = tier, then ``RETIRED_PATH`` before the others, then the source's own order (``MISSING``
and ``STALE`` keep the source order — a coverage name's turnover rank, ``STORED`` the oldest
``pit_cutoff`` first). The job runs the head of this list within its per-run
``--limit`` and per-day ``--daily-budget`` and logs how many due names it left.

No trading authority: these lists only choose what to *analyse*; nothing here selects, sizes or orders.
"""
from __future__ import annotations

import json
import math
import sqlite3
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

TIERS = ("HOLDING", "RUNNER_CANDIDATE", "DESK_DEMAND", "WATCHLIST", "COVERAGE", "STORED")
#: Tiers refreshed on the long age limit (a broad set refreshed in rotation, not daily).
LONG_AGE_TIERS = frozenset({"COVERAGE", "STORED"})
REASONS = ("RETIRED_PATH", "MISSING", "STALE")
#: Desk requests this recent keep their instrument in the refresh population.
DESK_DEMAND_DAYS = 30
#: Sessions of the turnover rank (mean close x volume over the bars present in this window).
TURNOVER_SESSIONS = 20
#: A symbol with fewer bars than this in the window is ranked after every measured one.
TURNOVER_MIN_BARS = 10
_NOT_CONFIGURED = "provider not configured"
_RUNTIME_READ_TIMEOUT_S = 0.25


@dataclass(frozen=True)
class StoredState:
    pit_cutoff: datetime | None
    #: Sections the current producer supplies that this document stored as "provider not configured".
    retired_sections: tuple[str, ...] = ()


@dataclass(frozen=True)
class RefreshItem:
    symbol: str
    tier: str
    reason: str
    #: Position inside the tier's own source list (0 = first).
    rank: int


@dataclass(frozen=True)
class RefreshPlan:
    due: tuple[RefreshItem, ...]
    #: Per tier: names seen in the tier (after earlier tiers took theirs) and how many were fresh.
    seen: Mapping[str, int]
    fresh: Mapping[str, int]


def _parse_iso(value: object) -> datetime | None:
    if not isinstance(value, str) or not value:
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    return parsed if parsed.tzinfo is not None else None


def _state(pit_cutoff: object, sections: Iterable[object]) -> StoredState:
    retired = tuple(sorted({
        str(section.get("section"))
        for section in sections
        if isinstance(section, dict) and _NOT_CONFIGURED in str(section.get("blank_reason") or "")
    }))
    return StoredState(_parse_iso(pit_cutoff), retired)


def stored_states(texts: Iterable[tuple[str, str]]) -> dict[str, StoredState]:
    """``(symbol, stored text)`` of the current analyses → their refresh-relevant state. A document
    that does not parse counts as missing (it is refreshed, not trusted)."""
    out: dict[str, StoredState] = {}
    for symbol, text in texts:
        try:
            doc = json.loads(text)
        except ValueError:
            continue
        if not isinstance(doc, dict):
            continue
        out[symbol] = _state(doc.get("pit_cutoff"), ((doc.get("evidence") or {}).get("sections")) or [])
    return out


def stored_states_of(rows: Iterable[Mapping[str, Any]]) -> dict[str, StoredState]:
    """The same states from :func:`stockbot.shared.analysis_lake.deep_states` rows (the documents
    never leave the lake's reader): a row whose document did not read as an object
    (``sections`` ``None``) counts as missing, as in :func:`stored_states`."""
    return {
        str(row["symbol"]): _state(row.get("pit_cutoff"), row["sections"])
        for row in rows
        if row.get("sections") is not None
    }


def due_reason(state: StoredState | None, *, now: datetime, max_age: timedelta) -> str | None:
    if state is None:
        return "MISSING"
    if state.retired_sections:
        return "RETIRED_PATH"
    if state.pit_cutoff is None or now - state.pit_cutoff > max_age:
        return "STALE"
    return None


def refresh_plan(
    sources: Mapping[str, Sequence[str]],
    stored: Mapping[str, StoredState],
    *,
    now: datetime,
    max_age: timedelta,
    long_max_age: timedelta,
    normalize: Callable[[str], str | None] = lambda symbol: symbol,
) -> RefreshPlan:
    """Due refresh items in run order (module docstring). ``sources`` maps a tier name to its symbols
    in the source's own order; the ``STORED`` tier is filled here from ``stored`` (oldest first).
    ``normalize`` returns the producer's symbol form or ``None`` for an unusable one (skipped)."""
    lists = {tier: list(sources.get(tier, ())) for tier in TIERS if tier != "STORED"}
    lists["STORED"] = [
        symbol for symbol, _ in sorted(
            stored.items(),
            key=lambda kv: (kv[1].pit_cutoff or datetime.min.replace(tzinfo=UTC), kv[0]),
        )
    ]
    taken: set[str] = set()
    items: list[RefreshItem] = []
    seen: dict[str, int] = {}
    fresh: dict[str, int] = {}
    for tier in TIERS:
        limit = long_max_age if tier in LONG_AGE_TIERS else max_age
        rank = 0
        for raw in lists[tier]:
            symbol = normalize(raw)
            if symbol is None or symbol in taken:
                continue
            taken.add(symbol)
            seen[tier] = seen.get(tier, 0) + 1
            reason = due_reason(stored.get(symbol), now=now, max_age=limit)
            if reason is None:
                fresh[tier] = fresh.get(tier, 0) + 1
            else:
                items.append(RefreshItem(symbol, tier, reason, rank))
            rank += 1
    items.sort(key=lambda item: (TIERS.index(item.tier), item.reason != "RETIRED_PATH", item.rank))
    return RefreshPlan(tuple(items), seen, fresh)


# ── sources ───────────────────────────────────────────────────────────────────


def desk_demand_symbols(db: Path, market: str, *, now: datetime, days: int = DESK_DEMAND_DAYS) -> list[str]:
    """Instruments of ``market`` the owner asked the desk to analyse in the last ``days`` (newest
    request first) — ``analysis_requests.sqlite`` opened read-only. Missing file = none."""
    if not db.is_file():
        return []
    since_us = int((now - timedelta(days=days)).timestamp() * 1_000_000)
    conn = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=_RUNTIME_READ_TIMEOUT_S)
    try:
        conn.execute("PRAGMA query_only = 1")
        rows = conn.execute(
            "SELECT symbol, MAX(requested_at_us) FROM requests WHERE market = ? AND requested_at_us >= ? "
            "GROUP BY symbol ORDER BY MAX(requested_at_us) DESC, symbol",
            (market, since_us),
        ).fetchall()
    finally:
        conn.close()
    return [str(symbol) for symbol, _at in rows]


def turnover_rank(
    symbols: Sequence[str], panel_bars: Mapping[str, Mapping[str, Sequence[Any]]], sessions: Sequence[str],
) -> tuple[list[str], int]:
    """``symbols`` ordered by mean close x volume over the bars present in ``sessions`` (``YYYYMMDD``),
    highest first; a symbol with fewer than :data:`TURNOVER_MIN_BARS` such bars goes after the measured
    ones in its original order. Returns (order, number measured)."""
    window = set(sessions)
    measured: list[tuple[float, int, str]] = []
    unmeasured: list[str] = []
    for position, symbol in enumerate(symbols):
        lane = panel_bars.get(symbol) or {}
        values = [
            float(close) * float(volume)
            for day, close, volume in zip(
                lane.get("days") or (), lane.get("close") or (), lane.get("volume") or (), strict=False,
            )
            if day in window and close is not None and volume is not None
            and math.isfinite(float(close)) and math.isfinite(float(volume))
        ]
        if len(values) < TURNOVER_MIN_BARS:
            unmeasured.append(symbol)
        else:
            measured.append((-math.fsum(values) / len(values), position, symbol))
    measured.sort()
    return [symbol for _neg, _pos, symbol in measured] + unmeasured, len(measured)


def lake_turnover_rank(
    canonical_root: Path, market: str, symbols: Sequence[str], *, now: datetime,
) -> tuple[list[str], str]:
    """:func:`turnover_rank` over the lake D1 (``stockcore.bars_daily_panel``, rows known at ``now``)
    for the last :data:`TURNOVER_SESSIONS` closed sessions. Returns (order, note)."""
    import stockcore

    from stockbot.shared.calendar_sessions import exchange_sessions

    now_ns = int(now.timestamp() * 1_000_000_000)
    today = now.astimezone(UTC).date()
    closed = [
        day.strftime("%Y%m%d")
        for day, close_ns in exchange_sessions(market, today - timedelta(days=TURNOVER_SESSIONS * 2 + 20), today)
        if close_ns <= now_ns
    ][-TURNOVER_SESSIONS:]
    if not closed:
        return list(symbols), "거래대금 창 세션 없음 — 원래 순서"
    start = f"{closed[0][:4]}-{closed[0][4:6]}-{closed[0][6:]}"
    end = f"{closed[-1][:4]}-{closed[-1][4:6]}-{closed[-1][6:]}"
    panel = stockcore.bars_daily_panel(
        str(canonical_root), market, start, end, symbols=list(symbols), known_at_ns=now_ns,
    )
    order, measured = turnover_rank(symbols, panel["bars"], closed)
    return order, f"lake D1 {start}..{end} 거래대금 순위 {measured}/{len(symbols)}"


def kr_index_constituents(canonical_root: Path, *, now: datetime) -> tuple[list[str], str]:
    """KOSPI200 + KOSDAQ150 constituent codes of the newest snapshot received at or before ``now``
    (lake ``relations`` ``source=kis_master_index`` — the KIS stock masters' index flags,
    :func:`stockbot_io.kr_index_membership.load_index_membership`). No snapshot yet raises its
    ``IndexMembershipError`` (``NO_SNAPSHOT``); nothing stands in for it (the paper contest list is
    a fixed 2026-09-21 list for the contest, not this set). The label names the source and the
    snapshot date."""
    from stockbot_io.kr_index_membership import load_index_membership

    membership = load_index_membership(canonical_root, int(now.timestamp() * 1_000_000_000))
    return [member.code for member in membership.members], (
        f"KOSPI200+KOSDAQ150 구성종목 {len(membership)} — {membership.describe()}"
    )


def us_common_symbols(master: Mapping[str, Any] | None) -> list[str]:
    """Common stocks of the US master (``us_universe_master.v1``) by the v4 name rules — preferreds,
    debt, structured products, funds and special listings out (a v3 master still on disk carries
    them)."""
    from stockbot.markets.us.sources.nasdaq_universe import (
        _classify_symbol,
        _is_non_common_security_name,
        _non_common_listing_kind,
    )

    out: list[str] = []
    for row in (master or {}).get("symbols") or []:
        if not isinstance(row, dict) or not row.get("symbol"):
            continue
        symbol = str(row["symbol"]).upper()
        name = str(row.get("name") or "")
        if (
            _classify_symbol(symbol) is None
            or _is_non_common_security_name(name)
            or _non_common_listing_kind(name) is not None
        ):
            continue
        out.append(symbol)
    return out


__all__ = [
    "DESK_DEMAND_DAYS",
    "LONG_AGE_TIERS",
    "REASONS",
    "TIERS",
    "RefreshItem",
    "RefreshPlan",
    "StoredState",
    "desk_demand_symbols",
    "due_reason",
    "kr_index_constituents",
    "lake_turnover_rank",
    "refresh_plan",
    "stored_states",
    "stored_states_of",
    "turnover_rank",
    "us_common_symbols",
]
