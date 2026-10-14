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

import hashlib
import json
from collections.abc import Iterator, Mapping
from contextlib import ExitStack
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import TYPE_CHECKING, Any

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

if TYPE_CHECKING:
    from stockbot.analysis.company_macro_context import MacroInputPublicationPin
    from stockbot.analysis.knowledge_publication import KnowledgePublicationPin


def document_text(analysis: CompanyAnalysis) -> str:
    """The stored text of an analysis (the JSON the old file held, with LF line ends)."""
    return json_document_text(analysis.to_dict())


@dataclass(frozen=True)
class CompanyAnalysisCatalog:
    analyses: tuple[CompanyAnalysis, ...]
    errors: tuple[tuple[str, str], ...]


@dataclass(frozen=True)
class CompanyAnalysisPublicationPin:
    """Exact retained bytes plus the typed source used by a derived producer.

    Pins CompanyAnalysis and, when supplied, macro PIT inputs and source state.
    A research producer may also bind canonical reference input. Quote and capital
    remain separate dependencies.
    The native lock is acquired only by run(), after generation/archive IO, and protects
    the cache write against every cooperating analysis_deep writer.
    """
    lake: Path
    market: str
    symbol: str
    analysis_id: str
    revision: str
    cutoff: str
    evidence_set_id: str
    document_sha256: str
    typed_document_sha256: str
    macro_source: MacroInputPublicationPin | None = None
    knowledge_source: KnowledgePublicationPin | None = None

    def requirement(self) -> dict[str, str]:
        """Immutable expected source, explicitly not a successful-publication receipt."""
        return {"schema": "company_analysis_publication_source.v1",
            "scope": "COMPANY_ANALYSIS_ONLY_NOT_WHOLE_INPUT_GRAPH",
            "status": "REQUIRED_AT_CACHE_WRITE_NOT_A_SUCCESS_OR_AVAILABILITY_RECEIPT",
            "market": self.market, "symbol": self.symbol, "analysis_id": self.analysis_id,
            "revision": self.revision, "pit_cutoff": self.cutoff, "evidence_set_id": self.evidence_set_id,
            "retained_document_sha256": self.document_sha256, "typed_document_sha256": self.typed_document_sha256}

    def validate_analysis(self, analysis: CompanyAnalysis) -> None:
        if ((analysis.identity.market, analysis.identity.symbol) != (self.market, self.symbol)
                or self.typed_document_sha256 != _typed_hash(analysis)):
            raise analysis_lake.AnalysisSourceChanged("publication source differs from producer analysis")

    def validate_context(self, context: Mapping[str, Any] | None) -> None:
        if self.macro_source is not None:
            inputs = context.get("macro_inputs") if isinstance(context, Mapping) else None
            if not isinstance(inputs, Mapping):
                raise analysis_lake.AnalysisSourceChanged("macro publication source is absent from producer context")
            self.macro_source.validate_inputs(inputs)

    def macro_requirement(self) -> dict[str, Any] | None:
        return self.macro_source.requirement() if self.macro_source is not None else None

    def knowledge_requirement(self):
        return self.knowledge_source.requirement() if self.knowledge_source is not None else None

    def validate_artifact(self, artifact: Mapping[str, Any], kind: str) -> None:
        if kind == "COMPANY_RESEARCH":
            pins = (artifact.get("market"), artifact.get("symbol"), artifact.get("source_analysis_id"),
                artifact.get("source_analysis_revision"), artifact.get("source_pit_cutoff"))
            receipt = artifact.get("research_basis_receipt")
            if not isinstance(receipt, Mapping) or receipt.get("analysis_document_sha256") != self.typed_document_sha256:
                raise analysis_lake.AnalysisSourceChanged("research publication full source hash differs")
            if artifact.get("publication_source_requirement") != self.requirement():
                raise analysis_lake.AnalysisSourceChanged("research publication expected-source receipt differs")
            if self.knowledge_source is not None:
                expected = self.knowledge_source.receipt()
                if (artifact.get("knowledge_input_receipt") != expected
                        or receipt.get("knowledge_input_sha256") != expected["input_sha256"]
                        or artifact.get("knowledge_publication_source_requirement") != self.knowledge_requirement()):
                    raise analysis_lake.AnalysisSourceChanged("research reference input differs from publication source")
        elif kind == "COMPANY_DECISION_PACKET":
            subject, lineage = artifact.get("subject"), artifact.get("analysis_lineage")
            if not isinstance(subject, Mapping) or not isinstance(lineage, Mapping):
                raise analysis_lake.AnalysisSourceChanged("packet has no publication source lineage")
            pins = (subject.get("market"), subject.get("symbol"), lineage.get("analysis_id"),
                lineage.get("revision"), lineage.get("pit_cutoff"))
            if lineage.get("evidence_set_id") != self.evidence_set_id:
                raise analysis_lake.AnalysisSourceChanged("packet publication evidence differs")
        else:
            raise ValueError("unsupported source-guarded artifact kind")
        if pins != (self.market, self.symbol, self.analysis_id, self.revision, self.cutoff):
            raise analysis_lake.AnalysisSourceChanged("artifact publication source differs")
        if self.macro_source is not None:
            expected = self.macro_source.receipt()
            review = artifact.get("macro_review")
            if (artifact.get("macro_input_receipt") != expected or not isinstance(review, Mapping)
                    or review.get("input_sha256") != expected["input_sha256"]):
                raise analysis_lake.AnalysisSourceChanged("artifact macro input differs from publication source")
            if artifact.get("macro_publication_source_requirement") != self.macro_requirement():
                raise analysis_lake.AnalysisSourceChanged("artifact macro publication requirement differs")

    def run(self, operation):
        def publish():
            return analysis_lake.deep_with_current(self.lake, self.market, self.symbol,
                analysis_id=self.analysis_id, document_sha256=self.document_sha256, operation=operation)
        # Fixed order: cache (caller), reference corpus, macro, company source.
        with ExitStack() as stack:
            if self.knowledge_source is not None:
                stack.enter_context(self.knowledge_source.hold_current())
            if self.macro_source is not None:
                stack.enter_context(self.macro_source.hold_current())
            return publish()


def _typed_hash(analysis: CompanyAnalysis) -> str:
    return hashlib.sha256(json.dumps(analysis.to_dict(), ensure_ascii=False, sort_keys=True,
        separators=(",", ":"), allow_nan=False).encode("utf-8")).hexdigest()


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

    def save_restoration_if_current(self, analysis: CompanyAnalysis) -> dict[str, int]:
        """Publish a source restoration with an atomic exact-parent check in Rust."""
        receipt = analysis.reprocessing
        if receipt is None or receipt.schema_version != "analysis_reprocessing.v2":
            raise CompanyAnalysisContractError("conditional source restoration requires its v2 receipt")
        return analysis_lake.deep_put_if_current(self._lake, analysis.identity.market, document_text(analysis),
            writer=WRITER, parent_analysis_id=receipt.parent_analysis_id,
            parent_document_sha256=receipt.parent_document_sha256)

    def publication_pin(self, analysis: CompanyAnalysis, *, macro_inputs: Mapping[str, Any] | None = None,
                        macro_path: Path | None = None) -> CompanyAnalysisPublicationPin:
        """Capture the actual current source before generation; missing capability is explicit."""
        analysis_lake.core("analysis_deep_with_current")
        text = self.load_text(analysis.identity.market, analysis.identity.symbol)
        if text is None:
            raise analysis_lake.AnalysisSourceChanged("publication source is absent")
        stored = parse_company_analysis(json.loads(text))
        if _typed_hash(stored) != _typed_hash(analysis):
            raise analysis_lake.AnalysisSourceChanged("publication source differs from requested analysis")
        macro_source = None
        if isinstance(macro_inputs, Mapping):
            from stockbot.analysis.company_macro_context import MacroInputPublicationPin, _instant

            if macro_path is None:
                raise ValueError("macro publication inputs require their retained source path")
            if _instant(macro_inputs.get("pit_cutoff")) != _instant(analysis.pit_cutoff):
                raise analysis_lake.AnalysisSourceChanged("macro publication cutoff differs from company analysis")
            macro_source = MacroInputPublicationPin.capture(macro_path, macro_inputs)
        return CompanyAnalysisPublicationPin(self._lake, analysis.identity.market, analysis.identity.symbol,
            analysis.analysis_id, analysis.revision, analysis.pit_cutoff, analysis.evidence.evidence_set_id,
            hashlib.sha256(text.encode("utf-8")).hexdigest(), _typed_hash(analysis), macro_source)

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

    def bucket_texts(self, market: str) -> Iterator[list[tuple[str, str]]]:
        """``(symbol, stored text)`` of the current analyses of ``market``, one symbol bucket at a
        time — a reader of the whole market holds one bucket's documents at once (every current US
        document together is 564 MB of text, memory inventory §2 #1·#2)."""
        for bucket in range(analysis_lake.deep_buckets()):
            yield analysis_lake.deep_texts(self._lake, market, bucket=bucket)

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
    "CompanyAnalysisPublicationPin",
    "CompanyAnalysisStore",
    "document_text",
]
