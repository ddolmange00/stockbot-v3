from __future__ import annotations

import sys
import zipfile
from pathlib import Path

import scripts.ingest_sec_nport as ingest
from scripts.ingest_sec_nport import extract_official_archive_url

from stockbot.markets.us.sources.sec_nport import SecNportCacheClient, build_sec_nport_index


def _tsv(header: str, row: str) -> str:
    return header + "\n" + row + "\n"


def test_nport_stream_index_and_exact_ticker_query(tmp_path: Path) -> None:
    source = tmp_path / "2026q2_nport.zip"
    accession = "0000000000-26-000001"
    with zipfile.ZipFile(source, "w") as archive:
        archive.writestr("SUBMISSION.tsv", _tsv(
            "ACCESSION_NUMBER\tFILING_DATE\tSUB_TYPE\tREPORT_ENDING_PERIOD\tREPORT_DATE",
            f"{accession}\t2026-06-30\tNPORT-P\t2026-05-31\t2026-05-31",
        ))
        archive.writestr("REGISTRANT.tsv", _tsv(
            "ACCESSION_NUMBER\tCIK\tREGISTRANT_NAME\tREGISTRANT_LEI",
            f"{accession}\t1234\tExample Manager\tLEI1",
        ))
        archive.writestr("FUND_REPORTED_INFO.tsv", _tsv(
            "ACCESSION_NUMBER\tSERIES_ID\tSERIES_NAME\tTOTAL_ASSETS\tNET_ASSETS",
            f"{accession}\tS1\tExample Fund\t1000000\t900000",
        ))
        archive.writestr("IDENTIFIERS.tsv", _tsv(
            "HOLDING_ID\tIDENTIFIER_TICKER\tIDENTIFIER_ISIN", "H1\tAAPL\tUS0378331005",
        ))
        archive.writestr("FUND_REPORTED_HOLDING.tsv", _tsv(
            "HOLDING_ID\tACCESSION_NUMBER\tISSUER_NAME\tISSUER_TITLE\tISSUER_CUSIP\tBALANCE\tUNIT\tCURRENCY_CODE\tCURRENCY_VALUE\tPERCENTAGE\tASSET_CAT\tISSUER_TYPE",
            f"H1\t{accession}\tApple Inc\tCommon Stock\t037833100\t5000\tNS\tUSD\t1000000\t2.5\tEC\tCORP\n"
            f"H2\t{accession}\tApple Inc\tCommon Stock\t037833100\t3000\tNS\tUSD\t600000\t1.5\tEC\tCORP",
        ))
    root = tmp_path / "index"
    build_sec_nport_index(
        source, root,
        source_url="https://www.sec.gov/files/dera/data/form-n-port-data-sets/2026q2_nport.zip",
        downloaded_at="2026-07-15T00:00:00+00:00",
    )
    component = SecNportCacheClient(root).fetch_component(
        "AAPL", pit_cutoff="2026-08-13T00:00:00+00:00",
    )
    assert component.records[0].title == "Example Fund"
    assert next(m.value for m in component.records[0].metrics if m.key == "value_usd") == 1_000_000
    assert "기관 순매수" in component.records[0].note
    by_cusip = SecNportCacheClient(root).fetch_component(
        "AAPL", cusip="037833100", pit_cutoff="2026-08-13T00:00:00+00:00",
    )
    assert len(by_cusip.records) == 2


def test_nport_catalog_uses_latest_official_link_only() -> None:
    html = """
      <a href="https://evil.example/files/dera/data/form-n-port-data-sets/2027q4_nport.zip">bad</a>
      <a href="/files/dera/data/form-n-port-data-sets/2026q1_nport.zip">q1</a>
      <a href="/files/dera/data/form-n-port-data-sets/2026q2_nport.zip">q2</a>
    """
    assert extract_official_archive_url(html).endswith("/2026q2_nport.zip")


def test_nport_ingest_reuses_existing_official_archive(
    tmp_path: Path, monkeypatch,
) -> None:
    url = "https://www.sec.gov/files/dera/data/form-n-port-data-sets/2026q2_nport.zip"
    source = tmp_path / "2026q2_nport.zip"
    source.write_bytes(b"existing")
    seen: dict[str, object] = {}

    monkeypatch.setattr(ingest, "discover_official_archive_url", lambda: url)
    monkeypatch.setattr(
        ingest, "_download", lambda *_: (_ for _ in ()).throw(AssertionError("downloaded")),
    )
    monkeypatch.setattr(
        ingest,
        "build_sec_nport_index",
        lambda path, output_dir, **kwargs: seen.update(
            path=path, output_dir=output_dir, kwargs=kwargs,
        ) or {"generation": "fixture"},
    )
    monkeypatch.setattr(sys, "argv", ["ingest_sec_nport.py", "--output-dir", str(tmp_path)])

    assert ingest.main() == 0
    assert seen["path"] == source.resolve()
