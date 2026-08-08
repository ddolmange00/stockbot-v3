from __future__ import annotations

import zipfile
from pathlib import Path

import pytest

from us_trade.observe.providers.sec_13f import (
    Sec13FCacheClient,
    build_institutional_ownership,
    build_sec13f_index,
)

_FIXTURES = Path(__file__).resolve().parents[1] / "fixtures"


def test_13f_full_corpus_replays_amendments_and_never_calls_holdings_flow() -> None:
    snapshot = build_institutional_ownership(
        submission_text=(_FIXTURES / "sec_13f_submission.tsv").read_text(encoding="utf-8"),
        coverpage_text=(_FIXTURES / "sec_13f_coverpage.tsv").read_text(encoding="utf-8"),
        infotable_text=(_FIXTURES / "sec_13f_infotable.tsv").read_text(encoding="utf-8"),
        cusip="037833100",
        pit_cutoff="2026-05-31T23:59:59+00:00",
        source_revision="sec13f_fixture",
    )

    assert snapshot.report_period == "2026-03-31"
    assert snapshot.manager_count == 3
    assert snapshot.reported_shares == 290
    assert snapshot.reported_value_usd == 58_000
    assert [row.reported_shares for row in snapshot.top_managers] == [120, 120, 50]
    assert snapshot.source_revision == "sec13f_fixture"
    assert snapshot.published_through == "2026-05-21T00:00:00+00:00"


def test_full_corpus_index_is_atomic_queryable_and_pit_aware(tmp_path) -> None:
    source = tmp_path / "fixture.zip"
    with zipfile.ZipFile(source, "w") as archive:
        archive.write(_FIXTURES / "sec_13f_submission.tsv", "SUBMISSION.tsv")
        archive.write(_FIXTURES / "sec_13f_coverpage.tsv", "COVERPAGE.tsv")
        archive.write(_FIXTURES / "sec_13f_infotable.tsv", "INFOTABLE.tsv")

    manifest = build_sec13f_index(source, tmp_path / "cache")

    assert manifest["schema_version"] == "sec13f_index_manifest.v1"
    assert manifest["cusip_count"] == 2
    assert manifest["holding_row_count"] > 0
    assert manifest["latest_report_period"] == "2026-03-31"
    assert len(manifest["source_sha256"]) == 64
    assert set(manifest["member_sha256"]) == {
        "SUBMISSION.tsv", "COVERPAGE.tsv", "INFOTABLE.tsv",
    }
    client = Sec13FCacheClient(tmp_path / "cache")
    before_amendment = client.fetch(
        "037833100", pit_cutoff="2026-05-19T23:59:59+00:00",
    )
    assert before_amendment.reported_shares == 250  # A + C + D, B/E not yet filed
    after_amendment = client.fetch(
        "037833100", pit_cutoff="2026-05-31T23:59:59+00:00",
    )
    assert after_amendment.reported_shares == 290
    assert after_amendment.published_through == "2026-05-21T00:00:00+00:00"


def test_13f_client_rejects_noncanonical_cusip_without_fuzzy_mapping(tmp_path) -> None:
    client = Sec13FCacheClient(tmp_path)
    with pytest.raises(ValueError, match="CUSIP"):
        client.fetch("AAPL")
