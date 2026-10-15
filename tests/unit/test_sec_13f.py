"""The company analysis's ``institutional_ownership`` from the 13F lake reader
(``stockcore.sec_13f_ownership``, Rust ``stock_analysis::sec_13f::ownership`` — its rules are pinned by
the Rust tests that carry this module's former fixture values: 250 before the amendments and 290
after, published through 2026-05-22, QoQ 170/150/20 over 75 % of the previous filers, the 48-day gate,
a same-day restatement unseen). Here: the client through a stand-in binding."""
from __future__ import annotations

import json
import sys
import types
from datetime import UTC, datetime

import pytest

from stockbot.markets.us.sources.sec_13f import Sec13FCacheClient, Sec13FRead, cutoff_ns
from stockbot.shared.contracts.company_analysis import InstitutionalOwnershipSnapshot

SNAPSHOT = {
    "report_period": "2026-03-31", "published_through": "2026-05-22T00:00:00+00:00",
    "cusip": "037833100", "source_revision": "sec_13f:0123456789abcdef01234567",
    "manager_count": 3, "reported_shares": 290.0, "reported_value_usd": 58000.0,
    "top_managers": [
        {"manager_cik": 3, "manager_name": "Manager Three", "reported_shares": 120.0,
         "reported_value_usd": 24000.0},
        {"manager_cik": 1, "manager_name": "Manager One", "reported_shares": 120.0,
         "reported_value_usd": 24000.0},
        {"manager_cik": 2, "manager_name": "Manager Two", "reported_shares": 50.0,
         "reported_value_usd": 10000.0},
    ],
    "quality_note": "SEC Form 13F as-filed quarterly holdings; amendments replayed.",
    "cadence": "QUARTERLY",
    "previous_report_period": None, "previous_published_through": None,
    "previous_manager_count": None, "comparison_manager_count": None,
    "comparison_coverage_pct": None, "comparable_current_shares": None,
    "comparable_previous_shares": None, "comparable_shares_change": None,
    "comparable_shares_change_pct": None, "top_increases": [], "top_decreases": [],
    "withheld_periods": ["2025-12-31"],
}


def _binding(monkeypatch, answer: dict, calls: list) -> None:
    def sec_13f_ownership(analysis_root, cusip, as_of_ns):
        calls.append((cusip, as_of_ns))
        return json.dumps(answer)

    monkeypatch.setitem(sys.modules, "stockcore", types.SimpleNamespace(sec_13f_ownership=sec_13f_ownership))


def test_the_client_reads_the_snapshot_and_the_withheld_quarter(monkeypatch, tmp_path) -> None:
    calls: list = []
    _binding(monkeypatch, {
        "snapshot": SNAPSHOT,
        "windows": [{"window": "2026-03-01_2026-05-31", "revision": "sec_13f:2026-03-01_2026-05-31:05f4"}],
        "withheld_periods": ["2025-12-31"],
    }, calls)
    read = Sec13FCacheClient(tmp_path).read(" 037833100 ", pit_cutoff="2026-05-31T23:59:59Z")
    assert calls == [("037833100", int(datetime(2026, 5, 31, 23, 59, 59, tzinfo=UTC).timestamp()) * 10**9)]
    assert read.snapshot is not None and read.snapshot.reported_shares == 290
    assert read.snapshot.withheld_periods == ("2025-12-31",)
    assert read.windows == ("2026-03-01_2026-05-31",)
    assert "2025-12-31" in (read.withheld_note() or "") and "제출 기한" in (read.withheld_note() or "")
    assert InstitutionalOwnershipSnapshot.from_dict(read.snapshot.to_dict()) == read.snapshot
    assert Sec13FCacheClient(tmp_path).fetch("037833100", pit_cutoff="2026-05-31T23:59:59Z") == read.snapshot


def test_no_snapshot_is_none_with_the_reason_kept(monkeypatch, tmp_path) -> None:
    calls: list = []
    _binding(monkeypatch, {"snapshot": None, "windows": [], "withheld_periods": []}, calls)
    read = Sec13FCacheClient(tmp_path).read("037833100", pit_cutoff="2026-05-31T00:00:00+00:00")
    assert read == Sec13FRead(snapshot=None)
    assert read.withheld_note() is None


def test_13f_client_rejects_noncanonical_cusip_without_fuzzy_mapping(tmp_path) -> None:
    with pytest.raises(ValueError, match="CUSIP"):
        Sec13FCacheClient(tmp_path).fetch("AAPL")


def test_the_cutoff_is_exact_nanoseconds() -> None:
    assert cutoff_ns("2026-05-31T23:59:59.123456Z") == (
        int(datetime(2026, 5, 31, 23, 59, 59, tzinfo=UTC).timestamp()) * 10**9 + 123_456_000
    )


def test_a_withheld_period_must_be_a_date() -> None:
    raw = dict(SNAPSHOT, withheld_periods=["2025-12"])
    with pytest.raises(Exception, match="withheld"):
        InstitutionalOwnershipSnapshot.from_dict(raw)
