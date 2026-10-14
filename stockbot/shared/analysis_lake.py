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
from collections.abc import Iterable, Iterator
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.shared.paths import analysis_lake_dir, analysis_symbol

log = logging.getLogger(__name__)

#: Markets the analysis lake holds.
ANALYSIS_MARKETS = ("KR", "US")


class AnalysisLakeUnavailable(RuntimeError):
    """The ``stockcore`` binding that owns the analysis lake is missing or too old."""


class AnalysisSourceChanged(RuntimeError):
    """A derived publication's exact durable company source is no longer current."""


def deep_with_current(lake: Path, market: str, symbol: str, *, analysis_id: str,
                      document_sha256: str, operation):
    """Runs only the short publication operation under the native source writer lock."""
    market, symbol = analysis_symbol(market, symbol)
    driver = core("analysis_deep_with_current")
    sys.audit(WRITE_AUDIT_EVENT, str(lake), "analysis_deep", market)
    try:
        return driver.analysis_deep_with_current(str(lake), market, symbol,
            analysis_id=analysis_id, document_sha256=document_sha256, operation=operation)
    except ValueError as exc:
        if str(exc).startswith("ANALYSIS_SOURCE_CHANGED:"):
            raise AnalysisSourceChanged(str(exc)) from exc
        raise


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


def deep_put_if_current(lake: Path, market: str, text: str, *, writer: str,
                        parent_analysis_id: str, parent_document_sha256: str) -> dict[str, Any]:
    market = _market(market)
    sys.audit(WRITE_AUDIT_EVENT, str(lake), "analysis_deep", market)
    return core("analysis_deep_put_if_current").analysis_deep_put_if_current(
        str(lake), market, text, writer=writer, parent_analysis_id=parent_analysis_id,
        parent_document_sha256=parent_document_sha256)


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
    bucket: int | None = None,
    symbols: Iterable[str] | None = None,
) -> list[tuple[str, str]]:
    """``(symbol, stored text)`` of every instrument's current analysis (or every revision), by
    symbol; ``written_since`` keeps documents written at or after it. ``bucket`` (``range(deep_buckets())``)
    reads only the instruments stored in that bucket — a reader that walks a market a bucket at a time
    holds one bucket's documents at once (memory inventory #8); ``symbols`` reads only those instruments'
    current analyses (their buckets alone). Not both."""
    since_ns = None if written_since is None else int(written_since.timestamp() * 1_000_000_000)
    extra: dict[str, Any] = {}
    if bucket is not None:
        extra["bucket"] = bucket
    if symbols is not None:
        extra["symbols"] = list(symbols)
    return list(core("analysis_deep_latest").analysis_deep_latest(
        str(lake), _market(market), all_revisions=all_revisions, written_since_ns=since_ns, **extra
    ))


def deep_buckets() -> int:
    """How many symbol buckets the analysis lake has (``analysis_deep`` and ``analysis_scores`` alike)."""
    return int(core("analysis_deep_buckets").analysis_deep_buckets())


def stage1_key(lake: Path, market: str) -> str | None:
    """The newest stage-1 snapshot's key, ``<date>:<universe>:<evaluations>:<periods>`` generations
    (read without decoding it); ``None`` before stage 1 ever committed one."""
    return core("analysis_stage1_key").analysis_stage1_key(str(lake), _market(market))


def merged_texts(
    lake: Path, market: str, texts: Iterable[tuple[str, str]]
) -> tuple[str | None, list[tuple[str, str | None, str | None]]]:
    """``(symbol, stored text)`` laid over stage 1 as the desk shows them (Rust
    ``read::merge_deep``; an instrument stage 1 does not hold keeps its document without valuation,
    ``read::deep_alone`` — the valuation numbers have one producer, stage 1). Returns the stage-1
    key the merge used and ``(symbol, merged text, None)`` — or ``(symbol, None, reason)`` where
    its stage-1 row cannot be read; a text that is not a JSON object comes back as it is."""
    key, rows = core("analysis_merged").analysis_merged(str(lake), _market(market), list(texts))
    return key, [(symbol, text, why) for symbol, text, why in rows]


def deep_index(lake: Path, market: str) -> list[dict[str, Any]]:
    """Identity of every instrument's current analysis without the documents."""
    return list(core("analysis_deep_index").analysis_deep_index(str(lake), _market(market)))


def deep_states(lake: Path, market: str) -> list[dict[str, Any]]:
    """What a refresh plan reads of every instrument's current analysis, by symbol —
    ``{"symbol", "analysis_id", "pit_cutoff", "pit_cutoff_ns", "written_at_ns", "sections"}``,
    ``sections`` = ``[{"section", "source", "blank_reason"}]`` or ``None`` when the document does
    not read as an object. The documents stay in Rust (decoded a bucket at a time for their
    sections only): the US plan used to receive every current document, 564 MB of text.
    """
    return list(core("analysis_deep_states").analysis_deep_states(str(lake), _market(market)))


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


# ── the deep producer's OpenDART cache (was ``<data>/observe/dart_analysis_cache/*.json``) ──────

#: Folder name of the old OpenDART cache; the callers still name their cache by a path in it.
DART_CACHE_DIRNAME = "dart_analysis_cache"
#: ``source`` of the OpenDART entries in ``provider_cache.v1``.
DART_SOURCE = "dart"


def dart_cache_lake(cache_dir: str | Path) -> Path:
    """The analysis lake holding the cache named by ``cache_dir``: the data root's lake for
    ``<data>/observe/dart_analysis_cache``; a private one inside any other folder (a test's or a
    tool's own cache folder — sharing a parent must not share a cache)."""
    folder = Path(cache_dir)
    if folder.name == DART_CACHE_DIRNAME:
        return analysis_lake_dir(folder.parent)
    return folder / "lake" / "analysis"


def cached_json(cache_path: str | Path) -> Any | None:
    """The cached response of ``<cache_dir>/<key>.json`` (``provider_cache.v1``, key = the file
    stem), or ``None`` when absent or unreadable now (a miss: the caller fetches again)."""
    path = Path(cache_path)
    key = path.stem
    try:
        found = core("provider_cache_get").provider_cache_get(
            str(dart_cache_lake(path.parent)), DART_SOURCE, [key]
        )
    except AnalysisLakeUnavailable:
        raise
    except (RuntimeError, ValueError) as exc:
        log.warning("provider_cache_unreadable", extra={"key": key, "error": str(exc)[:200]})
        return None
    text = found.get(key)
    if text is None:
        return None
    try:
        return json.loads(text)
    except ValueError:
        log.warning("provider_cache_not_json", extra={"key": key})
        return None


def cached_json_many(cache_dir: str | Path, keys: Iterable[str]) -> Iterator[tuple[str, Any]]:
    """``(key, cached response)`` of every stored key among ``keys`` (the cache named by
    ``cache_dir``), one partition at a time — each partition is read once and only its matches
    are held, so a bulk reader's memory is one partition. A partition that cannot be read now is
    skipped (logged): its keys are misses."""
    stockcore = core("provider_cache_partition")
    lake = str(dart_cache_lake(cache_dir))
    by_partition: dict[str, list[str]] = {}
    for key in dict.fromkeys(keys):
        by_partition.setdefault(stockcore.provider_cache_partition(DART_SOURCE, key), []).append(key)
    for partition, wanted in sorted(by_partition.items()):
        try:
            found = stockcore.provider_cache_get(lake, DART_SOURCE, wanted)
        except (RuntimeError, ValueError) as exc:
            log.warning(
                "provider_cache_unreadable", extra={"partition": partition, "error": str(exc)[:200]}
            )
            continue
        for key, text in found.items():
            try:
                yield key, json.loads(text)
            except ValueError:
                log.warning("provider_cache_not_json", extra={"key": key})


def store_cached_json(cache_path: str | Path, data: Any, *, writer: str = "dart_cache") -> None:
    """Stores ``data`` as the cached response of ``<cache_dir>/<key>.json`` (replacing it)."""
    from stockbot.shared.utils.atomic_json import json_document_text

    path = Path(cache_path)
    lake = dart_cache_lake(path.parent)
    sys.audit(WRITE_AUDIT_EVENT, str(lake), "provider_cache", path.stem)
    core("provider_cache_put").provider_cache_put(
        str(lake), DART_SOURCE, path.stem, json_document_text(data), writer=writer
    )


def filing_documents(
    cache_dir: str | Path,
    receipts: list[str],
    *,
    parser_revision: str | None = None,
    market: str = "KR",
) -> dict[str, dict[str, Any]]:
    """Newest stored original of each receipt (of ``parser_revision`` when given):
    ``{receipt: {"parser_revision", "source_sha256", "document"}}``; absent receipts are absent.
    A lake that cannot be read raises ``RuntimeError``."""
    if not receipts:
        return {}
    return dict(core("filing_documents_get").filing_documents_get(
        str(dart_cache_lake(cache_dir)), _market(market), list(receipts),
        parser_revision=parser_revision,
    ))


def score_documents(
    lake: Path, market: str, *, bucket: int | None = None, symbols: Iterable[str] | None = None
) -> dict[str, str]:
    """Stored ``company_analysis_scores.v1`` documents of ``market`` by symbol (``analysis_scores``);
    ``bucket`` = only that bucket's (the instrument's ``analysis_deep`` bucket), ``symbols`` = only those
    instruments' (their buckets alone). Not both."""
    extra: dict[str, Any] = {}
    if bucket is not None:
        extra["bucket"] = bucket
    if symbols is not None:
        extra["symbols"] = list(symbols)
    return dict(core("analysis_scores_all").analysis_scores_all(str(lake), _market(market), **extra))


def store_score_documents(
    lake: Path, market: str, texts: list[str], *, writer: str
) -> dict[str, Any]:
    """Archive old/new receipts before updating current scores; one commit per touched bucket.

    Refuse an old binding whose writer would discard the prior decision receipt.
    """
    market = _market(market)
    binding = core("analysis_scores_history")
    sys.audit(WRITE_AUDIT_EVENT, str(lake), "analysis_scores", market)
    return binding.analysis_scores_put(str(lake), market, texts, writer=writer)


def score_history(lake: Path, market: str, symbol: str) -> list[str]:
    """Original immutable score documents; missing history stays absent, never reconstructed."""
    return list(core("analysis_scores_history").analysis_scores_history(str(lake), _market(market), symbol))


def artifact_documents_put(lake: Path, market: str, symbol: str,
                           documents: list[tuple[str, str, str]], *, writer: str) -> dict[str, Any]:
    binding = core("analysis_artifacts_put")
    market, symbol = analysis_symbol(market, symbol)
    sys.audit(WRITE_AUDIT_EVENT, str(lake), "analysis_artifacts", market)
    return dict(binding.analysis_artifacts_put(str(lake), market, symbol, documents, writer=writer))


def artifact_history(lake: Path, market: str, symbol: str, *, kind: str | None = None,
                     as_of_ns: int | None = None) -> list[dict[str, Any]]:
    market, symbol = analysis_symbol(market, symbol)
    return list(core("analysis_artifacts_history").analysis_artifacts_history(
        str(lake), market, symbol, kind=kind, as_of_ns=as_of_ns))


def chart_sets(lake: Path, bar_set_ids: Iterable[str]) -> dict[str, str]:
    """Stored ``chart_series.v1`` documents of the asked ids (absent ids absent)."""
    ids = list(dict.fromkeys(bar_set_ids))
    if not ids:
        return {}
    return dict(core("chart_series_get").chart_series_get(str(lake), ids))


def store_chart_sets(lake: Path, texts: list[str], *, writer: str) -> dict[str, Any]:
    """Appends ``chart_series.v1`` documents (an id already stored adds nothing)."""
    sys.audit(WRITE_AUDIT_EVENT, str(lake), "chart_series", len(texts))
    return core("chart_series_put").chart_series_put(str(lake), texts, writer=writer)


def chart_pointers(lake: Path) -> list[dict[str, Any]]:
    """Every latest-chart pointer (``market``, ``symbol``, ``interval``, ``bar_set_id``,
    ``bar_count``, ``source``, ``as_of``, ``written_at_ns``)."""
    return list(core("chart_latest_all").chart_latest_all(str(lake)))


def point_chart(lake: Path, bar_set_id: str) -> None:
    """Makes the stored set ``bar_set_id`` the latest chart of its instrument and interval."""
    sys.audit(WRITE_AUDIT_EVENT, str(lake), "chart_latest", bar_set_id)
    core("chart_latest_point").chart_latest_point(str(lake), bar_set_id)


def latest_chart_document(
    observe_dir: str | Path, market: str, symbol: str, interval: str
) -> dict[str, Any] | None:
    """The parsed latest chart of (market, symbol, interval) as stored, or ``None`` when none is
    stored or it cannot be read now (logged) — for readers that look at a few fields."""
    lake = analysis_lake_dir(observe_dir)
    slot = (str(market).upper(), str(symbol).strip(), str(interval).strip())
    try:
        pointer = next(
            (r for r in chart_pointers(lake) if (r["market"], r["symbol"], r["interval"]) == slot),
            None,
        )
        if pointer is None:
            return None
        text = chart_sets(lake, [pointer["bar_set_id"]]).get(pointer["bar_set_id"])
    except AnalysisLakeUnavailable:
        raise
    except (RuntimeError, ValueError) as exc:
        log.warning("chart_lake_unreadable", extra={"slot": "|".join(slot), "error": str(exc)[:200]})
        return None
    if text is None:
        return None
    try:
        doc = json.loads(text)
    except ValueError:
        return None
    return doc if isinstance(doc, dict) else None


def cached_filing_html(cache_path: str | Path) -> str | None:
    """The stored original named the old way (``<cache_dir>/doc_html_<receipt>.json``), any parser
    revision, or ``None`` when absent, empty or unreadable now — for readers that never fetch."""
    path = Path(cache_path)
    receipt = path.stem.removeprefix("doc_html_")
    try:
        found = filing_documents(path.parent, [receipt])
    except AnalysisLakeUnavailable:
        raise
    except (RuntimeError, ValueError) as exc:
        log.warning("filing_document_unreadable", extra={"receipt": receipt, "error": str(exc)[:200]})
        return None
    html = (found.get(receipt) or {}).get("document")
    return html if isinstance(html, str) and html.strip() else None


def store_filing_document(
    cache_dir: str | Path,
    receipt_no: str,
    *,
    parser_revision: str,
    document: str,
    source_sha256: str | None,
    market: str = "KR",
    writer: str = "dart_document",
) -> None:
    """Stores one extracted original (a receipt + parser revision already stored adds nothing)."""
    lake = dart_cache_lake(cache_dir)
    sys.audit(WRITE_AUDIT_EVENT, str(lake), "filing_documents", receipt_no)
    core("filing_document_put").filing_document_put(
        str(lake), _market(market), receipt_no, parser_revision, document,
        source_sha256=source_sha256, writer=writer,
    )


def filing_digest_records(
    cache_dir: str | Path, receipts: list[str], *, market: str = "KR"
) -> dict[str, dict[str, Any]]:
    """Latest written digest record of each receipt (parsed), absent receipts absent."""
    if not receipts:
        return {}
    found = core("filing_digests_get").filing_digests_get(
        str(dart_cache_lake(cache_dir)), _market(market), list(receipts)
    )
    out: dict[str, dict[str, Any]] = {}
    for receipt, text in found.items():
        try:
            record = json.loads(text)
        except ValueError:
            continue
        if isinstance(record, dict):
            out[receipt] = record
    return out


def store_filing_digest(
    cache_dir: str | Path, record: dict[str, Any], *, market: str = "KR",
    writer: str = "filing_digest",
) -> None:
    """Stores one digest record (every record is kept; readers take the latest written)."""
    from stockbot.shared.utils.atomic_json import json_document_text

    lake = dart_cache_lake(cache_dir)
    sys.audit(WRITE_AUDIT_EVENT, str(lake), "filing_digests", str(record.get("receipt_no")))
    core("filing_digest_put").filing_digest_put(
        str(lake), _market(market), json_document_text(record), writer=writer
    )


__all__ = [
    "ANALYSIS_MARKETS",
    "DART_CACHE_DIRNAME",
    "WRITE_AUDIT_EVENT",
    "AnalysisLakeUnavailable",
    "AnalysisSourceChanged",
    "artifact_documents_put",
    "artifact_history",
    "cached_filing_html",
    "cached_json",
    "cached_json_many",
    "core",
    "dart_cache_lake",
    "deep_index",
    "deep_put",
    "deep_text",
    "deep_texts",
    "deep_with_current",
    "filing_digest_records",
    "filing_documents",
    "store_cached_json",
    "store_filing_digest",
    "store_filing_document",
    "stored_analysis_document",
]
