"""Actual SEC book normalization and staging preserve share kinds and distinct dates."""
from __future__ import annotations

import json
import sqlite3
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.analysis import universe_inputs as ui
from stockbot.markets.us.sources.sec_edgar_client import (
    latest_book_value_inputs,
    parse_company_facts,
)
from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysisContractError,
    ValuationSnapshot,
)


def producer_cases():
    conn = sqlite3.connect(":memory:")
    conn.executescript(ui._ddl())
    stamp = int(datetime(2027, 4, 30, 20, tzinfo=UTC).timestamp() * 1e9)
    cases = []
    for symbol, weighted in (("SOURCE_WAVG", True), ("SOURCE_COMMON", False)):
        share = {"end": "2025-09-30", "val": 10, "filed": "2025-11-01", "accn": "0000000001-25-000001"}
        if weighted:
            share["start"] = "2025-07-01"
        payload = {"cik": 1, "entityName": symbol, "facts": {
            "us-gaap": {"StockholdersEquity": {"units": {"USD": [{"end": "2025-06-30", "val": 400,
                "filed": "2025-08-01", "accn": "0000000001-25-000002"}]}},
                **({"WeightedAverageNumberOfDilutedSharesOutstanding": {"units": {"shares": [share]}}} if weighted else {})},
            "dei": {} if weighted else {"EntityCommonStockSharesOutstanding": {"units": {"shares": [share]}}},
        }}
        book = latest_book_value_inputs(parse_company_facts(payload))
        assert book is not None
        conn.execute("INSERT INTO sec_status (symbol, cik, fetched_at_ns, status, reason, periods, equity, "
                     "equity_as_of, shares, shares_basis, shares_as_of) VALUES (?, ?, ?, 'OK', NULL, 0, ?, ?, ?, ?, ?)",
            (symbol, 1, stamp, book.equity, book.equity_end.isoformat(), book.shares,
             book.shares_basis, book.shares_end.isoformat()))
        cases.append({"symbol": symbol, "payload": payload, "book": {
            "equity": book.equity, "equity_as_of": book.equity_end.isoformat(), "shares": book.shares,
            "shares_basis": book.shares_basis, "shares_as_of": book.shares_end.isoformat()}})
    rows = ui.sec_book_reference_rows(conn, ingested_at_ns=stamp)
    conn.close()
    for case in cases:
        case["row"] = next(row for row in rows if row["instrument_id"] == case["symbol"])
        row = case["row"]
        case["legacy_row"] = ui.reference_row(symbol=case["symbol"], market="US", as_of_date=row["as_of_date"],
            source_id=row["source_id"], values={name: row[name] for name in (*ui.REFERENCE_TEXT_FIELDS, *ui.REFERENCE_NUMBER_FIELDS)},
            ingested_at_ns=row["ingested_at_ns"], available_at_ns=row["available_at_ns"])
    return cases


def test_actual_sec_status_export_preserves_reported_share_kind_and_independent_dates():
    for case in producer_cases():
        row, book = case["row"], case["book"]
        assert row["book_equity"] == book["equity"] == 400
        assert row["listed_shares"] == book["shares"] == 10
        assert row["shares_basis"] == book["shares_basis"]
        assert row["shares_as_of"] == "2025-09-30"
        assert row["equity_as_of"] == "2025-06-30"
        assert row["as_of_date"] == "2027-04-30"


def test_metadata_changes_revision_without_rewriting_legacy_identity():
    row = producer_cases()[0]["row"]
    base = {name: row[name] for name in (*ui.REFERENCE_TEXT_FIELDS, *ui.REFERENCE_NUMBER_FIELDS)}
    old = ui.reference_row(symbol=row["instrument_id"], market="US", as_of_date=row["as_of_date"],
        source_id=row["source_id"], values=base, ingested_at_ns=1)
    assert old["source_revision"] == f'{row["source_id"]}:{row["as_of_date"]}:' + ui._digest(base)
    assert all(old[name] is None for name in ui.REFERENCE_VALUATION_FIELDS)
    assert old["source_revision"] != row["source_revision"]
    for name, bad in (("shares_basis", "UNKNOWN"), ("shares_basis", []), ("shares_as_of", "unknown"), ("equity_as_of", "unknown"), ("shares_as_of", "2025-02-30")):
        with pytest.raises(ui.UniverseInputError):
            ui.reference_row(symbol="BAD", market="US", as_of_date="2027-04-30", source_id=ui.SRC_SEC_BOOK,
                values={**base, name: bad}, ingested_at_ns=1)


def test_a_stated_fiscal_month_is_1_to_12_and_joins_the_revision_only_when_stated():
    values = {"name": "삼성전자", "market_cap": 1e14}
    plain = ui.reference_row(symbol="005930", market="KR", as_of_date="2026-10-14",
        source_id=ui.SRC_KIS_VALUE, values=values, ingested_at_ns=1)
    assert plain[ui.REFERENCE_FISCAL_MONTH] is None
    assert plain["source_revision"] == f"{ui.SRC_KIS_VALUE}:2026-10-14:" + ui._digest(
        {k: plain[k] for k in (*ui.REFERENCE_TEXT_FIELDS, *ui.REFERENCE_NUMBER_FIELDS)})
    stated = ui.reference_row(symbol="005930", market="KR", as_of_date="2026-10-14",
        source_id=ui.SRC_KIS_VALUE, values={**values, "fiscal_month": 12}, ingested_at_ns=1)
    assert stated[ui.REFERENCE_FISCAL_MONTH] == 12
    assert stated["source_revision"] != plain["source_revision"]
    for bad in (0, 13, True, 12.0, "12"):
        with pytest.raises(ui.UniverseInputError):
            ui.reference_row(symbol="005930", market="KR", as_of_date="2026-10-14",
                source_id=ui.SRC_KIS_VALUE, values={**values, "fiscal_month": bad}, ingested_at_ns=1)


def test_additive_reference_migration_keeps_original_rows_and_unknown_metadata(tmp_path):
    path = tmp_path / "legacy.sqlite"
    conn = ui.open_staging(path)
    original = ui.reference_row(symbol="OLD", market="US", as_of_date="2027-04-30", source_id=ui.SRC_SEC_BOOK,
        values={"book_equity": 400, "listed_shares": 10, "currency": "USD"}, ingested_at_ns=1)
    ui.replace_reference_rows(conn, "US", [original])
    for name in (*ui.REFERENCE_VALUATION_FIELDS, ui.REFERENCE_FISCAL_MONTH):
        conn.execute(f"ALTER TABLE reference_rows DROP COLUMN {name}")
    conn.commit()
    conn.close()
    conn = ui.open_staging(path)
    conn.row_factory = sqlite3.Row
    try:
        saved = dict(conn.execute("SELECT * FROM reference_rows").fetchone())
        assert saved == original
    finally:
        conn.close()


def test_positive_native_valuation_with_reported_basis_preserves_original_receipt():
    path = Path(__file__).resolve().parents[2] / "rust/stock-analysis/tests/fixtures/reference_metadata_documents.json"
    for document in json.loads(path.read_text(encoding="utf-8"))["documents"]:
        value = ValuationSnapshot.from_dict(document["valuation"])
        assert value.to_dict()["input_receipt"] == document["valuation"]["input_receipt"]
        assert value.shares_basis in {"SEC_DILUTED_WAVG", "SEC_COMMON_OUTSTANDING"}
        assert value.bps == 40 and value.pbr == 2.5
        for name, other in (("shares_outstanding", 999), ("shares_basis", "COMMON_LISTED")):
            with pytest.raises(CompanyAnalysisContractError, match="used shares differ"):
                ValuationSnapshot.from_dict({**document["valuation"], name: other})
