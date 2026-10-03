"""Retain original knowledge summary revisions before replacing the current projection.

Rust owns the Parquet archive. Callers hold knowledge_source_guard through preparation,
the atomic write, exact readback and publication observation. These are local publisher
observations, not upstream availability, archive commit visibility or order authorization.
"""
from __future__ import annotations

import json
import os
import sys
from datetime import UTC, datetime
from pathlib import Path
from uuid import uuid4

from stockbot.analysis.analysis_artifact_history import _decode
from stockbot.analysis.knowledge_publication import MAX_SOURCE_BYTES, KnowledgeSourceUnavailable
from stockbot.shared.analysis_lake import WRITE_AUDIT_EVENT, AnalysisLakeUnavailable, core
from stockbot.shared.contracts.knowledge_item import KNOWLEDGE_KINDS, parse_knowledge_item
from stockbot.shared.paths import knowledge_history_lake_dir, knowledge_item_path
from stockbot.shared.utils.atomic_json import json_document_text, retry_transient_access

EXISTING = "EXISTING_BEFORE_REPLACEMENT"
PREPARED = "PREPARED_BEFORE_PUBLICATION"
PUBLISHED = "PUBLICATION_OBSERVED_AFTER_ATOMIC_WRITE"
WRITER = "knowledge-registration"


class KnowledgePublicationUnconfirmed(KnowledgeSourceUnavailable):
    """Current bytes may have changed; this is explicitly not a rollback receipt."""


def _bytes(path: Path):
    def read():
        with path.open("rb") as handle:
            raw = handle.read(MAX_SOURCE_BYTES + 1)
        if len(raw) > MAX_SOURCE_BYTES:
            raise KnowledgeSourceUnavailable("기존 참고자료 크기 상한 초과 — 교체하지 않았습니다")
        return raw
    try:
        return retry_transient_access(read, what="knowledge revision capture", path=path)
    except FileNotFoundError:
        return None


def _put(root, rows):
    lake = knowledge_history_lake_dir(root)
    sys.audit(WRITE_AUDIT_EVENT, str(lake), "knowledge_events", WRITER)
    return core("knowledge_events_put").knowledge_events_put(str(lake), rows, writer=WRITER)


def publish_knowledge_revision(root, item, *, write):
    """Under the source guard, retain old/new bytes before any replacement.

    A failure after the current write preserves both documents and reports the uncertainty;
    a later retry is a fresh observation, never backdated to the missing publication receipt.
    """
    try:
        core("knowledge_events_put")
        core("knowledge_events_history")
        path = knowledge_item_path(root, item.kind, item.item_id)
        # The corpus contract uses global IDs, not a separate identity per kind.
        if path.stem != item.item_id or any(knowledge_item_path(root, kind, item.item_id).exists()
                                           for kind in KNOWLEDGE_KINDS if kind != item.kind):
            raise KnowledgeSourceUnavailable("참고자료 ID/종류 충돌 — 교체하지 않았습니다")
        snapshot = item.to_dict()
        if parse_knowledge_item(snapshot).to_dict() != snapshot:
            raise KnowledgeSourceUnavailable("새 참고자료 계약 불일치 — 교체하지 않았습니다")
        new_raw = json_document_text(snapshot).replace("\n", os.linesep).encode("utf-8")
        old_raw = _bytes(path)
        unchanged = False
        if old_raw is not None:
            old = parse_knowledge_item(_decode(old_raw))
            if old.item_id != item.item_id or old.kind != item.kind:
                raise KnowledgeSourceUnavailable("기존 참고자료 ID/종류 불일치 — 교체하지 않았습니다")
            unchanged = old.to_dict() == snapshot
            if unchanged:
                new_raw = old_raw  # Preserve existing tabs/CRLF on an identical typed retry.
                observed = knowledge_registration_history(root, item.kind, item.item_id)
                # Only a fully validated latest observation may suppress a redundant commit.
                # A failed preparation/confirmation or A -> B -> A is observed anew, never
                # matched to some convenient older publication with the same payload hash.
                if (observed and observed[-1]["phase"] == PUBLISHED
                        and observed[-1]["document"].encode("utf-8") == old_raw
                        and all(row["event_id"] == observed[-1]["event_id"]
                                or row["observed_at_ns"] < observed[-1]["observed_at_ns"] for row in observed)):
                    return
        event_id = uuid4().hex
        rows = [(event_id, PREPARED, new_raw.decode("utf-8"))]
        if old_raw is not None:
            rows.insert(0, (event_id, EXISTING, old_raw.decode("utf-8")))
        _put(root, rows)  # Committed preparation is mandatory; failure leaves current untouched.
    except (AnalysisLakeUnavailable, OSError, RuntimeError, ValueError, TypeError) as exc:
        if isinstance(exc, KnowledgeSourceUnavailable):
            raise
        raise KnowledgeSourceUnavailable(f"참고자료 이력 보존 실패({type(exc).__name__}) — 교체하지 않았습니다") from exc
    try:
        if not unchanged:
            write(path, snapshot)
        if _bytes(path) != new_raw:
            raise KnowledgePublicationUnconfirmed("참고자료 쓰기 후 원문 확인 불일치 — 게시 상태 미확인")
        _put(root, [(event_id, PUBLISHED, new_raw.decode("utf-8"))])
    except (OSError, RuntimeError, ValueError, TypeError) as exc:
        if isinstance(exc, KnowledgePublicationUnconfirmed):
            raise
        raise KnowledgePublicationUnconfirmed(
            f"참고자료 게시 확인 이력 실패({type(exc).__name__}) — 원문 교체 여부는 되돌리지 않았습니다"
        ) from exc


def knowledge_registration_history(root, kind: str, item_id: str, *, as_of_ns: int | None = None):
    """Original revision observations; absence/earlier cutoff is not proof of a past absence."""
    try:
        if as_of_ns is not None and (type(as_of_ns) is not int or as_of_ns < 0):
            raise ValueError("observation cutoff must be a nonnegative integer, never bool/unknown")
        return core("knowledge_events_history").knowledge_events_history(
            str(knowledge_history_lake_dir(root)), kind, item_id, as_of_ns=as_of_ns)
    except (AnalysisLakeUnavailable, OSError, RuntimeError, ValueError, TypeError) as exc:
        raise KnowledgeSourceUnavailable(f"참고자료 등록 이력 판독 실패({type(exc).__name__})") from exc


REGISTRATION_EVIDENCE = "LOCAL_PUBLISHER_OBSERVATIONS_NOT_UPSTREAM_OR_ARCHIVE_AVAILABILITY"
_HEADER = {"item_id", "kind", "event_id", "phase", "document_sha256",
           "declared_registered_at", "writer", "observed_at_ns"}


def _clock_ns(value: str) -> int:
    clock = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if clock.tzinfo is None:
        raise ValueError("registration capture clock must be aware")
    delta = clock.astimezone(UTC) - datetime(1970, 1, 1, tzinfo=UTC)
    ns = ((delta.days * 86400 + delta.seconds) * 1_000_000 + delta.microseconds) * 1000
    if not 0 <= ns <= 2**63 - 1:
        raise ValueError("registration capture clock outside native ns range")
    return ns


def _registration_state(latest, raw_hash):
    if not latest:
        return "UNCONFIRMED_LOCAL_PUBLICATION", "NO_VISIBLE_OBSERVATION_NOT_A_PAST_ABSENCE_RECEIPT"
    if len({row["event_id"] for row in latest}) != 1:
        return "UNCONFIRMED_LOCAL_PUBLICATION", "AMBIGUOUS_LATEST_OBSERVATION_CLOCK"
    published = next((row for row in latest if row["phase"] == PUBLISHED), None)
    if published is None:
        return "UNCONFIRMED_LOCAL_PUBLICATION", "LATEST_ATTEMPT_NOT_CONFIRMED_PUBLISHED"
    if published["document_sha256"] != raw_hash:
        return "UNCONFIRMED_LOCAL_PUBLICATION", "CURRENT_BYTES_DIFFER_FROM_LATEST_PUBLICATION"
    return "MATCHED_LOCAL_PUBLICATION", None


def registration_capture(root, manifest, items, clock):
    """Read each requested native bucket once; retain cutoff-safe evidence, fence current heads.

    The private unfiltered head is never an LLM or past-reference input. It detects
    source attempts/re-publications during generation even when final bytes are identical.
    """
    try:
        native = json.loads(core("knowledge_events_capture").knowledge_events_capture(
            str(knowledge_history_lake_dir(root)), [(i.kind, i.item_id) for i in items], _clock_ns(clock)))
        heads, current = native["reference_items"], native["current_items"]
        if len(heads) != len(items) or len(current) != len(items):
            raise ValueError("registration capture missing corpus identities")
        rows = []
        for source, item, head, now in zip(manifest, items, heads, current, strict=True):
            for candidate in (head, now):
                if (set(candidate) != {"kind", "item_id", "latest_events", "preparations"}
                        or candidate["kind"] != item.kind or candidate["item_id"] != item.item_id):
                    raise ValueError("registration capture foreign identity")
            status, reason = _registration_state(head["latest_events"], source["raw_sha256"])
            rows.append({"path": source["path"], "status": status, "reason": reason,
                         "latest_events": head["latest_events"], "preparations": head["preparations"]})
        return {"schema": "knowledge_registration_capture.v1", "temporal_evidence": REGISTRATION_EVIDENCE,
                "as_of_utc": clock, "items": rows}, current
    except (AnalysisLakeUnavailable, OSError, RuntimeError, ValueError, TypeError, KeyError) as exc:
        raise KnowledgeSourceUnavailable(f"참고자료 등록 연결 캡처 실패({type(exc).__name__})") from exc


def valid_registration_capture(capture, manifest, clock, originals) -> bool:
    """Offline consistency of the exact native-produced link; no new availability claim."""
    try:
        if (not isinstance(capture, dict) or set(capture) != {"schema", "temporal_evidence", "as_of_utc", "items"}
                or capture["schema"] != "knowledge_registration_capture.v1"
                or capture["temporal_evidence"] != REGISTRATION_EVIDENCE or capture["as_of_utc"] != clock):
            return False
        cutoff = _clock_ns(clock)
        sources = {row["path"]: row for row in manifest}
        raw = {row["path"]: row["document_text"] for row in originals}
        rows = capture["items"]
        if not isinstance(rows, list) or len(rows) != len(sources) or [row["path"] for row in rows] != list(sources):
            return False
        for row in rows:
            if set(row) != {"path", "status", "reason", "latest_events", "preparations"}:
                return False
            kind, id_json = row["path"].split("/")
            item_id = id_json.removesuffix(".json")
            latest, prepared = row["latest_events"], row["preparations"]
            if not isinstance(latest, list) or not isinstance(prepared, list):
                return False
            for group in (latest, prepared):
                keys = set()
                for event in group:
                    if (not isinstance(event, dict) or set(event) != _HEADER or event["kind"] != kind or event["item_id"] != item_id
                            or not isinstance(event["event_id"], str) or len(event["event_id"]) != 32
                            or any(c not in "0123456789abcdefABCDEF" for c in event["event_id"])
                            or event["phase"] not in {EXISTING, PREPARED, PUBLISHED}
                            or not isinstance(event["document_sha256"], str) or len(event["document_sha256"]) != 64
                            or any(c not in "0123456789abcdef" for c in event["document_sha256"])
                            or not isinstance(event["declared_registered_at"], str) or not event["declared_registered_at"].strip()
                            or not isinstance(event["writer"], str) or not event["writer"].strip() or "/" in event["writer"] or "\\" in event["writer"]
                            or type(event["observed_at_ns"]) is not int or not 0 <= event["observed_at_ns"] <= cutoff
                            or (event["event_id"], event["phase"]) in keys):
                        return False
                    keys.add((event["event_id"], event["phase"]))
            if len({event["observed_at_ns"] for event in latest}) > 1:
                return False
            pub = [event for event in latest if event["phase"] == PUBLISHED]
            if len(prepared) != len(pub) or any(event["phase"] != PREPARED for event in prepared):
                return False
            for event in pub:
                parent = next((p for p in prepared if p["event_id"] == event["event_id"]), None)
                if (parent is None or any(parent[k] != event[k] for k in ("document_sha256", "writer", "declared_registered_at"))
                        or parent["observed_at_ns"] > event["observed_at_ns"]):
                    return False
                if (event["document_sha256"] == sources[row["path"]]["raw_sha256"]
                        and event["declared_registered_at"] != _decode(raw[row["path"]].encode())["registered_at"]):
                    return False
            if (row["status"], row["reason"]) != _registration_state(latest, sources[row["path"]]["raw_sha256"]):
                return False
        return True
    except (KeyError, ValueError, TypeError, AttributeError):
        return False
