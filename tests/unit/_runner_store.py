"""Test helper — a Rust runner ``runtime.sqlite`` built from the golden DDL, and its ``shadow_config.v1``.

The store is the runtime's own schema (``rust/stock-domain/migrations/lease.sql`` + ``runtime.sql`` +
``lifecycle.sql`` — ``open_positions``, ``runtime_heartbeat``, ``candidate_record`` with their CHECKs), so
a fixture row the runtime could not write is refused here too. Used by the runner-interest reader's tests
(``stockbot.analysis.holding_events.read_runner_interest``) and its consumers'.
"""
from __future__ import annotations

import json
import sqlite3
from collections.abc import Iterable
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
MIGRATIONS = REPO / "rust" / "stock-domain" / "migrations"
DDL = ("lease.sql", "runtime.sql", "lifecycle.sql")

#: ``(position_id, market, instrument_id, qty_raw, opened_at_ns)``
Lot = tuple[str, str, str, int, int]
#: ``(instrument_id, state, created_at_ns)`` — a ``CLOSED`` one ends at ``created_at_ns + 1``.
Candidate = tuple[str, str, int]


def runner_store(
    state_dir: Path,
    *,
    lots: Iterable[Lot] = (),
    candidates: Iterable[Candidate] = (),
    heartbeats: Iterable[tuple[str, int]] = (),
    tables: tuple[str, ...] = DDL,
) -> Path:
    """``<state_dir>/runtime.sqlite`` with the given rows; ``heartbeats`` = ``(writer, sent_at_ns)``."""
    state_dir.mkdir(parents=True, exist_ok=True)
    db = state_dir / "runtime.sqlite"
    conn = sqlite3.connect(db)
    try:
        for name in tables:
            conn.executescript((MIGRATIONS / name).read_text(encoding="utf-8"))
        for position_id, market, instrument, qty, opened in lots:
            conn.execute(
                "INSERT INTO open_positions (position_id, account_id, market, instrument_id, qty_raw,"
                " qty_scale, avg_price_raw, price_scale, management_owner_strategy,"
                " strategy_package_id, package_hash, package_version, originating_scenario_id,"
                " originating_scenario_revision, position_policy_version, entry_decision_id,"
                " opened_at_ns, updated_at_ns) VALUES (?, ?, ?, ?, ?, 0, 1000, 0, 'S04', 'pkg', ?,"
                " '1.1.0', 'scn', 1, 'pm.v1', 'dec', ?, ?)",
                (position_id, f"{market}-ACCT", market, instrument, qty, "b" * 64, opened, opened),
            )
        for epoch, (instrument, state, created) in enumerate(candidates, start=1):
            candidate_id = f"{instrument}:S04@1.0.0:core:DAYS:{epoch}"
            entry = "WATCH" if state == "SCENARIO_READY" else None
            terminal = {"reason": "HORIZON_EXPIRED", "at_ns": created + 1} if state == "CLOSED" else None
            record = {
                "id": candidate_id, "state": state, "entry": entry, "discovery_axis": "STRUCTURAL",
                "created": {"decision_at_ns": created}, "revision": 0, "terminal": terminal,
            }
            conn.execute(
                "INSERT INTO candidate_record (candidate_id, instrument_id, strategy_id, strategy_version,"
                " structural_scope, horizon, discovery_epoch, state, entry_state, discovery_axis,"
                " created_at_ns, revision, row_version, terminal_reason, ended_at_ns, record_json)"
                " VALUES (?, ?, 'S04', '1.0.0', 'core', 'DAYS', ?, ?, ?, 'STRUCTURAL', ?, 0, 1, ?, ?, ?)",
                (candidate_id, instrument, epoch, state, entry, created,
                 terminal["reason"] if terminal else None, terminal["at_ns"] if terminal else None,
                 json.dumps(record)),
            )
        for pid, (writer, sent_at) in enumerate(heartbeats, start=1):
            conn.execute(
                "INSERT INTO runtime_heartbeat (writer, pid, sequence, execution_mode, sent_at_ns, phase)"
                " VALUES (?, ?, 1, 'SHADOW', ?, 'READY')",
                (writer, pid, sent_at),
            )
        conn.commit()
    finally:
        conn.close()
    return db


def shadow_config(path: Path, instruments: Iterable[tuple[str, str, str]]) -> Path:
    """``shadow_config.v1`` naming ``(instrument_id, market, symbol)``."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"schema": "shadow_config.v1", "instruments": [
        {"instrument_id": iid, "venue_symbol": {"market": market, "symbol": symbol}}
        for iid, market, symbol in instruments
    ]}), encoding="utf-8")
    return path
