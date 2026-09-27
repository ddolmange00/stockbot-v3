"""Test helper: store a raw analysis document in a test's analysis lake, as the producer would.

The lake (``stockbot.shared.analysis_lake``) accepts only a ``company_analysis.v1`` document with
its identity, ``analysis_id``, ``revision`` and ``pit_cutoff``; tests that only care about a few
fields give those and let this fill the identity.
"""
from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any

import pytest

from stockbot.shared import analysis_lake
from stockbot.shared.paths import analysis_lake_dir


def require_lake_binding() -> None:
    """Skip when the installed ``stockcore`` predates the analysis lake binding."""
    stockcore = pytest.importorskip("stockcore")
    if not hasattr(stockcore, "analysis_deep_put"):
        pytest.skip("stockcore without the analysis lake binding")


def store_raw_filing_document(
    cache_dir: str | Path,
    receipt_no: str,
    html: str,
    *,
    parser_revision: str = "test",
    source_sha256: str | None = None,
) -> None:
    """Stores an extracted original as ``load_document_html_cached`` does (the cache folder names
    the lake, ``analysis_lake.dart_cache_lake``)."""
    require_lake_binding()
    analysis_lake.store_filing_document(
        cache_dir, receipt_no, parser_revision=parser_revision, document=html,
        source_sha256=source_sha256,
    )


def store_raw_chart(
    observe_dir: str | Path,
    market: str,
    symbol: str,
    interval: str,
    body: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Stores ``body`` (fields over a minimal ``chart_series.v1`` identity) as a bar set and makes
    it the latest chart of its slot; returns the stored document."""
    require_lake_binding()
    doc: dict[str, Any] = {
        "schema_version": "chart_series.v1",
        "market": market,
        "symbol": symbol,
        "interval": interval,
        "bars": [],
    }
    doc.update(body or {})
    doc.setdefault(
        "bar_set_id",
        "bars_" + hashlib.sha256(json.dumps(doc, sort_keys=True).encode()).hexdigest()[:24],
    )
    lake = analysis_lake_dir(observe_dir)
    report = analysis_lake.store_chart_sets(lake, [json.dumps(doc, ensure_ascii=False)], writer="test")
    assert not report["refused"], report["refused"]
    analysis_lake.point_chart(lake, doc["bar_set_id"])
    return doc


def store_raw_analysis(
    observe_dir: str | Path,
    market: str,
    symbol: str,
    body: dict[str, Any] | None = None,
    *,
    pit_cutoff: str = "2026-09-01T06:00:00+00:00",
) -> dict[str, Any]:
    """Stores ``body`` (fields over a minimal ``company_analysis.v1`` identity) and returns the
    stored document."""
    require_lake_binding()
    doc: dict[str, Any] = {
        "schema_version": "company_analysis.v1",
        "revision": "company_analysis:test",
        "pit_cutoff": pit_cutoff,
        "identity": {"market": market, "symbol": symbol},
    }
    doc.update(body or {})
    doc.setdefault(
        "analysis_id",
        "analysis_" + hashlib.sha256(json.dumps(doc, sort_keys=True).encode()).hexdigest()[:24],
    )
    report = analysis_lake.deep_put(
        analysis_lake_dir(observe_dir), market, [json.dumps(doc, ensure_ascii=False)], writer="test"
    )
    assert not report["refused"], report["refused"]
    return doc
