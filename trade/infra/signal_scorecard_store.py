"""Immutable per-symbol signal issuance and exact-session outcome settlement.

Honesty contract
----------------
* A signal belongs to **one symbol**.  ``symbol``/``market`` are part of the immutable
  payload and settlement reads that symbol's own closes only, so another symbol's close
  can never decide this signal's outcome.
* The outcome session comes from the caller supplied trading-day calendar
  (``expected_sessions``), never from "whichever closes happen to be in the map".  Without
  a calendar the store cannot tell a real h-th trading day from a shifted one, so the
  calendar is a required argument rather than an optional refinement.
* ``signed_return_gross`` is a gross price return.  Fees, tax, slippage, gaps and partial
  fills are **not** applied - it measures signal direction quality, not realised P&L.
* Unusable inputs stay unusable: a corrupt close is skipped and counted, a missing session
  keeps the signal ``PENDING`` with the missing sessions named, and an unreadable schema
  raises instead of being reinterpreted.
"""

from __future__ import annotations

import json
import math
import sqlite3
import statistics
from collections.abc import Iterator, Mapping, Sequence
from contextlib import closing, contextmanager
from datetime import datetime
from itertools import pairwise
from pathlib import Path
from typing import Any

SCHEMA_VERSION = 2

_SESSION_HINT = "session keys are compact trading days like '20260821'"

_REQUIRED_COLUMNS = frozenset(
    {
        "signal_id",
        "symbol",
        "market",
        "issued_session",
        "direction",
        "reference_price",
        "horizon_sessions",
        "policy_version",
        "payload_json",
        "outcome_session",
        "outcome_price",
        "signed_return_gross",
        "outcome_status",
    }
)


class SignalScorecardSchemaError(RuntimeError):
    """Existing database file does not match the current scorecard schema.

    Raised instead of reinterpreting old rows under new column meanings: a v1 database has
    no symbol axis, so its rows cannot be re-read as per-symbol signals without inventing
    the symbol.
    """


def wilson95(wins: int, n: int) -> tuple[float | None, float | None]:
    """Wilson 95% interval for ``wins`` out of ``n`` **decided** trials.

    ``n`` must be the same denominator as the reported hit rate (wins + losses); passing a
    denominator that includes undecided/FLAT outcomes understates the interval centre.
    """
    if n <= 0:
        return None, None
    z = 1.959963984540054
    p = wins / n
    denominator = 1 + z * z / n
    center = (p + z * z / (2 * n)) / denominator
    half = z * ((p * (1 - p) / n + z * z / (4 * n * n)) ** 0.5) / denominator
    return center - half, center + half


def _normalize_session(value: Any, *, field: str) -> str:
    text = str(value).strip()
    if len(text) != 8 or not text.isdigit():
        raise ValueError(f"{field}={value!r} is not a valid session key; {_SESSION_HINT}")
    try:
        datetime.strptime(text, "%Y%m%d")
    except ValueError as exc:
        raise ValueError(f"{field}={value!r} is not a real calendar date; {_SESSION_HINT}") from exc
    return text


def _normalize_code(value: Any, *, field: str) -> str:
    text = str(value).strip().upper()
    if not text:
        raise ValueError(f"{field} is required")
    return text


def _coerce_close(value: Any) -> float | None:
    """Return a usable close price, or ``None`` when the entry is unusable.

    A corrupt entry is isolated rather than raised: one broken quote in a close map must not
    stop every other symbol of the same settlement pass from settling.  The caller still
    learns about it through the returned ``corrupt_closes`` count.
    """
    if value is None or isinstance(value, bool):
        return None
    try:
        price = float(value)
    except (TypeError, ValueError):
        return None
    if not math.isfinite(price) or price <= 0:
        return None
    return price


class SignalScorecardStore:
    def __init__(self, path: str | Path) -> None:
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        with closing(self._connect()) as connection, self._transaction(connection):
            self._ensure_schema(connection)

    def _connect(self) -> sqlite3.Connection:
        # isolation_level=None keeps sqlite3 out of implicit transaction control so writers
        # can take an explicit BEGIN IMMEDIATE lock before the read that guards the write.
        connection = sqlite3.connect(self.path, timeout=10.0, isolation_level=None)
        connection.row_factory = sqlite3.Row
        connection.execute("PRAGMA journal_mode=WAL")
        connection.execute("PRAGMA busy_timeout=10000")
        return connection

    @contextmanager
    def _transaction(self, connection: sqlite3.Connection) -> Iterator[sqlite3.Connection]:
        connection.execute("BEGIN IMMEDIATE")
        try:
            yield connection
        except BaseException:
            connection.rollback()
            raise
        connection.commit()

    def _ensure_schema(self, connection: sqlite3.Connection) -> None:
        version = int(connection.execute("PRAGMA user_version").fetchone()[0])
        exists = (
            connection.execute(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='signals'"
            ).fetchone()
            is not None
        )
        if not exists:
            connection.execute(
                """
                CREATE TABLE signals (
                  signal_id TEXT PRIMARY KEY,
                  symbol TEXT NOT NULL,
                  market TEXT NOT NULL,
                  issued_session TEXT NOT NULL,
                  direction TEXT NOT NULL,
                  reference_price REAL NOT NULL,
                  horizon_sessions INTEGER NOT NULL,
                  policy_version TEXT NOT NULL,
                  payload_json TEXT NOT NULL,
                  outcome_session TEXT,
                  outcome_price REAL,
                  signed_return_gross REAL,
                  outcome_status TEXT NOT NULL DEFAULT 'PENDING'
                )
                """
            )
            connection.execute(
                """
                CREATE INDEX signal_policy_horizon
                ON signals(policy_version, horizon_sessions, outcome_status)
                """
            )
            connection.execute(
                "CREATE INDEX signal_symbol_status ON signals(symbol, outcome_status)"
            )
            connection.execute(f"PRAGMA user_version={SCHEMA_VERSION}")
            return
        columns = {str(row[1]) for row in connection.execute("PRAGMA table_info(signals)")}
        if version != SCHEMA_VERSION or not columns >= _REQUIRED_COLUMNS:
            raise SignalScorecardSchemaError(
                f"{self.path} holds scorecard schema version {version} "
                f"(columns={sorted(columns)}), expected version {SCHEMA_VERSION} with "
                f"{sorted(_REQUIRED_COLUMNS)}. Migrate or remove the file explicitly; old "
                "rows are not reinterpreted under the current schema."
            )

    def record_signal(
        self,
        *,
        signal_id: str,
        symbol: str,
        market: str,
        issued_session: str,
        direction: str,
        reference_price: float,
        horizon_sessions: int,
        policy_version: str,
        **extra: Any,
    ) -> None:
        """Persist one immutable signal.

        Re-recording the exact same payload is a no-op (settlement replays are safe); the
        same ``signal_id`` with any different field raises ``ValueError`` instead of
        rewriting history.
        """
        normalized_symbol = _normalize_code(symbol, field="symbol")
        normalized_market = _normalize_code(market, field="market")
        normalized_session = _normalize_session(issued_session, field="issued_session")
        normalized_direction = direction.strip().upper()
        if normalized_direction not in {"LONG", "SHORT"}:
            raise ValueError("direction must be LONG or SHORT")
        if not math.isfinite(reference_price) or reference_price <= 0:
            raise ValueError("reference_price must be positive and finite")
        if horizon_sessions <= 0:
            raise ValueError("horizon_sessions must be positive")
        payload = {
            "signal_id": signal_id,
            "symbol": normalized_symbol,
            "market": normalized_market,
            "issued_session": normalized_session,
            "direction": normalized_direction,
            "reference_price": float(reference_price),
            "horizon_sessions": int(horizon_sessions),
            "policy_version": policy_version,
            **extra,
        }
        canonical = json.dumps(payload, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
        with closing(self._connect()) as connection, self._transaction(connection):
            # BEGIN IMMEDIATE holds the write lock across the read, so a concurrent writer
            # cannot slip an INSERT between this SELECT and the INSERT below and turn the
            # intended immutability ValueError into a raw IntegrityError.
            existing = connection.execute(
                "SELECT payload_json FROM signals WHERE signal_id=?", (signal_id,)
            ).fetchone()
            if existing is not None:
                if existing["payload_json"] != canonical:
                    raise ValueError(f"immutable signal conflict for {signal_id}")
                return
            connection.execute(
                """
                INSERT INTO signals (
                  signal_id, symbol, market, issued_session, direction, reference_price,
                  horizon_sessions, policy_version, payload_json
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    signal_id, normalized_symbol, normalized_market, normalized_session,
                    normalized_direction, float(reference_price), int(horizon_sessions),
                    policy_version, canonical,
                ),
            )

    def settle_due_signals(
        self,
        closes_by_symbol: Mapping[str, Mapping[str, Any]],
        *,
        expected_sessions: Sequence[str],
    ) -> dict[str, Any]:
        """Settle pending signals on their exact h-th trading day.

        ``closes_by_symbol`` maps ``symbol -> {session: close}``; only the signal's own
        symbol is consulted.  ``expected_sessions`` is the caller's trading-day calendar in
        chronological order - the outcome session is ``calendar[issued_index + horizon]``,
        so a hole in the close map can no longer promote a later session into the horizon
        slot.  Every session of the horizon window must carry a usable close; otherwise the
        signal stays ``PENDING`` and the missing sessions are reported, because a gap means
        the exact-session claim cannot be verified against the data actually supplied.

        Returns a report: ``settled``, ``pending`` (still unsettled rows), ``corrupt_closes``
        with ``corrupt_close_refs`` (``SYMBOL:session`` of skipped entries) and ``unsettled``
        rows carrying ``reason`` (``ISSUED_SESSION_NOT_IN_CALENDAR``, ``HORIZON_NOT_REACHED``,
        ``SYMBOL_NOT_PROVIDED``, ``CLOSE_MISSING``) and ``missing_sessions``.
        """
        calendar = self._normalize_calendar(expected_sessions)
        calendar_index = {session: index for index, session in enumerate(calendar)}
        closes, corrupt_refs = self._normalize_closes(closes_by_symbol)
        settled = 0
        unsettled: list[dict[str, Any]] = []
        with closing(self._connect()) as connection, self._transaction(connection):
            pending = connection.execute(
                """
                SELECT signal_id, symbol, issued_session, direction, reference_price,
                       horizon_sessions
                FROM signals WHERE outcome_status='PENDING'
                ORDER BY issued_session, signal_id
                """
            ).fetchall()
            for row in pending:
                symbol = str(row["symbol"])
                issued = str(row["issued_session"])
                horizon = int(row["horizon_sessions"])
                start = calendar_index.get(issued)
                if start is None:
                    unsettled.append(
                        self._unsettled(row, "ISSUED_SESSION_NOT_IN_CALENDAR", [])
                    )
                    continue
                window = list(calendar[start + 1: start + 1 + horizon])
                if len(window) < horizon:
                    unsettled.append(self._unsettled(row, "HORIZON_NOT_REACHED", []))
                    continue
                symbol_closes = closes.get(symbol)
                if symbol_closes is None:
                    unsettled.append(self._unsettled(row, "SYMBOL_NOT_PROVIDED", window))
                    continue
                missing = [session for session in window if session not in symbol_closes]
                if missing:
                    unsettled.append(self._unsettled(row, "CLOSE_MISSING", missing))
                    continue
                outcome_session = window[-1]
                outcome_price = symbol_closes[outcome_session]
                raw_return = outcome_price / float(row["reference_price"]) - 1.0
                signed_return = raw_return if row["direction"] == "LONG" else -raw_return
                status = "WIN" if signed_return > 0 else ("LOSS" if signed_return < 0 else "FLAT")
                cursor = connection.execute(
                    """
                    UPDATE signals
                    SET outcome_session=?, outcome_price=?, signed_return_gross=?,
                        outcome_status=?
                    WHERE signal_id=? AND outcome_status='PENDING'
                    """,
                    (
                        outcome_session, outcome_price, signed_return, status,
                        row["signal_id"],
                    ),
                )
                settled += cursor.rowcount
        return {
            "settled": settled,
            "pending": len(pending) - settled,
            "corrupt_closes": len(corrupt_refs),
            "corrupt_close_refs": corrupt_refs,
            "unsettled": unsettled,
        }

    @staticmethod
    def _unsettled(row: sqlite3.Row, reason: str, missing: Sequence[str]) -> dict[str, Any]:
        return {
            "signal_id": str(row["signal_id"]),
            "symbol": str(row["symbol"]),
            "issued_session": str(row["issued_session"]),
            "horizon_sessions": int(row["horizon_sessions"]),
            "reason": reason,
            "missing_sessions": list(missing),
        }

    @staticmethod
    def _normalize_calendar(expected_sessions: Sequence[str]) -> list[str]:
        if isinstance(expected_sessions, str):
            raise TypeError("expected_sessions must be a sequence of session keys, not a string")
        sessions = [
            _normalize_session(value, field="expected_sessions entry")
            for value in expected_sessions
        ]
        if not sessions:
            raise ValueError("expected_sessions must list the trading-day calendar")
        for previous, current in pairwise(sessions):
            if current <= previous:
                raise ValueError(
                    "expected_sessions must be strictly ascending unique session keys "
                    f"(got {previous} then {current})"
                )
        return sessions

    @staticmethod
    def _normalize_closes(
        closes_by_symbol: Mapping[str, Mapping[str, Any]],
    ) -> tuple[dict[str, dict[str, float]], list[str]]:
        normalized: dict[str, dict[str, float]] = {}
        corrupt: list[str] = []
        for raw_symbol, sessions in closes_by_symbol.items():
            symbol = _normalize_code(raw_symbol, field="closes_by_symbol key")
            if symbol in normalized:
                raise ValueError(f"closes_by_symbol has duplicate symbol {symbol}")
            if not isinstance(sessions, Mapping):
                raise TypeError(f"closes_by_symbol[{symbol}] must map session -> close")
            per_symbol: dict[str, float] = {}
            seen: set[str] = set()
            for raw_session, raw_price in sessions.items():
                session = _normalize_session(
                    raw_session, field=f"closes_by_symbol[{symbol}] session"
                )
                if session in seen:
                    raise ValueError(f"closes_by_symbol[{symbol}] has duplicate session {session}")
                seen.add(session)
                price = _coerce_close(raw_price)
                if price is None:
                    corrupt.append(f"{symbol}:{session}")
                    continue
                per_symbol[session] = price
            normalized[symbol] = per_symbol
        return normalized, sorted(corrupt)

    def get(self, signal_id: str) -> dict[str, Any] | None:
        with closing(self._connect()) as connection:
            row = connection.execute(
                "SELECT * FROM signals WHERE signal_id=?", (signal_id,)
            ).fetchone()
        return dict(row) if row is not None else None

    def summarize(
        self,
        policy_version: str,
        horizon: int,
        *,
        symbol: str | None = None,
    ) -> dict[str, Any]:
        """Summarize settled signals of one policy/horizon (optionally one symbol).

        ``hit_rate`` and the Wilson interval use the **decided** denominator
        (``wins + losses``).  FLAT outcomes carry no direction information, so counting them
        in the denominator only - as a non-win - biased the hit rate downwards; they are
        reported separately as ``flat_n`` and ``n`` keeps the completed total.

        Returns are gross (``mean_signed_return_gross`` / ``median_signed_return_gross``):
        no fees, tax or slippage are deducted.
        """
        normalized_symbol = _normalize_code(symbol, field="symbol") if symbol is not None else None
        query = """
            SELECT outcome_status, signed_return_gross
            FROM signals WHERE policy_version=? AND horizon_sessions=?
        """
        parameters: list[Any] = [policy_version, horizon]
        if normalized_symbol is not None:
            query += " AND symbol=?"
            parameters.append(normalized_symbol)
        with closing(self._connect()) as connection:
            rows = connection.execute(query, tuple(parameters)).fetchall()
        completed = [row for row in rows if row["outcome_status"] != "PENDING"]
        returns = [
            float(row["signed_return_gross"])
            for row in completed
            if row["signed_return_gross"] is not None
        ]
        wins = sum(row["outcome_status"] == "WIN" for row in completed)
        losses = sum(row["outcome_status"] == "LOSS" for row in completed)
        flat_n = sum(row["outcome_status"] == "FLAT" for row in completed)
        decided_n = wins + losses
        low, high = wilson95(wins, decided_n)
        return {
            "policy_version": policy_version,
            "horizon_sessions": horizon,
            "symbol": normalized_symbol,
            "n": len(completed),
            "pending_n": len(rows) - len(completed),
            "wins": wins,
            "losses": losses,
            "flat_n": flat_n,
            "decided_n": decided_n,
            "hit_rate": wins / decided_n if decided_n else None,
            "wilson95_low": low,
            "wilson95_high": high,
            "mean_signed_return_gross": statistics.fmean(returns) if returns else None,
            "median_signed_return_gross": statistics.median(returns) if returns else None,
        }


__all__ = ["SCHEMA_VERSION", "SignalScorecardSchemaError", "SignalScorecardStore", "wilson95"]
