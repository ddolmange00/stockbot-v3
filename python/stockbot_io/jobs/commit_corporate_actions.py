"""`events.v1` → `corporate_actions.v1` 1층(RAW_EVENT) 커밋 job (`plan/DAT.md` DAT-13).

    python -m stockbot_io.jobs.commit_corporate_actions --market KR|US \\
        --lake-root data/lake/canonical [--dry-run | --commit] [--no-gc]

한 시장의 **기업행위 원천 계열의 커밋된 events 파티션 전부**(``events/market=<M>/source=<dart_ds005|kis_ksd|kis_us_rights|
massive_ca|tiingo_actions>/period=*`` — DAT-24c 원천 계열 배치, 13F 같은 다른 원천은 열지 않는다)를 읽어 정규화(`normalize.corporate_actions`)하고,
커밋된 ``corporate_actions/market=<M>/period=*`` 와 병합해 바뀐 파티션만 다음 generation 으로 커밋한다 — 증분이다:

* 같은 원천 이벤트 판본 = 같은 원장 행(``action_id`` = ``<source>:<source_event_id>:e<이벤트 revision>``). 이미 같은 내용이
  있으면 아무것도 쓰지 않는다(재실행 멱등 — 새 generation 없음).
* 원천의 정정(DART ``[기재정정]``·바뀐 예탁원 행·Massive 갱신)은 events 에서 이미 다음 revision 이고, 여기서는 그 판본의
  **새 원장 행**이다(원 행은 그대로 — 2층이 같은 원천 안 최신을 고른다). 정정 이력 보존.
* 이 정규화기의 판이 바뀌어 같은 이벤트 판본을 다르게 읽으면 그 원장 행의 다음 revision(``supersedes``), 그 행 자신의
  계약 파티션에(효력일을 새로 읽은 판이면 직전 행과 다른 해 — lake 가 대상 행을 모든 파티션 이력에서 증명한다). 커밋된
  행을 고치거나 지우지 않는다 — 이번에 다시 만들지 않은 행 수는 manifest 에 남긴다.
* 파티션 = 효력일(ex_date → effective_at_ns) 없으면 알게 된 날(available_date · available_at_ns)의 해 — 계약
  (`stock_domain::canonical::validate_partition`)과 같은 순서(`normalize.corporate_actions.partition_date`). 기준일은 쓰지 않는다.

PIT: 원장 행의 공개 시각은 원천 이벤트의 것 그대로다(DART 접수일·예탁원 첫 수신·Massive 공표/수신·Tiingo 수신). 효력일과 알 수 있게
된 날은 다른 칸이다.

교차 확인(KR): DART 거래소공시 주식분할·병합 결정(``DART_I:``)과 예탁원 액면교체 원장 행을 이어 둘 다 있는 것·한쪽만
있는 것을 manifest ``skipped`` 에 센다(행의 품질을 바꾸지 않는다).

원천 호출 없음 · 키 없음 · lake 밖 쓰기 없음(job manifest 는 ``<lake-root>/../jobs``). 종료코드: 0 = 완료(커밋할 것 없음
포함) · 2 = 정규화 실패(행 규칙 위반) · 3 = lake 실패. 판단 권한 0.
"""

from __future__ import annotations

import argparse
import json
import sys
import time
import uuid
from collections.abc import Callable, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import stockcore

from .. import events_layout
from ..manifest import (
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from ..normalize.corporate_actions import (
    EVENT_SOURCES,
    NORMALIZER_VERSION,
    merge_actions,
    partition_date,
    raw_actions_from_events,
    split_filing_crosscheck,
)

DATASET = "corporate_actions"
EVENTS = "events"
WRITER = "stockbot_io.corporate_actions"
JOB_VERSION = "1.0.0"
EXIT_OK, EXIT_NORMALIZE, EXIT_LAKE = 0, 2, 3
#: manifest 에 이름을 남기는 교차 확인 항목 수.
MAX_LISTED = 30


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument(
        "--lake-root", required=True, help="canonical lake 루트(data/lake/canonical)"
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    parser.set_defaults(dry_run=True)
    add_gc_arguments(parser)
    return parser


def committed_partitions(lake_root: Path, dataset: str, market: str) -> list[str]:
    """``<dataset>/market=<M>/period=*`` 중 커밋된 generation 이 있는 파티션(오름차순) — 원장(corporate_actions).

    events 는 원천 계열 배치라 `events_layout.committed_partitions` 를 쓴다.
    """
    base = lake_root / dataset / f"market={market}"
    if not base.is_dir():
        return []
    out = []
    for child in sorted(base.iterdir()):
        if child.is_dir() and child.name.startswith("period="):
            partition = f"market={market}/{child.name}"
            if stockcore.lake_current_generation(str(lake_root), dataset, partition) is not None:
                out.append(partition)
    return out


def read_committed(lake_root: Path, dataset: str, partition: str) -> dict[str, Any]:
    outcome = stockcore.lake_read_rows(str(lake_root), dataset, partition)
    if outcome["quarantined"]:
        raise RuntimeError(
            f"{dataset}/{partition} generation {outcome['generation']} 에 검증 실패 파일 "
            f"{len(outcome['quarantined'])}개 — 복구 전에는 읽지 않는다"
        )
    return outcome


def main(argv: Sequence[str] | None = None, *, now_ns: Callable[[], int] = time.time_ns) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    args = build_parser().parse_args(argv)
    lake_root = Path(args.lake_root)
    if lake_root.name != "canonical" or lake_root.parent.name != "lake":
        print(
            f"[commit_corporate_actions] --lake-root 는 …/lake/canonical 여야 한다: {lake_root}",
            file=sys.stderr,
        )
        return EXIT_LAKE
    started = now_ns()
    market = args.market
    date_iso = datetime.fromtimestamp(started / 1_000_000_000, UTC).date().isoformat()
    lineage: list[str] = [f"normalizer:{NORMALIZER_VERSION}"]
    notes: list[str] = []

    def emit(code, written, partition="", *, generation=None, gc=None, error=None, extra=None):
        manifest = JobManifest(
            job_id=f"corporate-actions-{market}-{started}-{uuid.uuid4().hex}",
            provider="events->corporate_actions",
            version=f"{JOB_VERSION}/{NORMALIZER_VERSION}",
            market=market,
            timeframe="event",
            date=date_iso,
            lake_root=str(lake_root),
            partition=partition,
            rows=len(written),
            generation=generation,
            committed=generation is not None,
            dry_run=args.dry_run,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=code,
            source_revisions=sorted(set(lineage)),
            degraded_rows=sum(row["quality"] == "DEGRADED" for row in written),
            id_scheme="canonical",
            skipped=[*notes, *(extra or [])],
            gc=gc,
            error=error,
        )
        if args.dry_run:
            print(json.dumps(manifest.to_dict(), ensure_ascii=False, sort_keys=True))
        else:
            try:
                manifest_file = write_manifest(lake_root, manifest)
            except OSError:
                print("[commit_corporate_actions] job manifest write failed", file=sys.stderr)
                return EXIT_LAKE
            print(
                f"[commit_corporate_actions] {partition or '-'} rows={len(written)} "
                f"generation={generation} exit={code} manifest={manifest_file}"
            )
        if error:
            print(f"[commit_corporate_actions] {error}", file=sys.stderr)
        return code

    # ── 읽기 ────────────────────────────────────────────────────────────────
    try:
        # 옛 배치(market/period)가 이관 전이면 새 배치에는 그 행이 없다 — 원장이 사건을 놓친 채 증분하지 않는다.
        events_layout.require_migrated(lake_root)
        events: list[dict[str, Any]] = []
        for partition in events_layout.committed_partitions(
            lake_root, market=market, families=EVENT_SOURCES
        ):
            outcome = read_committed(lake_root, EVENTS, partition)
            events.extend(outcome["rows"])
            lineage.append(f"events:{partition}:gen{outcome['generation']}")
        existing: dict[str, list[dict[str, Any]]] = {}
        for partition in committed_partitions(lake_root, DATASET, market):
            existing[partition] = read_committed(lake_root, DATASET, partition)["rows"]
    except (RuntimeError, ValueError, OSError) as exc:
        return emit(EXIT_LAKE, [], error=f"{type(exc).__name__}: {exc}")

    # ── 정규화 · 병합 ───────────────────────────────────────────────────────
    events.sort(
        key=lambda e: (e["source_id"], e["source_event_id"], e["event_kind"], e["revision"])
    )
    normalized = raw_actions_from_events(events)
    notes.append(
        f"events {len(events)}행 → 원장 후보 {len(normalized.rows)}행 "
        + json.dumps(dict(sorted(normalized.counts.items())), ensure_ascii=False)
    )
    if normalized.skipped:
        notes.append(
            "행을 만들지 않은 이벤트(사유별): "
            + json.dumps(dict(sorted(normalized.skipped.items())), ensure_ascii=False)
        )
    try:
        merged = merge_actions(
            existing,
            normalized.rows,
            partition_of=lambda row: stockcore.canonical_partition(
                DATASET, partition_date(row), market=market
            ),
        )
    except ValueError as exc:
        return emit(EXIT_NORMALIZE, [], error=f"ValueError: {exc}")
    notes.append(f"이미 같은 원장 행 {merged.unchanged}건")
    if merged.revised:
        notes.append(f"정규화기 판 변경으로 다음 revision {len(merged.revised)}건")
    if merged.not_reproduced:
        notes.append(
            f"커밋돼 있으나 이번 정규화가 만들지 않은 원장 행 {merged.not_reproduced}건 — 지우지 않음"
        )
    if merged.held_by_fact_check:
        notes.append(
            f"팩트체크 정정이 최신이라 원천 판으로 되돌리지 않은 행 {len(merged.held_by_fact_check)}건: "
            + "; ".join(merged.held_by_fact_check[:MAX_LISTED])
        )
    if market == "KR":
        all_actions = [row for rows in existing.values() for row in rows]
        all_actions += [row for rows in merged.added.values() for row in rows]
        check = split_filing_crosscheck(events, all_actions)
        notes.append(
            f"주식분할·병합 교차(DART 거래소공시 ↔ 예탁원 액면교체): 둘 다 {len(check.matched)} · "
            f"DART 만 {len(check.dart_only)} · 예탁원만 {len(check.ksd_only)}"
        )
        if check.dart_only:
            notes.append("DART 만(비율 없음): " + "; ".join(check.dart_only[:MAX_LISTED]))
        if check.ksd_only:
            notes.append("예탁원만: " + "; ".join(check.ksd_only[:MAX_LISTED]))

    if not merged.added:
        return emit(EXIT_OK, [])
    if args.dry_run:
        return max(
            emit(EXIT_OK, rows, partition) for partition, rows in sorted(merged.added.items())
        )
    for partition, added in sorted(merged.added.items()):
        snapshot = merged.snapshots[partition]
        try:
            # The committed generation's lineage from its manifest only — its rows were read (and their files
            # verified) above, and the commit's CAS on expected_prev refuses a generation that moved since
            # (lead 46 2026-10-13 memory inventory #3: no second read of the partition into dicts).
            held = stockcore.lake_generation_lineage(str(lake_root), DATASET, partition)
            current = None if held is None else int(held["generation"])
            committed_lineage: list[str] = [] if held is None else list(held["source_revisions"])
            result = stockcore.lake_commit_rows(
                str(lake_root),
                DATASET,
                partition,
                snapshot,
                writer_id=WRITER,
                source_revisions=sorted(set(lineage) | set(committed_lineage)),
                expected_prev=current or 0,
            )
            generation = int(result["generation"])
        except (ValueError, RuntimeError, OSError) as exc:
            return emit(
                EXIT_LAKE,
                [],
                partition,
                error=f"{type(exc).__name__}: {exc} (넣으려던 행 {len(added)})",
            )
        gc_report = (
            None
            if args.no_gc
            else run_partition_gc(
                lake_root,
                DATASET,
                partition,
                label="commit_corporate_actions",
                grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                now_ns=now_ns(),
                pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                pin_binding_sha256=args.pin_binding_sha256,
                pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
            )
        )
        code = emit(EXIT_OK, added, partition, generation=generation, gc=gc_report)
        if code:
            return code
    return EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
