#!/usr/bin/env python3
"""Company analysis refresh — one market, one bounded batch (replaces the worker's analysis drain).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\company_analysis.py
        --market KR|US [--limit 8] [--max-age-hours 20] [--env-file env\\trade.env]

``stock-surface`` shows the instrument's stored analysis (the analysis lake, ``analysis_deep.v1`` —
``CompanyAnalysisStore``) on the instrument page (``/api/v1/instrument``). Until the cutover almost all of them were produced for candidates the
legacy runner nominated (analysis-job actors ``shadow_premarket`` KR and ``us_shadow_plan`` US —
4,537 of 4,678 jobs on 2026-09-27); both nominations are legacy decision paths and stop with the
runner, and the worker that drained the queue stops at cutover. One run of this job:

1. drains the market's pending desk requests (``data/state/analysis_jobs``, any actor — the owner's
   desk requests, the Toss poller's holdings), oldest first;
2. then refreshes the names the desk shows for that market whose stored analysis is missing or
   older than ``--max-age-hours`` (its ``pit_cutoff``): the active watchlist, then the latest
   unexpired scan-candidate file of the market, in the producer's order. Each gets one
   deterministic request per market trading date (``data-analyze-<m>-<symbol>-<yyyymmdd>``,
   actor ``data_jobs``), so a re-run the same day never repeats a success or retries a failure.

3. with ``--sec-refill-before DATE`` (US), then re-runs stored analyses whose financials are not SEC
   companyfacts (``non_sec_fundamentals_symbols`` — the names the padded-``cik`` parser defect left
   on Finnhub ratios) that were produced before DATE, oldest first, under the same per-day
   request ids.

``--completed-daily-reprocess`` is a separate network-free mode: append retrospective corrections
of legacy research from immutable pinned bars, retain parents, archive completed children without
moving chart pointers, and label unavailable historical benchmarks. Matching scores need a later
regeneration. ``--technicals-refill`` only fills null technicals of completed-basis analyses;
legacy raw-basis documents are refused. Neither mode invokes an analysis runner or needs KIS/DART
credentials; ``--limit`` does not apply and ``--dry-run`` previews without publishing research.

At most ``--limit`` analyses run per call. Each one is ``scripts/analyze_stock.py``'s own
``run_job_once`` (DART + the account-less ``KIS_QUOTE_*`` client, US: the KIS overseas quote TRs
and SEC/Finnhub) — the same producer, called without ``TraderEnvGuard`` (the S8-H fence refuses it
after the cutover) and with the producer view of the settings. The surface projection of the job
states is left to ``surface_refresh``.

Not covered (a gap to close in the runtime, not here): the Rust runner's own candidates
(``candidate_record``) are not a population yet — no producer-readable export of them exists.

Exit: 0 = every run succeeded or nothing was due · 1 = the ``KIS_QUOTE_*`` split is missing ·
2 = at least one analysis failed (its job carries the reason) · 5 = fenced.
"""
from __future__ import annotations

import argparse
import importlib.util
import re
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_PROVIDER,
    EXIT_USAGE,
    REPO,
    JobLog,
    add_common_arguments,
    enter_cwd,
    producer_settings,
    run_job,
)

JOB = "company_analysis"
ACTOR = "data_jobs"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--limit", type=int, default=8, help="analyses per run (default 8)")
    parser.add_argument(
        "--max-age-hours",
        type=float,
        default=20.0,
        help="an analysis whose pit_cutoff is older than this is refreshed (default 20)",
    )
    parser.add_argument("--no-drain", action="store_true", help="skip pending desk requests")
    parser.add_argument(
        "--sec-refill-before",
        default=None,
        metavar="YYYY-MM-DD",
        help=(
            "US: after the desk names, re-run stored analyses produced before this UTC date whose "
            "financials are not the SEC companyfacts canon (Finnhub fallback or none), oldest first, "
            "within --limit. Give the date the SEC cik fix was deployed: an analysis produced after "
            "it that is still not SEC is a real gap (foreign filer, IFRS, no 10-K), not a re-run"
        ),
    )
    parser.add_argument(
        "--technicals-refill",
        action="store_true",
        help=(
            "only derive the missing technicals of stored analyses from their pinned bar revision "
            "and save new revisions (no network, no analysis run, --limit ignored)"
        ),
    )
    parser.add_argument(
        "--completed-daily-reprocess", action="store_true",
        help="only append retrospective completed-daily research corrections (no network, originals retained)",
    )
    parser.add_argument(
        "--sec-context-restore", action="store_true",
        help="US only: restore missing dimension periods from pinned local SEC bytes into research-only children with exact-parent CAS",
    )
    parser.add_argument("--sec-context-symbol", action="append", default=None,
                        help="with --sec-context-restore: only this US symbol (repeatable)")
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="with refill/reprocess/SEC context restoration: preview without writing",
    )
    return parser


def load_analyze_stock():
    name = "analyze_stock_for_data_jobs"
    loaded = sys.modules.get(name)
    if loaded is not None:
        return loaded
    spec = importlib.util.spec_from_file_location(name, REPO / "scripts" / "analyze_stock.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


def request_id_for(market: str, symbol: str, trading_date: str) -> str:
    safe = re.sub(r"[^A-Za-z0-9_-]", "_", symbol)
    return f"data-analyze-{market.lower()}-{safe}-{trading_date.replace('-', '')}"[:128]


def _parse_iso(value: object) -> datetime | None:
    if not isinstance(value, str) or not value:
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    return parsed if parsed.tzinfo is not None else None


def analysis_is_fresh(observe_dir: Path, market: str, symbol: str, *, now: datetime,
                      max_age: timedelta) -> bool:
    """The stored analysis exists, parses as JSON and its ``pit_cutoff`` is within ``max_age``."""
    import json

    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from stockbot.shared.contracts.company_analysis import CompanyAnalysisContractError

    try:
        text = CompanyAnalysisStore(observe_dir).load_text(market, symbol)
        raw = json.loads(text) if text is not None else None
    except (CompanyAnalysisContractError, ValueError):
        raw = None
    if not isinstance(raw, dict):
        return False  # missing or unreadable: refresh it
    cutoff = _parse_iso(raw.get("pit_cutoff"))
    return cutoff is not None and now - cutoff <= max_age


#: The fundamentals evidence source of an analysis whose financials came from SEC companyfacts.
SEC_FUNDAMENTALS_SOURCE = "sec_edgar_companyfacts"


def non_sec_fundamentals_symbols(observe_dir: Path, market: str, before: str) -> list[str]:
    """Stored analyses of ``market`` produced before ``before`` (UTC ``YYYY-MM-DD``) whose
    fundamentals section is not SEC companyfacts, oldest ``pit_cutoff`` first (read only).

    Until 2026-09-27 the SEC parser refused a ``cik`` SEC sends as a zero-padded string, so those
    companies fell back to Finnhub ratios and the desk showed no revenue / operating income / net
    income. A stored analysis keeps its old financials until it is produced again; this names them.
    """
    import json

    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore

    found: list[tuple[str, str]] = []
    for symbol, text in CompanyAnalysisStore(observe_dir).texts(market):
        try:
            raw = json.loads(text)
        except ValueError:
            continue
        if not isinstance(raw, dict):
            continue
        sections = (raw.get("evidence") or {}).get("sections") or []
        sources = {
            section.get("source")
            for section in sections
            if isinstance(section, dict) and section.get("section") == "fundamentals"
        }
        if SEC_FUNDAMENTALS_SOURCE in sources:
            continue
        cutoff = _parse_iso(raw.get("pit_cutoff"))
        if cutoff is not None and cutoff.astimezone(UTC).date().isoformat() >= before:
            continue  # produced by the fixed parser: a remaining gap is real, not a re-run
        found.append((str(raw.get("pit_cutoff") or ""), symbol))
    return [symbol for _cutoff, symbol in sorted(found)]


def watchlist_symbols(settings: Any, market: str) -> list[str]:
    """Active watchlist symbols of one market, in the store's order (read only)."""
    from stockbot.shared.paths import resolve_desk_state_dir, watchlist_path
    from stockbot.shared.us_paths import US_DATA_STATE_DIR
    from stockbot.shared.watchlist import WatchlistCurationStore

    if market == "KR":
        state_dir = resolve_desk_state_dir(settings)
    else:
        state_dir = Path(
            settings.get("US_DASHBOARD_STATE_DIR")
            or settings.get("US_DATA_STATE_DIR")
            or US_DATA_STATE_DIR
        )
    records = WatchlistCurationStore(watchlist_path(state_dir)).load()
    return [record.symbol for record in records.values() if record.active]


def candidate_symbols(settings: Any, market: str, *, now: datetime) -> tuple[list[str], str | None]:
    """Symbols of the newest unexpired candidate file of the market (file order) and its name."""
    from stockbot.shared.contracts.candidate_schema import (
        CandidateSchemaError,
        parse_candidate_file,
    )
    from stockbot.shared.paths import candidates_dir, resolve_observe_dir
    from stockbot.shared.us_paths import US_DATA_OBSERVE_DIR
    from stockbot.shared.utils.atomic_json import read_json_or_none
    from stockbot.shared.utils.time_utils import is_expired

    if market == "KR":
        folder = candidates_dir(resolve_observe_dir(settings))
    else:
        folder = (
            Path(settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR)
            / "candidates"
        )
    files = sorted(
        folder.glob(f"{market}_*.json"), key=lambda path: path.stat().st_mtime, reverse=True
    )
    for path in files:
        try:
            parsed = parse_candidate_file(read_json_or_none(path))
        except (OSError, ValueError, TypeError, CandidateSchemaError):
            continue
        if parsed.market != market or is_expired(parsed.expires_at, now):
            continue
        return [str(item.symbol) for item in parsed.candidates], path.name
    return [], None


def main(argv: list[str] | None = None, *, now: datetime | None = None, runner=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    market = args.market

    from stockbot.analysis.analyze_symbol_jobs import (
        AnalyzeSymbolJobError,
        AnalyzeSymbolJobStatus,
        AnalyzeSymbolJobStore,
        normalize_analysis_symbol,
        submit_analyze_symbol,
    )
    from stockbot.shared.paths import resolve_observe_dir, resolve_state_dir
    from stockbot.shared.utils.time_utils import market_trading_date

    settings, missing = producer_settings(args.env_file)
    state_dir = resolve_state_dir(settings)
    observe_dir = resolve_observe_dir(settings)

    if sum((args.technicals_refill, args.completed_daily_reprocess, args.sec_context_restore)) > 1:
        return EXIT_USAGE
    if args.sec_context_restore:
        if market != "US":
            return EXIT_USAGE
        from stockbot.analysis.restore_sec_dimension_contexts import (
            restore_stored_sec_dimension_contexts,
        )

        def restore_contexts(log):
            result = restore_stored_sec_dimension_contexts(observe_dir,
                reprocessed_at=(now or datetime.now(UTC)).isoformat(), limit=args.limit, dry_run=args.dry_run,
                symbols=args.sec_context_symbol)
            log(f"[{JOB}] US sec_context_restore {result}")
            return EXIT_PROVIDER if result["errors"] else EXIT_OK

        return run_job(f"{JOB}", state_dir, restore_contexts, lock_name=f"{JOB}-{market}")
    if args.completed_daily_reprocess:
        return run_job(
            f"{JOB}", state_dir,
            lambda log: completed_daily_reprocess(
                market, observe_dir, log, now=now or datetime.now(UTC), dry_run=args.dry_run
            ), lock_name=f"{JOB}-{market}",
        )
    if args.technicals_refill:
        return run_job(
            f"{JOB}",
            state_dir,
            lambda log: technicals_refill(settings, market, observe_dir, log, dry_run=args.dry_run),
            lock_name=f"{JOB}-{market}",
        )

    def body(log: JobLog) -> int:
        moment = (now or datetime.now(UTC)).astimezone(UTC)
        run = runner
        if run is None:
            if missing:
                log(f"[{JOB}] {missing}")
                return EXIT_USAGE
            run = _live_runner(settings, market, log)
            if run is None:
                return EXIT_USAGE
        store = AnalyzeSymbolJobStore(state_dir)
        queue: list[str] = []
        if not args.no_drain:
            pending = sorted(
                (job for job in store.pending() if job.market == market),
                key=lambda job: (job.requested_at, job.request_id),
            )
            queue.extend(job.request_id for job in pending)
        trading_date = market_trading_date(market, moment)
        max_age = timedelta(hours=args.max_age_hours)
        fresh = 0
        cand, cand_file = candidate_symbols(settings, market, now=moment)
        seen: set[str] = set()
        for raw_symbol in [*watchlist_symbols(settings, market), *cand]:
            if len(queue) >= args.limit:
                break
            try:
                symbol = normalize_analysis_symbol(market, raw_symbol)
            except (AnalyzeSymbolJobError, ValueError):
                log(f"[{JOB}] skip unusable symbol {raw_symbol!r}")
                continue
            if symbol in seen:
                continue
            seen.add(symbol)
            if analysis_is_fresh(observe_dir, market, symbol, now=moment, max_age=max_age):
                fresh += 1
                continue
            request_id = request_id_for(market, symbol, trading_date)
            job = store.load(request_id) or submit_analyze_symbol(
                state_dir,
                symbol=symbol,
                fallback_name=symbol,
                actor=ACTOR,
                market=market,
                request_id=request_id,
                requested_at=moment.isoformat(),
            )
            # Today's request already ran (SUCCEEDED, or FAILED with its reason): not again today.
            # RUNNING can only be this job's own crashed run (one run per market holds the lock).
            if (
                job.status in (AnalyzeSymbolJobStatus.PENDING, AnalyzeSymbolJobStatus.RUNNING)
                and request_id not in queue
            ):
                queue.append(request_id)
        refill = 0
        if args.sec_refill_before and market == "US":
            # Freshness does not matter here: a fresh analysis on Finnhub ratios is still the gap.
            for symbol in non_sec_fundamentals_symbols(observe_dir, market, args.sec_refill_before):
                if len(queue) >= args.limit:
                    break
                if symbol in seen:
                    continue
                seen.add(symbol)
                request_id = request_id_for(market, symbol, trading_date)
                job = store.load(request_id) or submit_analyze_symbol(
                    state_dir,
                    symbol=symbol,
                    fallback_name=symbol,
                    actor=ACTOR,
                    market=market,
                    request_id=request_id,
                    requested_at=moment.isoformat(),
                )
                if (
                    job.status in (AnalyzeSymbolJobStatus.PENDING, AnalyzeSymbolJobStatus.RUNNING)
                    and request_id not in queue
                ):
                    queue.append(request_id)
                    refill += 1
        succeeded = failed = 0
        for request_id in queue[: args.limit]:
            try:
                run(request_id)
            except Exception as exc:
                failed += 1
                log(f"[{JOB}] {request_id} failed — {type(exc).__name__}")
                continue
            succeeded += 1
        log(
            f"[{JOB}] {market} candidates_file={cand_file} fresh={fresh} sec_refill={refill} "
            f"ran={succeeded + failed} succeeded={succeeded} failed={failed} "
            f"left={max(len(queue) - args.limit, 0)}"
        )
        return EXIT_PROVIDER if failed else EXIT_OK

    return run_job(f"{JOB}", state_dir, body, lock_name=f"{JOB}-{market}")


def completed_daily_reprocess(
    market: str, observe_dir: Path, log: JobLog, *, now: datetime, dry_run: bool = False,
) -> int:
    from stockbot.analysis.refill_company_technicals import reprocess_completed_daily_analyses

    result = reprocess_completed_daily_analyses(
        observe_dir, market, reprocessed_at=now.isoformat(), dry_run=dry_run
    )
    log(f"[{JOB}] {market} completed_daily_reprocess{' (dry run)' if dry_run else ''} {result.summary()}")
    for reason, symbols in sorted(result.skipped.items()):
        log(f"[{JOB}] {market} completed_daily_reprocess skipped {reason}: {' '.join(symbols[:20])}")
    log(f"[{JOB}] retrospective research only; matching analysis scores need regeneration")
    return EXIT_OK


def technicals_refill(
    settings: Any, market: str, observe_dir: Path, log: JobLog, *, dry_run: bool = False
) -> int:
    """``--technicals-refill``: fill null ``technicals`` from each analysis' pinned bars (no network).

    Only completed-basis analyses qualify. Current benchmark caches lack historical availability
    receipts, so this offline job leaves beta unavailable instead of backfilling a past decision.
    """
    from stockbot.analysis.refill_company_technicals import refill_company_technicals

    result = refill_company_technicals(
        observe_dir, market, benchmark_for=lambda _symbol: (None, None), dry_run=dry_run
    )
    log(f"[{JOB}] {market} technicals_refill{' (dry run)' if dry_run else ''} {result.summary()}")
    for reason, symbols in sorted(result.skipped.items()):
        shown = " ".join(symbols[:20]) + (" ..." if len(symbols) > 20 else "")
        log(f"[{JOB}] {market} technicals_refill skipped {reason}: {shown}")
    return EXIT_OK


def _live_runner(settings: Any, market: str, log: JobLog):
    """``run_job_once`` bound to one quote client and one HTTP client for the whole batch."""
    clients = live_clients(settings, market, log)
    if clients is None:
        return None
    analyze = clients["analyze"]

    def run(request_id: str) -> None:
        analyze.run_job_once(
            settings,
            request_id=request_id,
            quote_client=clients["quote_client"],
            dart_get_bytes=clients["dart_get_bytes"],
            dart_get_json=clients["dart_get_json"],
            report_discovery_fn=clients["report_discovery_fn"],
            project=False,
        )

    return run


def live_clients(settings: Any, market: str, log: JobLog) -> dict[str, Any] | None:
    """The producer's clients for one market, built once per run: ``analyze_stock`` itself, the
    account-less quote client (authenticated now), the OpenDART byte/JSON getters over one HTTP
    client and the broker-report discovery. ``None`` when the ``KIS_QUOTE_*`` split is missing.
    ``analysis_requests.py`` calls the producer through the same clients."""
    import httpx

    from stockbot.shared.kis.config import from_trader_quote_settings

    if from_trader_quote_settings(settings) is None:
        log(f"[{JOB}] KIS_QUOTE_* split missing — the account-less quote credential is required")
        return None
    analyze = load_analyze_stock()
    http = httpx.Client(timeout=30.0)

    def get_bytes(url: str, params: dict[str, str]) -> bytes:
        response = http.get(url, params=params)
        response.raise_for_status()
        return response.content

    def get_json(url: str, params: dict[str, str]) -> dict[str, Any]:
        response = http.get(url, params=params)
        response.raise_for_status()
        payload = response.json()
        if not isinstance(payload, dict):
            raise RuntimeError("OpenDART response is not an object")
        return payload

    build = analyze.build_us_quote_client if market == "US" else analyze.build_quote_client
    quote_client = build(settings, http=http, probe_auth=True)
    return {
        "analyze": analyze,
        "quote_client": quote_client,
        "dart_get_bytes": get_bytes,
        "dart_get_json": get_json,
        "report_discovery_fn": analyze._naver_report_discovery(settings),
    }


if __name__ == "__main__":
    raise SystemExit(main())
