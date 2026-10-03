"""Canonical reference captures, not historical availability or trading authority."""
from __future__ import annotations

import hashlib
import json
import time
from contextlib import contextmanager
from dataclasses import dataclass, replace
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.shared.analysis_lake import AnalysisSourceChanged
from stockbot.shared.contracts.knowledge_item import (
    KNOWLEDGE_KINDS,
    KnowledgeItem,
    parse_knowledge_item,
)
from stockbot.shared.paths import knowledge_dir, knowledge_kind_dir
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock
from stockbot.shared.utils.time_utils import utc_now_iso

MAX_SOURCE_BYTES = 2 * 1024 * 1024
TEMPORAL_SCOPE = "CURRENT_REFERENCE_CAPTURE_NOT_HISTORICAL_COMPANY_CUTOFF_AVAILABILITY"


class KnowledgeSourceUnavailable(RuntimeError):
    """Canonical reference input or its shared ownership cannot be proved."""


def _text(value: Any) -> str:
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False)


def _hash(value: Any) -> str:
    return hashlib.sha256(_text(value).encode()).hexdigest()


@contextmanager
def knowledge_source_guard(root: str | Path | None):
    source = knowledge_dir(root).resolve()
    source.parent.mkdir(parents=True, exist_ok=True)
    # Keep the coordinator outside the corpus: derived index creation does not
    # turn an absent canonical collection into a new observed reference item.
    lock = source.with_name(source.name + ".source.lock")
    with lock.open("a+b") as handle:
        deadline = time.monotonic() + 5.0
        while not try_lock_exclusive(handle):
            if time.monotonic() >= deadline:
                raise KnowledgeSourceUnavailable("reference source ownership unavailable")
            time.sleep(.02)
        try:
            yield
        finally:
            unlock(handle)


def _read_sources(root: Path):
    if root.exists() and not root.is_dir():
        raise KnowledgeSourceUnavailable("reference root is not a directory")
    manifest, items, documents = [], [], []
    identities = set()
    for kind in KNOWLEDGE_KINDS:
        directory = knowledge_kind_dir(root, kind)
        if directory.exists() and not directory.is_dir():
            raise KnowledgeSourceUnavailable("reference kind path is not a directory")
        for path in sorted(directory.glob("*.json")):
            with path.open("rb") as handle:
                raw = handle.read(MAX_SOURCE_BYTES + 1)
            if len(raw) > MAX_SOURCE_BYTES:
                raise KnowledgeSourceUnavailable("canonical reference exceeds capture size limit")
            # The artifact decoder rejects duplicate keys, nonfinite numbers and
            # lossy decoding. Preserve raw source text, not a reserialized copy.
            from stockbot.analysis.analysis_artifact_history import _decode

            item = parse_knowledge_item(_decode(raw))
            if item.kind != kind or item.item_id != path.stem:
                raise KnowledgeSourceUnavailable("reference filename/kind differs from document identity")
            if item.item_id in identities:
                raise KnowledgeSourceUnavailable("reference corpus has duplicate global item identities")
            identities.add(item.item_id)
            relative = path.relative_to(root).as_posix()
            manifest.append({"path": relative, "raw_sha256": hashlib.sha256(raw).hexdigest(),
                             "size_bytes": len(raw), "typed_sha256": _hash(item.to_dict())})
            items.append(item)
            documents.append({"path": relative, "document_text": raw.decode("utf-8")})
    return manifest, tuple(items), documents


@dataclass(frozen=True)
class KnowledgePublicationPin:
    root: Path
    manifest_text: str
    items: tuple[KnowledgeItem, ...]
    source_documents_text: str
    captured_at_utc: str
    receipt_text: str | None = None
    registration_capture_text: str | None = None
    registration_head_text: str | None = None

    @classmethod
    def capture(cls, root: str | Path | None, *, include_registration=True):
        source = knowledge_dir(root).resolve()
        try:
            with knowledge_source_guard(source):
                manifest, items, documents = _read_sources(source)
                clock = utc_now_iso()
                registration, heads = None, None
                if include_registration:
                    from stockbot.analysis.knowledge_history import (
                        registration_capture,
                        valid_registration_capture,
                    )

                    registration, heads = registration_capture(source, manifest, items, clock)
                    if not valid_registration_capture(registration, manifest, clock, documents):
                        raise KnowledgeSourceUnavailable("registration source link differs from canonical input")
        except (OSError, ValueError, TypeError) as exc:
            raise KnowledgeSourceUnavailable("canonical reference capture unavailable") from exc
        return cls(source, _text(manifest), items, _text(documents), clock,
                   registration_capture_text=_text(registration) if registration is not None else None,
                   registration_head_text=_text(heads) if heads is not None else None)

    def with_selection(self, selected, *, retrieval=None):
        chosen = [item.to_dict() for item in selected]
        corpus = {(item.kind, item.item_id): item.to_dict() for item in self.items}
        if any(corpus.get((item.kind, item.item_id)) != item.to_dict() for item in selected):
            raise AnalysisSourceChanged("selected reference differs from captured canonical item")
        paths = {f"{item.kind}/{item.item_id}.json" for item in selected}
        document = {"corpus_manifest": json.loads(self.manifest_text), "selected_items": chosen,
                    "selected_source_documents": [row for row in json.loads(self.source_documents_text) if row["path"] in paths]}
        if retrieval is not None:
            from stockbot.analysis.knowledge_base import valid_retrieval_receipt

            if not valid_retrieval_receipt(retrieval, self.items, chosen):
                raise AnalysisSourceChanged("reference selection differs from retained retrieval inputs")
            document.update({"corpus_items": [item.to_dict() for item in self.items],
                "corpus_source_documents": json.loads(self.source_documents_text), "retrieval_receipt": retrieval})
            if self.registration_capture_text is not None:
                document["registration_capture"] = json.loads(self.registration_capture_text)
        receipt = {"schema": ("company_knowledge_input_receipt.v3" if "registration_capture" in document
                              else "company_knowledge_input_receipt.v2" if retrieval is not None else "company_knowledge_input_receipt.v1"),
                   "temporal_scope": TEMPORAL_SCOPE,
                   "captured_at_utc": self.captured_at_utc,
                   "source_status": "READABLE_ITEMS" if self.items else "NO_CANONICAL_ITEMS_NOT_A_HEALTH_RECEIPT",
                   "input_sha256": _hash(chosen), "corpus_sha256": _hash(document["corpus_manifest"]),
                   "input_document_sha256": _hash(document), "input_document": document}
        if "registration_capture" in document:
            receipt["registration_input_sha256"] = _hash(document["registration_capture"])
        # Do not retain a second full-corpus text copy through model generation.
        return replace(self, source_documents_text="[]", receipt_text=_text(receipt))

    def receipt(self):
        if self.receipt_text is None:
            raise ValueError("reference selection was not bound")
        return json.loads(self.receipt_text)

    @classmethod
    def from_receipt(cls, root, receipt, basis, *, generated_at_utc):
        if not isinstance(generated_at_utc, str) or not valid_knowledge_receipt(receipt, basis, generated_at_utc=generated_at_utc):
            raise KnowledgeSourceUnavailable("retained reference receipt is invalid")
        selected = tuple(parse_knowledge_item(row) for row in receipt["input_document"]["selected_items"])
        current = cls.capture(root, include_registration=receipt["schema"] == "company_knowledge_input_receipt.v3")
        if current.manifest_text != _text(receipt["input_document"]["corpus_manifest"]):
            raise AnalysisSourceChanged("reference source differs from retained research corpus")
        current = current.with_selection(selected, retrieval=receipt["input_document"].get("retrieval_receipt")).reuse_original_capture(receipt)
        if current.receipt() != receipt:
            raise AnalysisSourceChanged("reference source differs from retained research input")
        return current

    def reference_as_of(self, cached):
        """Reuse a prior clock only while all declared temporal eligibility stays identical."""
        from stockbot.analysis.knowledge_base import reference_time_exclusion

        if not isinstance(cached, dict):
            return self.captured_at_utc
        receipt = cached.get("knowledge_input_receipt")
        if (not isinstance(cached.get("generated_at_utc"), str)
                or not valid_knowledge_receipt(receipt, cached.get("research_basis_receipt"), generated_at_utc=cached["generated_at_utc"])
                or receipt.get("schema") != "company_knowledge_input_receipt.v3"
                or _text(receipt["input_document"]["corpus_manifest"]) != self.manifest_text):
            return self.captured_at_utc
        from stockbot.analysis.knowledge_history import _clock_ns

        old = receipt["input_document"]["registration_capture"]
        if (self.registration_capture_text is None
                or old["items"] != json.loads(self.registration_capture_text)["items"]
                or any(event["observed_at_ns"] > _clock_ns(receipt["captured_at_utc"])
                       for head in json.loads(self.registration_head_text) for event in head["latest_events"])):
            return self.captured_at_utc
        clock = receipt["input_document"]["retrieval_receipt"]["request"]["as_of_utc"]
        if any(reference_time_exclusion(item, clock) != reference_time_exclusion(item, self.captured_at_utc) for item in self.items):
            return self.captured_at_utc
        return clock

    def requirement(self):
        return {"schema": "company_knowledge_publication_source.v1",
                "scope": "CANONICAL_REFERENCE_CORPUS_AND_SELECTED_INPUT_NOT_RETRIEVAL_INDEX_OR_WHOLE_GRAPH",
                "status": "REQUIRED_AT_CACHE_WRITE_NOT_A_SUCCESS_OR_AVAILABILITY_RECEIPT",
                "source_receipt": {key: value for key, value in self.receipt().items() if key != "input_document"},
                "input_document_path": "/knowledge_input_receipt/input_document"}

    def reuse_original_capture(self, receipt):
        """An unchanged cache keeps its original capture clock, never a new stamp."""
        if not isinstance(receipt, dict):
            return self
        expected = self.receipt()
        try:
            original = datetime.fromisoformat(receipt["captured_at_utc"].replace("Z", "+00:00"))
            current = datetime.fromisoformat(self.captured_at_utc.replace("Z", "+00:00"))
            valid_clock = original.tzinfo is not None and original <= current
        except (KeyError, ValueError, TypeError, AttributeError):
            return self
        if not valid_clock:
            return self
        if expected["schema"] == receipt.get("schema") == "company_knowledge_input_receipt.v3":
            from stockbot.analysis.knowledge_history import _clock_ns

            if any(event["observed_at_ns"] > _clock_ns(receipt["captured_at_utc"])
                   for head in json.loads(self.registration_head_text) for event in head["latest_events"]):
                return self
            expected["input_document"]["registration_capture"]["as_of_utc"] = receipt["captured_at_utc"]
            expected["input_document_sha256"] = _hash(expected["input_document"])
            expected["registration_input_sha256"] = _hash(expected["input_document"]["registration_capture"])
        if {k: v for k, v in receipt.items() if k != "captured_at_utc"} == {k: v for k, v in expected.items() if k != "captured_at_utc"}:
            return replace(self, receipt_text=_text(receipt),
                           registration_capture_text=_text(expected["input_document"]["registration_capture"])
                           if expected["schema"] == "company_knowledge_input_receipt.v3" else self.registration_capture_text)
        return self

    @contextmanager
    def hold_current(self):
        with knowledge_source_guard(self.root):
            try:
                manifest, _, _ = _read_sources(self.root)
            except (OSError, ValueError, TypeError) as exc:
                raise KnowledgeSourceUnavailable("canonical reference publication read unavailable") from exc
            if _text(manifest) != self.manifest_text:
                raise AnalysisSourceChanged("canonical reference corpus changed after capture")
            if self.registration_head_text is not None:
                from stockbot.analysis.knowledge_history import registration_capture

                _, heads = registration_capture(self.root, manifest, self.items, self.captured_at_utc)
                if _text(heads) != self.registration_head_text:
                    raise AnalysisSourceChanged("reference registration head changed after capture")
            yield


def valid_knowledge_receipt(receipt, basis, *, generated_at_utc=None) -> bool:
    try:
        if (not isinstance(receipt, dict) or receipt.get("schema") not in {"company_knowledge_input_receipt.v1", "company_knowledge_input_receipt.v2", "company_knowledge_input_receipt.v3"}
                or receipt.get("temporal_scope") != TEMPORAL_SCOPE):
            return False
        clock = datetime.fromisoformat(receipt["captured_at_utc"].replace("Z", "+00:00"))
        if clock.tzinfo is None:
            return False
        if generated_at_utc is not None:
            generated = datetime.fromisoformat(generated_at_utc.replace("Z", "+00:00"))
            if generated.tzinfo is None or clock > generated:
                return False
        doc = receipt["input_document"]
        if receipt["schema"] != "company_knowledge_input_receipt.v3" and (
                "registration_capture" in doc or "registration_input_sha256" in receipt
                or "knowledge_registration_sha256" in basis):
            return False
        manifest, selected, documents = doc["corpus_manifest"], doc["selected_items"], doc["selected_source_documents"]
        if not all(isinstance(rows, list) for rows in (manifest, selected, documents)):
            return False
        if (receipt["input_document_sha256"] != _hash(doc) or receipt["corpus_sha256"] != _hash(manifest)
                or receipt["input_sha256"] != _hash(selected) or basis.get("knowledge_input_sha256") != _hash(selected)
                or receipt["source_status"] != ("READABLE_ITEMS" if manifest else "NO_CANONICAL_ITEMS_NOT_A_HEALTH_RECEIPT")):
            return False
        sources = {row["path"]: row for row in manifest}
        if len(sources) != len(manifest):
            return False
        for row in manifest:
            if (set(row) != {"path", "raw_sha256", "size_bytes", "typed_sha256"}
                    or type(row["size_bytes"]) is not int or row["size_bytes"] < 0
                    or any(not isinstance(row[key], str) or len(row[key]) != 64
                           or any(ch not in "0123456789abcdef" for ch in row[key]) for key in ("raw_sha256", "typed_sha256"))):
                return False
        chosen = {f"{item['kind']}/{item['item_id']}.json": item for item in selected}
        raw_sources = {row["path"]: row["document_text"] for row in documents}
        if len(chosen) != len(selected) or len(raw_sources) != len(documents) or set(raw_sources) != set(chosen):
            return False
        from stockbot.analysis.analysis_artifact_history import _decode

        for path, item in chosen.items():
            raw = raw_sources[path].encode("utf-8")
            source = sources[path]
            if (hashlib.sha256(raw).hexdigest() != source["raw_sha256"] or len(raw) != source["size_bytes"]
                    or _hash(item) != source["typed_sha256"] or parse_knowledge_item(_decode(raw)).to_dict() != item):
                return False
        if receipt["schema"] in {"company_knowledge_input_receipt.v2", "company_knowledge_input_receipt.v3"}:
            from stockbot.analysis.knowledge_base import reference_clock, valid_retrieval_receipt

            corpus, originals, retrieval = doc["corpus_items"], doc["corpus_source_documents"], doc["retrieval_receipt"]
            if not isinstance(corpus, list) or not isinstance(originals, list):
                return False
            corpus_by_path = {f"{item['kind']}/{item['item_id']}.json": item for item in corpus}
            original_by_path = {row["path"]: row["document_text"] for row in originals}
            if (len(corpus_by_path) != len(corpus) or len(original_by_path) != len(originals)
                    or set(corpus_by_path) != set(sources) or set(original_by_path) != set(sources)
                    or any(corpus_by_path.get(path) != item for path, item in chosen.items())):
                return False
            for path, item in corpus_by_path.items():
                raw = original_by_path[path].encode("utf-8")
                source = sources[path]
                if (hashlib.sha256(raw).hexdigest() != source["raw_sha256"] or len(raw) != source["size_bytes"]
                        or _hash(item) != source["typed_sha256"] or parse_knowledge_item(_decode(raw)).to_dict() != item):
                    return False
            if (reference_clock(retrieval["request"]["as_of_utc"]) > clock
                    or not valid_retrieval_receipt(retrieval, [parse_knowledge_item(item) for item in corpus], selected)):
                return False
            if receipt["schema"] == "company_knowledge_input_receipt.v3":
                from stockbot.analysis.knowledge_history import valid_registration_capture

                if (receipt["registration_input_sha256"] != _hash(doc["registration_capture"])
                        or basis.get("knowledge_registration_sha256") != receipt["registration_input_sha256"]
                        or not valid_registration_capture(doc["registration_capture"], manifest, receipt["captured_at_utc"], originals)):
                    return False
        return True
    except (KeyError, ValueError, TypeError, AttributeError):
        return False


def valid_knowledge_requirement(requirement, receipt) -> bool:
    if not isinstance(receipt, dict) or not isinstance(requirement, dict):
        return False
    return requirement == {"schema": "company_knowledge_publication_source.v1",
        "scope": "CANONICAL_REFERENCE_CORPUS_AND_SELECTED_INPUT_NOT_RETRIEVAL_INDEX_OR_WHOLE_GRAPH",
        "status": "REQUIRED_AT_CACHE_WRITE_NOT_A_SUCCESS_OR_AVAILABILITY_RECEIPT",
        "source_receipt": {key: value for key, value in receipt.items() if key != "input_document"},
        "input_document_path": "/knowledge_input_receipt/input_document"}
