"""The Toss account's symbols from the broker-view store (``scripts/ops/toss_holdings.py``).

Lead 2026-10-04: ``_refdata.held_symbols``, ``open_data.priority_symbols`` and
``backfill_minute_bars --holdings`` read ``external_broker_snapshot.json`` / ``toss_orders/*.json``,
which stopped on 2026-09-29 02:06 — new holdings never reached the dictionary or flow collection.
They now read ``toss_account.sqlite`` (the store ``stock-broker-view`` writes) read-only.

Contract under test (isolated SQLite fixtures, never ``data/``):

* positions (``market``/``symbol``) + orders (``currency`` KRW → KR, USD → US), per market;
* the store is opened read-only — the file's bytes do not change, and the account id or any amount
  never appears in what the reader returns or logs;
* missing file, locked database, another schema, no snapshot yet = ``NOT_READY`` with a reason, never
  an empty "holds nothing";
* the three producers use it, and say NOT_READY when it is.
"""

from __future__ import annotations

import hashlib
import importlib.util
import json
import sqlite3
import sys
from datetime import UTC, datetime
from pathlib import Path

import httpx
import pytest

_REPO = Path(__file__).resolve().parents[2]
for extra in (
    _REPO / "python",
    _REPO,
    _REPO / "scripts" / "ops",
    _REPO / "scripts" / "ops" / "data_jobs",
):
    if str(extra) not in sys.path:
        sys.path.insert(0, str(extra))

import toss_holdings  # noqa: E402

ACCOUNT = "fixture-account-0000-9999"


def _store(path: Path, *, positions=(), orders=(), schema="toss_account.v1", snapshot=True) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    db = sqlite3.connect(path)
    db.executescript(
        """
        CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
        CREATE TABLE snapshot_latest (id INTEGER PRIMARY KEY CHECK (id = 1), sync_id TEXT,
          snapshot_id TEXT NOT NULL, observed_at TEXT NOT NULL, doc TEXT NOT NULL,
          written_at_us INTEGER NOT NULL) STRICT;
        CREATE TABLE orders (order_id TEXT PRIMARY KEY, sort_stamp TEXT NOT NULL, doc TEXT NOT NULL,
          written_at_us INTEGER NOT NULL) STRICT;
        """
    )
    db.execute("INSERT INTO meta (key, value) VALUES ('schema', ?)", (schema,))
    if snapshot:
        doc = {
            "account_id": ACCOUNT, "broker": "toss", "observed_at": "2026-10-04T10:00:00Z",
            "cash": {"krw": 123456789}, "status": "OK",
            "positions": [
                {"symbol": s, "market": m, "quantity": 7, "market_value": 987654, "name": "x"}
                for m, s in positions
            ],
        }  # fmt: skip
        db.execute(
            "INSERT INTO snapshot_latest VALUES (1, 's1', 'snap-1', '2026-10-04T10:00:00Z', ?, 1)",
            (json.dumps(doc),),
        )
    for i, (currency, symbol) in enumerate(orders):
        doc = {
            "order_id": f"o{i}",
            "symbol": symbol,
            "currency": currency,
            "price": 1234,
            "quantity": 3,
        }
        db.execute(
            "INSERT INTO orders VALUES (?, ?, ?, 1)",
            (f"o{i}", f"2026-10-0{i % 9 + 1}", json.dumps(doc)),
        )
    db.commit()
    db.close()
    return path


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def test_positions_and_orders_per_market_read_only_and_without_account_fields(tmp_path):
    path = _store(
        tmp_path / "state" / "toss_account.sqlite",
        positions=[("US", "msft"), ("KR", "005930"), ("JP", "7203")],
        orders=[("KRW", "000660"), ("USD", "NVDA"), ("EUR", "SAP"), ("USD", "MSFT")],
    )
    before = _sha(path)
    held = toss_holdings.read_toss_holdings(path)
    assert held.ready and held.reason is None
    assert held.symbols == {
        "KR": frozenset({"005930", "000660"}),
        "US": frozenset({"MSFT", "NVDA"}),
    }
    assert held.observed_at == "2026-10-04T10:00:00Z"
    assert _sha(path) == before  # opened mode=ro: nothing written
    line = held.describe()
    assert "READY: KR=2 US=2" in line
    for secret in (ACCOUNT, "123456789", "987654", "1234"):
        assert secret not in line and secret not in repr(held)


@pytest.mark.parametrize(
    ("make", "reason"),
    [
        (lambda p: None, "store file not found"),
        (lambda p: _store(p, schema="toss_account.v0"), "schema is 'toss_account.v0'"),
        (lambda p: _store(p, snapshot=False, orders=[("USD", "AAPL")]), "no account snapshot"),
        (
            lambda p: (
                p.parent.mkdir(parents=True, exist_ok=True),
                p.write_bytes(b"not sqlite" * 50),
            ),
            "store unreadable",
        ),
    ],
)
def test_a_store_that_cannot_be_read_is_not_ready_with_its_reason(tmp_path, make, reason):
    path = tmp_path / "state" / "toss_account.sqlite"
    make(path)
    held = toss_holdings.read_toss_holdings(path)
    assert held.status == "NOT_READY" and reason in (held.reason or ""), held
    assert held.symbols == {"KR": frozenset(), "US": frozenset()}
    assert "NOT_READY" in held.describe()


def test_a_locked_store_is_not_ready(tmp_path, monkeypatch):
    path = _store(tmp_path / "toss_account.sqlite", positions=[("US", "MSFT")])
    monkeypatch.setattr(toss_holdings, "_BUSY_TIMEOUT_S", 0.1)
    writer = sqlite3.connect(path)
    writer.execute("BEGIN EXCLUSIVE")
    try:
        held = toss_holdings.read_toss_holdings(path)
    finally:
        writer.rollback()
        writer.close()
    assert held.status == "NOT_READY" and "locked" in (held.reason or ""), held


def _load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


def test_refdata_jobs_take_the_store_and_record_not_ready(tmp_path):
    rd = _load("refdata_under_test", _REPO / "scripts" / "ops" / "data_jobs" / "_refdata.py")
    data_root = tmp_path / "data"
    # A stale JSON snapshot next to the store is no longer read.
    (data_root / "state").mkdir(parents=True)
    (data_root / "state" / "external_broker_snapshot.json").write_text(
        json.dumps({"positions": [{"symbol": "OLD", "market": "US"}]}), encoding="utf-8"
    )
    _store(
        data_root / "state" / "toss_account.sqlite", positions=[("KR", "005930"), ("US", "MSFT")]
    )
    held = rd.held_symbols(data_root)
    assert held.ready and held.symbols["US"] == frozenset({"MSFT"})

    flow = _load(
        "investor_flow_under_test", _REPO / "scripts" / "ops" / "data_jobs" / "investor_flow.py"
    )
    symbols, cut = flow.kr_symbols(data_root, ["000660"], 10, held)
    assert (symbols, cut) == (["005930", "000660"], 0)  # the account first

    dictionary = _load(
        "symbol_dictionary_under_test",
        _REPO / "scripts" / "ops" / "data_jobs" / "symbol_dictionary.py",
    )
    ready = dictionary.coverage({}, data_root, lambda: (None, []))
    assert ready["held"] == {"KR": ["005930"], "US": ["MSFT"]}
    assert ready["held_source"]["status"] == "READY"

    (data_root / "state" / "toss_account.sqlite").unlink()
    missing = dictionary.coverage({}, data_root, lambda: (None, []))
    assert missing["held"] == {"KR": [], "US": []}
    assert missing["held_source"]["status"] == "NOT_READY"
    assert "not found" in missing["held_source"]["reason"]


def test_open_data_priority_puts_the_accounts_us_holdings_first(tmp_path):
    open_data = _load(
        "open_data_under_test", _REPO / "scripts" / "ops" / "data_jobs" / "open_data.py"
    )
    state, us_state = tmp_path / "state", tmp_path / "us_state"
    us_state.mkdir(parents=True)
    _store(state / "toss_account.sqlite", positions=[("US", "ZZZZ"), ("KR", "005930")])
    symbols, counts, account = open_data.priority_symbols(state, us_state, tmp_path)
    assert symbols[0] == "ZZZZ" and "005930" not in symbols and counts["holdings"] == 1
    assert "READY: KR=1 US=1" in account
    (state / "toss_account.sqlite").unlink()
    symbols, counts, account = open_data.priority_symbols(state, us_state, tmp_path)
    assert "holdings" not in counts and "NOT_READY" in account


def test_backfill_minute_bars_takes_the_store_as_holdings_and_logs_not_ready(tmp_path):
    minute = _load(
        "backfill_minute_tests_for_toss", _REPO / "tests" / "unit" / "test_backfill_minute_bars.py"
    )
    KR_DAYS, KR_CALENDAR, kr_handler, run = minute.KR_DAYS, minute.KR_CALENDAR, minute.kr_handler, minute.run

    store = _store(tmp_path / "account" / "toss_account.sqlite",
                   positions=[("KR", "005930"), ("US", "MSFT")])  # fmt: skip
    now = int(datetime(2026, 9, 23, 12, 0, tzinfo=UTC).timestamp()) * 10**9
    seen: list[httpx.Request] = []
    assert run(tmp_path, "KR", kr_handler(seen), now, KR_DAYS, KR_CALENDAR, ["--holdings", str(store)]) == 0
    assert {r.url.params["FID_INPUT_ISCD"] for r in seen} == {"005930"}
    [log] = (tmp_path / "state" / "logs" / "backfill_minute").glob("KR-*.log")
    text = log.read_text(encoding="utf-8")
    assert "toss_account READY: KR=1 US=1" in text and '"holdings:toss_account.sqlite": 1' in text

    missing = tmp_path / "nowhere" / "toss_account.sqlite"
    assert run(tmp_path, "KR", kr_handler(seen), now, KR_DAYS, KR_CALENDAR,
               ["--holdings", str(missing), "--symbols", "005930"]) == 0  # fmt: skip
    text = log.read_text(encoding="utf-8")
    assert "toss_account NOT_READY: store file not found" in text
    assert '"holdings:toss_account.sqlite": "NOT_READY"' in text
