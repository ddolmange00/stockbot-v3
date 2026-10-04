"""The Toss account's symbols, read-only from the broker-view store (``toss_account.sqlite``).

``stock-broker-view`` (a stockctl child since 2026-09-28) writes the Toss account into
``<repo>/data/state/toss_account.sqlite`` (``rust/stock-broker-view/src/store.rs``, schema
``toss_account.v1``): ``snapshot_latest`` replaced ``external_broker_snapshot.json`` and ``orders``
replaced ``toss_orders/*.json``. The JSON files stopped on 2026-09-29 02:06, so the producers that
still read them (``data_jobs/_refdata.held_symbols``, ``data_jobs/open_data.priority_symbols``,
``backfill_minute_bars --holdings``) missed every symbol bought since.

What is read — and nothing else: ``positions[].{symbol, market}`` of the latest snapshot and
``{symbol, currency}`` of each order (KRW → KR, USD → US), extracted by SQLite's ``json_extract`` so
no other field of the documents (account id, amounts) reaches this process. The file is opened
``mode=ro`` (a URI), never written.

A store that cannot be read is **NOT_READY with its reason** — missing file, locked or unreadable
database, another schema, no snapshot yet — never an empty symbol set that looks like "holds
nothing".
"""

from __future__ import annotations

import sqlite3
from dataclasses import dataclass, field
from pathlib import Path

#: The store below the repository root (``store.rs`` ``DB_REL``).
STORE_REL = Path("data") / "state" / "toss_account.sqlite"
#: ``meta.schema`` this reader understands.
SCHEMA = "toss_account.v1"
READY = "READY"
NOT_READY = "NOT_READY"
_CURRENCY_MARKET = {"KRW": "KR", "USD": "US"}
_BUSY_TIMEOUT_S = 5.0


@dataclass(frozen=True)
class TossHoldings:
    """Symbols per market (``READY``), or why there are none to give (``NOT_READY``)."""

    status: str
    reason: str | None
    path: Path
    symbols: dict[str, frozenset[str]] = field(
        default_factory=lambda: {"KR": frozenset(), "US": frozenset()}
    )
    #: The latest snapshot's ``observed_at`` (how old the account view is).
    observed_at: str | None = None

    @property
    def ready(self) -> bool:
        return self.status == READY

    def describe(self) -> str:
        """One log line: the status, the counts or the reason, the snapshot time."""
        if not self.ready:
            return f"toss_account {NOT_READY}: {self.reason} ({self.path})"
        counts = " ".join(
            f"{market}={len(found)}" for market, found in sorted(self.symbols.items())
        )
        return f"toss_account {READY}: {counts} observed_at={self.observed_at} ({self.path})"


def store_path(data_root: Path) -> Path:
    """``<data-root>/state/toss_account.sqlite`` (``data_root`` = ``<repo>/data``)."""
    return Path(data_root) / "state" / STORE_REL.name


def _not_ready(path: Path, reason: str) -> TossHoldings:
    return TossHoldings(NOT_READY, reason, path)


def read_toss_holdings(path: Path) -> TossHoldings:
    """The account's symbols from the store at ``path`` (module doc)."""
    path = Path(path)
    if not path.is_file():
        return _not_ready(path, "store file not found (stock-broker-view has not written it)")
    uri = "file:" + path.resolve().as_posix() + "?mode=ro"
    try:
        connection = sqlite3.connect(uri, uri=True, timeout=_BUSY_TIMEOUT_S)
    except sqlite3.Error as exc:
        return _not_ready(path, f"store cannot be opened read-only ({type(exc).__name__}: {exc})")
    try:
        row = connection.execute("SELECT value FROM meta WHERE key = 'schema'").fetchone()
        if row is None or row[0] != SCHEMA:
            return _not_ready(path, f"store schema is {row[0] if row else None!r}, not {SCHEMA}")
        latest = connection.execute(
            "SELECT json_extract(doc, '$.observed_at') FROM snapshot_latest WHERE id = 1"
        ).fetchone()
        if latest is None:
            return _not_ready(path, "no account snapshot in the store yet")
        found: dict[str, set[str]] = {"KR": set(), "US": set()}
        positions = connection.execute(
            "SELECT json_extract(p.value, '$.market'), json_extract(p.value, '$.symbol') "
            "FROM snapshot_latest, json_each(snapshot_latest.doc, '$.positions') AS p "
            "WHERE snapshot_latest.id = 1"
        )
        for market, symbol in positions:
            market = str(market or "").strip().upper()
            symbol = str(symbol or "").strip().upper()
            if market in found and symbol:
                found[market].add(symbol)
        orders = connection.execute(
            "SELECT json_extract(doc, '$.currency'), json_extract(doc, '$.symbol') FROM orders"
        )
        for currency, symbol in orders:
            market = _CURRENCY_MARKET.get(str(currency or "").strip().upper())
            symbol = str(symbol or "").strip().upper()
            if market and symbol:
                found[market].add(symbol)
    except sqlite3.Error as exc:
        # "database is locked" past the busy timeout, a damaged file, a missing table …
        return _not_ready(path, f"store unreadable ({type(exc).__name__}: {exc})")
    finally:
        connection.close()
    return TossHoldings(
        READY,
        None,
        path,
        {market: frozenset(symbols) for market, symbols in found.items()},
        str(latest[0]) if latest[0] is not None else None,
    )
