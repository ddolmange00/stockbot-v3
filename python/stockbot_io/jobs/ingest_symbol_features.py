"""One-shot observe-only **instrument-scope** KIS features (`plan/DAT.md` DAT-24, trading weight 0) →
lake ``features`` (``market=<M>/scope=INSTRUMENT/set=<set>/period=<UTC month>``).

    KIS_QUOTE_…=… python -m stockbot_io.jobs.ingest_symbol_features --set kr_est [--set kr_trdvol] \\
        [--set kr_pgm_stk] --universe data/state/kis_sector_master.json [--symbols 005930,000660] \\
        --lake-root data/lake/features --symbol-master data/lake/canonical --token-cache-dir data/state \\
        [--history-sessions 5] [--max-calls 3000] [--dry-run | --commit]
    KIS_QUOTE_…=… python -m stockbot_io.jobs.ingest_symbol_features --set us_rank [--set us_ind] \\
        --lake-root data/lake/features --symbol-master data/lake/canonical --token-cache-dir data/state --commit

Sets and their meaning: `stockbot_io.providers.kis_symbol_observe`. One market per run. Rows are keyed
by the symbol-master id (resolved once, at the run's start, with the venue when the source names
one); a symbol the master cannot resolve gets no row and is listed in the manifest
(``unresolved_symbols``). ``--commit`` therefore needs ``--symbol-master``. Each set is its own
partition family, so a set's commit never rewrites another set's month. Merge = first receipt
stands (same key same value = re-observation, same key other value = conflict line, nothing
rewritten — the binding refuses a commit that drops or changes a committed row).

Exit 0 = success/dry-run, 2 = provider failure or nothing collected/resolvable, 3 = lake failure.
The quote key is shared with the runner: the job refuses to run inside the KR or US regular-session
window unless ``--allow-market-hours`` and paces calls at 0.15 s (≈6.7/s, under the 8/s budget).
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import uuid
from collections.abc import Callable, Sequence
from datetime import datetime, timedelta, timezone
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
from ..providers import kis_symbol_observe as kso
from ..providers.base import CallBudget, ProviderError
from ..providers.kis import KisQuoteClient, QuoteCredentials
from ..providers.kis_observe import ZONES, runner_window
from ..providers.kr.listing_dates import status_symbols, universe_symbols
from ..providers.symbols import resolve_many
from .ingest_market_context import MAX_CONFLICT_LINES, merge_rows

DATASET = "features"
EXIT_OK, EXIT_PROVIDER, EXIT_LAKE = 0, 2, 3
KIS_MIN_INTERVAL_S = 0.15
WRITER_ID = "stockbot_io.ingest_symbol_features"
KST = timezone(timedelta(hours=9))


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "--set",
        dest="sets",
        action="append",
        required=True,
        help=f"묶음(여러 번): {', '.join([*kso.SETS, *kso.SET_GROUPS])}",
    )
    parser.add_argument("--lake-root", required=True, help="…/lake/features")
    parser.add_argument("--symbol-master", default=None, help="symbol master lake 루트(canonical)")
    parser.add_argument("--symbol-provider", default="kis")
    parser.add_argument("--universe", default=None, help="KR 종목마다 묶음: kis_sector_master.json")
    parser.add_argument(
        "--symbols", default=None, help="KR 종목마다 묶음: 쉼표 목록(유니버스 대신)"
    )
    parser.add_argument(
        "--status-dictionary",
        default=None,
        help="kr_status: symbol_dictionary.json — 유니버스 보통주에 더해 러너 유니버스의 KIS 종류"
        "(리츠·인프라/투자회사·외국주·KDR, listing_dates.KR_STATUS_KINDS)도 관측",
    )
    parser.add_argument(
        "--hot-demand",
        action="append",
        default=[],
        help="러너 hot_demand.v1.json(반복) — 보유·주문·준비 후보만(장중 kr_status 갱신)",
    )
    parser.add_argument("--history-sessions", type=int, default=kso.DEFAULT_HISTORY_SESSIONS)
    parser.add_argument("--max-calls", type=int, default=kso.DEFAULT_MAX_CALLS)
    parser.add_argument("--token-cache-dir", required=True)
    parser.add_argument("--allow-market-hours", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    parser.set_defaults(dry_run=True)
    add_gc_arguments(parser)
    return parser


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
    if lake_root.name != "features" or lake_root.parent.name != "lake":
        print(f"[ingest_symbol_features] --lake-root 는 …/lake/features 여야 한다: {lake_root}",
              file=sys.stderr)  # fmt: skip
        return EXIT_LAKE
    try:
        sets = kso.expand_sets(args.sets)
    except ProviderError as exc:
        print(f"[ingest_symbol_features] {exc}", file=sys.stderr)
        return EXIT_PROVIDER
    markets = {kso.SET_MARKET[name] for name in sets}
    if len(markets) != 1:
        print(
            "[ingest_symbol_features] 한 실행 = 한 시장(KR 묶음과 US 묶음을 섞지 않는다)",
            file=sys.stderr,
        )
        return EXIT_PROVIDER
    (market,) = markets
    if not args.dry_run and not args.symbol_master:
        print("[ingest_symbol_features] --commit 은 --symbol-master 가 필요하다", file=sys.stderr)
        return EXIT_PROVIDER
    if args.max_calls < 1 or not 1 <= args.history_sessions <= 250:
        print(
            "[ingest_symbol_features] --max-calls ≥ 1 · --history-sessions 1~250", file=sys.stderr
        )
        return EXIT_PROVIDER
    started = now_ns()
    date_iso = datetime.fromtimestamp(started / 1_000_000_000, ZONES[market]).date().isoformat()
    skipped: list[str] = []
    unresolved: list[str] = []
    revisions: list[str] = []
    token: dict[str, Any] | None = None

    def emit(code, written, partition="", *, generation=None, gc=None, error=None, notes=None):
        manifest = JobManifest(
            job_id=f"symbol-features-{market}-{started}-{uuid.uuid4().hex}",
            provider=kso.PROVIDER_ID,
            version=kso.PROVIDER_VERSION,
            market=market,
            timeframe="+".join(sets),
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
                print("[ingest_symbol_features] job manifest write failed", file=sys.stderr)
                return EXIT_LAKE
            print(
                f"[ingest_symbol_features] {partition or '-'} rows={len(written)} "
                f"generation={generation} exit={code} manifest={manifest_file}"
            )
        if error:
            print(f"[ingest_symbol_features] {error}", file=sys.stderr)
        return code

    owned = client is None
    http_client = client if client is not None else httpx.Client()
    try:
        try:
            per_symbol = [
                name for name in sets if name in kso.KR_SETS
            ]
            symbols: list[str] = []
            if per_symbol:
                if args.hot_demand:
                    from .poll_adverse_disclosures import targets_of

                    documents = [json.loads(Path(p).read_text(encoding="utf-8")) for p in args.hot_demand]
                    symbols = sorted(
                        set(targets_of(documents, market))
                        | {s.strip() for s in (args.symbols or "").split(",") if s.strip()}
                    )
                    if not symbols:
                        return emit(EXIT_OK, [], notes=["hot demand: 보유·주문·준비 후보 0 — 부를 종목 없음"])
                elif args.symbols:
                    symbols = sorted({s.strip() for s in args.symbols.split(",") if s.strip()})
                elif args.universe:
                    symbols = universe_symbols(
                        json.loads(Path(args.universe).read_text(encoding="utf-8"))
                    )
                    if args.status_dictionary and "kr_status" in per_symbol:
                        # kr_status also covers the KIS kinds the runner's universe holds beyond the
                        # ordinary shares (listing_dates.KR_STATUS_KINDS). An unreadable dictionary
                        # leaves the ordinary shares observed and says so — never a guessed list.
                        try:
                            extra = status_symbols(
                                json.loads(Path(args.status_dictionary).read_text(encoding="utf-8"))
                            )
                        except (OSError, ValueError) as exc:
                            extra = []
                            skipped.append(f"kr_status: 종목 사전 읽기 실패 — 보통주만 관측({exc})")
                        if not extra:
                            skipped.append(
                                "kr_status: 종목 사전에 KR 대상 종류가 없다 — 리츠·펀드·외국주·KDR 미관측"
                            )
                        symbols = sorted(set(symbols) | set(extra))
                else:
                    raise ProviderError(
                        f"{', '.join(per_symbol)}: --universe 또는 --symbols 가 필요하다"
                    )
                if not symbols:
                    raise ProviderError("물을 종목이 0")
            window = None if args.allow_market_hours else runner_window(started)
            if window is not None:
                raise ProviderError(window)
            kis = KisQuoteClient(
                QuoteCredentials.from_env(env),
                http_client,
                token_cache_dir=Path(args.token_cache_dir),
                sleep=sleep,
                min_interval_s=KIS_MIN_INTERVAL_S,
            )
            observer = kso.SymbolObserver(
                kis,
                budget=CallBudget(args.max_calls),
                now_ns=now_ns,
                history_sessions=args.history_sessions,
            )
            reports = []
            try:
                for name in sets:
                    report = observer.fetch_set(name, date_iso=date_iso, symbols=symbols)
                    reports.append(report)
                    skipped.extend(report.skipped)
                    revisions.extend(report.revisions)
                    skipped.append(
                        f"{name}: 호출 {report.calls}회 · 관측 {len(report.observations)}"
                    )
            finally:
                token = {"issued": kis.issued_token, "cache_error": kis.cache_error}
            pairs = {(obs.symbol, obs.venue) for r in reports for obs in r.observations}
            resolved, unresolved[:] = resolve_many(
                args.symbol_master, market, pairs, provider=args.symbol_provider, at_ns=started
            )
            groups: dict[str, list[dict[str, Any]]] = {}
            for report in reports:
                rows, reasons = kso.feature_rows(report, resolved)
                skipped.extend(reasons[:MAX_CONFLICT_LINES])
                for row in rows:
                    partition = stockcore.instrument_features_partition(
                        market, report.name, row["ts_ns"]
                    )
                    groups.setdefault(partition, []).append(row)
            if not groups:
                raise ProviderError(
                    "쓸 행 0 — "
                    + ("판정 못 한 종목 " + str(len(unresolved)) + "개" if unresolved else "관측 0")
                )
        except (ProviderError, ValueError, OSError, RuntimeError) as exc:
            return emit(EXIT_PROVIDER, [], error=f"{type(exc).__name__}: {exc}")

        if args.dry_run:
            return max(emit(EXIT_OK, rows, partition) for partition, rows in sorted(groups.items()))
        for partition, rows in sorted(groups.items()):
            try:
                current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
                existing: list[dict[str, Any]] = []
                committed_revisions: list[str] = []
                if current is not None:
                    outcome = stockcore.lake_read_features(str(lake_root), partition)
                    if outcome["quarantined"] or outcome["generation"] != current:
                        raise RuntimeError("격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다")
                    existing = outcome["rows"]
                    committed_revisions = outcome["source_revisions"]
                snapshot, added, reobserved, conflicts = merge_rows(existing, rows)
                # 종목 범위: instrument_id 먼저 — row-group 통계로 종목 조회가 걸러지게.
                snapshot.sort(key=lambda r: (r["instrument_id"], r["feature_id"], int(r["ts_ns"])))
                notes = []
                if reobserved:
                    notes.append(f"재관측 {reobserved}행 — 같은 값, 첫 수신 유지")
                notes.extend(conflicts[:MAX_CONFLICT_LINES])
                if len(conflicts) > MAX_CONFLICT_LINES:
                    notes.append(f"충돌 {len(conflicts) - MAX_CONFLICT_LINES}행 더 — 첫 수신 유지")
                generation = None
                if added:
                    set_name = partition.split("/set=")[1].split("/")[0]
                    lineage = {r for r in revisions if r.split(":")[1] in _trs_of(set_name)}
                    result = stockcore.lake_commit_features(
                        str(lake_root),
                        partition,
                        snapshot,
                        writer_id=WRITER_ID,
                        source_revisions=sorted(lineage | set(committed_revisions)),
                        expected_prev=current or 0,
                    )
                    generation = int(result["generation"])
            except (ValueError, RuntimeError, OSError) as exc:
                return emit(EXIT_LAKE, [], partition,
                            error=f"{type(exc).__name__}: {exc} (넣으려던 행 {len(rows)})")  # fmt: skip
            gc_report = (
                run_partition_gc(
                    lake_root,
                    DATASET,
                    partition,
                    label="ingest_symbol_features",
                    grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                    now_ns=now_ns(),
                    pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                    pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                    pin_binding_sha256=args.pin_binding_sha256,
                    pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
                )
                if added and not args.no_gc
                else None
            )
            code = emit(EXIT_OK, added, partition, generation=generation, gc=gc_report, notes=notes)
            if code:
                return code
        return EXIT_OK
    finally:
        if owned:
            http_client.close()


def _trs_of(set_name: str) -> set[str]:
    """한 묶음의 행을 만든 TR — 파티션 계보에는 그 묶음의 응답만 싣는다."""
    if set_name in kso.RANKINGS:
        return {kso.RANKINGS[set_name][1]}
    return {
        "kr_est": {kso.EST[1]},
        **{name: {tr_id} for name, (_path, tr_id) in kso.HISTORY_SETS.items()},
        "kr_status": {kso.STATUS[1]},
        "us_ind": {kso.IND_LIST[1], kso.IND_MEMBERS[1]},
    }[set_name]


if __name__ == "__main__":
    raise SystemExit(main())
