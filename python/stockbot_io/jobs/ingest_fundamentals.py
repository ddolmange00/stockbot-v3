"""One-shot fundamentals ingest: fetch, normalize, snapshot commit, gc, job manifest.

Exit 0: success/dry-run; 2: provider/normalization; 3: lake/storage failure.
Dry-run emits a sibling jobs manifest, but never creates/writes the lake.

A generation is a snapshot, not a delta, so every commit rewrites the whole period and
supersedes the previous generation. gc after a durable commit is what keeps those from piling
up (24h grace by default, ``--gc-grace-hours``, ``--no-gc``). gc requires current ``--pin-evidence`` and an independently trusted
``--pin-binding-sha256``: a replay names old generations, and gc that has not read that list can
delete one out from under it. The report, or the reason it was skipped, goes in the manifest
``gc`` field; neither a skip nor a gc failure flips the exit code.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from collections.abc import Callable, Sequence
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
from ..providers.base import ProviderError, RawRequest
from ..providers.kr.dart_fundamentals import (
    PERIODS,
    DartFundamentalsProvider,
    fact_id,
    logical_key,
)

DATASET = "fundamentals"
EXIT_OK, EXIT_PROVIDER, EXIT_LAKE = 0, 2, 3


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--provider", required=True, choices=["dart"])
    parser.add_argument("--corp-code", required=True)
    parser.add_argument("--bsns-year", required=True)
    parser.add_argument("--reprt-code", required=True, choices=sorted(PERIODS))
    parser.add_argument("--lake-root", required=True)
    parser.add_argument("--symbol-master")
    parser.add_argument("--symbol-provider", default="kis")
    parser.add_argument("--api-key-env", default="DART_API_KEY")
    parser.add_argument("--dry-run", action="store_true")
    add_gc_arguments(parser)
    return parser


def merge_rows(
    existing: list[dict[str, Any]],
    incoming: list[dict[str, Any]],
) -> tuple[list[dict[str, Any]], int]:
    """Keep immutable history; replay carries receipt time, corrections append."""
    merged = list(existing)
    by_key: dict[tuple[Any, ...], list[dict[str, Any]]] = {}
    for row in existing:
        by_key.setdefault(logical_key(row), []).append(row)
    added = 0
    ignored = {"fact_id", "ingested_at_ns", "revision", "supersedes"}
    for source in incoming:
        history = by_key.get(logical_key(source), [])
        same_source = [
            row for row in history if row["source_revision"] == source["source_revision"]
        ]
        if same_source:
            previous = same_source[0]
            if any(previous[key] != value for key, value in source.items() if key not in ignored):
                raise RuntimeError("immutable DART source revision has conflicting content")
            continue
        row = dict(source)
        if history:
            previous = max(history, key=lambda item: item["revision"])
            if row["available_date"] < previous["available_date"]:
                raise RuntimeError("older filing cannot supersede a newer filing")
            row["revision"] = previous["revision"] + 1
            row["supersedes"] = previous["fact_id"]
            row["fact_id"] = fact_id(row)
        merged.append(row)
        by_key.setdefault(logical_key(row), []).append(row)
        added += 1
    merged.sort(
        key=lambda row: (
            row["instrument_id"],
            row["fiscal_end"],
            row["metric_id"],
            row["source_id"],
            row["revision"],
            row["fact_id"],
        )
    )
    return merged, added


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
) -> int:
    args = build_parser().parse_args(argv)
    started = now_ns()
    lake_root = Path(args.lake_root)
    fiscal_end = f"{args.bsns_year}-{PERIODS[args.reprt_code][2]}"
    try:
        partition = stockcore.canonical_partition(DATASET, fiscal_end, market="KR")
    except ValueError:
        print("[ingest_fundamentals] invalid fiscal year", file=sys.stderr)
        return EXIT_PROVIDER
    rows: list[dict[str, Any]] = []
    revisions: list[str] = []
    degraded = 0

    def finish(
        code: int,
        *,
        error: str | None = None,
        generation: int | None = None,
        gc: dict[str, Any] | None = None,
    ) -> int:
        manifest = JobManifest(
            job_id=f"dart-fundamentals-{args.corp_code}-{started}-{os.getpid()}",
            provider="dart",
            version=DartFundamentalsProvider.version,
            market="KR",
            timeframe=PERIODS[args.reprt_code][0],
            date=fiscal_end,
            lake_root=str(lake_root),
            partition=partition,
            rows=len(rows),
            generation=generation,
            committed=generation is not None,
            dry_run=args.dry_run,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=code,
            source_revisions=revisions,
            degraded_rows=degraded,
            id_scheme="canonical",
            gc=gc,
            error=error,
        )
        try:
            path = write_manifest(lake_root, manifest)
        except OSError:
            print("[ingest_fundamentals] job manifest write failed", file=sys.stderr)
            return EXIT_LAKE
        print(
            f"[ingest_fundamentals] rows={len(rows)} generation={generation} exit={code} manifest={path}"
        )
        if error:
            print(f"[ingest_fundamentals] {error}", file=sys.stderr)
        return code

    if not args.symbol_master:
        return finish(EXIT_PROVIDER, error="--symbol-master is required for canonical IDs")
    api_key = os.environ.get(args.api_key_env, "")
    if not api_key:
        return finish(EXIT_PROVIDER, error="API key environment variable is missing or empty")
    owned = client is None
    http_client = client if client is not None else httpx.Client()
    try:
        try:
            provider = DartFundamentalsProvider(
                api_key,
                http_client,
                corp_code=args.corp_code,
                bsns_year=args.bsns_year,
                reprt_code=args.reprt_code,
                symbol_master=args.symbol_master,
                symbol_provider=args.symbol_provider,
                now_ns=now_ns,
            )
            raw = provider.fetch(RawRequest("KR", fiscal_end))
            report = provider.normalize_report(raw)
            rows = report.rows
            degraded = report.degraded_rows
            revisions = sorted({row["source_revision"] for row in rows})
            print(
                "[ingest_fundamentals] "
                + json.dumps(
                    {
                        "unmapped_count": report.unmapped_count,
                        "unmapped_accounts": report.unmapped_accounts,
                        "excluded_ofs_rows": report.excluded_ofs_rows,
                    },
                    ensure_ascii=True,
                ).replace(api_key, "[REDACTED]")
            )
            if not rows:
                raise ProviderError("DART produced no mapped consolidated facts")
        except (ProviderError, ValueError) as exc:
            return finish(EXIT_PROVIDER, error=str(exc).replace(api_key, "[REDACTED]"))
        except RuntimeError:
            return finish(EXIT_LAKE, error="symbol master read failed")
        if args.dry_run:
            return finish(EXIT_OK)
        try:
            current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
            existing: list[dict[str, Any]] = []
            previous_revisions: list[str] = []
            if current is not None:
                outcome = stockcore.lake_read_rows(str(lake_root), DATASET, partition)
                if outcome["quarantined"] or outcome["generation"] != current:
                    raise RuntimeError("quarantined or concurrently changed snapshot")
                existing = outcome["rows"]
                previous_revisions = outcome["source_revisions"]
            snapshot, added = merge_rows(existing, rows)
            revisions = sorted(set(revisions + previous_revisions))
            expected = (current or 0) if added else (current or 1) - 1
            summary = stockcore.lake_commit_rows(
                str(lake_root),
                DATASET,
                partition,
                snapshot,
                writer_id="stockbot_io.dart_fundamentals",
                source_revisions=revisions,
                expected_prev=expected,
            )
        except (ValueError, RuntimeError, OSError) as exc:
            return finish(EXIT_LAKE, error=str(exc).replace(api_key, "[REDACTED]"))
        # Only once the commit is durable: a generation is a snapshot, so the previous one is
        # now unreachable and stays on disk until gc removes it.
        gc_report = (
            None
            if args.no_gc
            else run_partition_gc(
                lake_root,
                DATASET,
                partition,
                label="ingest_fundamentals",
                grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                now_ns=now_ns(),
                pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                pin_binding_sha256=args.pin_binding_sha256,
                pin_authority_db=(
                    Path(args.pin_authority_db) if args.pin_authority_db else None
                ),
            )
        )
        return finish(EXIT_OK, generation=int(summary["generation"]), gc=gc_report)
    finally:
        if owned:
            http_client.close()


if __name__ == "__main__":
    raise SystemExit(main())
