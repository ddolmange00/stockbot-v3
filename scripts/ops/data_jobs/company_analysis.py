#!/usr/bin/env python3
"""Company analysis refresh — one market, one bounded batch (replaces the worker's analysis drain).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\company_analysis.py
        --market KR|US [--limit 8] [--daily-budget 300] [--max-age-hours 20]
        [--coverage-max-age-hours 120] [--us-coverage 500]
        [--runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json]
        [--env-file env\\trade.env]

``stock-surface`` shows the instrument's stored analysis (the analysis lake, ``analysis_deep.v1`` —
``CompanyAnalysisStore``) on the instrument page (``/api/v1/instrument``). Until the cutover almost all of them were produced for candidates the
legacy runner nominated (analysis-job actors ``shadow_premarket`` KR and ``us_shadow_plan`` US —
4,537 of 4,678 jobs on 2026-09-27); both nominations are legacy decision paths and stop with the
runner, and the worker that drained the queue stops at cutover. One run of this job:

1. drains the market's pending desk requests (``data/state/analysis_jobs``, any actor — the owner's
   desk requests, the Toss poller's holdings), oldest first;
2. then refreshes the due names of the refresh population (``stockbot/analysis/
   analysis_refresh_universe.py``), in tier order — the runner's holdings and live candidates
   (``--runtime-state``/``--shadow-config``, read-only), the owner's desk requests of the last 30
   days, the active watchlist, the newest unexpired scan-candidate file, the ranked coverage set (KR
   KOSPI200 + KOSDAQ150 constituents, US ``--us-coverage`` common stocks, both by lake 20-session
   turnover) and every other stored analysis — retired-path records (a section stored as "provider
   not configured") first inside each tier. Due = missing, retired-path, or older than
   ``--max-age-hours`` (``--coverage-max-age-hours`` for the coverage set and the rest). At most
   ``--daily-budget`` refresh runs per market trading date (all runs together) and ``--limit`` per
   run. Each gets one deterministic request per market trading date
   (``data-analyze-<m>-<symbol>-<yyyymmdd>``, actor ``data_jobs``), so a re-run the same day never
   repeats a success or retries a failure. The log names every source that could not be read and
   how many due names were left for the next run.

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
#: Refresh analyses per market and trading date (all runs together). Measured 2026-10-01..03: one
#: analysis takes 11-30 s (8 per run in 1.5-4 min), so 300 is ~1.5 h of producer time a day per
#: market; the steady population (holdings + live candidates + desk demand + watchlist daily, the
#: coverage set and the rest every 5 days) fits in it once the retired backlog is through.
DEFAULT_DAILY_BUDGET = 300
DEFAULT_COVERAGE_MAX_AGE_HOURS = 120.0
DEFAULT_US_COVERAGE = 500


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
        "--daily-budget",
        type=int,
        default=DEFAULT_DAILY_BUDGET,
        help=(
            "refresh analyses per market trading date across all runs (default "
            f"{DEFAULT_DAILY_BUDGET}); pending desk requests do not count"
        ),
    )
    parser.add_argument(
        "--coverage-max-age-hours",
        type=float,
        default=DEFAULT_COVERAGE_MAX_AGE_HOURS,
        help=(
            "age limit of the coverage set and of the other stored analyses (default "
            f"{DEFAULT_COVERAGE_MAX_AGE_HOURS:g}); holdings, runner candidates, desk demand, the "
            "watchlist and candidate files use --max-age-hours"
        ),
    )
    parser.add_argument(
        "--us-coverage", type=int, default=DEFAULT_US_COVERAGE,
        help=f"US coverage = this many common stocks by 20-session turnover (default {DEFAULT_US_COVERAGE})",
    )
    parser.add_argument("--runtime-state", action="append", default=[],
                        help="Rust runner state directory (runtime.sqlite, read-only) — paired with --shadow-config")
    parser.add_argument("--shadow-config", action="append", default=[],
                        help="that runner's shadow_config.v1 (instrument → symbol)")
    parser.add_argument(
        "--canonical-root", default=None,
        help="lake canonical root (default: <observe>/../lake/canonical) — index constituents and D1 turnover",
    )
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


def refresh_runs_today(state_dir: Path, market: str, trading_date: str) -> int:
    """Refresh analyses this job already ran for ``market`` on ``trading_date`` (its own request ids
    that reached SUCCEEDED or FAILED) — what the daily budget has spent."""
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStatus, AnalyzeSymbolJobStore
    from stockbot.shared.paths import analysis_jobs_dir

    suffix = trading_date.replace("-", "")
    store = AnalyzeSymbolJobStore(state_dir)
    used = 0
    for path in analysis_jobs_dir(state_dir).glob(f"data-analyze-{market.lower()}-*-{suffix}.json"):
        try:
            job = store.load(path.stem)
        except ValueError:
            continue
        if job is not None and job.status in (
            AnalyzeSymbolJobStatus.SUCCEEDED, AnalyzeSymbolJobStatus.FAILED,
        ):
            used += 1
    return used


def stored_analysis_states(observe_dir: Path, market: str):
    from stockbot.analysis.analysis_refresh_universe import stored_states
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore

    return stored_states(CompanyAnalysisStore(observe_dir).texts(market))


def refresh_sources(
    args: argparse.Namespace, settings: Any, market: str, *, state_dir: Path, observe_dir: Path,
    now: datetime,
) -> tuple[dict[str, list[str]], list[str], str | None]:
    """The refresh population by tier (``analysis_refresh_universe`` docstring), the notes of every
    source that could not be read (logged — an unreadable source is never an empty one silently), and
    the candidate file used."""
    from stockbot.analysis import analysis_refresh_universe as universe
    from stockbot.shared.utils.atomic_json import read_json_or_none

    sources: dict[str, list[str]] = {}
    notes: list[str] = []

    def read(tier: str, reader) -> None:
        try:
            sources[tier] = list(reader())
        except Exception as exc:  # one unreadable source must not stop the others
            notes.append(f"{tier} 읽지 못함 — {type(exc).__name__}: {str(exc)[:160]}")

    if len(args.runtime_state) != len(args.shadow_config):
        notes.append("--runtime-state 와 --shadow-config 의 수가 다르다 — 러너 보유·후보 없이 진행")
    elif args.runtime_state:
        held, live, runner_notes = universe.runner_symbols(
            [(Path(s), (Path(c),)) for s, c in zip(args.runtime_state, args.shadow_config, strict=True)],
            market,
        )
        sources["HOLDING"], sources["RUNNER_CANDIDATE"] = held, live
        notes.extend(runner_notes)
    else:
        notes.append("러너 배포 미지정(--runtime-state · --shadow-config) — 러너 보유·후보 없음")
    read("DESK_DEMAND", lambda: universe.desk_demand_symbols(
        Path(state_dir) / "analysis_requests.sqlite", market, now=now,
    ))
    read("WATCHLIST", lambda: watchlist_symbols(settings, market))
    cand, cand_file = candidate_symbols(settings, market, now=now)
    sources["CANDIDATE_FILE"] = cand
    canonical = Path(args.canonical_root) if args.canonical_root else Path(observe_dir).parent / "lake" / "canonical"
    try:
        if market == "KR":
            members, label = universe.kr_index_constituents(canonical)
        else:
            master = read_json_or_none(Path(state_dir) / "us_universe_master.json")
            members = universe.us_common_symbols(master if isinstance(master, dict) else None)
            label = f"미장 명부 보통주 {len(members)}"
        if not members:
            raise ValueError("구성 종목 0")
        order, rank_note = universe.lake_turnover_rank(canonical, market, members, now=now)
        sources["COVERAGE"] = order if market == "KR" else order[: max(args.us_coverage, 0)]
        notes.append(f"COVERAGE {label} · {rank_note} · 실행 대상 {len(sources['COVERAGE'])}")
    except Exception as exc:
        notes.append(f"COVERAGE 읽지 못함 — {type(exc).__name__}: {str(exc)[:160]}")
    return sources, notes, cand_file


def main(argv: list[str] | None = None, *, now: datetime | None = None, runner=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    market = args.market

    from stockbot.analysis.analysis_refresh_universe import TIERS, refresh_plan
    from stockbot.analysis.analyze_symbol_jobs import (
        AnalyzeSymbolJobError,
        AnalyzeSymbolJobStatus,
        AnalyzeSymbolJobStore,
        submit_analyze_symbol,
        validate_analysis_symbol,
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
        drained = len(queue)
        used = refresh_runs_today(state_dir, market, trading_date)
        room = max(min(args.limit - drained, args.daily_budget - used), 0)

        def normalize(raw_symbol: str) -> str | None:
            # 검증까지 여기서 한다: job 계약이 거부할 코드는 이 종목만 건너뛴다(정규화만 하고 넘기면 job 을
            # 만들 때 예외가 배치 전체를 멈춘다 — 2026-10-04~05 국장 3회, 영문 섞인 KRX 코드).
            try:
                return validate_analysis_symbol(market, raw_symbol)
            except (AnalyzeSymbolJobError, ValueError):
                log(f"[{JOB}] skip unusable symbol {raw_symbol!r}")
                return None

        sources, notes, cand_file = refresh_sources(
            args, settings, market, state_dir=state_dir, observe_dir=observe_dir, now=moment,
        )
        for note in notes:
            log(f"[{JOB}] {market} source: {note}")
        plan = refresh_plan(
            sources, stored_analysis_states(observe_dir, market),
            now=moment, max_age=timedelta(hours=args.max_age_hours),
            long_max_age=timedelta(hours=args.coverage_max_age_hours), normalize=normalize,
        )
        due: list[tuple[str, str]] = [(item.symbol, f"{item.tier}/{item.reason}") for item in plan.due]
        if args.sec_refill_before and market == "US":
            # Freshness does not matter here: a fresh analysis on Finnhub ratios is still the gap.
            due.extend(
                (symbol, "SEC_REFILL/NON_SEC")
                for symbol in non_sec_fundamentals_symbols(observe_dir, market, args.sec_refill_before)
            )
        picked: dict[str, int] = {}
        seen: set[str] = set()
        terminal_today = 0
        for symbol, why in due:
            if room <= 0:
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
            # Today's request already ran (SUCCEEDED, or FAILED with its reason): not again today.
            # RUNNING can only be this job's own crashed run (one run per market holds the lock).
            if (
                job.status in (AnalyzeSymbolJobStatus.PENDING, AnalyzeSymbolJobStatus.RUNNING)
                and request_id not in queue
            ):
                queue.append(request_id)
                picked[why] = picked.get(why, 0) + 1
                room -= 1
            else:
                terminal_today += 1
        # Due names this run did not reach (budget or --limit) and that have not run today either.
        left = 0
        for symbol in dict.fromkeys(s for s, _ in due):
            if symbol in seen:
                continue
            job = store.load(request_id_for(market, symbol, trading_date))
            if job is None or job.status in (
                AnalyzeSymbolJobStatus.PENDING, AnalyzeSymbolJobStatus.RUNNING,
            ):
                left += 1
        refill = sum(n for why, n in picked.items() if why.startswith("SEC_REFILL"))
        fresh = sum(plan.fresh.values())
        log(
            f"[{JOB}] {market} plan "
            + " ".join(f"{tier}={plan.seen.get(tier, 0)}(fresh {plan.fresh.get(tier, 0)})"
                       for tier in TIERS if plan.seen.get(tier))
            + f" · due={len({s for s, _ in due})} · today ran={used} budget={args.daily_budget}"
            + " · picked " + (", ".join(f"{why}={n}" for why, n in sorted(picked.items())) or "none")
        )
        from stockbot.markets.kr.analysis.produce_kr_company_analysis import (
            PreferredShareNotAnalyzed,
        )

        succeeded = failed = preferred = 0
        for request_id in queue[: args.limit]:
            try:
                run(request_id)
            except PreferredShareNotAnalyzed as exc:
                # A preferred share is not a provider failure: its job is FAILED with the reason
                # (OpenDART maps the issuer's common code only), the batch exit stays 0 for it.
                preferred += 1
                log(f"[{JOB}] {request_id} not analysed — {exc}")
                continue
            except Exception as exc:
                failed += 1
                log(f"[{JOB}] {request_id} failed — {type(exc).__name__}")
                continue
            succeeded += 1
        # left = due names this run did not reach (budget or --limit), plus queued requests past
        # --limit; already-run-today names are not "left" (they ran).
        log(
            f"[{JOB}] {market} candidates_file={cand_file} fresh={fresh} sec_refill={refill} "
            f"drained={drained} ran={succeeded + failed + preferred} succeeded={succeeded} "
            f"failed={failed} preferred_not_analysed={preferred} "
            f"already_ran_today={terminal_today} "
            f"left={left + max(len(queue) - args.limit, 0)}"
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
