"""The company analysis's ``fund_holdings`` from the N-PORT lake reader (``stockcore.nport_stock_holders``,
Rust ``stock_analysis::nport_models``): the component's mapping of a ``ui.nport_stock_holders.v1``
answer, and the client through a stand-in binding."""
from __future__ import annotations

import copy
import json
import sys
import types
from datetime import UTC, datetime

from stockbot.markets.us.sources.sec_nport import NportHoldersClient, component_of

AVAILABLE_NS = 1_791_389_601_000_000_000


def _position(report: str, shares: int, value: int) -> dict:
    return {
        "report_date": report, "filing_date": "2026-08-27", "available_at_ns": AVAILABLE_NS,
        "accession": f"0000000000-26-{shares:06d}",
        "shares": {"raw": shares, "scale": 0, "n": 1}, "value_usd": {"raw": value, "scale": 0, "n": 1},
        "holdings_n": 1,
    }


HOLDERS = {
    "schema": "ui.nport_stock_holders.v1", "market": "US", "instrument_id": "US-000000015",
    "as_of_ns": AVAILABLE_NS + 1,
    "lag": "가장 늦은 보고일 2026-06-30, 데이터셋 공개 2026-10-07. 보고일부터 공개까지 약 99일 늦은 자료입니다.",
    "coverage_gaps": [],
    "shares_outstanding": {"missing": "SHARES_OUTSTANDING_UNKNOWN", "detail": "x"},
    "summary": {
        "holders": 2, "shares": {"raw": 30, "scale": 0, "n": 2}, "value_usd": {"raw": 800, "scale": 0, "n": 2},
        "pct_of_outstanding": {"value": 0.003}, "top10_share": {"value": 1.0}, "hhi": {"value": 5556},
        "report_dates": {"from": "2026-06-30", "to": "2026-06-30"}, "latest_available_at_ns": AVAILABLE_NS,
        "changes": {"new": 0, "added": 1, "cut": 0, "unchanged": 0, "exited": 1, "first_seen": 1},
        "net_shares_change": {"raw": -3, "scale": 0, "n": 3},
    },
    "funds_total": 3,
    "funds": [
        {"holder_key": "S0000000A", "holder_name": "A FUND", "fund_instrument_id": None, "ticker": None,
         "status": "ADDED", "current": _position("2026-06-30", 10, 300), "previous": _position("2026-03-31", 8, 200),
         "shares_change": {"raw": 2, "scale": 0, "n": 2}, "pct_of_outstanding": {"value": 0.001},
         "weight_in_fund": {"value": 0.05}},
        {"holder_key": "S0000000B", "holder_name": "B FUND", "fund_instrument_id": "US-000000018", "ticker": "SPY",
         "status": "FIRST_SEEN", "current": _position("2026-06-30", 20, 500), "previous": None,
         "shares_change": None, "pct_of_outstanding": {"value": 0.002},
         "weight_in_fund": {"missing": "NET_ASSETS_UNKNOWN", "detail": "x"}},
        {"holder_key": "cik:123", "holder_name": "C FUND", "fund_instrument_id": None, "ticker": None,
         "status": "EXITED", "current": None, "previous": _position("2026-03-31", 5, 100),
         "shares_change": {"raw": -5, "scale": 0, "n": 1},
         "pct_of_outstanding": {"missing": "NOT_HELD", "detail": "exited"},
         "weight_in_fund": {"missing": "NOT_HELD", "detail": "exited"}},
    ],
    "by_report_month": [{"report_month": "2026-06", "holders": 2,
                         "shares": {"raw": 30, "scale": 0, "n": 2}, "value_usd": {"raw": 800, "scale": 0, "n": 2}}],
}


def _metrics(record) -> dict:
    return {metric.key: metric.value for metric in record.metrics}


def test_the_current_positions_by_value_with_their_change_and_stake() -> None:
    component = component_of(HOLDERS, limit=20)
    assert component.health == "LIVE"
    assert [record.title for record in component.records] == ["B FUND", "A FUND"], "exited funds are not holders"
    assert component.as_of == datetime.fromtimestamp(AVAILABLE_NS / 1e9, tz=UTC).isoformat()
    assert component.revision == f"nport_contributions:2026-06-30@{AVAILABLE_NS}"
    assert component.coverage == 1.0
    a = _metrics(component.records[1])
    assert (a["balance"], a["value_usd"], a["portfolio_pct"], a["shares_change"]) == (10, 300, 5.0, 2)
    assert abs(a["stake_pct"] - 0.1) < 1e-12
    assert (a["change"], a["match_basis"], a["filed_date"]) == ("증가", "INSTRUMENT_ID", "2026-08-27")
    b = _metrics(component.records[0])
    assert b["change"] == "첫 보고" and b["fund_ticker"] == "SPY"
    assert "portfolio_pct" not in b and "shares_change" not in b, "a missing value is left out, never zero"
    assert component.records[0].period == "2026-06-30"
    assert "99일" in component.records[0].note
    assert [r.title for r in component_of(HOLDERS, limit=1).records] == ["B FUND"]


def test_the_data_sets_the_lake_lacks_are_noted_and_coverage_is_unknown() -> None:
    holders = copy.deepcopy(HOLDERS)
    holders["coverage_gaps"] = [{"data_set": "2025q3", "affects_report_dates_through": "2025-09-30"}]
    component = component_of(holders)
    assert component.coverage is None
    assert "2025q3" in component.records[0].note


def test_nothing_reported_is_offline_with_the_reason() -> None:
    holders = copy.deepcopy(HOLDERS)
    holders.update(funds=[], by_report_month=[], lag="2026-10-08 기준 공개된 N-PORT 보고가 없습니다.")
    holders["summary"].update(report_dates=None, latest_available_at_ns=0)
    component = component_of(holders, as_of_fallback="2026-10-08T00:00:00+00:00")
    assert component.health == "OFFLINE" and not component.records
    assert "공개된 N-PORT 보고가 없습니다" in component.blank_reason


def test_no_current_holder_is_live_without_records_dated_by_the_cutoff() -> None:
    holders = copy.deepcopy(HOLDERS)
    holders["funds"] = [holders["funds"][2]]
    holders["summary"].update(report_dates=None, latest_available_at_ns=0)
    component = component_of(holders, as_of_fallback="2026-10-08T00:00:00+00:00")
    assert (component.health, component.records) == ("LIVE", ())
    assert component.as_of == "2026-10-08T00:00:00+00:00"
    assert component.blank_reason.startswith("공개된 N-PORT 보고에 이 종목 보유 없음")


def test_the_client_reads_through_the_binding(monkeypatch, tmp_path) -> None:
    calls = []

    def nport_stock_holders(canonical, analysis, ticker, as_of_ns, limit):
        calls.append((ticker, as_of_ns, limit))
        return json.dumps(HOLDERS) if ticker == "AAPL" else None

    monkeypatch.setitem(sys.modules, "stockcore", types.SimpleNamespace(nport_stock_holders=nport_stock_holders))
    client = NportHoldersClient(tmp_path / "canonical", tmp_path / "analysis")
    component = client.fetch_component(" aapl ", pit_cutoff="2026-10-08T00:00:00Z")
    assert component.health == "LIVE" and len(component.records) == 2
    cutoff_ns = int(datetime(2026, 10, 8, tzinfo=UTC).timestamp() * 1_000_000_000)
    assert calls == [("AAPL", cutoff_ns, 100)]
    unknown = client.fetch_component("ZZZZ", pit_cutoff="2026-10-08T00:00:00Z")
    assert unknown.health == "UNSUPPORTED" and "ZZZZ" in unknown.blank_reason
