"""STR-9 — the ``holding_events`` collection axis: the Rust runner's held KR symbols as targets,
the KIS stock status per symbol, nothing joined (the join is ``stock-surface``'s
``ui.runtime_holding_events.v1``).

The runner store is created from the golden DDL (``rust/stock-domain/migrations/lease.sql`` +
``runtime.sql``) in WAL mode, as the runtime writes it; KIS is replaced by the injected
``status_lookup`` seam (no network). The runner-interest reader the axis takes its targets from
(``read_runner_interest``) is tested at the end over the same DDL plus ``lifecycle.sql``.
"""
from __future__ import annotations

import json
import sqlite3
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.analysis import holding_events as subject
from stockbot.analysis.holding_events import (
    KR_HOLDING_STATUS_FILENAME,
    KR_HOLDING_STATUS_SCHEMA,
    HeldTargets,
    read_held_kr_symbols,
    read_runner_interest,
    refresh_holding_events,
)
from stockbot.markets.kr.gates.stock_status import StockStatus
from stockbot.shared.utils.env_loader import Settings
from tests.unit._runner_store import runner_store, shadow_config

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


# ------------------------------------------------------------------ the runner-interest reader
# read_runner_interest (lead 6e 2026-10-14): interest = the runner's own statement, never the legacy scan
# files. The store is the golden DDL with lease + runtime + lifecycle (``tests/unit/_runner_store.py``).

SENT = int(datetime(2026, 10, 13, 13, 31, 6, 394814, tzinfo=UTC).timestamp()) * 1_000_000_000 + 394_814_000


def _interest_world(tmp_path: Path, **store) -> tuple[Path, Path]:
    state = tmp_path / "rt"
    store.setdefault("lots", [
        ("p-1", "KR", "KR:005930", 10, 300),
        ("p-2", "KR", "KR:000660", 5, 100),     # the oldest holding
        ("p-3", "KR", "KR:035720", 0, 50),      # a lot holding nothing: not held
        ("p-4", "KR", "KR:005930", 3, 400),     # a second lot of a held instrument
        ("p-5", "US", "US:AAPL", 2, 200),
    ])
    store.setdefault("candidates", [
        ("KR:000270", "OBSERVING", 900),
        ("KR:051910", "SCENARIO_READY", 500),
        ("KR:006400", "SCENARIO_READY", 700),
        ("KR:035420", "CLOSED", 800),           # closed: not interest
        ("KR:000660", "OBSERVING", 600),        # a held name with an open candidate
        ("US:NVDA", "SCENARIO_READY", 650),
        ("KR:999999", "SCENARIO_READY", 999),   # the deployment does not name it
    ])
    store.setdefault("heartbeats", [("stock-runtime", SENT - 5_000_000_000), ("stockctl", SENT)])
    runner_store(state, **store)
    config = shadow_config(tmp_path / "shadow_config.json", [
        ("KR:005930", "KR", "005930"), ("KR:000660", "KR", "000660"), ("KR:035720", "KR", "035720"),
        ("KR:000270", "KR", "000270"), ("KR:051910", "KR", "051910"), ("KR:006400", "KR", "006400"),
        ("KR:035420", "KR", "035420"), ("US:AAPL", "US", "AAPL"), ("US:NVDA", "US", "NVDA"),
    ])
    return state, config


def test_interest_is_the_held_lots_then_the_open_candidates_with_the_runners_as_of(tmp_path) -> None:
    state, config = _interest_world(tmp_path)
    before = sorted((p.name, p.read_bytes()) for p in state.iterdir())
    kr = read_runner_interest([(state, (config,))], "KR")
    assert kr.status == "OK" and kr.notes == ()
    # Held = lots with a quantity, the oldest first, one entry per instrument (the deploy.rs rule).
    assert kr.held == ("000660", "005930")
    # Open candidates: SCENARIO_READY first, newest first, then the rest newest first; CLOSED and an
    # instrument the deployment does not name are not the market's interest.
    assert kr.candidates == ("006400", "051910", "000270", "000660")
    assert kr.symbols == ("000660", "005930", "006400", "051910", "000270")
    # As-of = the runner's last statement (the newest heartbeat of any writer), per deployment too.
    assert kr.as_of_ns == SENT
    assert kr.as_of_utc == "2026-10-13T13:31:06.394814+00:00"
    assert kr.deployment_as_of == ((str(state / "runtime.sqlite"), SENT),)
    # Read-only: the store is byte-identical and no file appeared beside it.
    assert sorted((p.name, p.read_bytes()) for p in state.iterdir()) == before
    # The held part is what holding_events collects.
    assert read_held_kr_symbols([(state, (config,))]) == kr.held_targets()
    assert kr.held_targets().symbols == ("000660", "005930")


def test_the_market_filter_keeps_each_market_to_its_own(tmp_path) -> None:
    state, config = _interest_world(tmp_path)
    us = read_runner_interest([(state, (config,))], "US")
    assert (us.status, us.held, us.candidates) == ("OK", ("AAPL",), ("NVDA",))
    assert us.as_of_ns == SENT


def test_a_runner_without_a_heartbeat_is_read_with_its_as_of_unknown(tmp_path) -> None:
    state, config = _interest_world(tmp_path, heartbeats=[])
    stopped = read_runner_interest([(state, (config,))], "KR")
    assert stopped.status == "OK" and stopped.held == ("000660", "005930")
    assert stopped.as_of_ns is None and stopped.as_of_utc is None
    assert stopped.deployment_as_of == ((str(state / "runtime.sqlite"), None),)
    assert any("heartbeat" in note and "as-of 모름" in note for note in stopped.notes)
    conn = sqlite3.connect(state / "runtime.sqlite")
    conn.execute("DROP TABLE runtime_heartbeat")
    conn.commit()
    conn.close()
    no_table = read_runner_interest([(state, (config,))], "KR")
    assert no_table.status == "OK" and no_table.symbols == stopped.symbols
    assert any("heartbeat 를 읽지 못함" in note for note in no_table.notes)


def test_unread_candidates_leave_the_holdings_and_say_so(tmp_path) -> None:
    state, config = _interest_world(tmp_path, candidates=[], tables=("lease.sql", "runtime.sql"))
    kr = read_runner_interest([(state, (config,))], "KR")
    assert kr.status == "PARTIAL"
    assert kr.held == ("000660", "005930") and kr.candidates == ()
    assert any("후보 기록을 읽지 못함" in note for note in kr.notes)


def test_interest_never_pretends_the_runner_has_none(tmp_path) -> None:
    unset = read_runner_interest([], "KR")
    assert (unset.status, unset.symbols) == ("NOT_CONFIGURED", ())
    assert unset.notes == (subject.INTEREST_NOT_CONFIGURED,)
    assert unset.held_targets() is subject.NOT_CONFIGURED
    state, config = _interest_world(tmp_path)
    missing = read_runner_interest([(tmp_path / "nowhere", (config,))], "KR")
    assert missing.status == "UNREADABLE" and missing.symbols == () and missing.as_of_ns is None
    assert any("없음" in note for note in missing.notes)
    damaged_dir = tmp_path / "damaged"
    damaged_dir.mkdir()
    (damaged_dir / "runtime.sqlite").write_bytes(b"not a database at all")
    damaged = read_runner_interest([(damaged_dir, (config,))], "KR")
    assert damaged.status == "UNREADABLE"
    assert damaged.held_targets().status == "UNREADABLE"
    assert sorted(p.name for p in damaged_dir.iterdir()) == ["runtime.sqlite"], "the reader wrote"
    # One deployment unreadable beside a readable one: the readable one's statement, PARTIAL, said.
    partial = read_runner_interest([(tmp_path / "nowhere", (config,)), (state, (config,))], "KR")
    assert partial.status == "PARTIAL" and partial.held == ("000660", "005930")
    assert partial.as_of_ns == SENT and partial.deployment_as_of == ((str(state / "runtime.sqlite"), SENT),)


def test_the_latest_statement_of_several_deployments_is_the_as_of(tmp_path) -> None:
    first, config = _interest_world(tmp_path)
    second = tmp_path / "rt2"
    runner_store(second, lots=[("q-1", "KR", "KR:051910", 1, 50)], heartbeats=[("stock-runtime", SENT + 60)])
    kr = read_runner_interest([(first, (config,)), (second, (config,))], "KR")
    assert kr.status == "OK"
    assert kr.held == ("051910", "000660", "005930")         # oldest lot first across deployments
    assert kr.as_of_ns == SENT + 60
    assert kr.deployment_as_of == (
        (str(first / "runtime.sqlite"), SENT), (str(second / "runtime.sqlite"), SENT + 60),
    )
