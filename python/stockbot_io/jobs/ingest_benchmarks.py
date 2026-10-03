"""one-shot 기준지수 일봉 job — 한 시장 기준지수의 최근 N 거래일(이력 채움·매일 갱신 겸용).

    .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_benchmarks --market KR|US --to YYYY-MM-DD \\
        --lake-root data/lake/canonical --token-cache-dir data/state [--history-sessions N] \\
        [--benchmarks FILE] [--dry-run] [gc 인자]

기준지수 = `universe/benchmarks.v1.json`(KR ``KOSPI`` = KIS 업종 0001, US ``SPY`` = KIS 해외 AMS). 시장 방향
게이트(`BENCHMARK.MA50_MA200`)가 그 `instrument_id` 의 완료 `D1` 봉 200개 이상을 lake `bars`
(`market=<M>/tf=D1`)에서 읽는다. 기준지수는 맥락이지 유니버스가 아니다 — 이 job 은 그 목록의 종목만 받는다.

`--to` = 마감된 거래일(그 시장 현지 날짜). 마감 전이면 호출 없이 종료코드 2. `--history-sessions N`(기본 5,
상한 1,000) = `--to` 이하 최근 N 거래일 — 처음 한 번은 260 정도로 이력을 채우고, 매일은 작은 N 으로 새
거래일과 정정을 받는다. 행은 월 파티션마다 `ingest_bars.snapshot_for_commit` 규칙(누적 스냅샷 · 같은 원천의
다른 값 = revision + 1 · 다른 원천의 다른 값 = 거부 · 새 행·표지 없으면 커밋 안 함)으로 커밋하고, 날짜마다
``coverage:D1:<date>:<source>:LISTED:1:<sha16>`` 표지가 같은 커밋에 들어간다. job manifest 는 커밋한
파티션마다 하나(`ingest_job.v1`).

종료코드: 0 성공·재관측 · 2 provider(자격·HTTP·응답 형식·0행·마감 전) · 3 lake(충돌·CAS·I/O).
자격 = `KIS_QUOTE_*`(시세 전용)만, 환경변수 이름으로.
"""

from __future__ import annotations

import argparse
import os
import sys
import time
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path
from typing import Any

import httpx
import stockcore

from ..manifest import (
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from ..normalize.bars import BarConflictError, coverage_marker, listed_scope
from ..normalize.sessions import session_close_on_or_before_ns
from ..providers.base import ProviderError
from ..providers.kis import KisQuoteClient, QuoteCredentials
from ..providers.kis_benchmark_daily import (
    MAX_HISTORY_SESSIONS,
    PROVIDER_VERSION,
    KisBenchmarkDailyProvider,
)
from ..universe import DEFAULT_BENCHMARKS, UniverseError, load_benchmarks
from .ingest_bars import (
    DATASET,
    EXIT_LAKE,
    EXIT_OK,
    EXIT_PROVIDER,
    ID_SCHEME_MARKER_PREFIX,
    ID_SCHEME_RAW,
    bars_partition,
    snapshot_for_commit,
)

TIMEFRAME = "D1"
DEFAULT_HISTORY_SESSIONS = 5
WRITER_ID = "stockbot_io.benchmark_daily"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="python -m stockbot_io.jobs.ingest_benchmarks",
        description="시장 기준지수 일봉(최근 N 거래일) → canonical lake bars",
    )
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--to", required=True, help="마감된 거래일 YYYY-MM-DD(그 시장 현지 날짜)")
    parser.add_argument("--lake-root", required=True)
    parser.add_argument(
        "--token-cache-dir", required=True, help="KIS 토큰 캐시(레거시와 같은 파일)"
    )
    parser.add_argument(
        "--history-sessions",
        type=int,
        default=DEFAULT_HISTORY_SESSIONS,
        help=f"--to 이하 최근 거래일 수(기본 {DEFAULT_HISTORY_SESSIONS}, 상한 {MAX_HISTORY_SESSIONS})",
    )
    parser.add_argument("--benchmarks", default=None, help="기준지수 목록(생략 = 커밋된 기본)")
    parser.add_argument("--dry-run", action="store_true")
    add_gc_arguments(parser)
    return parser


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    environ: Mapping[str, str] | None = None,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    args = build_parser().parse_args(argv)
    env = os.environ if environ is None else environ
    started = now_ns()
    lake_root = Path(args.lake_root)
    try:
        benchmark = load_benchmarks(
            Path(args.benchmarks) if args.benchmarks else DEFAULT_BENCHMARKS
        )[args.market]
    except (OSError, UniverseError, KeyError) as exc:
        print(f"[ingest_benchmarks] 기준지수 목록: {type(exc).__name__}: {exc}", file=sys.stderr)
        return EXIT_PROVIDER
    try:
        to_partition = bars_partition(args.market, TIMEFRAME, args.to)
    except ValueError as exc:
        print(f"[ingest_benchmarks] --to {args.to}: {exc}", file=sys.stderr)
        return EXIT_PROVIDER
    token: dict[str, Any] | None = None

    def finish(
        *,
        exit_code: int,
        partition: str,
        date_iso: str,
        rows: int = 0,
        generation: int | None = None,
        committed: bool = False,
        source_revisions: list[str] | None = None,
        carried: int = 0,
        revised: list[str] | None = None,
        skipped: list[str] | None = None,
        gc: dict[str, Any] | None = None,
        error: str | None = None,
    ) -> int:
        job_id = (
            f"benchmark-{args.market}-{benchmark.instrument_id}-{date_iso}-{started}-{os.getpid()}"
        )
        manifest = JobManifest(
            job_id=job_id,
            provider=f"benchmark:{benchmark.source}",
            version=PROVIDER_VERSION,
            market=args.market,
            timeframe=TIMEFRAME,
            date=date_iso,
            lake_root=str(lake_root),
            partition=partition,
            rows=rows,
            generation=generation,
            committed=committed,
            dry_run=bool(args.dry_run),
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=exit_code,
            source_revisions=source_revisions or [],
            carried_pit_rows=carried,
            id_scheme=ID_SCHEME_RAW,
            revised_bars=revised or [],
            skipped=skipped or [],
            gc=gc,
            token=token,
            error=error,
        )
        path = write_manifest(lake_root, manifest)
        stream = sys.stdout if exit_code == EXIT_OK else sys.stderr
        print(
            f"[ingest_benchmarks] {benchmark.instrument_id} {partition} rows={rows} "
            f"generation={generation} committed={committed} exit={exit_code} manifest={path}",
            file=stream,
        )
        if error:
            print(f"[ingest_benchmarks] {error}", file=sys.stderr)
        return exit_code

    def fail(code: int, error: str) -> int:
        return finish(exit_code=code, partition=to_partition, date_iso=args.to, error=error)

    if not 1 <= args.history_sessions <= MAX_HISTORY_SESSIONS:
        return fail(EXIT_PROVIDER, f"--history-sessions 는 1..{MAX_HISTORY_SESSIONS} 이다")
    try:
        close_ns = session_close_on_or_before_ns(args.market, args.to)
    except ValueError as exc:
        return fail(EXIT_PROVIDER, f"session calendar: {exc}")
    if started < close_ns:
        return fail(
            EXIT_PROVIDER,
            f"{args.to} {args.market} 정규장이 아직 끝나지 않았다 — 확정되지 않은 일봉은 받지 않는다",
        )

    owns_client = client is None
    http_client = client if client is not None else httpx.Client()
    try:
        try:
            kis = KisQuoteClient(
                QuoteCredentials.from_env(env),
                http_client,
                token_cache_dir=Path(args.token_cache_dir),
                sleep=sleep,
            )
        except ProviderError as exc:
            return fail(EXIT_PROVIDER, f"ProviderError: {exc}")
        provider = KisBenchmarkDailyProvider(kis, benchmark, now_ns=now_ns)
        try:
            raw = provider.fetch_history(args.to, args.history_sessions)
            history = provider.normalize_history(raw, args.history_sessions)
        except (ProviderError, ValueError) as exc:
            token = {"issued": kis.issued_token, "cache_error": kis.cache_error}
            return fail(EXIT_PROVIDER, f"{type(exc).__name__}: {exc}")
        token = {"issued": kis.issued_token, "cache_error": kis.cache_error}
        if not history.rows:
            return fail(EXIT_PROVIDER, f"{benchmark.instrument_id} {args.to} 이하 행 0개")

        scope = listed_scope([benchmark.instrument_id])
        id_marker = f"{ID_SCHEME_MARKER_PREFIX}{ID_SCHEME_RAW}"
        by_partition: dict[str, list[dict[str, Any]]] = {}
        dates: dict[str, list[str]] = {}
        for row, date_iso in zip(history.rows, sorted(history.lineage), strict=True):
            partition = bars_partition(args.market, TIMEFRAME, date_iso)
            by_partition.setdefault(partition, []).append(row)
            dates.setdefault(partition, []).append(date_iso)
        skipped_zero = [f"휴장일 채움(전부 0) 건너뜀: {day}" for day in history.skipped_zero_days]

        worst = EXIT_OK
        for partition in sorted(by_partition):
            rows = by_partition[partition]
            days = dates[partition]
            lineage = sorted({id_marker, *(history.lineage[day] for day in days)})
            markers = [coverage_marker(TIMEFRAME, day, benchmark.source, scope) for day in days]
            common: dict[str, Any] = {
                "partition": partition,
                "date_iso": days[-1],
                "rows": len(rows),
                "source_revisions": lineage,
            }
            if args.dry_run:
                finish(exit_code=EXIT_OK, skipped=skipped_zero, **common)
                continue
            try:
                current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
                snapshot = snapshot_for_commit(
                    lake_root,
                    args.market,
                    TIMEFRAME,
                    days[-1],
                    rows,
                    lineage,
                    current,
                    id_scheme=ID_SCHEME_RAW,
                    extra_markers=markers,
                )
            except BarConflictError as exc:
                worst = EXIT_LAKE
                finish(exit_code=EXIT_LAKE, error=f"커밋된 세대와 충돌: {exc}", **common)
                continue
            except (ValueError, RuntimeError) as exc:
                worst = EXIT_LAKE
                finish(exit_code=EXIT_LAKE, error=f"lake 거부: {exc}", **common)
                continue
            if snapshot.expected_prev is None:
                finish(
                    exit_code=EXIT_OK,
                    generation=current,
                    carried=snapshot.carried_pit_rows,
                    skipped=["재관측: 새 행·새 표지가 없다 — 커밋하지 않는다", *skipped_zero],
                    **common,
                )
                continue
            try:
                summary = stockcore.lake_commit_bars(
                    str(lake_root),
                    args.market,
                    TIMEFRAME,
                    days[-1],
                    snapshot.rows,
                    writer_id=WRITER_ID,
                    source_revisions=snapshot.source_revisions,
                    expected_prev=snapshot.expected_prev,
                )
            except (ValueError, RuntimeError) as exc:
                worst = EXIT_LAKE
                finish(exit_code=EXIT_LAKE, error=f"lake 거부: {exc}", **common)
                continue
            gc_report = (
                None
                if args.no_gc
                else run_partition_gc(
                    lake_root,
                    DATASET,
                    partition,
                    label="ingest_benchmarks",
                    grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                    now_ns=now_ns(),
                    pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                    pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                    pin_binding_sha256=args.pin_binding_sha256,
                    pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
                )
            )
            finish(
                exit_code=EXIT_OK,
                generation=int(summary["generation"]),
                committed=True,
                carried=snapshot.carried_pit_rows,
                revised=snapshot.revised,
                skipped=skipped_zero,
                gc=gc_report,
                **common,
            )
        return worst
    finally:
        if owns_client:
            http_client.close()


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    raise SystemExit(main())
