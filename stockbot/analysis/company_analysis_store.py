"""Durable store of per-symbol :class:`CompanyAnalysis` revisions — the analysis lake.

The documents live in ``<data>/lake/analysis/analysis_deep`` (``analysis_deep.v1``, Rust
``stock_analysis::deep`` through the ``stockcore.analysis_deep_*`` binding,
:mod:`stockbot.shared.analysis_lake`): one row per instrument and ``analysis_id`` holding the
document text verbatim, 32 symbol buckets per market, appended — a re-analysis adds a row and the
earlier revision stays readable by its id. The *current* analysis of an instrument is its row with
the latest ``pit_cutoff`` (ties: the later write). The Rust desk reads the same rows
(``/api/v1/instrument``).

There is no JSON file store any more (``data/observe/company_analysis/<M>_<S>.json`` was moved into
the lake by ``stock-analysis convert-deep``). A missing ``stockcore`` binding is an error
(:class:`~stockbot.shared.analysis_lake.AnalysisLakeUnavailable`), not an empty store.
"""
from __future__ import annotations

import json
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.shared import analysis_lake
from stockbot.shared.analysis_lake import ANALYSIS_MARKETS, AnalysisLakeUnavailable
from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysis,
    CompanyAnalysisContractError,
    parse_company_analysis,
)
from stockbot.shared.paths import analysis_lake_dir, analysis_symbol
from stockbot.shared.utils.atomic_json import json_document_text

#: Writer label of documents saved through this store (``source_path`` = ``producer:<writer>``).
WRITER = "company_analysis_store"


def document_text(analysis: CompanyAnalysis) -> str:
    """The stored text of an analysis (the JSON the old file held, with LF line ends)."""
    return json_document_text(analysis.to_dict())


@dataclass(frozen=True)
class CompanyAnalysisCatalog:
    analyses: tuple[CompanyAnalysis, ...]
    errors: tuple[tuple[str, str], ...]


class CompanyAnalysisStore:
    """The analysis lake of the data root ``observe_dir`` belongs to (``<data>/observe`` →
    ``<data>/lake/analysis``, :func:`~stockbot.shared.paths.analysis_lake_dir`)."""

    def __init__(self, observe_dir: str | Path) -> None:
        self._observe_dir = Path(observe_dir)
        self._lake = analysis_lake_dir(self._observe_dir)

    @property
    def lake_dir(self) -> Path:
        return self._lake

    def save(self, analysis: CompanyAnalysis) -> str:
        """Stores ``analysis`` (a document already stored under the same ``analysis_id`` adds
        nothing) and returns its ``analysis_id``. A document the lake refuses raises."""
        self.save_many([analysis])
        return analysis.analysis_id

    def save_many(self, analyses: list[CompanyAnalysis]) -> dict[str, int]:
        """Stores several analyses with one commit per touched bucket (per market)."""
        by_market: dict[str, list[str]] = {}
        for analysis in analyses:
            market, _symbol = analysis_symbol(analysis.identity.market, analysis.identity.symbol)
            by_market.setdefault(market, []).append(document_text(analysis))
        added = unchanged = 0
        for market, texts in by_market.items():
            report = analysis_lake.deep_put(self._lake, market, texts, writer=WRITER)
            if report["refused"]:
                where, why = report["refused"][0]
                raise CompanyAnalysisContractError(
                    f"analysis lake refused {market} {where}: {why}"
                )
            added += report["added"]
            unchanged += report["unchanged"]
        return {"added": added, "unchanged": unchanged}

    def load_text(self, market: str, symbol: str, *, analysis_id: str | None = None) -> str | None:
        """The stored text of the current analysis (or of revision ``analysis_id``); ``None``
        when none is stored. A lake that cannot be read raises
        :class:`CompanyAnalysisContractError` (the old "unreadable file")."""
        try:
            return analysis_lake.deep_text(self._lake, market, symbol, analysis_id=analysis_id)
        except AnalysisLakeUnavailable:
            raise
        except RuntimeError as exc:
            raise CompanyAnalysisContractError(f"analysis lake unreadable: {exc}") from exc

    def load(
        self, market: str, symbol: str, *, analysis_id: str | None = None
    ) -> CompanyAnalysis | None:
        text = self.load_text(market, symbol, analysis_id=analysis_id)
        if text is None:
            return None
        try:
            raw = json.loads(text)
        except ValueError as exc:
            raise CompanyAnalysisContractError("unreadable JSON") from exc
        return parse_company_analysis(raw)

    def texts(
        self,
        market: str,
        *,
        all_revisions: bool = False,
        written_since: datetime | None = None,
    ) -> list[tuple[str, str]]:
        """``(symbol, stored text)`` of every instrument's current analysis of ``market``, by
        symbol — or, with ``all_revisions``, of every stored revision. ``written_since`` keeps
        only documents written at or after that instant (a document moved from its old file
        counts as written when that file was)."""
        return analysis_lake.deep_texts(
            self._lake, market, all_revisions=all_revisions, written_since=written_since
        )

    def index(self, market: str) -> list[dict[str, Any]]:
        """Identity of every instrument's current analysis of ``market`` without the documents:
        ``{"symbol", "analysis_id", "revision", "pit_cutoff", "pit_cutoff_ns", "written_at_ns",
        "source_path"}``, by symbol."""
        return analysis_lake.deep_index(self._lake, market)

    def load_all(self, markets: tuple[str, ...] = ANALYSIS_MARKETS) -> CompanyAnalysisCatalog:
        """Every instrument's current analysis; a document that does not parse is an error entry
        (``<M>_<S>``, reason) and a lake that cannot be read one (``<M>``, reason)."""
        analyses: list[CompanyAnalysis] = []
        errors: list[tuple[str, str]] = []
        for market in markets:
            try:
                texts = self.texts(market)
            except AnalysisLakeUnavailable:
                raise
            except RuntimeError as exc:
                errors.append((market, f"analysis lake unreadable: {str(exc)[:300]}"))
                continue
            for symbol, text in texts:
                label = f"{market}_{symbol}"
                try:
                    raw = json.loads(text)
                except ValueError:
                    errors.append((label, "unreadable JSON"))
                    continue
                try:
                    analyses.append(parse_company_analysis(raw))
                except CompanyAnalysisContractError as exc:
                    errors.append((label, str(exc)[:300]))
        return CompanyAnalysisCatalog(tuple(analyses), tuple(errors))


__all__ = [
    "ANALYSIS_MARKETS",
    "WRITER",
    "AnalysisLakeUnavailable",
    "CompanyAnalysisCatalog",
    "CompanyAnalysisStore",
    "document_text",
]
