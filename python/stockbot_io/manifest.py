"""job manifest (`ingest_job.v1`) — 한 번의 one-shot 실행이 남기는 사실.

lake 의 `GenerationManifest` 는 "이 파티션에 무엇이 커밋됐는가"를 답한다. 이 파일은 다른
질문을 답한다: **누가·언제·무엇을 넣으려 했고 어떻게 끝났는가.** 그래서 커밋이 없던 실행
(dry-run, 0행, 실패)도 manifest 를 남긴다 — 실행 흔적이 성공한 실행에만 있으면 "돌지 않은 것"과
"돌았는데 아무것도 못 넣은 것"을 구분할 수 없다.

경로 = ``<lake-root>/../jobs/<job_id>.json``. atomic write(같은 디렉터리 tmp → fsync →
``os.replace``)라 읽는 쪽이 반쪽 JSON 을 보지 않는다.

커밋 뒤 gc 도 여기 있다(`run_partition_gc`). gc 는 결과를 남길 곳이 이 manifest 의 ``gc`` 필드
하나뿐이고, "실패해도 종료코드를 뒤집지 않는다"는 규칙이 그 필드의 뜻 자체라 세 job 이 같은
열 줄을 복제하는 대신 필드 옆에 둔다.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

SCHEMA = "ingest_job.v1"
JOBS_DIRNAME = "jobs"

#: gc 기본 유예 = 24h. 밀려난 세대가 이만큼 남는다.
#:
#: 바닥은 `stock_lake::DEFAULT_MIN_GRACE_NS`(60s, reader 가 `CURRENT` 를 읽고 파일을 열기까지의
#: 창)이고 여기는 그보다 훨씬 긴 운영값이다 — 하루치 수집이 잘못됐을 때 `CURRENT` 를 앞 세대로
#: 되돌릴 수 있는 시간을 남긴다. 낮추려면 `--gc-grace-hours`.
DEFAULT_GC_GRACE_NS = 24 * 60 * 60 * 1_000_000_000

#: pin 레지스트리 파일의 스키마 이름. 다르면 읽지 않는다.
PIN_REGISTRY_SCHEMA = "lake_pins.v1"

#: 레지스트리 항목 하나의 키 집합. 미지 키는 거부한다 — `pinned_generation` 처럼 오타 난 키를
#: 무시하면 "pin 이 없다"로 읽히고, 그 순간 재생이 가리키는 세대가 수거 대상이 된다.
_PIN_ENTRY_KEYS = frozenset({"dataset", "partition", "pinned_generations"})
_PIN_REGISTRY_KEYS = frozenset({"schema_version", "entries"})

#: `_quarantine/*` 은 수집 job 이 지우지 않는다.
#:
#: 격리물은 "이 파일을 믿을 수 없다"는 **사건 증거**이고 운영 grace 기본값은 아직 결정되지
#: 않았다(`plan/S8.md` §E 잔여). 결정 전까지 증거를 지우는 주체가 되지 않으려면 유예가 끝나지
#: 않아야 하므로 `i64` 상한을 준다 — gc 는 `quarantined_at + grace` 를 `saturating_add` 로 재기
#: 때문에 이 값이면 항상 미래이고 전부 `retained_quarantine` 으로 남는다.
QUARANTINE_RETAIN_NS = 2**63 - 1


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
    #: 커밋 뒤 같은 파티션에 돌린 lake gc 의 결과(`run_partition_gc`). `None` = 부르지도 않았다 —
    #: dry-run · 커밋 없음 · `--no-gc`. 어느 쪽인지는 `dry_run`·`committed` 가 말한다.
    #: pin 상태를 모르면 `{"skipped": …}` 로 보존하고, 실패는 `{"error": …}` 다. 어느 쪽이든
    #: `exit_code` 는 0 그대로다(데이터는 이미 durable).
    gc: dict[str, Any] | None = None
    #: 실패 사유. 성공이면 None.
    error: str | None = None
    schema: str = SCHEMA

    def to_dict(self) -> dict[str, Any]:
        """JSON 본문. 키 순서는 선언 순서다."""
        return asdict(self)


def add_gc_arguments(parser: argparse.ArgumentParser) -> None:
    """세 job 이 같은 gc CLI 계약을 갖게 한다 — `--pin-registry` · `--gc-grace-hours` · `--no-gc`."""
    parser.add_argument(
        "--pin-registry",
        default=None,
        help=(
            f"pin 레지스트리 JSON 경로({PIN_REGISTRY_SCHEMA}). 없으면 gc 를 돌리지 않는다 — "
            "재생이 가리키는 세대를 모르는 채로 지우지 않기 위해서다"
        ),
    )
    parser.add_argument(
        "--gc-grace-hours",
        type=float,
        default=None,
        help="밀려난 generation 을 남겨 두는 시간(기본 24h, 바닥 60s)",
    )
    parser.add_argument(
        "--no-gc",
        action="store_true",
        help="커밋 뒤 gc 를 돌리지 않는다(밀려난 세대가 커밋 수만큼 쌓인다)",
    )


def gc_grace_ns_of(hours: float | None) -> int:
    """`--gc-grace-hours` → ns. 생략하면 [`DEFAULT_GC_GRACE_NS`].

    바닥(60s)은 `stock_lake` 가 판정한다 — 여기서 다시 검사하면 같은 규칙이 두 곳에 생기고,
    두 값이 갈라지면 이쪽 검사를 통과한 값이 lake 에서 거부된다.
    """
    if hours is None:
        return DEFAULT_GC_GRACE_NS
    return round(hours * 3_600 * 1_000_000_000)


class PinRegistryError(Exception):
    """pin 레지스트리를 **믿을 수 없다**. 이 예외가 나면 gc 는 돌지 않는다."""


def load_pin_registry(path: Path) -> dict[tuple[str, str], list[int]]:
    """pin 레지스트리 JSON → `(dataset, partition) → pinned_generations`.

    형식::

        {"schema_version": "lake_pins.v1",
         "entries": [{"dataset": "bars",
                      "partition": "market=KR/tf=D1/period=2026-09",
                      "pinned_generations": [2]}]}

    전부 엄격하다 — 미지 키·중복 항목·타입 불일치·음수 세대는 전부
    [`PinRegistryError`] 다. 느슨하게 읽으면 오타 하나가 "pin 없음"으로 읽히고, 그 순간
    `TrialSpec.data_generations`·`ReproCapsule.dataset_generation_ids` 가 이름한 세대가 수거
    대상이 된다. 레지스트리를 못 믿으면 지우지 않는 쪽이 fail-safe 다.
    """
    try:
        body = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise PinRegistryError(f"{path}: {type(exc).__name__}: {exc}") from exc
    if not isinstance(body, dict):
        raise PinRegistryError(f"{path}: 최상위가 object 가 아니다")
    unknown = sorted(set(body) - _PIN_REGISTRY_KEYS)
    if unknown:
        raise PinRegistryError(f"{path}: 미지 키 {unknown}")
    if body.get("schema_version") != PIN_REGISTRY_SCHEMA:
        raise PinRegistryError(
            f"{path}: schema_version 이 {PIN_REGISTRY_SCHEMA} 가 아니다: "
            f"{body.get('schema_version')!r}"
        )
    entries = body.get("entries")
    if not isinstance(entries, list):
        raise PinRegistryError(f"{path}: entries 가 리스트가 아니다")

    out: dict[tuple[str, str], list[int]] = {}
    for index, entry in enumerate(entries):
        if not isinstance(entry, dict):
            raise PinRegistryError(f"{path}: entries[{index}] 가 object 가 아니다")
        missing = sorted(_PIN_ENTRY_KEYS - set(entry))
        extra = sorted(set(entry) - _PIN_ENTRY_KEYS)
        if missing or extra:
            raise PinRegistryError(f"{path}: entries[{index}] 누락 {missing} · 미지 키 {extra}")
        dataset, partition = entry["dataset"], entry["partition"]
        if not isinstance(dataset, str) or not isinstance(partition, str):
            raise PinRegistryError(f"{path}: entries[{index}] dataset·partition 은 문자열이다")
        generations = entry["pinned_generations"]
        if not isinstance(generations, list):
            raise PinRegistryError(f"{path}: entries[{index}] pinned_generations 가 리스트가 아니다")
        pinned: list[int] = []
        for position, generation in enumerate(generations):
            if isinstance(generation, bool) or not isinstance(generation, int) or generation < 0:
                raise PinRegistryError(
                    f"{path}: entries[{index}].pinned_generations[{position}] 가 "
                    f"음이 아닌 정수가 아니다: {generation!r}"
                )
            pinned.append(generation)
        key = (dataset, partition)
        if key in out:
            raise PinRegistryError(f"{path}: entries 에 {dataset} {partition} 항목이 둘 이상이다")
        out[key] = pinned
    return out


def run_partition_gc(
    lake_root: Path,
    dataset: str,
    partition: str,
    *,
    label: str,
    grace_ns: int,
    now_ns: int,
    pin_registry: Path | None,
) -> dict[str, Any]:
    """커밋 뒤 그 파티션의 도달 불가 세대를 지우고, manifest `gc` 필드에 넣을 dict 를 돌려준다.

    기간 파티션은 커밋마다 그 달 전체를 다시 쓰므로(lake 세대 = 델타가 아니라 스냅샷) gc 를
    돌리지 않으면 같은 달의 세대가 거래일 수만큼 남는다 — 실측 16.9×
    (`docs/research/2026-09-21-lake-partition-bench/` §결론 4). 수거 조건은 전부
    `stock_lake::compaction::gc` 가 판정하고 여기서는 부르기만 한다.

    **pin 을 모르면 지우지 않는다.** replay·trial 은 옛 generation 을 이름으로 붙잡고 있고
    (`TrialSpec.data_generations` · `ReproCapsule.dataset_generation_ids`), 그 목록을 조회하지
    않은 gc 는 재생 중인 세대를 지울 수 있다. 그래서 세 갈래 전부 **보존**으로 떨어진다:

    * `--pin-registry` 미지정 → `{"skipped": "no_pin_registry"}`
    * 레지스트리에 이 dataset+partition 항목 없음 = pin 상태 불명 → `{"skipped": "no_pin_entry"}`
    * 레지스트리를 믿을 수 없음 → `{"skipped": "registry_invalid", "error": …}`

    항목이 있으면 그 목록이 `GcRequest.pinned` 다. **빈 목록은 "pin 이 없음을 확인했다"는 명시
    선언**이고 위 세 경우와 다르다.

    **실패해도 예외를 올리지 않는다.** 이 함수가 도는 시점에 커밋은 이미 durable 하다. 청소
    실패로 종료코드를 2·3 으로 바꾸면 스케줄러가 멀쩡히 들어간 하루치를 실패로 보고 다시
    넣으려 한다. 대신 삼키지도 않는다: 건너뛴 이유와 실패는 반환 dict 에 남고 stderr 로도 나간다.
    """
    import stockcore  # 지연 import — 이 모듈의 나머지는 확장 없이도 읽힌다

    def skip(reason: str, detail: str, **extra: Any) -> dict[str, Any]:
        print(f"[{label}] lake gc 건너뜀({reason}): {detail}", file=sys.stderr)
        return {"skipped": reason, **extra}

    if pin_registry is None:
        return skip(
            "no_pin_registry",
            f"--pin-registry 가 없다 — {dataset} {partition} 의 세대를 그대로 둔다",
        )
    try:
        registry = load_pin_registry(pin_registry)
    except PinRegistryError as exc:
        return skip("registry_invalid", str(exc), error=str(exc))
    pinned = registry.get((dataset, partition))
    if pinned is None:
        return skip(
            "no_pin_entry",
            f"{pin_registry} 에 {dataset} {partition} 항목이 없다 — pin 상태 불명이라 보존한다",
        )

    try:
        report = stockcore.lake_gc(
            str(lake_root),
            dataset,
            partition,
            grace_ns=grace_ns,
            quarantine_grace_ns=QUARANTINE_RETAIN_NS,
            now_ns=now_ns,
            pinned=pinned,
        )
    except (ValueError, RuntimeError, OSError) as exc:
        message = f"{type(exc).__name__}: {exc}"
        print(f"[{label}] lake gc 실패(커밋은 유지): {message}", file=sys.stderr)
        return {"error": message}
    # 레지스트리가 무엇을 붙잡으라 했는지까지 남긴다 — `retained_pinned` 는 실제로 살아남은
    # 것이라 "pin 했는데 이미 CURRENT 였다" 같은 경우에 요청과 결과가 다르다.
    return {**report, "pinned": pinned}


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


__all__ = [
    "DEFAULT_GC_GRACE_NS",
    "JOBS_DIRNAME",
    "PIN_REGISTRY_SCHEMA",
    "QUARANTINE_RETAIN_NS",
    "SCHEMA",
    "JobManifest",
    "PinRegistryError",
    "add_gc_arguments",
    "gc_grace_ns_of",
    "load_pin_registry",
    "manifest_path",
    "run_partition_gc",
    "write_manifest",
]
