"""One-shot SEC events ingest. Default dry-run writes nothing; --commit persists.

Exit 0: success/dry-run; 2: provider/normalization; 3: lake/storage failure.
Dry-run manifests are emitted to stdout; commit manifests use the sibling jobs directory.
--since filters filingDate inclusively. Only submissions.filings.recent is fetched.

A generation is a snapshot, not a delta, so a commit supersedes the previous generation of that
partition. gc after a durable commit is what keeps those from piling up (24h grace by default,
``--gc-grace-hours``, ``--no-gc``). gc requires current ``--pin-evidence`` and an independently trusted ``--pin-binding-sha256``: a replay
names old generations, and gc that has not read that list can delete one out from under it. The
report, or the reason it was skipped, goes in the manifest ``gc`` field; neither a skip nor a gc
failure flips the exit code. Dry-run runs no gc.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import uuid
from collections.abc import Callable, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import httpx
import stockcore

from .. import events_layout
from ..manifest import (
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from ..providers.base import ProviderError, RawRequest
from ..providers.us.sec_events import NormalizedEvents, SecEventsProvider

DATASET = "events"
EXIT_OK, EXIT_PROVIDER, EXIT_LAKE = 0, 2, 3


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--provider", required=True, choices=["sec"])
    parser.add_argument("--cik", required=True)
    parser.add_argument("--lake-root", required=True)
    parser.add_argument("--symbol-master")
    parser.add_argument("--user-agent-env", default="SEC_USER_AGENT")
    parser.add_argument("--since")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    parser.set_defaults(dry_run=True)
    add_gc_arguments(parser)
    return parser


def merge_rows(existing: list[dict[str, Any]], incoming: list[dict[str, Any]]):
    """Replay preserves the first receipt; conflicting immutable events are refused."""

    def key(row):
        return row["source_id"], row["source_event_id"], row["event_kind"]

    merged = list(existing)
    known = {key(row): row for row in existing}
    added = 0
    for row in incoming:
        previous = known.get(key(row))
        if previous is not None:
            if any(
                previous[name] != value for name, value in row.items() if name != "ingested_at_ns"
            ):
                raise RuntimeError("immutable SEC event identity has conflicting content")
            continue
        merged.append(row)
        known[key(row)] = row
        added += 1
    merged.sort(key=lambda row: (row["available_at_ns"], *key(row)))
    return merged, added


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
) -> int:
    args = build_parser().parse_args(argv)
    started = now_ns()
    today = datetime.fromtimestamp(started // 1_000_000_000, UTC).date().isoformat()
    lake_root = Path(args.lake_root)
    report = NormalizedEvents()
    secret = os.environ.get(args.user_agent_env, "")

    def emit(code, rows, partition="", *, generation=None, gc=None, error=None):
        manifest = JobManifest(
            job_id=f"sec-events-{started}-{uuid.uuid4().hex}",
            provider="sec",
            version=SecEventsProvider.version,
            market=rows[0]["instrument_id"].split("-", 1)[0] if rows else "US",
            timeframe="event",
            date=args.since or today,
            lake_root=str(lake_root),
            partition=partition,
            rows=len(rows),
            generation=generation,
            committed=generation is not None,
            dry_run=args.dry_run,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=code,
            source_revisions=report.source_revisions,
            degraded_rows=sum(row["quality"] == "DEGRADED" for row in rows),
            id_scheme="canonical",
            unresolved_symbols=report.unresolved_symbols,
            gc=gc,
            error=error,
        )
        if args.dry_run:
            rendered = json.dumps(manifest.to_dict(), sort_keys=True)
            print(rendered.replace(secret, "[REDACTED]") if secret else rendered)
        else:
            try:
                write_manifest(lake_root, manifest)
            except OSError:
                print("[ingest_events] job manifest write failed", file=sys.stderr)
                return EXIT_LAKE
            print(f"[ingest_events] rows={len(rows)} generation={generation} exit={code}")
        if error:
            print(f"[ingest_events] {error}", file=sys.stderr)
        return code

    try:
        # 원천을 부르기 전에 — 옛 배치(market/period)가 이관되지 않았으면 새 배치 병합이 틀린다(DAT-24c).
        events_layout.require_migrated(lake_root)
    except (events_layout.LayoutPending, OSError, ValueError) as exc:
        return emit(EXIT_LAKE, [], error=str(exc))
    owned = client is None
    http_client = client if client is not None else httpx.Client()
    try:
        try:
            provider = SecEventsProvider(
                http_client,
                cik=args.cik,
                symbol_master=args.symbol_master,
                user_agent_env=args.user_agent_env,
                since=args.since,
                now_ns=now_ns,
            )
            report = provider.normalize_report(provider.fetch(RawRequest("US", today)))
            summary = json.dumps(
                {
                    "unmapped_count": report.unmapped_count,
                    "unmapped_forms": report.unmapped_forms,
                    "unresolved_rows": report.unresolved_rows,
                    "unresolved_symbols": report.unresolved_symbols,
                    "excluded_since_rows": report.excluded_since_rows,
                    "linked_amendments": report.linked_amendments,
                },
                sort_keys=True,
            )
            print(summary.replace(secret, "[REDACTED]") if secret else summary)
            if not report.rows:
                raise ProviderError("SEC produced no mapped, resolved events")
            groups: dict[str, list[dict[str, Any]]] = {}
            for row in report.rows:
                # 시장 · 원천 계열 · 가용 날짜의 해(DAT-24c, `stock_domain::lake::events_partition`).
                groups.setdefault(events_layout.partition_of(row), []).append(row)
        except (ProviderError, ValueError):
            # Do not expose transport/provider/ledger strings containing contact information.
            return emit(
                EXIT_PROVIDER,
                [],
                error="SEC fetch/normalization failed; check input and User-Agent environment",
            )
        except (RuntimeError, OSError):
            return emit(EXIT_LAKE, [], error="SEC symbol master read failed")
        if args.dry_run:
            codes = [emit(EXIT_OK, rows, partition) for partition, rows in sorted(groups.items())]
            return max(codes)
        # Do not write earlier partitions before discovering the known contract conflict.
        if report.linked_amendments:
            return emit(
                EXIT_LAKE,
                report.rows,
                error="PARTIAL: Rust rejects revision=0 with supersedes; linked SEC amendments cannot be committed",
            )
        for partition, rows in sorted(groups.items()):
            try:
                current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
                existing = []
                revisions = report.source_revisions
                if current is not None:
                    outcome = stockcore.lake_read_rows(str(lake_root), DATASET, partition)
                    if outcome["quarantined"] or outcome["generation"] != current:
                        raise RuntimeError("quarantined or concurrently changed snapshot")
                    existing = outcome["rows"]
                    revisions = sorted(set(revisions + outcome["source_revisions"]))
                snapshot, added = merge_rows(existing, rows)
                if added:
                    result = stockcore.lake_commit_rows(
                        str(lake_root),
                        DATASET,
                        partition,
                        snapshot,
                        writer_id="stockbot_io.sec_events",
                        source_revisions=revisions,
                        expected_prev=current or 0,
                    )
                    current = int(result["generation"])
            except (ValueError, RuntimeError, OSError):
                return emit(EXIT_LAKE, rows, partition, error="SEC lake commit/read failed")
            # Only once the commit is durable, and outside the try: gc cannot fail this run.
            # Without a commit nothing was superseded, so there is nothing for gc to reach.
            gc_report = (
                run_partition_gc(
                    lake_root,
                    DATASET,
                    partition,
                    label="ingest_events",
                    grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                    now_ns=now_ns(),
                    pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                    pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                    pin_binding_sha256=args.pin_binding_sha256,
                    pin_authority_db=(
                        Path(args.pin_authority_db) if args.pin_authority_db else None
                    ),
                )
                if added and not args.no_gc
                else None
            )
            code = emit(EXIT_OK, rows, partition, generation=current, gc=gc_report)
            if code:
                return code
        return EXIT_OK
    finally:
        if owned:
            http_client.close()


if __name__ == "__main__":
    raise SystemExit(main())
