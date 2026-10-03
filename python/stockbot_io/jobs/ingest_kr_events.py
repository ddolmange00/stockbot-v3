"""One-shot KIS/DART events ingest (`plan/DAT.md` DAT-24, observe-only): OpenDART DS005 major
reports, KIS/KSD corporate schedules, KIS VI triggers (KR) or KIS overseas rights (US) → lake
``events.v1`` (canonical). The module name predates the US provider; the partition market follows
the provider (``kis_us_rights`` = US).

    python -m stockbot_io.jobs.ingest_kr_events --provider dart_ds005 [--days 3] \\
        --lake-root data/lake/canonical --symbol-master data/lake/canonical [--dry-run | --commit]
    python -m stockbot_io.jobs.ingest_kr_events --provider kis_ksd [--back-days 7 --ahead-days 90] \\
        --lake-root data/lake/canonical --symbol-master data/lake/canonical \\
        --token-cache-dir data/state [--dry-run | --commit]
    python -m stockbot_io.jobs.ingest_kr_events --provider kis_vi [--back-days 7] \
        --lake-root data/lake/canonical --symbol-master data/lake/canonical --token-cache-dir data/state
    python -m stockbot_io.jobs.ingest_kr_events --provider kis_us_rights [--universe <stockbot_universe.v1>] \
        [--back-days 7 --ahead-days 90] --lake-root data/lake/canonical --symbol-master data/lake/canonical \
        --token-cache-dir data/state
    python -m stockbot_io.jobs.ingest_kr_events --provider massive_ca [--back-days 7 --ahead-days 90] \
        [--api-key-env POLYGON_API_KEY] --lake-root data/lake/canonical --symbol-master data/lake/canonical

Default is dry-run (manifest per partition to stdout, nothing written). Exit 0 = success/dry-run
(also a quiet day with no filing), 2 = provider/normalisation failure or nothing resolvable while
there were events (no symbol master, every symbol unresolved), 3 = lake failure.

``events.v1`` keys a row by the symbol-master id (``^KR-[0-9]{9}$``), so ``--commit`` needs
``--symbol-master``; without one the run reports how many events it saw and could not place
(``unresolved_symbols``) and commits nothing. A partition (``market=KR/period=<year of the
availability date>``) is a snapshot: the committed generation is read and merged — the same
payload is a re-observation, a different payload for the same source identity is appended as the
next revision (``supersedes`` = the previous ``event_id``), a DART event whose detail went missing
again is held back (`dart_major_reports.regresses`). Committed rows are never rewritten.

Keys come from the environment variable names only: ``--api-key-env`` (``DART_API_KEY``, only
``DART_*`` names) for dart_ds005, (``POLYGON_API_KEY``, only ``POLYGON_*``/``MASSIVE_*`` names) for
massive_ca, ``KIS_QUOTE_*`` for the kis_* providers. The kis_* providers share the runner's quote key,
so they refuse to run inside the KR or US regular-session window unless ``--allow-market-hours`` and
pace at 0.15 s. massive_ca (DAT-13, US splits/dividends of every ticker in one date window) paces at
the free plan's 5 calls/minute.

``--split-filings`` (dart_ds005) also reads the exchange-filing list (``pblntf_ty=I``) for the stock
split / consolidation decisions DS005 does not carry (``DART_I:주식분할결정`` events, no detail).

The per-partition merge-and-commit (:func:`commit_partition_events`) is shared with the history
backfill (`stockbot_io.jobs.backfill_corporate_actions`).
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import uuid
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta, timezone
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
from ..normalize.events import merge_events
from ..providers import kis_events
from ..providers.base import CallBudget, ProviderError, RawRequest
from ..providers.kis import KisQuoteClient, QuoteCredentials
from ..providers.kis_observe import ZONES, runner_window
from ..providers.kr import dart_major_reports as dart
from ..providers.kr import kis_ksd_schedule as ksd
from ..providers.kr.dart_client import DartClient
from ..providers.us import massive_corporate_actions as massive
from ..universe import US_DEFAULT_UNIVERSE, load_universe

DATASET = "events"
EXIT_OK, EXIT_PROVIDER, EXIT_LAKE = 0, 2, 3
KST = timezone(timedelta(hours=9))
KIS_MIN_INTERVAL_S = 0.15
MAX_CONFLICT_LINES = 50
WRITERS = {
    "dart_ds005": "stockbot_io.dart_ds005",
    "kis_ksd": "stockbot_io.kis_ksd",
    "kis_vi": "stockbot_io.kis_vi",
    "kis_us_rights": "stockbot_io.kis_us_rights",
    "massive_ca": "stockbot_io.massive_ca",
}
MARKETS = {
    "dart_ds005": "KR",
    "kis_ksd": "KR",
    "kis_vi": "KR",
    "kis_us_rights": "US",
    "massive_ca": "US",
}
#: provider -> (default key variable, allowed name prefixes).
KEY_NAMES = {
    "dart_ds005": ("DART_API_KEY", ("DART_",)),
    "massive_ca": ("POLYGON_API_KEY", ("POLYGON_", "MASSIVE_")),
}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--provider", required=True, choices=sorted(WRITERS))
    parser.add_argument(
        "--lake-root", required=True, help="canonical lake 루트(data/lake/canonical)"
    )
    parser.add_argument("--symbol-master", default=None, help="symbol master 가 있는 lake 루트")
    parser.add_argument("--symbol-provider", default="kis")
    parser.add_argument("--days", type=int, default=dart.DEFAULT_DAYS, help="dart_ds005 접수일 창")
    parser.add_argument("--back-days", type=int, default=ksd.DEFAULT_BACK_DAYS)
    parser.add_argument("--ahead-days", type=int, default=ksd.DEFAULT_AHEAD_DAYS)
    parser.add_argument(
        "--only", default=None, help="kis_ksd 종류 일부만(쉼표, 예: dividend,sharehld-meet)"
    )
    parser.add_argument(
        "--api-key-env",
        default=None,
        help="키 환경변수 이름(dart_ds005 = DART_API_KEY, massive_ca = POLYGON_API_KEY 기본)",
    )
    parser.add_argument(
        "--split-filings",
        action="store_true",
        help="dart_ds005: 거래소공시 목록의 주식분할·병합 결정도 사건으로(DAT-13)",
    )
    parser.add_argument("--token-cache-dir", default=None, help="kis_* KIS 토큰 캐시(data/state)")
    parser.add_argument(
        "--universe",
        default=None,
        help="kis_us_rights: stockbot_universe.v1(기본 = 패키지 US 유니버스)",
    )
    parser.add_argument("--max-calls", type=int, default=None, help="세부·쪽 호출 상한")
    parser.add_argument("--allow-market-hours", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    parser.set_defaults(dry_run=True)
    add_gc_arguments(parser)
    return parser


def partition_of(row: dict[str, Any], market: str = "KR") -> str:
    """가용 날짜(날짜만 = ``available_date``, 시각 = UTC 날짜)의 해 — `stock_domain::lake::events_partition`."""
    day = (
        row["available_date"]
        or datetime.fromtimestamp(row["available_at_ns"] / 1_000_000_000, UTC).date().isoformat()
    )
    return stockcore.canonical_partition(DATASET, day, market=market)


def group_by_partition(
    rows: Sequence[dict[str, Any]], market: str
) -> dict[str, list[dict[str, Any]]]:
    groups: dict[str, list[dict[str, Any]]] = {}
    for row in rows:
        groups.setdefault(partition_of(row, market), []).append(row)
    return groups


@dataclass
class PartitionCommit:
    """한 파티션의 병합·커밋 결과. ``generation`` = None 이면 새로 붙일 행이 없었다(재관측뿐)."""

    added: list[dict[str, Any]]
    generation: int | None
    notes: list[str] = field(default_factory=list)


def commit_partition_events(
    lake_root: Path,
    partition: str,
    rows: Sequence[dict[str, Any]],
    *,
    writer_id: str,
    source_revisions: Sequence[str],
    regresses: Callable[[Any, Any], bool] = lambda _old, _new: False,
) -> PartitionCommit:
    """커밋된 generation 을 읽어 병합(첫 수신 · 정정 = 다음 revision)하고 새 행이 있으면 다음 generation 으로 커밋한다.

    실패 = ``ValueError``(행 규칙) · ``RuntimeError``(격리 파일·CAS) · ``OSError`` — 호출자가 lake 실패로 다룬다.
    """
    current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
    existing: list[dict[str, Any]] = []
    committed_revisions: list[str] = []
    if current is not None:
        outcome = stockcore.lake_read_rows(str(lake_root), DATASET, partition)
        if outcome["quarantined"] or outcome["generation"] != current:
            raise RuntimeError("격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다")
        existing = outcome["rows"]
        committed_revisions = outcome["source_revisions"]
    merged = merge_events(existing, rows, regresses=regresses)
    notes = []
    if merged.reobserved:
        notes.append(f"재관측 {merged.reobserved}건 — 같은 payload, 첫 수신 유지")
    if merged.revised:
        notes.append(f"정정 revision {len(merged.revised)}건")
    notes.extend(merged.held[:MAX_CONFLICT_LINES])
    generation = None
    if merged.added:
        result = stockcore.lake_commit_rows(
            str(lake_root),
            DATASET,
            partition,
            merged.snapshot,
            writer_id=writer_id,
            source_revisions=sorted(set(source_revisions) | set(committed_revisions)),
            expected_prev=current or 0,
        )
        generation = int(result["generation"])
    return PartitionCommit(merged.added, generation, notes)


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    environ: dict[str, str] | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    args = build_parser().parse_args(argv)
    env = os.environ if environ is None else environ
    lake_root = Path(args.lake_root)
    if lake_root.name != "canonical" or lake_root.parent.name != "lake":
        print(
            f"[ingest_kr_events] --lake-root 는 …/lake/canonical 여야 한다: {lake_root}",
            file=sys.stderr,
        )
        return EXIT_LAKE
    if not args.dry_run and not args.symbol_master:
        print(
            "[ingest_kr_events] --commit 은 --symbol-master 가 필요하다 — events.v1 은 영구 id 로만 쓴다",
            file=sys.stderr,
        )
        return EXIT_PROVIDER
    key_env = None
    if args.provider in KEY_NAMES:
        default_name, prefixes = KEY_NAMES[args.provider]
        key_env = args.api_key_env or default_name
        if not key_env.startswith(prefixes):
            print(
                f"[ingest_kr_events] --api-key-env 는 {'·'.join(prefixes)} 로 시작해야 한다",
                file=sys.stderr,
            )
            return EXIT_PROVIDER
    if args.provider.startswith("kis_") and not args.token_cache_dir:
        print(
            f"[ingest_kr_events] {args.provider} 는 --token-cache-dir 이 필요하다", file=sys.stderr
        )
        return EXIT_PROVIDER
    if args.max_calls is not None and args.max_calls < 1:
        print("[ingest_kr_events] --max-calls 는 1 이상이어야 한다", file=sys.stderr)
        return EXIT_PROVIDER
    started = now_ns()
    market = MARKETS[args.provider]
    date_iso = datetime.fromtimestamp(started / 1_000_000_000, ZONES[market]).date().isoformat()
    version = {
        "dart_ds005": dart.PROVIDER_VERSION,
        "kis_ksd": ksd.PROVIDER_VERSION,
        "kis_vi": kis_events.PROVIDER_VERSION,
        "kis_us_rights": kis_events.PROVIDER_VERSION,
        "massive_ca": massive.PROVIDER_VERSION,
    }[args.provider]
    rows: list[dict[str, Any]] = []
    skipped: list[str] = []
    unresolved: list[str] = []
    revisions: list[str] = []
    token: dict[str, Any] | None = None
    regresses = dart.regresses if args.provider == "dart_ds005" else (lambda _old, _new: False)

    def emit(code, written, partition="", *, generation=None, gc=None, error=None, notes=None):
        manifest = JobManifest(
            job_id=f"kr-events-{args.provider}-{started}-{uuid.uuid4().hex}",
            provider=args.provider,
            version=version,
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
            source_revisions=sorted(set(revisions)),
            degraded_rows=sum(row["quality"] == "DEGRADED" for row in written),
            id_scheme="canonical",
            unresolved_symbols=unresolved,
            skipped=[*skipped, *(notes or [])],
            gc=gc,
            token=token,
            error=error,
        )
        if args.dry_run:
            print(json.dumps(manifest.to_dict(), ensure_ascii=False, sort_keys=True))
        else:
            try:
                manifest_file = write_manifest(lake_root, manifest)
            except OSError:
                print("[ingest_kr_events] job manifest write failed", file=sys.stderr)
                return EXIT_LAKE
            # manifest= 끝 칸: 예약작업 래퍼가 그 파일을 읽어 행 수·skipped·미판정을 작업 로그에 남긴다.
            print(
                f"[ingest_kr_events] {partition or '-'} rows={len(written)} generation={generation} "
                f"exit={code} manifest={manifest_file}"
            )
        if error:
            print(f"[ingest_kr_events] {error}", file=sys.stderr)
        return code

    owned = client is None
    http_client = client if client is not None else httpx.Client()
    try:
        try:
            if args.provider == "dart_ds005":
                source = dart.DartMajorReportsProvider(
                    DartClient(env.get(key_env or "", ""), http_client, now_ns=now_ns, sleep=sleep),
                    symbol_master=args.symbol_master,
                    symbol_provider=args.symbol_provider,
                    days=args.days,
                    budget=CallBudget(args.max_calls or dart.DEFAULT_MAX_CALLS),
                    now_ns=now_ns,
                    split_filings=args.split_filings,
                )
                report = source.normalize_report(source.fetch(RawRequest("KR", date_iso)))
                if report.unmapped_reports:
                    skipped.append(
                        "DS005 로 맞지 않은 보고서명: "
                        + json.dumps(report.unmapped_reports, ensure_ascii=False, sort_keys=True)
                    )
                if report.no_detail_reports:
                    skipped.append(
                        "DS005 세부 API 없는 보고서명(NOT_AVAILABLE): "
                        + json.dumps(report.no_detail_reports, ensure_ascii=False, sort_keys=True)
                    )
                if report.unresolved_listing:
                    skipped.append(
                        "symbol master 미판정 종목의 DART 법인구분(Y 유가·K 코스닥·N 코넥스·E 기타)·회사명: "
                        + json.dumps(report.unresolved_listing, ensure_ascii=False, sort_keys=True)
                    )
                skipped.append(f"dart_ds005 세부 호출 {source.budget.used}/{source.budget.limit}회")
            elif args.provider == "massive_ca":
                start, end = massive.default_window(
                    date.fromisoformat(date_iso),
                    back_days=args.back_days,
                    ahead_days=args.ahead_days,
                )
                source = massive.MassiveCorporateActionsProvider(
                    massive.MassiveClient(
                        env.get(key_env or "", ""),
                        http_client,
                        budget=CallBudget(args.max_calls or massive.DEFAULT_MAX_CALLS),
                        now_ns=now_ns,
                        sleep=sleep,
                    ),
                    symbol_master=args.symbol_master,
                    symbol_provider=args.symbol_provider,
                    start=start,
                    end=end,
                )
                report = source.normalize_report(source.fetch(RawRequest("US", date_iso)))
                skipped.append(
                    f"massive_ca 호출 {source.budget.used}/{source.budget.limit}회 · 행 "
                    + json.dumps(report.counts, ensure_ascii=False, sort_keys=True)
                )
            elif args.provider in ("kis_vi", "kis_us_rights"):
                window = None if args.allow_market_hours else runner_window(started)
                if window is not None:
                    raise ProviderError(window)
                members: list[tuple[str, str]] = []
                if args.provider == "kis_us_rights":
                    universe = load_universe(args.universe or US_DEFAULT_UNIVERSE)
                    if universe.market != "US":
                        raise ProviderError(f"--universe 가 US 가 아니다: {universe.market}")
                    members = [(m.symbol, m.kis_excd or "") for m in universe.members]
                kis = KisQuoteClient(
                    QuoteCredentials.from_env(environ),
                    http_client,
                    token_cache_dir=Path(args.token_cache_dir),
                    sleep=sleep,
                    min_interval_s=KIS_MIN_INTERVAL_S,
                )
                source = kis_events.KisEventsProvider(
                    args.provider,
                    kis,
                    symbol_master=args.symbol_master,
                    symbol_provider=args.symbol_provider,
                    budget=CallBudget(
                        args.max_calls or kis_events.DEFAULT_MAX_CALLS[args.provider]
                    ),
                    now_ns=now_ns,
                    back_days=args.back_days,
                    ahead_days=args.ahead_days,
                    members=members,
                )
                try:
                    report = source.normalize_report(source.fetch(RawRequest(market, date_iso)))
                finally:
                    token = {"issued": kis.issued_token, "cache_error": kis.cache_error}
                skipped.append(
                    f"{args.provider} 호출 {source.budget.used}/{source.budget.limit}회 · 행 "
                    + json.dumps(report.counts, ensure_ascii=False, sort_keys=True)
                )
            else:
                window = None if args.allow_market_hours else runner_window(started)
                if window is not None:
                    raise ProviderError(window)
                kis = KisQuoteClient(
                    QuoteCredentials.from_env(environ),
                    http_client,
                    token_cache_dir=Path(args.token_cache_dir),
                    sleep=sleep,
                    min_interval_s=KIS_MIN_INTERVAL_S,
                )
                only = (
                    tuple(s.strip() for s in args.only.split(",") if s.strip())
                    if args.only
                    else None
                )
                source = ksd.KsdScheduleProvider(
                    kis,
                    symbol_master=args.symbol_master,
                    symbol_provider=args.symbol_provider,
                    back_days=args.back_days,
                    ahead_days=args.ahead_days,
                    budget=CallBudget(args.max_calls or ksd.DEFAULT_MAX_CALLS),
                    now_ns=now_ns,
                    only=only,
                )
                try:
                    report = source.normalize_report(source.fetch(RawRequest("KR", date_iso)))
                finally:
                    token = {"issued": kis.issued_token, "cache_error": kis.cache_error}
                skipped.append(
                    f"kis_ksd 호출 {source.budget.used}/{source.budget.limit}회 · 종류별 행 "
                    + json.dumps(report.counts, ensure_ascii=False, sort_keys=True)
                )
            rows = report.rows
            skipped.extend(report.skipped)
            unresolved.extend(report.unresolved_symbols)
            revisions.extend(report.source_revisions)
            if not rows and unresolved:
                raise ProviderError(
                    f"사건 {len(unresolved)}건을 영구 id 로 판정하지 못했다 — symbol master 확인"
                )
            groups = group_by_partition(rows, market)
        except (ProviderError, ValueError, OverflowError) as exc:
            # ProviderError 문구 = TR·HTTP·msg_cd·DART status 뿐(키·토큰 없음).
            return emit(EXIT_PROVIDER, [], error=f"{type(exc).__name__}: {exc}")

        if not groups:
            return emit(EXIT_OK, [])
        if args.dry_run:
            return max(emit(EXIT_OK, part, partition) for partition, part in sorted(groups.items()))
        for partition, part in sorted(groups.items()):
            try:
                merged = commit_partition_events(
                    lake_root,
                    partition,
                    part,
                    writer_id=WRITERS[args.provider],
                    source_revisions=revisions,
                    regresses=regresses,
                )
            except (ValueError, RuntimeError, OSError) as exc:
                return emit(
                    EXIT_LAKE,
                    [],
                    partition,
                    error=f"{type(exc).__name__}: {exc} (넣으려던 행 {len(part)})",
                )
            gc_report = (
                run_partition_gc(
                    lake_root,
                    DATASET,
                    partition,
                    label="ingest_kr_events",
                    grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                    now_ns=now_ns(),
                    pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                    pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                    pin_binding_sha256=args.pin_binding_sha256,
                    pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
                )
                if merged.added and not args.no_gc
                else None
            )
            code = emit(
                EXIT_OK,
                merged.added,
                partition,
                generation=merged.generation,
                gc=gc_report,
                notes=merged.notes,
            )
            if code:
                return code
        return EXIT_OK
    finally:
        if owned:
            http_client.close()


if __name__ == "__main__":
    raise SystemExit(main())
