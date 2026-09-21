"""job manifest (`ingest_job.v1`) — 한 번의 one-shot 실행이 남기는 사실.

lake 의 `GenerationManifest` 는 "이 파티션에 무엇이 커밋됐는가"를 답한다. 이 파일은 다른
질문을 답한다: **누가·언제·무엇을 넣으려 했고 어떻게 끝났는가.** 그래서 커밋이 없던 실행
(dry-run, 0행, 실패)도 manifest 를 남긴다 — 실행 흔적이 성공한 실행에만 있으면 "돌지 않은 것"과
"돌았는데 아무것도 못 넣은 것"을 구분할 수 없다.

경로 = ``<lake-root>/../jobs/<job_id>.json``. atomic write(같은 디렉터리 tmp → fsync →
``os.replace``)라 읽는 쪽이 반쪽 JSON 을 보지 않는다.
"""

from __future__ import annotations

import json
import os
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

SCHEMA = "ingest_job.v1"
JOBS_DIRNAME = "jobs"


@dataclass(frozen=True)
class JobManifest:
    """`ingest_job.v1` 본문.

    `generation` 이 None 인 경우는 세 가지이고 전부 정직한 부재다: dry-run · 커밋할 행 0 ·
    커밋 실패. 어느 쪽인지는 `exit_code` 와 `committed` 가 말한다.
    """

    job_id: str
    provider: str
    version: str
    market: str
    timeframe: str
    date: str
    lake_root: str
    partition: str
    rows: int
    generation: int | None
    committed: bool
    dry_run: bool
    started_at_ns: int
    finished_at_ns: int
    exit_code: int
    source_revisions: list[str] = field(default_factory=list)
    #: 체결이 없어 커밋에서 제외된 종목(가격 0 을 쓰지 않기 위해).
    no_trade_symbols: list[str] = field(default_factory=list)
    #: `quality = DEGRADED` 로 기록된 행 수.
    degraded_rows: int = 0
    #: 이미 커밋돼 있어 첫 관측 `pit_available_at_ns` 를 유지한 행 수(재실행에서만 > 0).
    carried_pit_rows: int = 0
    #: `instrument_id` 표기 — `raw`(provider 심볼) 또는 `canonical`(불투명 영구 id).
    #: 세대 하나가 두 표기를 섞으면 안 되므로 실행 기록에도 남긴다(GPT-PROPOSAL-0003 §1).
    id_scheme: str = "raw"
    #: symbol master 가 판정하지 못해 커밋에서 빠진 심볼과 사유. 조용히 버리지 않는다.
    unresolved_symbols: list[str] = field(default_factory=list)
    #: 실패 사유. 성공이면 None.
    error: str | None = None
    schema: str = SCHEMA

    def to_dict(self) -> dict[str, Any]:
        """JSON 본문. 키 순서는 선언 순서다."""
        return asdict(self)


def manifest_path(lake_root: Path, job_id: str) -> Path:
    """`<lake-root>/../jobs/<job_id>.json`."""
    return lake_root.resolve().parent / JOBS_DIRNAME / f"{job_id}.json"


def write_manifest(lake_root: Path, manifest: JobManifest) -> Path:
    """manifest 를 atomic 하게 쓴다. 반환 = 기록한 경로.

    이미 같은 `job_id` 의 manifest 가 있으면 덮어쓰지 않고 `FileExistsError` 다 — 실행 기록은
    한 실행에 하나이고, 조용히 덮어쓰면 두 실행 중 하나가 없던 일이 된다.
    """
    path = manifest_path(lake_root, manifest.job_id)
    if path.exists():
        raise FileExistsError(f"job manifest 가 이미 있다: {path}")
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = json.dumps(manifest.to_dict(), ensure_ascii=False, indent=2, sort_keys=False)
    tmp = path.with_name(f"{path.name}.{os.getpid()}.tmp")
    with open(tmp, "w", encoding="utf-8") as handle:
        handle.write(payload)
        handle.flush()
        os.fsync(handle.fileno())
    os.replace(tmp, path)
    return path


__all__ = ["JOBS_DIRNAME", "SCHEMA", "JobManifest", "manifest_path", "write_manifest"]
