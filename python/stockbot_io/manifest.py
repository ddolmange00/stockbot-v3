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
    #: 체결이 없어 행이 되지 않은 종목(가격 0 을 쓰지 않기 위해). 세대 계보에는 `NO_TRADE` 표지로 남는다.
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
    #: 행으로 만들지 않은 항목과 사유(시장 맥락 job — 창 밖 수신·값 없음·이미 커밋된 다른 값 등).
    skipped: list[str] = field(default_factory=list)
    #: 정정으로 덧붙인 revision — `"<instrument> <ts_ns>: r<이전> → r<새>, <열>: <이전> → <새>"`.
    revised_bars: list[str] = field(default_factory=list)
    #: 요청했는데 그날 봉을 받지 못한 종목과 사유(`"<symbol>: <사유>"`). 세대 계보에는 `MISSING`
    #: 표지로 남는다.
    missing_symbols: list[str] = field(default_factory=list)
    #: 커밋 뒤 같은 파티션에 돌린 lake gc 의 결과(`run_partition_gc`). `None` = 부르지도 않았다 —
    #: dry-run · 커밋 없음 · `--no-gc`. 어느 쪽인지는 `dry_run`·`committed` 가 말한다.
    #: pin 상태를 모르면 `{"skipped": …}` 로 보존하고, 실패는 `{"error": …}` 다. 어느 쪽이든
    #: `exit_code` 는 0 그대로다(데이터는 이미 durable).
    gc: dict[str, Any] | None = None
    #: KIS 토큰 사실(시장 맥락 job) — ``{"issued": 이 실행이 새로 발급했는가, "cache_error": 캐시에 못 쓴
    #: 사유}``. `None` = 토큰을 쓰지 않는 job.
    token: dict[str, Any] | None = None
    #: 실패 사유. 성공이면 None.
    error: str | None = None
    schema: str = SCHEMA

    def to_dict(self) -> dict[str, Any]:
        """JSON 본문. 키 순서는 선언 순서다."""
        return asdict(self)


def add_gc_arguments(parser: argparse.ArgumentParser) -> None:
    """세 job의 GC 증거·binding·export·유예 인자 계약을 공유한다."""
    parser.add_argument(
        "--pin-registry",
        default=None,
        help=(
            f"검증할 Rust 생산자 출력({PIN_REGISTRY_SCHEMA}). evidence와 현재 binding이 별도로 필요하다"
        ),
    )
    parser.add_argument(
        "--pin-evidence",
        default=None,
        help="현재 전체 TrialRegistry/ReproCapsule 증거(lake_pin_evidence.v1). Rust가 GC 직전에 pin을 계산한다",
    )
    parser.add_argument(
        "--pin-binding-sha256",
        default=None,
        help="권위 소유자가 별도로 전달한 현재 root-bound digest. 파일 자체의 해시는 권위가 아니다",
    )
    parser.add_argument(
        "--pin-authority-db",
        default=None,
        help=(
            "권위 데이터베이스(runtime.sqlite) 경로. 주면 Rust 가 그 파일의 쓰기 잠금 아래에서 "
            "trial_registry/repro_capsules 전량을 읽고 pin 판정·수거까지 한 호출로 끝낸다"
            "(파일 인자와 동시 사용 불가)"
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


def run_partition_gc(
    lake_root: Path,
    dataset: str,
    partition: str,
    *,
    label: str,
    grace_ns: int,
    now_ns: int,
    pin_registry: Path | None,
    pin_evidence: Path | None = None,
    pin_binding_sha256: str | None = None,
    pin_authority_db: Path | None = None,
) -> dict[str, Any]:
    """Rust가 현재 권위 binding을 검증한 뒤 GC한 결과를 기록한다.

    증거의 출처는 둘 중 하나이고, 섞지 않는다:

    * `pin_authority_db` — runtime writer가 소유한 `runtime.sqlite`. Rust가 그 파일의 쓰기
      잠금(`BEGIN IMMEDIATE`) 아래에서 `trial_registry`/`repro_capsules` 전량을 읽고 pin을
      생산해 수거까지 **한 호출** 안에서 끝낸다. 그래서 스냅샷과 삭제 사이에 trial이
      등록될 틈이 없다 — 등록이 먼저면 스냅샷에 들어오고, 판정이 먼저면 등록이 기다린다.
      운영자가 등록을 멈춰 둘 필요는 없다(`plan/OPS.md` OPS-17 hidden manual step 0).
    * `pin_evidence` + `pin_binding_sha256` — 권위 소유자가 파일과 digest를 각각 전달하는 경로.

    Python은 어느 쪽에서도 pin을 해석하지 않는다. 증거/binding 없는 수동 pin 목록, 미지
    partition, 낡거나 변조된 자료는 보존한다. GC 실패는 이미 durable한 커밋의 종료코드를
    바꾸지 않는다.
    """

    import stockcore  # 지연 import — 이 모듈의 나머지는 확장 없이도 읽힌다

    def skip(reason: str, detail: str, **extra: Any) -> dict[str, Any]:
        print(f"[{label}] lake gc 건너뜀({reason}): {detail}", file=sys.stderr)
        return {"skipped": reason, **extra}

    def failed(exc: BaseException) -> dict[str, Any]:
        message = f"{type(exc).__name__}: {exc}"
        print(f"[{label}] lake gc 실패(커밋은 유지): {message}", file=sys.stderr)
        return {"error": message}

    if pin_authority_db is not None:
        if pin_registry is not None or pin_evidence is not None or pin_binding_sha256 is not None:
            return skip(
                "pin_authority_conflict",
                "권위 데이터베이스와 파일 증거를 동시에 받았다 — 어느 쪽이 현재인지 알 수 없어 보존한다",
            )
        collect = getattr(stockcore, "lake_gc_from_authority", None)
        if collect is None:
            return skip(
                "pin_authority_unavailable",
                "설치된 stockcore 에 lake_gc_from_authority 가 없다(확장 재빌드 필요) — 보존한다",
            )
        try:
            report = collect(
                str(lake_root),
                dataset,
                partition,
                runtime_db=str(pin_authority_db),
                grace_ns=grace_ns,
                quarantine_grace_ns=QUARANTINE_RETAIN_NS,
                now_ns=now_ns,
            )
        except ValueError as exc:
            return skip("registry_invalid", str(exc), error=str(exc))
        except (RuntimeError, OSError) as exc:
            return failed(exc)
        if report.get("skipped") == "no_pin_entry":
            return skip("no_pin_entry", f"{dataset} {partition} pin 상태 불명 — 보존한다")
        return report

    if pin_registry is None and pin_evidence is None:
        return skip(
            "no_pin_registry",
            f"pin 증거가 없다 — {dataset} {partition} 의 세대를 그대로 둔다",
        )
    elif pin_evidence is None or pin_binding_sha256 is None:
        return skip(
            "no_pin_authority",
            "현재 전체 evidence와 권위 소유자가 전달한 binding이 필요하다 — 보존한다",
        )
    else:
        try:
            evidence = pin_evidence.read_text(encoding="utf-8")
            exported = (
                pin_registry.read_text(encoding="utf-8") if pin_registry is not None else None
            )
        except (OSError, UnicodeError) as exc:
            return skip("registry_invalid", str(exc), error=str(exc))

    try:
        report = stockcore.lake_gc(
            str(lake_root),
            dataset,
            partition,
            grace_ns=grace_ns,
            quarantine_grace_ns=QUARANTINE_RETAIN_NS,
            now_ns=now_ns,
            evidence_json=evidence,
            binding_sha256=pin_binding_sha256,
            exported_json=exported,
        )
    except ValueError as exc:
        return skip("registry_invalid", str(exc), error=str(exc))
    except (RuntimeError, OSError) as exc:
        return failed(exc)
    if report.get("skipped") == "no_pin_entry":
        return skip("no_pin_entry", f"{dataset} {partition} pin 상태 불명 — 보존한다")
    return report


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
    "add_gc_arguments",
    "gc_grace_ns_of",
    "manifest_path",
    "run_partition_gc",
    "write_manifest",
]
