from __future__ import annotations

import csv
import io
import zipfile
from pathlib import Path

import pytest
from scripts.ingest_sec_13f import extract_official_archive_urls

from stockbot.markets.us.sources.sec_13f import (
    Sec13FCacheClient,
    build_institutional_ownership,
    build_sec13f_index,
)
from stockbot.shared.contracts.company_analysis import InstitutionalOwnershipSnapshot

_FIXTURES = Path(__file__).resolve().parents[1] / "fixtures"


def _tsv(rows: list[dict[str, object]], fields: tuple[str, ...]) -> str:
    output = io.StringIO()
    writer = csv.DictWriter(output, fieldnames=fields, delimiter="\t", lineterminator="\n")
    writer.writeheader()
    writer.writerows(rows)
    return output.getvalue()


def _qoq_corpus() -> tuple[str, str, str]:
    submissions: list[dict[str, object]] = []
    covers: list[dict[str, object]] = []
    holdings: list[dict[str, object]] = []
    prior = {1: 100, 2: 50, 3: 0, 4: 40}
    current = {1: 150, 2: 0, 3: 20, 5: 30}
    for period, filed, positions in (
        ("2025-12-31", "2026-02-15", prior),
        ("2026-03-31", "2026-05-15", current),
    ):
        for cik, shares in positions.items():
            accession = f"{cik:010d}-{period.replace('-', '')}"
            submissions.append({
                "ACCESSION_NUMBER": accession,
                "FILING_DATE": filed,
                "SUBMISSIONTYPE": "13F-HR",
                "CIK": cik,
                "PERIODOFREPORT": period,
            })
            covers.append({
                "ACCESSION_NUMBER": accession,
                "FILINGMANAGER_NAME": f"Manager {cik}",
                "AMENDMENTTYPE": "",
            })
            if shares:
                holdings.append({
                    "ACCESSION_NUMBER": accession,
                    "CUSIP": "037833100",
                    "NAMEOFISSUER": "APPLE INC",
                    "TITLEOFCLASS": "COM",
                    "SSHPRNAMT": shares,
                    "SSHPRNAMTTYPE": "SH",
                    "PUTCALL": "",
                    "VALUE": shares * 200,
                })
    return (
        _tsv(submissions, (
            "ACCESSION_NUMBER", "FILING_DATE", "SUBMISSIONTYPE", "CIK",
            "PERIODOFREPORT",
        )),
        _tsv(covers, (
            "ACCESSION_NUMBER", "FILINGMANAGER_NAME", "AMENDMENTTYPE",
        )),
        _tsv(holdings, (
            "ACCESSION_NUMBER", "CUSIP", "NAMEOFISSUER", "TITLEOFCLASS",
            "SSHPRNAMT", "SSHPRNAMTTYPE", "PUTCALL", "VALUE",
        )),
    )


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
    assert snapshot.published_through == "2026-05-22T00:00:00+00:00"


def test_full_corpus_index_is_atomic_queryable_and_pit_aware(tmp_path) -> None:
    source = tmp_path / "fixture.zip"
    with zipfile.ZipFile(source, "w") as archive:
        archive.write(_FIXTURES / "sec_13f_submission.tsv", "SUBMISSION.tsv")
        archive.write(_FIXTURES / "sec_13f_coverpage.tsv", "COVERPAGE.tsv")
        archive.write(_FIXTURES / "sec_13f_infotable.tsv", "INFOTABLE.tsv")

    manifest = build_sec13f_index(source, tmp_path / "cache")

    assert manifest["schema_version"] == "sec13f_index_manifest.v2"
    assert len(manifest["sources"]) == 1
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
    assert after_amendment.published_through == "2026-05-22T00:00:00+00:00"


def test_13f_client_rejects_noncanonical_cusip_without_fuzzy_mapping(tmp_path) -> None:
    client = Sec13FCacheClient(tmp_path)
    with pytest.raises(ValueError, match="CUSIP"):
        client.fetch("AAPL")


def test_13f_qoq_compares_only_managers_who_filed_both_periods() -> None:
    submission_text, coverpage_text, infotable_text = _qoq_corpus()

    snapshot = build_institutional_ownership(
        submission_text=submission_text,
        coverpage_text=coverpage_text,
        infotable_text=infotable_text,
        cusip="037833100",
        pit_cutoff="2026-05-31T23:59:59+00:00",
        source_revision="sec13f_qoq_fixture",
    )

    assert snapshot.cadence == "QUARTERLY"
    assert snapshot.report_period == "2026-03-31"
    assert snapshot.previous_report_period == "2025-12-31"
    assert snapshot.manager_count == 3
    assert snapshot.previous_manager_count == 3
    assert snapshot.comparison_manager_count == 3
    assert snapshot.comparison_coverage_pct == pytest.approx(75.0)
    assert snapshot.comparable_current_shares == 170
    assert snapshot.comparable_previous_shares == 150
    assert snapshot.comparable_shares_change == 20
    assert snapshot.comparable_shares_change_pct == pytest.approx(20 / 150 * 100)
    assert [(row.manager_cik, row.status, row.shares_change) for row in snapshot.top_increases] == [
        (1, "INCREASED", 50),
        (3, "NEW", 20),
    ]
    assert [(row.manager_cik, row.status, row.shares_change) for row in snapshot.top_decreases] == [
        (2, "EXITED", -50),
    ]
    assert all(row.manager_cik != 4 for row in snapshot.top_decreases), (
        "latest-quarter non-filer must not be fabricated as an exit"
    )
    assert all(row.manager_cik != 5 for row in snapshot.top_increases), (
        "manager without a prior-quarter filing is not a comparable new position"
    )
    assert InstitutionalOwnershipSnapshot.from_dict(snapshot.to_dict()) == snapshot


def test_13f_does_not_promote_an_incomplete_new_quarter() -> None:
    submission_text, coverpage_text, infotable_text = _qoq_corpus()
    submissions = list(csv.DictReader(io.StringIO(submission_text), delimiter="\t"))
    covers = list(csv.DictReader(io.StringIO(coverpage_text), delimiter="\t"))
    holdings = list(csv.DictReader(io.StringIO(infotable_text), delimiter="\t"))
    submissions.append({
        "ACCESSION_NUMBER": "0000000001-20260630",
        "FILING_DATE": "2026-08-01",
        "SUBMISSIONTYPE": "13F-HR",
        "CIK": "1",
        "PERIODOFREPORT": "2026-06-30",
    })
    covers.append({
        "ACCESSION_NUMBER": "0000000001-20260630",
        "FILINGMANAGER_NAME": "Manager 1",
        "AMENDMENTTYPE": "",
    })
    holdings.append({
        "ACCESSION_NUMBER": "0000000001-20260630",
        "CUSIP": "037833100",
        "NAMEOFISSUER": "APPLE INC",
        "TITLEOFCLASS": "COM",
        "SSHPRNAMT": "999",
        "SSHPRNAMTTYPE": "SH",
        "PUTCALL": "",
        "VALUE": "199800",
    })

    snapshot = build_institutional_ownership(
        submission_text=_tsv(submissions, (
            "ACCESSION_NUMBER", "FILING_DATE", "SUBMISSIONTYPE", "CIK", "PERIODOFREPORT",
        )),
        coverpage_text=_tsv(covers, (
            "ACCESSION_NUMBER", "FILINGMANAGER_NAME", "AMENDMENTTYPE",
        )),
        infotable_text=_tsv(holdings, (
            "ACCESSION_NUMBER", "CUSIP", "NAMEOFISSUER", "TITLEOFCLASS",
            "SSHPRNAMT", "SSHPRNAMTTYPE", "PUTCALL", "VALUE",
        )),
        cusip="037833100",
        pit_cutoff="2026-08-01T23:59:59+00:00",
        source_revision="sec13f_partial_fixture",
    )

    assert snapshot.report_period == "2026-03-31"
    assert snapshot.previous_report_period == "2025-12-31"


def test_13f_same_day_filing_is_not_visible_before_acceptance_time_is_known() -> None:
    submission_text, coverpage_text, infotable_text = _qoq_corpus()
    submissions = list(csv.DictReader(io.StringIO(submission_text), delimiter="\t"))
    covers = list(csv.DictReader(io.StringIO(coverpage_text), delimiter="\t"))
    holdings = list(csv.DictReader(io.StringIO(infotable_text), delimiter="\t"))
    submissions.append({
        "ACCESSION_NUMBER": "0000000001-restatement",
        "FILING_DATE": "2026-06-01", "SUBMISSIONTYPE": "13F-HR/A",
        "CIK": "1", "PERIODOFREPORT": "2026-03-31",
    })
    covers.append({
        "ACCESSION_NUMBER": "0000000001-restatement",
        "FILINGMANAGER_NAME": "Manager 1", "AMENDMENTTYPE": "RESTATEMENT",
    })
    holdings.append({
        "ACCESSION_NUMBER": "0000000001-restatement", "CUSIP": "037833100",
        "NAMEOFISSUER": "APPLE INC", "TITLEOFCLASS": "COM", "SSHPRNAMT": "999",
        "SSHPRNAMTTYPE": "SH", "PUTCALL": "", "VALUE": "199800",
    })

    snapshot = build_institutional_ownership(
        submission_text=_tsv(submissions, (
            "ACCESSION_NUMBER", "FILING_DATE", "SUBMISSIONTYPE", "CIK", "PERIODOFREPORT",
        )),
        coverpage_text=_tsv(covers, (
            "ACCESSION_NUMBER", "FILINGMANAGER_NAME", "AMENDMENTTYPE",
        )),
        infotable_text=_tsv(holdings, (
            "ACCESSION_NUMBER", "CUSIP", "NAMEOFISSUER", "TITLEOFCLASS",
            "SSHPRNAMT", "SSHPRNAMTTYPE", "PUTCALL", "VALUE",
        )),
        cusip="037833100",
        pit_cutoff="2026-06-01T23:59:59+00:00",
        source_revision="sec13f_same_day_fixture",
    )

    manager = next(row for row in snapshot.top_managers if row.manager_cik == 1)
    assert manager.reported_shares == 150
    assert snapshot.published_through == "2026-05-16T00:00:00+00:00"


def test_full_corpus_index_merges_two_official_windows_for_qoq(tmp_path) -> None:
    submission_text, coverpage_text, infotable_text = _qoq_corpus()
    submission_rows = tuple(csv.DictReader(io.StringIO(submission_text), delimiter="\t"))
    cover_rows = tuple(csv.DictReader(io.StringIO(coverpage_text), delimiter="\t"))
    holding_rows = tuple(csv.DictReader(io.StringIO(infotable_text), delimiter="\t"))
    sources = []
    for label, period in (("prior", "2025-12-31"), ("current", "2026-03-31")):
        accessions = {
            row["ACCESSION_NUMBER"] for row in submission_rows
            if row["PERIODOFREPORT"] == period
        }
        source = tmp_path / f"{label}.zip"
        with zipfile.ZipFile(source, "w") as archive:
            archive.writestr("SUBMISSION.tsv", _tsv(
                [dict(row) for row in submission_rows if row["ACCESSION_NUMBER"] in accessions],
                ("ACCESSION_NUMBER", "FILING_DATE", "SUBMISSIONTYPE", "CIK", "PERIODOFREPORT"),
            ))
            archive.writestr("COVERPAGE.tsv", _tsv(
                [dict(row) for row in cover_rows if row["ACCESSION_NUMBER"] in accessions],
                ("ACCESSION_NUMBER", "FILINGMANAGER_NAME", "AMENDMENTTYPE"),
            ))
            archive.writestr("INFOTABLE.tsv", _tsv(
                [dict(row) for row in holding_rows if row["ACCESSION_NUMBER"] in accessions],
                ("ACCESSION_NUMBER", "CUSIP", "NAMEOFISSUER", "TITLEOFCLASS", "SSHPRNAMT", "SSHPRNAMTTYPE", "PUTCALL", "VALUE"),
            ))
        sources.append(source)

    manifest = build_sec13f_index(sources, tmp_path / "cache")
    snapshot = Sec13FCacheClient(tmp_path / "cache").fetch(
        "037833100", pit_cutoff="2026-05-31T23:59:59+00:00",
    )

    assert manifest["schema_version"] == "sec13f_index_manifest.v2"
    assert len(manifest["sources"]) == 2
    assert manifest["source_count"] == 2
    assert len(manifest["source_bundle_sha256"]) == 64
    assert "source_path" not in manifest
    assert "source_sha256" not in manifest
    assert manifest["source_bundle_size_bytes"] == sum(
        source.stat().st_size for source in sources
    )
    assert manifest["report_periods"] == ["2025-12-31", "2026-03-31"]
    assert snapshot is not None
    assert snapshot.previous_report_period == "2025-12-31"
    assert snapshot.comparable_shares_change == 20

    with pytest.raises(RuntimeError, match="overlap by accession"):
        build_sec13f_index(
            [sources[0], sources[0]], tmp_path / "overlap-cache",
        )


def test_13f_catalog_discovery_never_predicts_an_unpublished_filename() -> None:
    html = """
    <a href="/files/structureddata/data/form-13f-data-sets/01dec2025-28feb2026_form13f.zip">prior</a>
    <a href="/files/structureddata/data/form-13f-data-sets/01mar2026-31may2026_form13f.zip">latest</a>
    <a href="/files/structureddata/data/form-13f-data-sets/01jun2026-31aug2026_form13f.csv">not zip</a>
    <a href="https://evil.example/structureddata/data/form-13f-data-sets/01jun2026-31aug2026_form13f.zip">foreign host</a>
    """

    assert extract_official_archive_urls(html) == (
        "https://www.sec.gov/files/structureddata/data/form-13f-data-sets/01mar2026-31may2026_form13f.zip",
        "https://www.sec.gov/files/structureddata/data/form-13f-data-sets/01dec2025-28feb2026_form13f.zip",
    )
