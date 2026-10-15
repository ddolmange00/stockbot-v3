"""The company analysis's ``us_research.fails_to_deliver`` and the 13F ticker → CUSIP link from the FTD
lake reader (``stockcore.sec_ftd_symbol``, Rust ``stock_analysis::sec_ftd::symbol_balances``): the client
through a stand-in binding."""
from __future__ import annotations

import json
import sys
import types

import pytest

from stockbot.markets.us.sources.sec_ftd import SecFtdCacheClient

AS_OF_NS = 1_785_542_400_000_000_000  # 2026-08-01T00:00:00Z

ANSWER = {
    "revision": "sec_ftd:0123456789abcdef01234567", "as_of_ns": AS_OF_NS, "halves": 2,
    "latest_half": "202607a",
    "cusip": {"cusip": "037833100", "settlement_date": "2026-07-02", "earlier_cusips": ["037999999"]},
    "rows": [
        {"settlement_date": "2026-07-02", "cusip": "037833100", "quantity": 900,
         "description": "APPLE INC", "price": {"raw": 21100, "scale": 2}, "half": "202607a"},
        {"settlement_date": "2026-07-01", "cusip": "037833100", "quantity": 1200,
         "description": "APPLE INC", "price": None, "half": "202607a"},
    ],
}


def _binding(monkeypatch, calls: list, answer: dict | None = ANSWER) -> None:
    def sec_ftd_symbol(analysis_root, symbol, as_of_ns, lookback_days, limit):
        calls.append((symbol, as_of_ns, lookback_days, limit))
        return None if answer is None else json.dumps(answer)

    monkeypatch.setitem(sys.modules, "stockcore", types.SimpleNamespace(sec_ftd_symbol=sec_ftd_symbol))


def test_component_and_cusip_link_share_one_read(monkeypatch, tmp_path) -> None:
    calls: list = []
    _binding(monkeypatch, calls)
    client = SecFtdCacheClient(tmp_path)
    link = client.cusip_for(" aapl ", pit_cutoff="2026-08-13T00:00:00+00:00")
    component = client.fetch_component("AAPL", pit_cutoff="2026-08-13T00:00:00+00:00")
    assert len(calls) == 1 and calls[0][0] == "AAPL" and calls[0][2:] == (365, 24)
    assert link is not None and link.cusip == "037833100" and link.earlier_cusips == ("037999999",)
    assert link.generation == "sec_ftd:0123456789abcdef01234567"
    assert component.records[0].period == "2026-07-02"
    assert component.records[0].metrics[0].value == 900
    assert component.records[0].metrics[1].value == 211.0
    assert [m.key for m in component.records[1].metrics] == ["quantity", "cusip"], "no price, no metric"
    assert "누적 잔고" in component.records[0].note
    assert component.as_of == "2026-08-01T00:00:00+00:00"
    assert component.revision == "sec_ftd:0123456789abcdef01234567"


def test_a_symbol_without_rows_has_no_link_and_says_so(monkeypatch, tmp_path) -> None:
    calls: list = []
    _binding(monkeypatch, calls, dict(ANSWER, cusip=None, rows=[]))
    client = SecFtdCacheClient(tmp_path)
    assert client.cusip_for("ZZZZ", pit_cutoff="2026-08-13T00:00:00Z") is None
    component = client.fetch_component("ZZZZ", pit_cutoff="2026-08-13T00:00:00Z")
    assert component.records == () and component.coverage == 0.0
    assert "202607a" in (component.blank_reason or "")


def test_no_half_published_by_the_cutoff_is_not_found(monkeypatch, tmp_path) -> None:
    calls: list = []
    _binding(monkeypatch, calls, None)
    with pytest.raises(FileNotFoundError, match="sec_ftd_balances"):
        SecFtdCacheClient(tmp_path).cusip_for("AAPL", pit_cutoff="2026-01-01T00:00:00Z")
