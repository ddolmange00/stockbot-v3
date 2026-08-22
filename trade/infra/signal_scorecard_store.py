"""Immutable signal issuance and exact-session outcome settlement."""

from __future__ import annotations

import json
import math
import sqlite3
import statistics
from collections.abc import Mapping
from pathlib import Path
from typing import Any


def wilson95(wins: int, n: int) -> tuple[float | None, float | None]:
    if n <= 0:
        return None, None
    z = 1.959963984540054
    p = wins / n
    denominator = 1 + z * z / n
    center = (p + z * z / (2 * n)) / denominator
    half = z * ((p * (1 - p) / n + z * z / (4 * n * n)) ** 0.5) / denominator
    return center - half, center + half


class SignalScorecardStore:
    def __init__(self, path: str | Path) -> None:
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        with self._connect() as connection:
            connection.executescript(
                """
                CREATE TABLE IF NOT EXISTS signals (
                  signal_id TEXT PRIMARY KEY,
                  issued_session TEXT NOT NULL,
                  direction TEXT NOT NULL,
                  reference_price REAL NOT NULL,
                  horizon_sessions INTEGER NOT NULL,
                  policy_version TEXT NOT NULL,
                  payload_json TEXT NOT NULL,
                  outcome_session TEXT,
                  outcome_price REAL,
                  signed_return REAL,
                  outcome_status TEXT NOT NULL DEFAULT 'PENDING'
                );
                CREATE INDEX IF NOT EXISTS signal_policy_horizon
                ON signals(policy_version, horizon_sessions, outcome_status);
                """
            )

    def _connect(self) -> sqlite3.Connection:
        connection = sqlite3.connect(self.path, timeout=10.0)
        connection.row_factory = sqlite3.Row
        connection.execute("PRAGMA journal_mode=WAL")
        connection.execute("PRAGMA busy_timeout=10000")
        return connection

    def record_signal(
        self,
        *,
        signal_id: str,
        issued_session: str,
        direction: str,
        reference_price: float,
        horizon_sessions: int,
        policy_version: str,
        **extra: Any,
    ) -> None:
        normalized_direction = direction.strip().upper()
        if normalized_direction not in {"LONG", "SHORT"}:
            raise ValueError("direction must be LONG or SHORT")
        if not math.isfinite(reference_price) or reference_price <= 0:
            raise ValueError("reference_price must be positive and finite")
        if horizon_sessions <= 0:
            raise ValueError("horizon_sessions must be positive")
        payload = {
            "signal_id": signal_id,
            "issued_session": issued_session,
            "direction": normalized_direction,
            "reference_price": float(reference_price),
            "horizon_sessions": int(horizon_sessions),
            "policy_version": policy_version,
            **extra,
        }
        canonical = json.dumps(payload, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
        with self._connect() as connection:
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
                  signal_id, issued_session, direction, reference_price,
                  horizon_sessions, policy_version, payload_json
                ) VALUES (?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    signal_id, issued_session, normalized_direction, float(reference_price),
                    int(horizon_sessions), policy_version, canonical,
                ),
            )

    def settle_due_signals(self, closes_by_session: Mapping[str, float]) -> int:
        closes = sorted(
            (str(session), float(price))
            for session, price in closes_by_session.items()
            if math.isfinite(float(price)) and float(price) > 0
        )
        settled = 0
        with self._connect() as connection:
            pending = connection.execute(
                "SELECT * FROM signals WHERE outcome_status='PENDING' ORDER BY issued_session"
            ).fetchall()
            for row in pending:
                future = [(session, price) for session, price in closes if session > row["issued_session"]]
                horizon = int(row["horizon_sessions"])
                if len(future) < horizon:
                    continue
                outcome_session, outcome_price = future[horizon - 1]
                raw_return = outcome_price / float(row["reference_price"]) - 1.0
                signed_return = raw_return if row["direction"] == "LONG" else -raw_return
                status = "WIN" if signed_return > 0 else ("LOSS" if signed_return < 0 else "FLAT")
                connection.execute(
                    """
                    UPDATE signals
                    SET outcome_session=?, outcome_price=?, signed_return=?, outcome_status=?
                    WHERE signal_id=? AND outcome_status='PENDING'
                    """,
                    (outcome_session, outcome_price, signed_return, status, row["signal_id"]),
                )
                settled += 1
        return settled

    def get(self, signal_id: str) -> dict[str, Any] | None:
        with self._connect() as connection:
            row = connection.execute("SELECT * FROM signals WHERE signal_id=?", (signal_id,)).fetchone()
        return dict(row) if row is not None else None

    def summarize(self, policy_version: str, horizon: int) -> dict[str, Any]:
        with self._connect() as connection:
            rows = connection.execute(
                """
                SELECT outcome_status, signed_return
                FROM signals WHERE policy_version=? AND horizon_sessions=?
                """,
                (policy_version, horizon),
            ).fetchall()
        completed = [row for row in rows if row["outcome_status"] != "PENDING"]
        returns = [float(row["signed_return"]) for row in completed if row["signed_return"] is not None]
        wins = sum(row["outcome_status"] == "WIN" for row in completed)
        low, high = wilson95(wins, len(completed))
        return {
            "policy_version": policy_version,
            "horizon_sessions": horizon,
            "n": len(completed),
            "pending_n": len(rows) - len(completed),
            "wins": wins,
            "hit_rate": wins / len(completed) if completed else None,
            "wilson95_low": low,
            "wilson95_high": high,
            "mean_signed_return": statistics.fmean(returns) if returns else None,
            "median_signed_return": statistics.median(returns) if returns else None,
        }


__all__ = ["SignalScorecardStore", "wilson95"]
