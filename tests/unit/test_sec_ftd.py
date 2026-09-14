from __future__ import annotations

import shutil
import sys
import zipfile
from pathlib import Path

import scripts.ingest_sec_ftd as ingest
from scripts.ingest_sec_ftd import extract_official_archive_urls

from stockbot.markets.us.sources.sec_ftd import SecFtdCacheClient, build_sec_ftd_index


def test_ftd_index_and_pit_query(tmp_path: Path) -> None:
    source = tmp_path / "cnsfails202607a.zip"
    with zipfile.ZipFile(source, "w") as archive:
        archive.writestr(
            "cnsfails202607a.txt",
            "SETTLEMENT DATE|CUSIP|SYMBOL|QUANTITY (FAILS)|DESCRIPTION|PRICE\n"
            "20260701|037833100|AAPL|1200|APPLE INC|210.50\n"
            "20260702|037833100|AAPL|900|APPLE INC|211.00\n",
        )
    root = tmp_path / "index"
    build_sec_ftd_index(
        (source,), root, source_urls=("https://www.sec.gov/files/data/fails-deliver-data/cnsfails202607a.zip",),
        downloaded_at="2026-08-01T00:00:00+00:00",
    )
    component = SecFtdCacheClient(root).fetch_component(
        "AAPL", pit_cutoff="2026-08-13T00:00:00+00:00",
    )
    assert component.records[0].period == "2026-07-02"
    assert component.records[0].metrics[0].value == 900
    assert "누적 잔고" in component.records[0].note


def test_ftd_catalog_rejects_external_host() -> None:
    html = """
      <a href="https://evil.example/files/data/fails-deliver-data/cnsfails202607a.zip">bad</a>
      <a href="/files/data/fails-deliver-data/cnsfails202606b.zip">good</a>
    """
    assert extract_official_archive_urls(html, limit=2) == (
        "https://www.sec.gov/files/data/fails-deliver-data/cnsfails202606b.zip",
    )


def test_ftd_generation_is_content_addressed_not_path_addressed(tmp_path: Path) -> None:
    source = tmp_path / "first.zip"
    with zipfile.ZipFile(source, "w") as archive:
        archive.writestr(
            "ftd.txt",
            "SETTLEMENT DATE|CUSIP|SYMBOL|QUANTITY (FAILS)|DESCRIPTION|PRICE\n"
            "20260701|037833100|AAPL|12|APPLE INC|210.50\n",
        )
    moved = tmp_path / "renamed.zip"
    shutil.copyfile(source, moved)
    first = build_sec_ftd_index((source,), tmp_path / "one", downloaded_at="2026-08-01T00:00:00Z")
    second = build_sec_ftd_index((moved,), tmp_path / "two", downloaded_at="2026-08-02T00:00:00Z")
    assert first["generation"] == second["generation"]


def test_ftd_ingest_reuses_existing_official_archives(
    tmp_path: Path, monkeypatch,
) -> None:
    url = "https://www.sec.gov/files/data/fails-deliver-data/cnsfails202607a.zip"
    source = tmp_path / "cnsfails202607a.zip"
    source.write_bytes(b"existing")
    seen: dict[str, object] = {}

    monkeypatch.setattr(ingest, "discover_official_archive_urls", lambda **_: (url,))
    monkeypatch.setattr(
        ingest, "_download", lambda *_: (_ for _ in ()).throw(AssertionError("downloaded")),
    )
    monkeypatch.setattr(
        ingest,
        "build_sec_ftd_index",
        lambda paths, output_dir, **kwargs: seen.update(
            paths=paths, output_dir=output_dir, kwargs=kwargs,
        ) or {"generation": "fixture"},
    )
    monkeypatch.setattr(sys, "argv", ["ingest_sec_ftd.py", "--output-dir", str(tmp_path)])

    assert ingest.main() == 0
    assert seen["paths"] == (source.resolve(),)
