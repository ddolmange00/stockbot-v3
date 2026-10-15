"""``events.v1`` 옛 배치(``market/period``) → 원천 계열 배치(``market/source/period``) 이관 one-shot (DAT-24c).

    python -m stockbot_io.jobs.migrate_events_layout --lake-root data/lake/canonical [--dry-run | --commit]

* 옛 파티션 ``events/market=<M>/period=<YYYY>`` 의 **현재 generation** 행을 읽어 행마다 새 파티션
  (`stockbot_io.events_layout.partition_of` = Rust ``events_partition``)으로 나눠 커밋한다. 행은 그대로 옮긴다 —
  ``event_id``·``revision``·``supersedes``·가용 시각·payload 를 바꾸지 않는다.
* **세대 보존**: 옛 파티션은 지우지도 고치지도 않는다(모든 generation·``CURRENT`` 그대로 — pin·재생이 이름한 세대가
  남는다). 새 파티션 계보에는 ``events_layout_migration:v1:<옛 파티션>@gen<g>`` 한 줄이 붙는다(행을 만든 원천 계보는
  그 옛 generation manifest 에 있다).
* **병합**: 새 파티션마다 `stockcore.merge_snapshot_commit` 의 ``events_relayout`` 규칙(아래 `plan_target` +
  `snapshot_order` 와 같은 규칙) — 새 파티션은 Arrow 로만 읽고 dict 로 만들지 않는다(메모리 인벤토리 §2 #20). 옛 파티션
  읽기는 이관의 입력이라 그대로다. dry-run 도 다음 generation 을 커밋의 행 규칙으로 판정한다(쓰지는 않는다).
* **멱등**: 새 파티션에 같은 ``event_id`` 가 이미 같은 내용으로 있으면 건너뛰고, 더할 행이 없으면 커밋하지 않는다.
  옛 파티션마다 이관한 generation 을 ``events/_layout_migration.v1.json`` 에 적는다 — 기록된 generation 그대로면
  다시 읽지도 않는다. 옛 파티션이 이관 뒤 다시 커졌으면(옛 코드가 썼다) 그 generation 을 다시 이관한다(늘어난 행만
  더해진다). 같은 ``event_id`` 가 다른 내용이면 충돌 — 그 옛 파티션은 기록하지 않고 종료코드 2.
* 이관 전에는 events 를 쓰거나 읽는 job 이 멈춘다(`events_layout.require_migrated`) — 새 배치에 옛 행이 없는
  채로 병합하면 이미 있는 사건이 revision 0 으로 다시 들어간다.

원천 호출 없음 · 키 없음 · lake 밖 쓰기 = job manifest(``<lake-root>/../jobs``)뿐. 종료코드: 0 = 완료(할 일 없음 포함)
· 2 = 행 충돌·배치 불가 행 · 3 = lake 실패. 판단 권한 0.
"""

from __future__ import annotations

import argparse
import json
import sys
import time
import uuid
from collections.abc import Callable, Mapping, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import stockcore

from ..events_layout import (
    DATASET,
    MIGRATION_SCHEMA,
    group_by_partition,
    legacy_partitions,
    migration_marker,
    read_record,
    require_binding,
    write_record,
)
from ..manifest import JobManifest, write_manifest

WRITER = "stockbot_io.migrate_events_layout"
JOB_VERSION = "1.0.0"
EXIT_OK, EXIT_CONFLICT, EXIT_LAKE = 0, 2, 3


class Conflict(ValueError):
    """같은 ``event_id`` 가 새 파티션에 다른 내용으로 있다(`plan_target` 의 거부 — Rust 규칙은 같은 글의 ``ValueError``)."""


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "--lake-root", required=True, help="canonical lake 루트(data/lake/canonical)"
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    parser.set_defaults(dry_run=True)
    return parser


def snapshot_order(row: Mapping[str, Any]) -> tuple[Any, ...]:
    """`normalize.events.merge_events` 스냅샷과 같은 순서(가용 날짜·식별·revision).

    `main` 은 이 함수와 `plan_target` 을 부르지 않는다 — 같은 규칙을 Rust(`stockcore.merge_snapshot_commit` 의
    ``events_relayout``)가 돌린다. 둘은 동등성 시험(`tests/unit/test_merge_snapshot_commit.py`)이 대조하는 원본이다."""
    return (
        row["available_date"] or "",
        row["available_at_ns"] or 0,
        row["source_id"],
        row["source_event_id"],
        row["event_kind"],
        row["revision"],
    )


def read_current(lake_root: Path, partition: str) -> dict[str, Any] | None:
    current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
    if current is None:
        return None
    outcome = stockcore.lake_read_rows(str(lake_root), DATASET, partition)
    if outcome["quarantined"] or outcome["generation"] != current:
        raise RuntimeError(
            f"{DATASET}/{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다 — 이관하지 않는다"
        )
    return outcome


def plan_target(
    existing: Sequence[Mapping[str, Any]], incoming: Sequence[Mapping[str, Any]]
) -> list[dict[str, Any]]:
    """새 파티션에 더할 행. 같은 ``event_id`` 같은 내용 = 이미 있음, 다른 내용 = :class:`Conflict`."""
    held = {row["event_id"]: row for row in existing}
    add: list[dict[str, Any]] = []
    for row in incoming:
        before = held.get(row["event_id"])
        if before is None:
            add.append(dict(row))
            held[row["event_id"]] = row
        elif dict(before) != dict(row):
            differ = sorted(k for k in row if before.get(k) != row.get(k))
            raise Conflict(f"{row['event_id']}: 새 배치에 다른 내용으로 있다(다른 칸 {differ})")
    return add


def main(argv: Sequence[str] | None = None, *, now_ns: Callable[[], int] = time.time_ns) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    args = build_parser().parse_args(argv)
    lake_root = Path(args.lake_root)
    if lake_root.name != "canonical" or lake_root.parent.name != "lake":
        print(
            f"[migrate_events_layout] --lake-root 는 …/lake/canonical 여야 한다: {lake_root}",
            file=sys.stderr,
        )
        return EXIT_LAKE
    started = now_ns()
    date_iso = datetime.fromtimestamp(started / 1_000_000_000, UTC).date().isoformat()

    def emit(
        code: int,
        partition: str,
        rows: int,
        generation: int | None,
        notes: list[str],
        *,
        error=None,
    ) -> int:
        manifest = JobManifest(
            job_id=f"events-layout-migration-{started}-{uuid.uuid4().hex}",
            provider="events_layout_migration",
            version=JOB_VERSION,
            market=partition.split("/", 1)[0].removeprefix("market=") if partition else "-",
            timeframe=DATASET,
            date=date_iso,
            lake_root=str(lake_root),
            partition=partition,
            rows=rows,
            generation=generation,
            committed=generation is not None,
            dry_run=args.dry_run,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=code,
            id_scheme="canonical",
            skipped=notes,
            error=error,
        )
        if args.dry_run:
            print(json.dumps(manifest.to_dict(), ensure_ascii=False, sort_keys=True))
        else:
            try:
                path = write_manifest(lake_root, manifest)
            except OSError:
                print("[migrate_events_layout] job manifest write failed", file=sys.stderr)
                return EXIT_LAKE
            print(
                f"[migrate_events_layout] {partition or '-'} rows={rows} generation={generation} "
                f"exit={code} manifest={path}"
            )
        if error:
            print(f"[migrate_events_layout] {error}", file=sys.stderr)
        return code

    try:
        require_binding()
        legacy = legacy_partitions(lake_root)
        record = read_record(lake_root)
    except (RuntimeError, ValueError, OSError) as exc:
        return emit(EXIT_LAKE, "", 0, None, [], error=f"{type(exc).__name__}: {exc}")
    if not legacy:
        print("[migrate_events_layout] 옛 배치(market/period) 파티션 없음 — 할 일 없음")
        return EXIT_OK
    done: dict[str, Any] = dict(record["legacy"])
    worst = EXIT_OK
    for old, generation in sorted(legacy.items()):
        entry = done.get(old)
        if entry and entry.get("generation") == generation:
            print(f"[migrate_events_layout] {old} gen {generation} 이미 이관됨 — 건너뜀")
            continue
        marker = migration_marker(old, generation)
        try:
            outcome = read_current(lake_root, old)
            if outcome is None or int(outcome["generation"]) != generation:
                raise RuntimeError(f"{old}: 목록을 만든 뒤 generation 이 바뀌었다 — 다시 실행한다")
            groups = group_by_partition(outcome["rows"])
        except ValueError as exc:
            worst = max(worst, emit(EXIT_CONFLICT, old, 0, None, [], error=f"배치 불가 행: {exc}"))
            continue
        except (RuntimeError, OSError) as exc:
            return emit(EXIT_LAKE, old, 0, None, [], error=f"{type(exc).__name__}: {exc}")
        targets: dict[str, int] = {}
        failed = False
        old_market, old_period = old.split("/")
        for target, rows in sorted(groups.items()):
            notes = [f"옛 파티션 {old} gen {generation} → {target}: 행 {len(rows)}"]
            market_segment, _source, period_segment = target.split("/")
            if (market_segment, period_segment) != (old_market, old_period):
                notes.append(
                    f"시장·해가 옛 파티션과 다르다({market_segment}/{period_segment}) — 행의 instrument_id·가용 날짜를 따른다"
                )
            # The target's committed generation is merged in Rust (`events_relayout` = `plan_target` +
            # `snapshot_order`; the target is not read into dicts): the same row under an id = there
            # already, another row = the caller's `ValueError` (a conflict, or a row the commit's rule
            # refuses — both exit 2, the legacy partition stays unrecorded). Lineage = the target's and
            # the marker; CAS on the generation it read. The dry run writes nothing but judges the next
            # generation by the commit's row rule.
            try:
                out = stockcore.merge_snapshot_commit(
                    str(lake_root),
                    DATASET,
                    target,
                    rows,
                    [marker],
                    rule="events_relayout",
                    writer_id=WRITER,
                    write=not args.dry_run,
                )
            except ValueError as exc:
                worst = max(worst, emit(EXIT_CONFLICT, target, 0, None, notes, error=str(exc)))
                failed = True
                break
            except (RuntimeError, OSError) as exc:
                return emit(EXIT_LAKE, target, 0, None, notes, error=f"{type(exc).__name__}: {exc}")
            added = len(out["added"])
            already = len(rows) - added
            if already:
                notes.append(f"이미 같은 내용으로 있는 행 {already}")
            targets[target] = len(rows)
            if out["commit"] is None:
                emit(EXIT_OK, target, added, None, notes)
                continue
            code = emit(EXIT_OK, target, added, int(out["commit"]["generation"]), notes)
            if code:
                return code
        if failed:
            continue
        done[old] = {
            "generation": generation,
            "rows": len(outcome["rows"]),
            "targets": targets,
            "migrated_at_ns": now_ns(),
        }
        if args.dry_run:
            print(
                f"[migrate_events_layout] {old} gen {generation}: 행 {len(outcome['rows'])} → 파티션 {len(targets)} (dry-run)"
            )
            continue
        try:
            write_record(lake_root, {"schema": MIGRATION_SCHEMA, "legacy": done})
        except OSError as exc:
            return emit(
                EXIT_LAKE, old, 0, None, [], error=f"이관 기록 실패: {type(exc).__name__}: {exc}"
            )
        print(
            f"[migrate_events_layout] {old} gen {generation}: 행 {len(outcome['rows'])} → 파티션 {len(targets)} 기록"
        )
    return worst


if __name__ == "__main__":
    raise SystemExit(main())
