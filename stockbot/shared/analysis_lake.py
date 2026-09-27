"""The analysis lake (``<data>/lake/analysis``) as Python sees it — thin calls into ``stockcore``.

Rules live in Rust ``stock_analysis`` (document checks, symbol buckets, append-only commits,
"current analysis" = latest ``pit_cutoff``). This module only resolves the lake root from an
observe directory (:func:`~stockbot.shared.paths.analysis_lake_dir`) and forwards; it is the base
layer every lane may import (the US lane reads stored analyses through it without importing the
analysis package). :class:`stockbot.analysis.company_analysis_store.CompanyAnalysisStore` is the
typed store over the same calls.

A ``stockcore`` without these bindings raises :class:`AnalysisLakeUnavailable` — never an empty
answer: an old extension after a deploy must be seen, not read as "no analysis".
"""
from __future__ import annotations

import json
import logging
import sys
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.shared.paths import analysis_lake_dir, analysis_symbol

log = logging.getLogger(__name__)

#: Markets the analysis lake holds.
ANALYSIS_MARKETS = ("KR", "US")


class AnalysisLakeUnavailable(RuntimeError):
    """The ``stockcore`` binding that owns the analysis lake is missing or too old."""


def core(required: str = "analysis_deep_put") -> Any:
    """The ``stockcore`` module, checked to carry ``required``."""
    try:
        import stockcore
    except ImportError as exc:  # pragma: no cover - the extension is part of every install
        raise AnalysisLakeUnavailable(
            "stockcore 확장이 없음 — 분석 lake 를 읽고 쓸 수 없다(rust/stock-py maturin 설치 필요)"
        ) from exc
    if not hasattr(stockcore, required):
        raise AnalysisLakeUnavailable(
            f"설치된 stockcore 에 {required} 바인딩이 없음 — rust/stock-py 를 다시 설치해야 한다"
        )
    return stockcore


def _market(market: str) -> str:
    normalized = str(market).upper()
    if normalized not in ANALYSIS_MARKETS:
        raise ValueError(f"unsupported analysis market: {market!r}")
    return normalized


#: Audit event raised before every write into the lake. The writes happen in Rust, out of sight of
#: Python's own ``open``/``os.*`` audit events, so a guard (the test suite's real-``data/``
#: tripwire) listens for this one instead.
WRITE_AUDIT_EVENT = "stockbot.analysis_lake.write"


def deep_put(lake: Path, market: str, texts: list[str], *, writer: str) -> dict[str, Any]:
    """Appends ``company_analysis.v1`` texts of ``market`` (``stockcore.analysis_deep_put``)."""
    market = _market(market)
    sys.audit(WRITE_AUDIT_EVENT, str(lake), "analysis_deep", market)
    return core().analysis_deep_put(str(lake), market, texts, writer=writer)


def deep_text(
    lake: Path, market: str, symbol: str, *, analysis_id: str | None = None
) -> str | None:
    """Stored text of ``symbol``'s current analysis (or revision ``analysis_id``); ``None`` when
    none is stored. A lake that cannot be read raises ``RuntimeError``."""
    market, symbol = analysis_symbol(market, symbol)
    return core("analysis_deep_get").analysis_deep_get(
        str(lake), market, symbol, analysis_id=analysis_id
    )


def deep_texts(
    lake: Path,
    market: str,
    *,
    all_revisions: bool = False,
    written_since: datetime | None = None,
) -> list[tuple[str, str]]:
    """``(symbol, stored text)`` of every instrument's current analysis (or every revision), by
    symbol; ``written_since`` keeps documents written at or after it."""
    since_ns = None if written_since is None else int(written_since.timestamp() * 1_000_000_000)
    return list(core("analysis_deep_latest").analysis_deep_latest(
        str(lake), _market(market), all_revisions=all_revisions, written_since_ns=since_ns
    ))


def deep_index(lake: Path, market: str) -> list[dict[str, Any]]:
    """Identity of every instrument's current analysis without the documents."""
    return list(core("analysis_deep_index").analysis_deep_index(str(lake), _market(market)))


def stored_analysis_document(
    observe_dir: str | Path, market: str, symbol: str
) -> dict[str, Any] | None:
    """The parsed current analysis of ``symbol`` (the JSON object as stored), or ``None`` when
    none is stored or it cannot be read now (the reason is logged). For readers that only look
    at a few fields and treat "absent" and "unreadable" alike."""
    try:
        text = deep_text(analysis_lake_dir(observe_dir), market, symbol)
    except AnalysisLakeUnavailable:
        raise
    except (RuntimeError, ValueError) as exc:
        log.warning(
            "analysis_lake_unreadable",
            extra={"market": market, "symbol": symbol, "error": str(exc)[:200]},
        )
        return None
    if text is None:
        return None
    try:
        raw = json.loads(text)
    except ValueError:
        log.warning("analysis_document_not_json", extra={"market": market, "symbol": symbol})
        return None
    return raw if isinstance(raw, dict) else None


__all__ = [
    "ANALYSIS_MARKETS",
    "WRITE_AUDIT_EVENT",
    "AnalysisLakeUnavailable",
    "core",
    "deep_index",
    "deep_put",
    "deep_text",
    "deep_texts",
    "stored_analysis_document",
]
