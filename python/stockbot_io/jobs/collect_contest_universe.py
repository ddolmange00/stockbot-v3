"""모의투자 대회 거래 가능 종목(지수 구성종목, 고정 기준일) one-shot 수집 → lake ``canonical/relations``.

    python -m stockbot_io.jobs.collect_contest_universe --canonical-root data/lake/canonical \\
        --symbol-master data/lake/canonical [--contest hantoo_mtb_2026] (--dry-run | --commit)

대회 정의(기준일 · 지수 · 정확한 건수) = :mod:`stockbot_io.contest_universe`, 원천 = KRX 지수 홈페이지 구성종목
(:mod:`stockbot_io.providers.kr.krx_index_constituents`). 순서: 지수마다 조회 → 건수가 정의와 정확히 같은지·지수 사이 중복이 없는지
확인(다르면 아무것도 쓰지 않고 실패) → symbol master 로 코드를 기준일의 영구 id 로 판정(판정 못 한 코드도 간선은 쓰고 id 만 비운다 —
목록 자체가 원천 사실이다) → 한 파티션(``source=krx_index/period=<기준일의 해>``) 커밋 → 커밋된 세대를 :func:`load_contest_universe`
로 다시 읽어 받은 목록과 같은지 확인.

멱등: 커밋된 간선과 이번 간선을 병합한다(`_open_commit` relations 규칙) — 간선 attrs 에 응답 본문 sha256 이 들어 있으므로
같은 응답 바이트·같은 영구 id 판정이면 전부 재관측이고 새 세대를 쓰지 않는다(no-op). 응답이 바뀌면 그 응답에 있는 간선 전부가
다음 revision(새 sha)으로 덧붙고, 빠진 종목의 간선은 옛 sha 로 남는다 — 읽기 API 는 지수마다 가장 늦게 받은 응답의 sha 를 가진
간선만 그 응답의 목록으로 본다. 커밋된 행은 고치지 않는다. 계보(``krx_index:<지수>:<기준일>:sha256=<sha>``)는 세대 계보에 쌓인다.

Exit 0 = 성공 · dry-run · no-op, 2 = 원천 실패 또는 건수·형식 계약 위반, 3 = lake 실패. 키 없음(공개 원천).

**실행 금지 — 원천 교체 전(리드 2026-10-18).** 원천 index.krx.co.kr 은 robots ``Disallow: /`` 이고 KRX 법적고지가 사전 동의 없는
복제·전송·배포를 금지한다(``docs/research/2026-10-18-source-terms-addendum.md`` A5 · K4). 이미 커밋된 대회 목록(2026-09-21 기준
KOSPI200 201 · KOSDAQ150 150)은 그대로 읽힌다 — 대회 규정이 기준일을 고정하므로 다시 받을 일이 없다. 다음 원천 = KIS 공개 종목
마스터의 지수 편입 표지(``kospi_code.mst`` KOSPI200 섹터업종 ≠ 0 · ``kosdaq_code.mst`` KOSDAQ150 = Y — 2026-10-18 대조: 저장 목록과
201/201 · 150/150 일치), 이관 단위에서 바꾼다.
"""

from __future__ import annotations

import argparse
import json
import sys
import time
import uuid
from collections.abc import Callable, Sequence
from datetime import datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

import httpx

from ..contest_universe import (
    CONTESTS,
    DATASET,
    ContestDefinition,
    ContestUniverseError,
    load_contest_universe,
    partition_of,
)
from ..manifest import JobManifest, add_gc_arguments, write_manifest
from ..providers.base import ProviderError
from ..providers.kr.krx_index_constituents import (
    INDEXES,
    PROVIDER_VERSION,
    SOURCE_ID,
    IndexSnapshot,
    edge_rows,
    fetch_constituents,
)
from ..providers.public_http import PublicHttp
from ..providers.symbols import resolve_many
from ._open_commit import PartitionOutcome, commit_partition

EXIT_OK = 0
EXIT_PROVIDER = 2
EXIT_LAKE = 3
WRITER = "stockbot_io.collect_contest_universe"
KST = ZoneInfo("Asia/Seoul")
MIN_INTERVAL_S = 0.5


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        prog="python -m stockbot_io.jobs.collect_contest_universe",
        description=(
            "실행 금지 — 원천 교체 전: index.krx.co.kr 약관(무단 복제·배포 금지, robots Disallow /). "
            "커밋된 대회 목록(2026-09-21 기준)은 그대로 읽힌다. 다음 원천 = KIS 종목 마스터 지수 편입 표지."
        ),
    )
    p.add_argument("--canonical-root", required=True, help="…/lake/canonical")
    p.add_argument(
        "--symbol-master",
        default=None,
        help="symbol master lake 루트(canonical) — 없으면 id 없이 쓴다",
    )
    p.add_argument("--symbol-provider", default="kis")
    p.add_argument("--contest", default="hantoo_mtb_2026", choices=sorted(CONTESTS))
    p.add_argument("--timeout", type=float, default=30.0)
    add_gc_arguments(p)
    mode = p.add_mutually_exclusive_group(required=True)
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    return p


def check_counts(contest: ContestDefinition, snapshots: Sequence[IndexSnapshot]) -> None:
    """건수 정확 일치 + 지수 사이 중복 0. 위반은 :class:`ProviderError`(아무것도 쓰지 않는다)."""
    seen: dict[str, str] = {}
    for snapshot in snapshots:
        label = snapshot.index.label
        expected = contest.expected[label]
        if len(snapshot.members) != expected:
            raise ProviderError(
                f"{contest.contest_id}: {label} {contest.period} 구성종목 {len(snapshot.members)}개 ≠ 계약 {expected}개"
            )
        for member in snapshot.members:
            if member.code in seen:
                raise ProviderError(
                    f"{contest.contest_id}: 종목코드 {member.code} 가 {seen[member.code]} 와 {label} 둘 다에 있다"
                )
            seen[member.code] = label


def base_close_ns(contest: ContestDefinition) -> int:
    """기준일 15:30 KST — 그날의 종목코드 → 영구 id 판정 시각."""
    moment = datetime(
        contest.base_date.year, contest.base_date.month, contest.base_date.day, 15, 30, tzinfo=KST
    )
    return int(moment.timestamp()) * 1_000_000_000


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    args = build_parser().parse_args(argv)
    contest = CONTESTS[args.contest]
    root = Path(args.canonical_root)
    started = int(now_ns())
    state: dict[str, Any] = {"notes": [], "unresolved": [], "revisions": [], "counts": {}}

    def emit(
        code: int, outcome: PartitionOutcome | None = None, *, error: str | None = None
    ) -> int:
        manifest = JobManifest(
            job_id=f"contest-universe-{contest.contest_id}-{started}-{uuid.uuid4().hex}",
            provider=SOURCE_ID,
            version=PROVIDER_VERSION,
            market="KR",
            timeframe=DATASET,
            date=contest.period,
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
            "contest": contest.contest_id,
            "base_date": contest.period,
            "counts": state["counts"],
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
                print("[collect_contest_universe] job manifest write failed", file=sys.stderr)
                return EXIT_LAKE
            summary["manifest"] = str(path)
        print(json.dumps(summary, ensure_ascii=False, sort_keys=True))
        if error:
            print(f"[collect_contest_universe] {error}", file=sys.stderr)
        return code

    owned = client is None
    http_client = client if client is not None else httpx.Client()
    try:
        try:
            http = PublicHttp(
                http_client, min_interval_s=MIN_INTERVAL_S, sleep=sleep, now_ns=now_ns
            )
            snapshots = [
                fetch_constituents(http, INDEXES[label], contest.base_date, timeout_s=args.timeout)
                for label in contest.expected
            ]
            for snapshot in snapshots:
                state["revisions"].append(snapshot.revision)
                state["counts"][snapshot.index.label] = len(snapshot.members)
            check_counts(contest, snapshots)
            codes = {m.code for s in snapshots for m in s.members}
            found, unresolved = resolve_many(
                args.symbol_master,
                "KR",
                {(code, None) for code in codes},
                provider=args.symbol_provider,
                at_ns=base_close_ns(contest),
            )
            ids = {symbol: instrument for (symbol, _venue), instrument in found.items()}
            state["unresolved"] = unresolved
            if unresolved:
                state["notes"].append(
                    f"영구 id 판정 못 한 코드 {len(unresolved)}개 — 간선은 쓰고 dst_instrument_id 는 null"
                )
            rows = [row for s in snapshots for row in edge_rows(s, ids)]
        except (ProviderError, ValueError, OSError, RuntimeError) as exc:
            return emit(EXIT_PROVIDER, error=f"{type(exc).__name__}: {exc}")

        partition = partition_of(contest)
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
                label="collect_contest_universe",
            )
            if not args.dry_run:
                universe = load_contest_universe(root, contest)
                if universe.codes != codes:
                    raise ContestUniverseError(
                        f"커밋된 목록이 받은 목록과 다르다(차 {len(universe.codes ^ codes)}개)"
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
