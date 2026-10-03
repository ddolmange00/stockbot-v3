"""STR-9 — the ``holding_events`` collection axis: the Rust runner's held KR symbols as targets,
the KIS stock status per symbol, nothing joined (the join is ``stock-surface``'s
``ui.runtime_holding_events.v1``).

The runner store is created from the golden DDL (``rust/stock-domain/migrations/lease.sql`` +
``runtime.sql``) in WAL mode, as the runtime writes it; KIS is replaced by the injected
``status_lookup`` seam (no network).
"""
from __future__ import annotations

import json
import sqlite3
from pathlib import Path

import pytest

from stockbot.analysis import holding_events as subject
from stockbot.analysis.holding_events import (
    KR_HOLDING_STATUS_FILENAME,
    KR_HOLDING_STATUS_SCHEMA,
    HeldTargets,
    read_held_kr_symbols,
    refresh_holding_events,
)
from stockbot.markets.kr.gates.stock_status import StockStatus
from stockbot.shared.utils.env_loader import Settings

REPO = Path(__file__).resolve().parents[2]
MIGRATIONS = REPO / "rust" / "stock-domain" / "migrations"


def _halted() -> StockStatus:
    return StockStatus(
        status_code="58", status_key="trading_halt", status_label="거래정지",
        mrkt_warn_code="00", mrkt_warn_key="none", mrkt_warn_label="",
        sltr_yn="N", temp_stop_yn="Y", mang_issu_yn="N",
        tradeable=False, block_reasons=("거래정지(temp_stop_yn)",),
    )


def _runtime(db: Path) -> sqlite3.Connection:
    """A runtime store with the golden DDL and four open lots; the writer connection stays open."""
    db.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(db)
    conn.execute("PRAGMA journal_mode = WAL")
    for name in ("lease.sql", "runtime.sql"):
        conn.executescript((MIGRATIONS / name).read_text(encoding="utf-8"))
    lots = [
        ("p-1", "KR-ACCT", "KR", "KR:005930", 20),
        ("p-2", "KR-ACCT", "KR", "KR:000660", 10),
        ("p-3", "KR-ACCT", "KR", "KR:005930", 30),   # a second lot of the same instrument
        ("p-4", "KR-ACCT", "KR", "KR:999999", 40),   # the deployment does not name it
        ("p-5", "US-ACCT", "US", "US:AAPL", 5),
    ]
    for position_id, account, market, instrument, opened in lots:
        conn.execute(
            "INSERT INTO open_positions (position_id, account_id, market, instrument_id, qty_raw,"
            " qty_scale, avg_price_raw, price_scale, management_owner_strategy,"
            " strategy_package_id, package_hash, package_version, originating_scenario_id,"
            " originating_scenario_revision, position_policy_version, entry_decision_id,"
            " opened_at_ns, updated_at_ns) VALUES (?, ?, ?, ?, 1, 0, 1000, 0, 'S04', 'pkg', ?,"
            " '1.1.0', 'scn', 1, 'pm.v1', 'dec', ?, ?)",
            (position_id, account, market, instrument, "b" * 64, opened, opened),
        )
    conn.commit()
    return conn


def _shadow_config(path: Path) -> Path:
    item = lambda iid, market, symbol: {  # noqa: E731
        "instrument_id": iid, "venue_symbol": {"market": market, "symbol": symbol},
    }
    path.write_text(json.dumps({"schema": "shadow_config.v1", "instruments": [
        item("KR:005930", "KR", "005930"),
        item("KR:000660", "KR", "000660"),
        item("US:AAPL", "US", "AAPL"),
    ]}), encoding="utf-8")
    return path


def test_targets_are_the_runners_kr_lots_read_without_blocking_the_writer(tmp_path) -> None:
    state = tmp_path / "state"
    writer = _runtime(state / "runtime.sqlite")
    config = _shadow_config(tmp_path / "shadow_config.json")
    try:
        # The runtime is mid-write: a WAL reader neither waits for it nor takes a lock.
        writer.execute("BEGIN IMMEDIATE")
        writer.execute(
            "INSERT INTO runtime_heartbeat (writer, pid, sequence, execution_mode, sent_at_ns, phase)"
            " VALUES ('stock-runtime', 1, 1, 'SHADOW', 1, 'READY')"
        )
        targets = read_held_kr_symbols([(state, (config,))])
        writer.execute("COMMIT")
    finally:
        writer.close()
    # Oldest holding first, one entry per instrument, US and the unmapped id left out (and said).
    assert targets.symbols == ("000660", "005930")
    assert targets.status == "PARTIAL"
    assert "귀속하지 않는 보유 1건" in (targets.blank_reason or "")


def test_targets_never_pretend_nothing_is_held(tmp_path) -> None:
    assert read_held_kr_symbols([]).status == "NOT_CONFIGURED"
    config = _shadow_config(tmp_path / "shadow_config.json")
    missing = read_held_kr_symbols([(tmp_path / "nowhere", (config,))])
    assert missing.status == "UNREADABLE" and missing.symbols == ()
    assert "없음" in (missing.blank_reason or "")
    damaged_dir = tmp_path / "damaged"
    damaged_dir.mkdir()
    (damaged_dir / "runtime.sqlite").write_bytes(b"not a database at all")
    damaged = read_held_kr_symbols([(damaged_dir, (config,))])
    assert damaged.status == "UNREADABLE"
    assert sorted(p.name for p in damaged_dir.iterdir()) == ["runtime.sqlite"], "the reader wrote"


def test_status_is_collected_per_target_and_a_failure_is_its_own_row(tmp_path) -> None:
    targets = HeldTargets("OK", ("005930", "000660"))
    lookups: list[str] = []

    def lookup(symbol: str) -> StockStatus | None:
        lookups.append(symbol)
        return _halted() if symbol == "005930" else None

    result = refresh_holding_events(
        Settings({}, "test"), tmp_path, targets=targets, status_lookup=lookup,
    )
    doc = json.loads((tmp_path / KR_HOLDING_STATUS_FILENAME).read_text(encoding="utf-8"))
    assert lookups == ["005930", "000660"]
    assert doc["schema"] == KR_HOLDING_STATUS_SCHEMA
    assert doc["lookup"] == {"status": "OK", "blank_reason": None}
    assert doc["targets"]["symbols"] == ["005930", "000660"]
    assert doc["rows"] == [
        {"symbol": "005930", "status": "OBSERVED", "block_reasons": ["거래정지(temp_stop_yn)"]},
        {"symbol": "000660", "status": "FAILED", "error": "상태 응답 없음"},
    ]
    assert result["failed"] == 1
    # The joined file of the legacy axis is no longer written here.
    assert not (tmp_path / "holding_events.v1.json").exists()


def test_without_targets_no_client_is_built_and_the_reason_is_kept(tmp_path, monkeypatch) -> None:
    def refuse(_settings):
        raise AssertionError("a KIS client was built with nothing to ask")

    monkeypatch.setattr(subject, "_build_status_lookup", refuse)
    refresh_holding_events(Settings({}, "test"), tmp_path)
    doc = json.loads((tmp_path / KR_HOLDING_STATUS_FILENAME).read_text(encoding="utf-8"))
    assert doc["targets"]["status"] == "NOT_CONFIGURED"
    assert doc["lookup"]["status"] == "NOT_ATTEMPTED"
    assert "러너 배포 미지정" in doc["lookup"]["blank_reason"]
    assert doc["rows"] == []


def test_a_missing_client_is_unavailable_not_zero_designations(tmp_path, monkeypatch) -> None:
    monkeypatch.setattr(subject, "_build_status_lookup", lambda _settings: None)
    refresh_holding_events(
        Settings({}, "test"), tmp_path, targets=HeldTargets("OK", ("005930",)),
    )
    doc = json.loads((tmp_path / KR_HOLDING_STATUS_FILENAME).read_text(encoding="utf-8"))
    assert doc["lookup"]["status"] == "UNAVAILABLE"
    assert doc["rows"] == []


@pytest.mark.parametrize("held", [0, subject.MAX_STATUS_SYMBOLS + 3])
def test_the_status_budget_is_counted_not_hidden(tmp_path, held) -> None:
    symbols = tuple(f"{n:06d}" for n in range(held))
    refresh_holding_events(
        Settings({}, "test"), tmp_path, targets=HeldTargets("OK", symbols),
        status_lookup=lambda _s: _halted(),
    )
    doc = json.loads((tmp_path / KR_HOLDING_STATUS_FILENAME).read_text(encoding="utf-8"))
    assert len(doc["rows"]) == min(held, subject.MAX_STATUS_SYMBOLS)
    assert doc["targets"]["truncated"] == max(0, held - subject.MAX_STATUS_SYMBOLS)


def test_a_refresh_under_rust_authority_reads_no_legacy_ledger(tmp_path) -> None:
    """The axis consumes neither the retired portfolio/scan graph nor the legacy ledger readers
    (``shared.contracts.legacy_holdings`` stays, with no consumer here)."""
    import os
    import subprocess
    import sys

    state = tmp_path / "rt"
    _runtime(state / "runtime.sqlite").close()
    config = _shadow_config(tmp_path / "shadow_config.json")
    script = "\n".join([
        "import json, sys",
        "from pathlib import Path",
        "from stockbot.analysis.holding_events import read_held_kr_symbols, refresh_holding_events",
        "from stockbot.shared.utils.env_loader import Settings",
        f"root = Path({str(tmp_path)!r})",
        f"targets = read_held_kr_symbols([(Path({str(state)!r}), (Path({str(config)!r}),))])",
        "result = refresh_holding_events(Settings({}, 'test'), root / 'state', targets=targets,"
        " status_lookup=lambda _s: None)",
        "assert result['status'] == 'OK', result",
        "assert targets.symbols == ('000660', '005930'), targets",
        "bad = sorted(m for m in sys.modules if m.startswith(('stockbot.portfolio',"
        " 'stockbot.position', 'stockbot.app.scan', 'stockbot.shared.contracts.legacy_holdings',"
        " 'stockbot.shared.contracts.portfolio_ledger')))",
        "assert not bad, bad",
    ])
    env = {
        **os.environ, "STOCKBOT_TRADING_AUTHORITY": "rust", "PYTHONPATH": str(REPO),
        "PYTHONDONTWRITEBYTECODE": "1",
    }
    result = subprocess.run(
        [sys.executable, "-c", script], cwd=REPO, env=env,
        capture_output=True, text=True, timeout=120,
    )
    assert result.returncode == 0, result.stdout[-2000:] + result.stderr[-2000:]
