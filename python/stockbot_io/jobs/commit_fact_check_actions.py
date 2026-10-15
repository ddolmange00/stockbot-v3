"""팩트체크가 찾은 기업행위 → `corporate_actions.v1` 1층(RAW_EVENT) 커밋 job (대표님 2026-10-10 결정: 분할·병합·분사는
기업행위 원장에, 출처 ``fact_check`` + 공시 번호로).

    python -m stockbot_io.jobs.commit_fact_check_actions --market US \\
        --csv docs/research/2026-10-10-us-break-factcheck/corporate_actions_fact_check.csv \\
        --lake-root data/lake/canonical [--symbol-master data/lake/canonical] [--apply] [--no-gc]

입력 CSV 한 행 = 한 기업행위: ``ticker``, ``action_kind`` (`stock_domain::canonical::CorporateActionKind` 코드), ``ex_date``,
선택 ``record_date`` · ``pay_date``, ``ratio_num``/``ratio_den`` (그 종류의 비율 뜻 그대로 — SPINOFF = 존속회사가 지키는 가치
비율), ``cash_amount`` · ``currency``, ``quality`` (HEALTHY · DEGRADED — 추정 비율은 DEGRADED), ``evidence_ref`` (공시 번호·공지
번호 — ``source_revision`` 에 남는다), ``evidence_url``, ``checked_at_utc``, 선택 ``corrects_action_id``(고칠 원천 행의
``action_id``), ``note``.

* 새 행 = ``action_id = fact_check:<영구 id>:<종류>:<효력일>``, revision 0.
* 정정 = ``corrects_action_id`` 가 가리키는 **커밋된** 논리 사실의 다음 revision(``supersedes`` = 그 최신 행) — 같은 ``action_id``
  라 2층이 대체된 원천 행을 뺀다(원장 이력은 그대로, 덮어쓰기 없음). 가리키는 행이 없으면 거부.
* 이미 같은 종목·종류·효력일·기준일·지급일·비율·금액의 행이 원장에 살아 있으면(어느 원천이든, 이 job 의 지난 실행이든)
  새로 쓰지 않는다(``already_in_ledger`` — 재실행 멱등).
* PIT: 공개 시각 = 확인 시각(EXACT), 받은 시각 = 이 실행. 티커 판정 = `normalize.fact_check.resolve_checked`(효력일, 안 되면
  확인 시각; 둘이 다르면 거부).
* 병합·revision·파티션·커밋 = `commit_corporate_actions` 와 같은 경로(`stockcore.corporate_actions_snapshot_commit` —
  `merge_actions` 의 규칙, 원장은 Arrow 로만 읽는다, 메모리 인벤토리 §2 #20; CAS·원자 커밋·Rust 행 규칙). 위의 정정 대상
  확인·``already_in_ledger`` 는 그 바인딩의 ``gate="fact_check"``(아래 `plan` 과 같은 규칙). 원천 재정규화는 팩트체크 정정을
  되돌리지 않는다(``held_by_fact_check``).

기본 = dry-run(계획을 JSON 으로 표준 출력, 아무것도 쓰지 않음). ``--apply`` 일 때만 커밋. 종료코드: 0 = 완료 · 1 = 사용법 ·
2 = 입력 거부 · 3 = lake 실패. 판단 권한 0.
"""

from __future__ import annotations

import argparse
import csv
import json
import sys
import time
import uuid
from collections.abc import Callable, Sequence
from datetime import UTC, datetime
from decimal import Decimal, InvalidOperation
from pathlib import Path
from typing import Any

import stockcore

from ..manifest import (
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from ..normalize.corporate_actions import (
    corporate_action_row,
    logical_key,
    merge_actions,
    partition_date,
)
from ..normalize.fact_check import SOURCE_ID, file_revision, parse_utc_ns, resolve_checked
from .commit_corporate_actions import planned_partition

DATASET = "corporate_actions"
WRITER = "stockbot_io.corporate_actions.fact_check"
JOB_VERSION = "1.0.0"
EXIT_OK, EXIT_USAGE, EXIT_INPUT, EXIT_LAKE = 0, 1, 2, 3
KINDS = (
    "SPLIT",
    "REVERSE_SPLIT",
    "BONUS_ISSUE",
    "RIGHTS",
    "DIVIDEND",
    "SPINOFF",
    "MERGER",
    "CAPITAL_REDUCTION",
    "DELIST",
    "RENAME",
)


class InputError(ValueError):
    """입력 CSV 를 원장 행으로 만들 수 없다."""


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--csv", required=True, help="팩트체크 기업행위 CSV")
    parser.add_argument(
        "--lake-root", required=True, help="canonical lake 루트(data/lake/canonical)"
    )
    parser.add_argument(
        "--symbol-master", default=None, help="symbol master 루트(기본 = --lake-root)"
    )
    parser.add_argument("--symbol-provider", default="kis")
    parser.add_argument("--apply", action="store_true", help="커밋한다(없으면 dry-run)")
    add_gc_arguments(parser)
    return parser


def _opt(row: dict[str, str], key: str) -> str | None:
    value = (row.get(key) or "").strip()
    return value or None


def _cash(text: str, currency: str) -> tuple[int, int, str]:
    try:
        amount = Decimal(text)
    except InvalidOperation as exc:
        raise InputError(f"cash_amount {text!r}") from exc
    exponent = amount.normalize().as_tuple().exponent
    scale = max(0, -int(exponent)) if isinstance(exponent, int) else 0
    return int(amount.scaleb(scale)), scale, currency


def build_rows(
    rows: list[dict[str, str]],
    market: str,
    resolved: dict[tuple[str, str], tuple[str, str]],
    *,
    source_revision: str,
    ingested_at_ns: int,
) -> list[dict[str, Any]]:
    """CSV 행 → RAW_EVENT 후보(판정 못 한 행은 빠진다; 정정은 ``corrects_action_id`` 의 ``action_id`` 로)."""
    out = []
    for line, row in enumerate(rows, start=2):
        ticker, kind, ex = row["ticker"].strip(), row["action_kind"].strip(), row["ex_date"].strip()
        if kind not in KINDS:
            raise InputError(f"{line}행 {ticker}: action_kind {kind!r}")
        found = resolved.get((ticker, ex))
        if found is None:
            continue
        instrument, _at = found
        ratio = None
        if _opt(row, "ratio_num") or _opt(row, "ratio_den"):
            try:
                ratio = (int(row["ratio_num"]), int(row["ratio_den"]))
            except (KeyError, ValueError) as exc:
                raise InputError(f"{line}행 {ticker}: ratio_num/ratio_den 정수 쌍") from exc
        cash = None
        if _opt(row, "cash_amount"):
            currency = _opt(row, "currency")
            if not currency:
                raise InputError(f"{line}행 {ticker}: 금액에 currency 가 없다")
            cash = _cash(row["cash_amount"].strip(), currency)
        evidence = _opt(row, "evidence_ref") or _opt(row, "evidence_url")
        if not evidence:
            raise InputError(f"{line}행 {ticker}: 근거(evidence_ref 또는 evidence_url)가 없다")
        checked = parse_utc_ns(row["checked_at_utc"])
        action_id = _opt(row, "corrects_action_id") or f"{SOURCE_ID}:{instrument}:{kind}:{ex}"
        out.append(
            corporate_action_row(
                action_id=action_id,
                instrument_id=instrument,
                action_kind=kind,
                source_id=SOURCE_ID,
                source_revision=f"{SOURCE_ID}:{evidence}|{source_revision}",
                ingested_at_ns=max(ingested_at_ns, checked),
                available_at_ns=checked,
                ex_date=ex,
                record_date=_opt(row, "record_date"),
                pay_date=_opt(row, "pay_date"),
                ratio=ratio,
                cash=cash,
                quality=_opt(row, "quality") or "HEALTHY",
            )
        )
    return out


def _terms(row: dict[str, Any]) -> tuple:
    return (
        row["instrument_id"],
        row["action_kind"],
        row["ex_date"],
        row.get("record_date"),
        row.get("pay_date"),
        row.get("ratio_num"),
        row.get("ratio_den"),
        row.get("cash_amount_raw"),
        row.get("cash_amount_scale"),
    )


def plan(
    existing: dict[str, list[dict[str, Any]]], candidates: list[dict[str, Any]], market: str
) -> tuple[Any, list[str], list[str]]:
    """(``merge_actions`` 결과, 이미 원장에 있는 행, 거부 사유). 정정 대상이 없으면 거부.

    `main` 은 이 함수를 부르지 않는다 — 같은 규칙을 Rust(`stockcore.corporate_actions_snapshot_commit` 의
    ``gate="fact_check"``)가 원장 전부에 돌린다. 여기 남은 것은 동등성 시험이 대조하는 원본이다."""
    latest: dict[tuple[str, str], dict[str, Any]] = {}
    superseded: set[str] = set()
    for rows in existing.values():
        for row in rows:
            key = logical_key(row)
            if key not in latest or int(row["revision"]) > int(latest[key]["revision"]):
                latest[key] = row
            if row.get("supersedes"):
                superseded.add(str(row["supersedes"]))
    live = {
        _terms(row): str(row["action_row_id"])
        for row in latest.values()
        if str(row["action_row_id"]) not in superseded
    }
    keep, already, refused = [], [], []
    for row in candidates:
        corrects = not row["action_id"].startswith(f"{SOURCE_ID}:")
        if corrects and logical_key(row) not in latest:
            refused.append(f"{row['action_id']}: 고칠 원장 행이 없다(커밋된 action_id 가 아님)")
            continue
        # The same terms already live (any source, or this job's own earlier run): no new row —
        # a re-run is idempotent (`merge_actions` would see a new receipt instant as new content).
        held = live.get(_terms(row))
        if held:
            already.append(f"{row['instrument_id']} {row['action_kind']} {row['ex_date']}: {held}")
            continue
        keep.append(row)
    merged = merge_actions(
        existing,
        keep,
        partition_of=lambda row: stockcore.canonical_partition(
            DATASET, partition_date(row), market=market
        ),
    )
    return merged, already, refused


def main(argv: Sequence[str] | None = None, *, now_ns: Callable[[], int] = time.time_ns) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    args = build_parser().parse_args(argv)
    lake_root = Path(args.lake_root)
    if lake_root.name != "canonical" or lake_root.parent.name != "lake":
        print(
            f"[commit_fact_check_actions] --lake-root 는 …/lake/canonical: {lake_root}",
            file=sys.stderr,
        )
        return EXIT_USAGE
    started = now_ns()
    market = args.market
    csv_path = Path(args.csv)
    try:
        with csv_path.open(encoding="utf-8", newline="") as handle:
            rows = list(csv.DictReader(handle))
        need = {"ticker", "action_kind", "ex_date", "checked_at_utc"}
        if not rows or need - set(rows[0]):
            raise InputError(
                f"{csv_path}: 행 또는 열이 없다 {sorted(need - set(rows[0] if rows else ()))}"
            )
        revision = file_revision(csv_path)
        items = [
            (r["ticker"].strip(), r["ex_date"].strip(), parse_utc_ns(r["checked_at_utc"]))
            for r in rows
        ]
    except (OSError, InputError, ValueError, KeyError) as exc:
        print(f"[commit_fact_check_actions] 입력 거부: {exc}", file=sys.stderr)
        return EXIT_INPUT
    try:
        resolved, unresolved = resolve_checked(
            args.symbol_master or str(lake_root), market, items, provider=args.symbol_provider
        )
        candidates = build_rows(
            rows, market, resolved, source_revision=revision, ingested_at_ns=started
        )
        # The gate and the merge in Rust over the whole ledger (`plan`'s rule); this pass writes nothing.
        partitions = [planned_partition(row, market) for row in candidates]
        merged = stockcore.corporate_actions_snapshot_commit(
            str(lake_root),
            market,
            candidates,
            partitions,
            [revision],
            writer_id=WRITER,
            gate="fact_check",
            write=False,
        )
        already, refused = list(merged["already"]), list(merged["refused"])
    except InputError as exc:
        print(f"[commit_fact_check_actions] 입력 거부: {exc}", file=sys.stderr)
        return EXIT_INPUT
    except (RuntimeError, ValueError, OSError) as exc:
        print(
            f"[commit_fact_check_actions] lake·판정 실패: {type(exc).__name__}: {exc}",
            file=sys.stderr,
        )
        return EXIT_LAKE
    report: dict[str, Any] = {
        "dataset": DATASET,
        "market": market,
        "dry_run": not args.apply,
        "input": str(csv_path),
        "source_revision": revision,
        "rows_read": len(rows),
        "unresolved": sorted(f"{t} {d}: {why}" for (t, d), why in unresolved.items()),
        "already_in_ledger": already,
        "refused": refused,
        "unchanged": merged["unchanged"],
        "added": {
            partition: [
                {
                    "action_row_id": r["action_row_id"],
                    "instrument_id": r["instrument_id"],
                    "action_kind": r["action_kind"],
                    "ex_date": r["ex_date"],
                    "record_date": r["record_date"],
                    "pay_date": r["pay_date"],
                    "ratio": [r["ratio_num"], r["ratio_den"]] if r["ratio_num"] else None,
                    "cash": [r["cash_amount_raw"], r["cash_amount_scale"], r["currency"]]
                    if r["cash_amount_raw"] is not None
                    else None,
                    "quality": r["quality"],
                    "revision": r["revision"],
                    "supersedes": r.get("supersedes"),
                    "source_revision": r["source_revision"],
                }
                for r in added
            ]
            for partition, added in sorted(merged["added"].items())
        },
    }
    if refused:
        print(json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True))
        print("[commit_fact_check_actions] 거부된 행이 있어 커밋하지 않는다", file=sys.stderr)
        return EXIT_INPUT
    if not args.apply:
        print(json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True))
        return EXIT_OK
    date_iso = datetime.fromtimestamp(started / 1_000_000_000, UTC).date().isoformat()
    # The same gate and merge again, now committed (CAS on the generations it reads; the lineage = this file's
    # revision and each committed partition's).
    try:
        done = stockcore.corporate_actions_snapshot_commit(
            str(lake_root),
            market,
            candidates,
            partitions,
            [revision],
            writer_id=WRITER,
            gate="fact_check",
        )
    except (ValueError, RuntimeError, OSError) as exc:
        print(f"[commit_fact_check_actions] 커밋 실패: {exc}", file=sys.stderr)
        return EXIT_LAKE
    for partition, summary in sorted(done["commits"].items()):
        added = done["added"][partition]
        generation = int(summary["generation"])
        gc_report = (
            None
            if args.no_gc
            else run_partition_gc(
                lake_root,
                DATASET,
                partition,
                label="commit_fact_check_actions",
                grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                now_ns=now_ns(),
                pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                pin_binding_sha256=args.pin_binding_sha256,
                pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
            )
        )
        manifest = JobManifest(
            job_id=f"fact-check-actions-{market}-{started}-{uuid.uuid4().hex}",
            provider="fact_check->corporate_actions",
            version=JOB_VERSION,
            market=market,
            timeframe="event",
            date=date_iso,
            lake_root=str(lake_root),
            partition=partition,
            rows=len(added),
            generation=generation,
            committed=True,
            dry_run=False,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=EXIT_OK,
            source_revisions=[revision],
            degraded_rows=sum(r["quality"] == "DEGRADED" for r in added),
            id_scheme="canonical",
            unresolved_symbols=report["unresolved"],
            skipped=[f"이미 원장에 있음: {a}" for a in already],
            gc=gc_report,
        )
        try:
            path = write_manifest(lake_root, manifest)
        except OSError:
            print("[commit_fact_check_actions] job manifest write failed", file=sys.stderr)
            return EXIT_LAKE
        print(
            f"[commit_fact_check_actions] {partition} rows={len(added)} generation={generation} manifest={path}"
        )
    if done["failed"]:
        failed = done["failed"]
        print(
            f"[commit_fact_check_actions] {failed['partition']} 커밋 실패: {failed['error']}",
            file=sys.stderr,
        )
        return EXIT_LAKE
    print(json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True))
    return EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
