"""KOSPI200 · KOSDAQ150 구성종목 스냅샷(KIS 공개 종목 마스터 지수 표지) 수집 → lake ``canonical/relations``.

    python -m stockbot_io.jobs.collect_kr_index_membership --canonical-root data/lake/canonical \\
        [--symbol-master data/lake/canonical] (--dry-run | --commit)

원천 = :mod:`stockbot_io.providers.kr.kis_master_index`(두 마스터 zip 한 번씩, 키 없음), 읽기 =
:func:`stockbot_io.kr_index_membership.load_index_membership`. 순서: 두 zip 받기 → 표지 파싱(형식 · 건수 건전성이 어긋나면 아무것도
쓰지 않고 실패) → symbol master 로 코드를 수신 순간의 영구 id 로 판정(판정 못 한 코드도 간선은 쓰고 id 만 비운다 — 표지 자체가
원천 사실이다) → 한 파티션(``source=kis_master_index/period=<스냅샷 날짜의 해>``) 커밋 → 커밋된 세대를 수신 순간 기준으로 다시
읽어 받은 목록 · 스냅샷 sha 와 같은지 확인.

멱등: 커밋된 간선과 이번 간선을 병합한다(``_open_commit`` relations 규칙). 간선 식별에 스냅샷 날짜가, attrs 에 zip sha256 이
들어 있으므로 같은 날 같은 바이트를 다시 받으면 전부 재관측이고 새 세대를 쓰지 않는다(no-op). 같은 날 바이트가 바뀌면 그날
간선 전부가 다음 revision(새 스냅샷 sha)으로 덧붙고, 다음 날은 새 날짜의 간선이 덧붙는다. 커밋된 행은 고치지 않는다. 계보
(``kis_master_index:<시장>:<날짜>:sha256=<sha>:bytes=<크기>``)는 세대 계보에 쌓인다.

Exit 0 = 성공 · dry-run · no-op, 2 = 원천 실패 또는 형식 위반(``KisMasterIndexError`` 원인 코드), 3 = lake 실패. 키 없음(공개 원천).
"""

from __future__ import annotations

import argparse
import json
import sys
import time
import uuid
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import Any

import httpx

from ..kr_index_membership import DATASET, IndexMembershipError, load_index_membership, partition_of
from ..manifest import JobManifest, add_gc_arguments, write_manifest
from ..providers.base import ProviderError
from ..providers.kr.kis_master_index import (
    MIN_INTERVAL_S,
    PROVIDER_VERSION,
    SOURCE_ID,
    KisMasterIndexError,
    MembershipSnapshot,
    edge_rows,
    fetch_snapshot,
)
from ..providers.public_http import PublicHttp
from ..providers.symbols import resolve_many
from ._open_commit import PartitionOutcome, commit_partition

EXIT_OK = 0
EXIT_PROVIDER = 2
EXIT_LAKE = 3
WRITER = "stockbot_io.collect_kr_index_membership"
NAME = "collect_kr_index_membership"


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        prog=f"python -m stockbot_io.jobs.{NAME}",
        description="KOSPI200·KOSDAQ150 구성종목 스냅샷(KIS 종목 마스터 지수 표지) → lake relations",
    )
    p.add_argument("--canonical-root", required=True, help="…/lake/canonical")
    p.add_argument(
        "--symbol-master",
        default=None,
        help="symbol master lake 루트(canonical) — 없으면 id 없이 쓴다",
    )
    p.add_argument("--symbol-provider", default="kis")
    p.add_argument("--timeout", type=float, default=60.0)
    add_gc_arguments(p)
    mode = p.add_mutually_exclusive_group(required=True)
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    return p


def snapshot_summary(snapshot: MembershipSnapshot) -> dict[str, Any]:
    """로그 한 줄에 싣는 스냅샷 사실(지수별 수 · 주식 아닌 표지 행 · zip sha · 크기 · 수신 순간)."""
    return {
        "as_of": snapshot.as_of.isoformat(),
        "received_ns": snapshot.received_ns,
        "snapshot_sha256": snapshot.sha256,
        "counts": {label: len(lst.members) for label, lst in snapshot.lists.items()},
        "non_stock_flagged": {
            label: lst.non_stock_flagged for label, lst in snapshot.lists.items()
        },
        "masters": {
            market: {
                "sha256": m.sha256,
                "bytes": m.size,
                "mst_sha256": m.mst_sha256,
                "mst_bytes": m.mst_size,
                "received_ns": m.received_ns,
            }
            for market, m in sorted(snapshot.masters.items())
        },
    }


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    args = build_parser().parse_args(argv)
    root = Path(args.canonical_root)
    started = int(now_ns())
    state: dict[str, Any] = {"notes": [], "unresolved": [], "revisions": [], "snapshot": None}

    def emit(
        code: int, outcome: PartitionOutcome | None = None, *, error: str | None = None
    ) -> int:
        snapshot = state["snapshot"]
        manifest = JobManifest(
            job_id=f"kr-index-membership-{started}-{uuid.uuid4().hex}",
            provider=SOURCE_ID,
            version=PROVIDER_VERSION,
            market="KR",
            timeframe=DATASET,
            date=snapshot["as_of"] if snapshot else "",
            lake_root=str(root),
            partition=outcome.partition if outcome else "",
            rows=len(outcome.added) if outcome else 0,
            generation=outcome.generation if outcome else None,
            committed=bool(outcome and outcome.generation is not None),
            dry_run=args.dry_run,
            started_at_ns=started,
            finished_at_ns=int(now_ns()),
            exit_code=code,
            source_revisions=sorted(set(state["revisions"])),
            id_scheme="canonical",
            unresolved_symbols=list(state["unresolved"]),
            skipped=[*state["notes"], *(outcome.notes if outcome else [])],
            gc=outcome.gc if outcome else None,
            error=error,
        )
        summary = {
            "snapshot": snapshot,
            "partition": manifest.partition,
            "rows_added": manifest.rows,
            "generation": manifest.generation,
            "exit": code,
        }
        if args.dry_run:
            print(json.dumps(manifest.to_dict(), ensure_ascii=False, sort_keys=True))
        else:
            try:
                path = write_manifest(root, manifest)
            except OSError:
                print(f"[{NAME}] job manifest write failed", file=sys.stderr)
                return EXIT_LAKE
            summary["manifest"] = str(path)
        print(json.dumps(summary, ensure_ascii=False, sort_keys=True))
        if error:
            print(f"[{NAME}] {error}", file=sys.stderr)
        return code

    owned = client is None
    http_client = client if client is not None else httpx.Client()
    try:
        try:
            http = PublicHttp(
                http_client, min_interval_s=MIN_INTERVAL_S, sleep=sleep, now_ns=now_ns
            )
            snapshot = fetch_snapshot(http, timeout_s=args.timeout)
            state["snapshot"] = snapshot_summary(snapshot)
            state["revisions"] = snapshot.revisions
            for label, listed in snapshot.lists.items():
                if listed.non_stock_flagged:
                    state["notes"].append(
                        f"{label}: 주식(ST)이 아닌 행 {listed.non_stock_flagged}개에 편입 표지 — 구성종목에 넣지 않았다"
                    )
            codes = snapshot.codes()
            found, unresolved = resolve_many(
                args.symbol_master,
                "KR",
                {(code, None) for code in codes},
                provider=args.symbol_provider,
                at_ns=snapshot.received_ns,
            )
            ids = {symbol: instrument for (symbol, _venue), instrument in found.items()}
            state["unresolved"] = unresolved
            if unresolved:
                state["notes"].append(
                    f"영구 id 판정 못 한 코드 {len(unresolved)}개 — 간선은 쓰고 dst_instrument_id 는 null"
                )
            rows = edge_rows(snapshot, ids)
        except KisMasterIndexError as exc:
            return emit(EXIT_PROVIDER, error=f"{type(exc).__name__}[{exc.cause}]: {exc}")
        except (ProviderError, ValueError, OSError, RuntimeError) as exc:
            return emit(EXIT_PROVIDER, error=f"{type(exc).__name__}: {exc}")

        partition = partition_of(snapshot.as_of)
        try:
            outcome = commit_partition(
                root,
                DATASET,
                partition,
                rows,
                writer_id=WRITER,
                dry_run=args.dry_run,
                gc_args=args,
                now_ns=now_ns,
                label=NAME,
            )
            if not args.dry_run:
                stored = load_index_membership(root, snapshot.received_ns)
                if stored.snapshot_sha256 != snapshot.sha256 or stored.codes != codes:
                    raise IndexMembershipError(
                        "CORRUPT",
                        f"커밋된 스냅샷이 받은 것과 다르다(sha {stored.snapshot_sha256[:12]} · 코드 차 {len(stored.codes ^ codes)}개)",
                    )
        except (ValueError, RuntimeError, OSError) as exc:
            return emit(
                EXIT_LAKE,
                PartitionOutcome(DATASET, partition, len(rows)),
                error=f"{type(exc).__name__}: {exc}",
            )
        return emit(EXIT_OK, outcome)
    finally:
        if owned:
            http_client.close()


if __name__ == "__main__":
    raise SystemExit(main())
