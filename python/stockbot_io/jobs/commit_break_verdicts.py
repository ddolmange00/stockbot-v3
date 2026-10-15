"""팩트체크 판정 CSV → `break_verdicts.v1` 커밋 job (대표님 2026-10-10 결정 — 원장이 설명하지 못하는 US 종가 비율 이탈은
규칙으로 자르지 않고, 종목마다 공시·공지·보도로 확인해 근거와 함께 기록한다).

    python -m stockbot_io.jobs.commit_break_verdicts --market US \\
        --csv docs/research/2026-10-10-us-break-factcheck/verdicts.csv \\
        --lake-root data/lake/canonical [--symbol-master data/lake/canonical] [--apply] [--no-gc]

입력 = 팩트체크 CSV 한 행 = 한 세션의 판정(``docs/research/2026-10-10-us-break-factcheck/verdicts.csv`` 모양): ``instrument_id``
(또는 ``ticker`` — lake 일봉 레인의 티커), ``session_date``, ``verdict`` (REAL_MOVE · DATA_ERROR · SPLIT · REVERSE_SPLIT ·
SPINOFF · OTHER_ACTION · IDENTITY_CHANGE — 레인의 그 세션 앞 봉이 다른 증권이라는 판정, 5a 레인 정체 조사·리드 2026-10-11,
`docs/research/2026-10-11-us-lane-identity/identity_verdicts.csv`), ``evidence_url``, ``evidence_kind``, ``evidence_summary``, ``confidence`` (HIGH · MEDIUM · LOW),
``checked_at_utc`` (``2026-10-10T08:35Z``), 선택 ``notes`` · ``checker``(없으면 ``batch`` 열로 ``fact-check batch <A>``).

* 티커 → 영구 id 는 `normalize.fact_check.resolve_checked`(세션 날짜, 안 되면 확인 시각, 둘 다 안 되면 그 이름의 D1 lane 마지막
  봉 시각 ``LANE``; 두 시각이 다른 id 면 거부). 판정 못 한
  행은 만들지 않고 보고한다(``unresolved``).
* 같은 판정(시장·종목·세션)이 이미 같은 내용으로 커밋돼 있으면 쓰지 않는다(재실행 멱등). 내용이 다르면 다음 revision
  (``supersedes`` = 직전 행) — 재확인. 커밋된 행은 고치지 않는다.
* PIT: ``available_at_ns`` = 확인 시각(그 전 시각을 재생하는 뷰에서 이 세션은 `검증 대기`), ``ingested_at_ns`` = 이 실행.
* 파티션 = 세션 해(``break_verdicts/market=<M>/period=<YYYY>``). 병합·커밋 = `stockcore.rows_snapshot_commit` 의
  ``break_verdicts`` 규칙(아래 `merge` 와 같은 규칙 — 커밋된 파티션은 Arrow 로만 읽고 dict 로 만들지 않는다, 메모리 인벤토리
  §2 #20; CAS·원자 커밋·행 규칙은 Rust `stock_domain::canonical::break_verdicts` 가 판정).

기본 = dry-run(아무것도 쓰지 않고 계획을 JSON 으로 표준 출력에). ``--apply`` 일 때만 커밋하고 job manifest 를
``<lake-root>/../jobs`` 에 쓴다. 종료코드: 0 = 완료(쓸 것 없음 포함) · 1 = 사용법 · 2 = 입력 거부(열 없음·중복 판정·잘못된 값) ·
3 = lake 실패. 판단 권한 0 — 판정은 사람이 읽은 증거의 기록이고, 이 job 은 옮기기만 한다.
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
from ..normalize.fact_check import SOURCE_ID, file_revision, parse_utc_ns, resolve_checked

DATASET = "break_verdicts"
WRITER = "stockbot_io.break_verdicts"
JOB_VERSION = "1.0.0"
EXIT_OK, EXIT_USAGE, EXIT_INPUT, EXIT_LAKE = 0, 1, 2, 3
VERDICTS = (
    "REAL_MOVE",
    "DATA_ERROR",
    "SPLIT",
    "REVERSE_SPLIT",
    "SPINOFF",
    "OTHER_ACTION",
    "IDENTITY_CHANGE",
)
CONFIDENCE = ("HIGH", "MEDIUM", "LOW")
#: 행 dict 의 열 — `stock_domain::arrow_schema::break_verdicts_schema` 와 같은 순서·같은 집합.
COLUMNS = (
    "verdict_id",
    "market",
    "instrument_id",
    "ticker",
    "id_resolved_at",
    "session_date",
    "verdict",
    "evidence_url",
    "evidence_kind",
    "evidence_summary",
    "confidence",
    "checker",
    "notes",
    "source_id",
    "source_revision",
    "checked_at_ns",
    "available_at_ns",
    "ingested_at_ns",
    "revision",
    "supersedes",
)
#: 같은 판정인지 볼 때 빼는 계보 열(받은 시각·입력 파일 판본은 내용이 아니다).
_LINEAGE = ("verdict_id", "source_revision", "ingested_at_ns", "revision", "supersedes")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--csv", required=True, help="팩트체크 판정 CSV")
    parser.add_argument(
        "--lake-root", required=True, help="canonical lake 루트(data/lake/canonical)"
    )
    parser.add_argument(
        "--symbol-master", default=None, help="symbol master lake 루트(기본 = --lake-root)"
    )
    parser.add_argument("--symbol-provider", default="kis")
    parser.add_argument(
        "--apply", action="store_true", help="커밋한다(없으면 dry-run — 아무것도 쓰지 않는다)"
    )
    add_gc_arguments(parser)
    return parser


class InputError(ValueError):
    """입력 CSV 를 행으로 만들 수 없다(열 없음·값 잘못·한 세션에 두 판정)."""


def read_csv(path: Path) -> list[dict[str, str]]:
    with path.open(encoding="utf-8", newline="") as handle:
        rows = list(csv.DictReader(handle))
    if not rows:
        raise InputError(f"{path}: 행이 없다")
    need = {"session_date", "verdict", "evidence_url", "evidence_kind", "evidence_summary"}
    need |= {"confidence", "checked_at_utc"}
    have = set(rows[0])
    missing = sorted(need - have)
    if missing or not ({"ticker", "instrument_id"} & have):
        raise InputError(f"{path}: 열이 없다 {missing or ['ticker|instrument_id']}")
    return rows


def ticker_of(row: dict[str, str]) -> str:
    return (row.get("ticker") or row.get("instrument_id") or "").strip()


def checker_of(row: dict[str, str]) -> str:
    if (row.get("checker") or "").strip():
        return row["checker"].strip()
    if (row.get("batch") or "").strip():
        return f"fact-check batch {row['batch'].strip()}"
    return "fact-check"


def candidate_rows(
    rows: list[dict[str, str]],
    market: str,
    resolved: dict[tuple[str, str], tuple[str, str]],
    *,
    source_revision: str,
    ingested_at_ns: int,
) -> list[dict[str, Any]]:
    """해석된 CSV 행 → revision 0 후보(판정 못 한 행은 빠진다). 값이 틀린 행은 `InputError`."""
    out: list[dict[str, Any]] = []
    seen: set[tuple[str, str]] = set()
    for line, row in enumerate(rows, start=2):
        ticker, day = ticker_of(row), row["session_date"].strip()
        verdict = row["verdict"].strip()
        confidence = row["confidence"].strip()
        if verdict not in VERDICTS:
            raise InputError(f"{line}행 {ticker} {day}: verdict {verdict!r} (하나: {VERDICTS})")
        if confidence not in CONFIDENCE:
            raise InputError(f"{line}행 {ticker} {day}: confidence {confidence!r}")
        found = resolved.get((ticker, day))
        if found is None:
            continue
        instrument, at = found
        if (instrument, day) in seen:
            raise InputError(
                f"{line}행: {ticker}({instrument}) {day} 판정이 두 번 — 한 세션에 판정 하나"
            )
        seen.add((instrument, day))
        checked = parse_utc_ns(row["checked_at_utc"])
        notes = (row.get("notes") or "").strip() or None
        out.append(
            {
                "verdict_id": f"{market}:{instrument}:{day}:r0",
                "market": market,
                "instrument_id": instrument,
                "ticker": ticker,
                "id_resolved_at": at,
                "session_date": day,
                "verdict": verdict,
                "evidence_url": row["evidence_url"].strip(),
                "evidence_kind": row["evidence_kind"].strip(),
                "evidence_summary": row["evidence_summary"].strip(),
                "confidence": confidence,
                "checker": checker_of(row),
                "notes": notes,
                "source_id": SOURCE_ID,
                "source_revision": source_revision,
                "checked_at_ns": checked,
                "available_at_ns": checked,
                "ingested_at_ns": max(ingested_at_ns, checked),
                "revision": 0,
                "supersedes": None,
            }
        )
    return out


def _content(row: dict[str, Any]) -> tuple:
    return tuple(row.get(c) for c in COLUMNS if c not in _LINEAGE)


def _key(row: dict[str, Any]) -> tuple[str, str, str]:
    return str(row["market"]), str(row["instrument_id"]), str(row["session_date"])


def merge(
    existing: dict[str, list[dict[str, Any]]],
    incoming: list[dict[str, Any]],
    partition_of: Callable[[dict[str, Any]], str],
) -> tuple[dict[str, list[dict[str, Any]]], dict[str, list[dict[str, Any]]], int]:
    """(파티션 → 다음 스냅샷, 파티션 → 덧붙인 행, 같은 내용이라 쓰지 않은 수). 커밋된 행은 그대로.

    `main` 은 이 함수를 부르지 않는다 — 같은 규칙을 Rust(`stockcore.rows_snapshot_commit` 의 ``break_verdicts``)가 파티션마다
    돌린다. 여기 남은 것은 동등성 시험(`tests/unit/test_rows_snapshot_commit.py`)이 대조하는 원본이다."""
    latest: dict[tuple[str, str, str], dict[str, Any]] = {}
    for rows in existing.values():
        for row in rows:
            key = _key(row)
            if key not in latest or int(row["revision"]) > int(latest[key]["revision"]):
                latest[key] = row
    added: dict[str, list[dict[str, Any]]] = {}
    unchanged = 0
    for candidate in incoming:
        held = latest.get(_key(candidate))
        if held is not None and _content(held) == _content(candidate):
            unchanged += 1
            continue
        row = dict(candidate)
        if held is not None:
            revision = int(held["revision"]) + 1
            row["revision"] = revision
            row["supersedes"] = held["verdict_id"]
            row["verdict_id"] = (
                f"{row['market']}:{row['instrument_id']}:{row['session_date']}:r{revision}"
            )
        added.setdefault(partition_of(row), []).append(row)
        latest[_key(row)] = row
    snapshots = {
        partition: sorted(
            existing.get(partition, []) + rows,
            key=lambda r: (str(r["session_date"]), str(r["instrument_id"]), int(r["revision"])),
        )
        for partition, rows in added.items()
    }
    return snapshots, added, unchanged


def lane_last_reader(lake_root: Path, market: str, days: list[str]):
    """티커들 → 그 이름의 D1 lane 마지막 봉 ``ts_ns`` — 가장 이른 판정 세션의 달부터 이번 달까지 월 파티션마다 한 번
    (`stockcore.bars_last_ts_of_other_sources`, 원천 제외 없음). 커밋 안 된 달은 건너뛴다."""

    def read(tickers: set[str]) -> dict[str, int]:
        if not tickers or not days:
            return {}
        first = min(days)[:7]
        today = datetime.now(UTC).date()
        months: list[str] = []
        year, month = int(first[:4]), int(first[5:7])
        while (year, month) <= (today.year, today.month):
            months.append(f"{year:04d}-{month:02d}-01")
            year, month = (year + 1, 1) if month == 12 else (year, month + 1)
        last = stockcore.bars_last_ts_of_other_sources(str(lake_root), market, "D1", months, "")
        return {t: int(ns) for t, ns in last.items() if t in tickers}

    return read


def main(argv: Sequence[str] | None = None, *, now_ns: Callable[[], int] = time.time_ns) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    args = build_parser().parse_args(argv)
    lake_root = Path(args.lake_root)
    if lake_root.name != "canonical" or lake_root.parent.name != "lake":
        print(
            f"[commit_break_verdicts] --lake-root 는 …/lake/canonical 여야 한다: {lake_root}",
            file=sys.stderr,
        )
        return EXIT_USAGE
    started = now_ns()
    market = args.market
    csv_path = Path(args.csv)
    report: dict[str, Any] = {"dataset": DATASET, "market": market, "dry_run": not args.apply}
    try:
        rows = read_csv(csv_path)
        revision = file_revision(csv_path)
        items = [
            (ticker_of(row), row["session_date"].strip(), parse_utc_ns(row["checked_at_utc"]))
            for row in rows
        ]
    except (OSError, InputError, ValueError, KeyError) as exc:
        print(f"[commit_break_verdicts] 입력 거부: {exc}", file=sys.stderr)
        return EXIT_INPUT
    symbol_master = args.symbol_master or str(lake_root)
    try:
        resolved, refused = resolve_checked(
            symbol_master,
            market,
            items,
            provider=args.symbol_provider,
            lane_last=lane_last_reader(lake_root, market, [day for _, day, _ in items]),
        )
        candidates = candidate_rows(
            rows, market, resolved, source_revision=revision, ingested_at_ns=started
        )
    except InputError as exc:
        print(f"[commit_break_verdicts] 입력 거부: {exc}", file=sys.stderr)
        return EXIT_INPUT
    except (RuntimeError, ValueError, OSError) as exc:
        print(f"[commit_break_verdicts] symbol master 판정 실패: {exc}", file=sys.stderr)
        return EXIT_LAKE
    report.update(
        {
            "input": str(csv_path),
            "source_revision": revision,
            "rows_read": len(rows),
            "resolved": len(resolved),
            "resolved_at": {
                at: sum(1 for _, a in resolved.values() if a == at)
                for at in ("SESSION", "CHECK", "LANE")
            },
            "unresolved": sorted(f"{t} {d}: {why}" for (t, d), why in refused.items()),
            "by_verdict": {
                v: sum(1 for c in candidates if c["verdict"] == v)
                for v in VERDICTS
                if any(c["verdict"] == v for c in candidates)
            },
        }
    )
    # Each session's verdicts merge in Rust against that year's committed generation
    # (`stockcore.rows_snapshot_commit`, the `break_verdicts` rule = `merge`; memory inventory §2 #20 —
    # no partition is read into dicts). This pass writes nothing (`write=False`): the next generation
    # is judged by the rule the commit applies (`lake_validate_rows`, the same Rust validation), so a
    # row the lake would refuse is not reported green and stops the run before any partition is
    # written (2026-10-11). The rule has no gate that drops a row: a candidate not appended is a
    # re-observation.
    groups: dict[str, list[dict[str, Any]]] = {}
    added: dict[str, list[dict[str, Any]]] = {}
    unchanged = 0
    try:
        for candidate in candidates:
            partition = stockcore.canonical_partition(
                DATASET, str(candidate["session_date"]), market=market
            )
            groups.setdefault(partition, []).append(candidate)
        for partition, group in sorted(groups.items()):
            planned = stockcore.rows_snapshot_commit(
                str(lake_root),
                DATASET,
                partition,
                group,
                [revision],
                writer_id=WRITER,
                write=False,
            )
            unchanged += len(group) - len(planned["added"])
            if planned["added"]:
                added[partition] = list(planned["added"])
    except ValueError as exc:
        print(f"[commit_break_verdicts] 행 규칙 거부: {exc}", file=sys.stderr)
        return EXIT_INPUT
    except (RuntimeError, OSError) as exc:
        print(f"[commit_break_verdicts] lake 읽기 실패: {exc}", file=sys.stderr)
        return EXIT_LAKE
    report["unchanged"] = unchanged
    report["added"] = {
        partition: [
            f"{r['verdict_id']} {r['ticker']} {r['verdict']} ({r['id_resolved_at']})"
            + (f" supersedes {r['supersedes']}" if r["supersedes"] else "")
            for r in rows
        ]
        for partition, rows in sorted(added.items())
    }
    if not args.apply:
        print(json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True))
        return EXIT_OK
    date_iso = datetime.fromtimestamp(started / 1_000_000_000, UTC).date().isoformat()
    for partition in sorted(added):
        # The same merge again, now committed (CAS on the generation it reads; the lineage = this
        # file's revision and the committed generation's).
        try:
            done = stockcore.rows_snapshot_commit(
                str(lake_root),
                DATASET,
                partition,
                groups[partition],
                [revision],
                writer_id=WRITER,
            )
        except (ValueError, RuntimeError, OSError) as exc:
            print(
                f"[commit_break_verdicts] {partition} 커밋 실패: {type(exc).__name__}: {exc}",
                file=sys.stderr,
            )
            return EXIT_LAKE
        if done["commit"] is None:
            print(
                f"[commit_break_verdicts] {partition}: 계획 뒤 같은 판정이 먼저 커밋됨 — 쓸 행 없음",
                file=sys.stderr,
            )
            continue
        rows_added = list(done["added"])
        generation = int(done["commit"]["generation"])
        gc_report = (
            None
            if args.no_gc
            else run_partition_gc(
                lake_root,
                DATASET,
                partition,
                label="commit_break_verdicts",
                grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                now_ns=now_ns(),
                pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                pin_binding_sha256=args.pin_binding_sha256,
                pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
            )
        )
        manifest = JobManifest(
            job_id=f"break-verdicts-{market}-{started}-{uuid.uuid4().hex}",
            provider="fact_check->break_verdicts",
            version=JOB_VERSION,
            market=market,
            timeframe="event",
            date=date_iso,
            lake_root=str(lake_root),
            partition=partition,
            rows=len(rows_added),
            generation=generation,
            committed=True,
            dry_run=False,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=EXIT_OK,
            source_revisions=[revision],
            id_scheme="canonical",
            unresolved_symbols=report["unresolved"],
            skipped=[f"이미 같은 판정 {unchanged}건"],
            gc=gc_report,
        )
        try:
            path = write_manifest(lake_root, manifest)
        except OSError:
            print("[commit_break_verdicts] job manifest write failed", file=sys.stderr)
            return EXIT_LAKE
        print(
            f"[commit_break_verdicts] {partition} rows={len(rows_added)} generation={generation} "
            f"manifest={path}"
        )
    print(json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True))
    return EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
