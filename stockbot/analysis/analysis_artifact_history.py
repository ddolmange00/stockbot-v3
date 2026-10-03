"""Archive exact old/new bytes before publishing an explanation-only latest cache.

The Parquet archive belongs to Rust. A cache lock and an optional predecessor hash
protect cooperating publishers; this is not a transaction across the whole input graph.
"""
from __future__ import annotations

import hashlib
import json
import math
import os
from collections.abc import Mapping
from contextlib import contextmanager
from pathlib import Path
from types import EllipsisType
from typing import TYPE_CHECKING, Any

from stockbot.shared.analysis_lake import (
    AnalysisLakeUnavailable,
    AnalysisSourceChanged,
    artifact_documents_put,
    artifact_history,
    core,
)
from stockbot.shared.paths import analysis_artifact_lake_dir
from stockbot.shared.utils.atomic_json import retry_transient_access, write_json
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock

MAX_BYTES = 2 * 1024 * 1024

if TYPE_CHECKING:
    from stockbot.analysis.company_analysis_store import CompanyAnalysisPublicationPin


class AnalysisArtifactHistoryUnavailable(RuntimeError):
    """Required immutable history is missing, corrupt, busy or rejected."""


class AnalysisArtifactPublicationConflict(AnalysisArtifactHistoryUnavailable):
    """A generated explanation was archived but its predecessor changed before publication."""


def require_artifact_writer() -> None:
    try:
        core("analysis_artifacts_put")
        core("analysis_artifacts_history")
    except AnalysisLakeUnavailable as exc:
        raise AnalysisArtifactHistoryUnavailable(str(exc)) from exc


def _decode(raw: bytes) -> dict[str, Any]:
    def invalid_constant(value: str):
        raise ValueError(f"non-finite JSON constant: {value}")

    def unique_keys(pairs):
        out = {}
        for key, value in pairs:
            if key in out:
                raise ValueError("duplicate JSON key in original artifact")
            out[key] = value
        return out

    def finite_float(value: str) -> float:
        out = float(value)
        if not math.isfinite(out):
            raise ValueError("non-finite JSON number in original artifact")
        return out

    doc = json.loads(raw.decode("utf-8"), parse_constant=invalid_constant, parse_float=finite_float, object_pairs_hook=unique_keys)
    if not isinstance(doc, dict):
        raise ValueError("original artifact is not a JSON object")
    return doc


def read_artifact_cache(path: Path) -> tuple[dict[str, Any] | None, str | None]:
    """Missing is absent; corrupt/unreadable never becomes permission to overwrite."""
    raw = _bytes(path)
    if raw is None:
        return None, None
    try:
        return _decode(raw), hashlib.sha256(raw).hexdigest()
    except (UnicodeError, ValueError) as exc:
        raise AnalysisArtifactHistoryUnavailable("기존 판단 원문이 손상되어 교체할 수 없습니다") from exc


def _bytes(path: Path) -> bytes | None:
    def read():
        with path.open("rb") as handle:
            raw = handle.read(MAX_BYTES + 1)
        if len(raw) > MAX_BYTES:
            raise AnalysisArtifactHistoryUnavailable("판단 원문의 크기 상한 초과")
        return raw
    try:
        return retry_transient_access(read, what="analysis artifact capture", path=path)
    except FileNotFoundError:
        return None
    except OSError as exc:
        raise AnalysisArtifactHistoryUnavailable("기존 판단 원문을 읽을 수 없습니다") from exc


@contextmanager
def _cache_lock(path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.with_suffix(path.suffix + ".lock").open("a+b") as handle:
        if not try_lock_exclusive(handle):
            raise AnalysisArtifactHistoryUnavailable("다른 작성자가 판단 캐시를 게시 중입니다")
        try:
            yield
        finally:
            unlock(handle)


def _archive(lake: Path, market: str, symbol: str, kind: str, raw: bytes, mode: str) -> None:
    try:
        _decode(raw)  # No duplicate keys, NaN/Inf, or lossy replacement decoding.
        artifact_documents_put(lake, market, symbol, [(kind, mode, raw.decode("utf-8"))], writer="analysis-artifact-history")
    except (AnalysisLakeUnavailable, RuntimeError, ValueError, OSError) as exc:
        raise AnalysisArtifactHistoryUnavailable(f"판단 원문 이력 보존 실패: {exc}") from exc


def publish_analysis_artifact(path: Path, value: Mapping[str, Any], *, state_dir: str | Path | None,
                              market: str, symbol: str, kind: str,
                              expected_prior_sha256: str | EllipsisType | None = Ellipsis,
                              publication_source: CompanyAnalysisPublicationPin | None = None) -> Path:
    """Archive generated and displaced bytes before an atomic legacy projection update.

    The generated result remains archived even if the cache lock or CAS refuses publication.
    An archive record is a capture receipt, not evidence the result was published or executed.
    """
    require_artifact_writer()
    text = json.dumps(dict(value), ensure_ascii=False, indent=2, allow_nan=False) + "\n"
    raw = text.replace("\n", os.linesep).encode("utf-8")
    if len(raw) > MAX_BYTES:
        raise AnalysisArtifactHistoryUnavailable("새 판단 원문의 크기 상한 초과")
    snapshot = _decode(raw)  # Own nested values across detached Rust IO and cache-lock waits.
    if publication_source is not None:
        try:
            publication_source.validate_artifact(snapshot, kind)
        except AnalysisSourceChanged as exc:
            raise AnalysisArtifactPublicationConflict(str(exc)) from exc
    lake = analysis_artifact_lake_dir(state_dir)
    _archive(lake, market, symbol, kind, raw, "GENERATED_BEFORE_PUBLICATION")
    with _cache_lock(path):
        previous = _bytes(path)
        if previous is not None:
            _archive(lake, market, symbol, kind, previous, "LATEST_BEFORE_REPLACEMENT")
        current_hash = hashlib.sha256(previous).hexdigest() if previous is not None else None
        if expected_prior_sha256 is not Ellipsis and current_hash != expected_prior_sha256:
            raise AnalysisArtifactPublicationConflict("새 연구는 보존했지만 생성 중 최신 판단이 바뀌어 게시하지 않았습니다")
        try:
            if publication_source is None:
                write_json(path, snapshot)
            else:
                publication_source.run(lambda: write_json(path, snapshot))
        except AnalysisSourceChanged as exc:
            raise AnalysisArtifactPublicationConflict("새 원문은 보존했지만 원천 분석이 바뀌어 게시하지 않았습니다") from exc
        except (AnalysisLakeUnavailable, RuntimeError, ValueError, OSError) as exc:
            raise AnalysisArtifactHistoryUnavailable(f"판단 원천 보호/게시 실패: {exc}") from exc
    return path


def captured_artifact_history(state_dir: str | Path | None, market: str, symbol: str, *,
                              kind: str | None = None, as_of_ns: int | None = None) -> list[dict[str, Any]]:
    try:
        return artifact_history(analysis_artifact_lake_dir(state_dir), market, symbol, kind=kind, as_of_ns=as_of_ns)
    except (AnalysisLakeUnavailable, RuntimeError, ValueError, OSError) as exc:
        raise AnalysisArtifactHistoryUnavailable(f"판단 원문 이력 조회 실패: {exc}") from exc
