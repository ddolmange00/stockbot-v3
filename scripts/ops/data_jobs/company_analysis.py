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
   analysis_refresh_universe.py``), in tier order — the runner's holdings and open candidates
   (``--runtime-state``/``--shadow-config``: ``holding_events.read_runner_interest``, read-only, a
   stopped runner's last statement with its as-of logged; the legacy scan-candidate files are not
   read), the owner's desk requests of the last 30 days, the active watchlist, the ranked coverage
   set (KR KOSPI200 + KOSDAQ150 constituents, US ``--us-coverage`` common stocks, both by lake
   20-session turnover) and every other stored analysis — retired-path records (a section stored as
   "provider not configured") first inside each tier. Due = missing, retired-path, or older than
   ``--max-age-hours`` (``--coverage-max-age-hours`` for the coverage set and the rest). At most
   ``--daily-budget`` refresh runs per market trading date (all runs together) and ``--limit`` per
   run. Each gets one deterministic request per market trading date
   (``data-analyze-<m>-<symbol>-<yyyymmdd>``, actor ``data_jobs``), so a re-run the same day never
   repeats a success or retries a failure. The log names every source that could not be read and
   how many due names were left for the next run.

3. with ``--sec-refill-before DATE`` (US), then re-runs stored analyses whose financials are not SEC
   companyfacts (``non_sec_fundamentals_symbols`` — the names the padded-``cik`` parser defect left
   on Finnhub ratios) that were produced before DATE, oldest first, under the same per-day
   request ids. SEC financials = the Python producer's ``sec_edgar_companyfacts`` section or the
   Rust assembler's ``lake_fundamental_periods(sec_edgar_companyfacts)`` one that read periods.

``--completed-daily-reprocess`` is a separate network-free mode: append retrospective corrections
of legacy research from immutable pinned bars, retain parents, archive completed children without
moving chart pointers, and label unavailable historical benchmarks. Matching scores need a later
regeneration. ``--technicals-refill`` only fills null technicals of completed-basis analyses;
legacy raw-basis documents are refused. Neither mode invokes an analysis runner or needs KIS/DART
credentials; ``--limit`` does not apply and ``--dry-run`` previews without publishing research.

At most ``--limit`` analyses run per call.

* Each market's requests are one batch for its Rust assembler, ``stock-analysis company-<m>``
  (``--compute-bin``; every section read from the lakes as of its own cutoff, no provider call — US
  T4.1-B, KR T4.1-KR): every job → RUNNING, its symbols → ``<state>/company_analysis/<m>_batch.txt``;
  then the pre-fetch of exactly those names (``--filings-bin``, the ``--env-file`` the job got) — US
  ``ownership.py --symbols-file … --fetch-only`` (Form 4 two years, the 10-K, the filing documents
  and Schedule 13D/G the assembler reads; ``SEC_USER_AGENT``), KR ``stock-filings dart-documents``
  (the originals of the disclosures section's riskiest filings and the audit opinion of the latest
  annual report; ``DART_API_KEY``); then ``company-<m> --mode commit --json
  <state>/company_analysis/<m>_batch.receipt.json``, after the fetch, so its cutoff (``now``) sees
  what was just fetched. The receipt is JSON lines written as the batch goes (a row per name after
  its store answered, a ``done`` line last — ``analysis_receipt.rs``). Each job closes from its row:
  stored (``added`` · ``unchanged``) → SUCCEEDED with the document's ``analysis_id`` / ``revision`` /
  ``evidence_set_id``; a KR class share without its issuer's filings → FAILED
  ``PreferredShareNotAnalyzed`` (not a failure of the run); any other answer (not stored while a
  section is not assembled, refused by the store, an assembly error, a finished receipt without its
  row) → FAILED with that answer. Both steps are told when to stop (``--deadline-ns``, their
  bound less :data:`PREFETCH_MARGIN_S` / :data:`ASSEMBLE_MARGIN_S`): ``ownership.py`` ends its own
  steps by then, the assembler starts no name past it and ends its receipt with a ``stopped`` line.
  A receipt without its ``done`` line (stopped, killed or crashed): the rows written stand, a job
  without a row → FAILED ``ANALYSIS_FAILED: company-<m> 시간 초과/중단(마감 전 정지 | <exit>)`` —
  *interrupted*, not today's answer: the next run of the day asks for that
  name again (first, under the next attempt id ``data-analyze-<m>-<S>-a<n>-<yyyymmdd>``, at most
  :data:`MAX_ATTEMPTS_PER_DAY` a name a day, each attempt counted in the daily budget). A job left
  RUNNING by a run that died before closing it (reboot, kill, low-memory reaping — any actor's: the
  desk's, the Toss poller's, this job's) is found by the next run of its market: only that run
  starts jobs and it holds the market lock (an OS lock, released when its process dies), so under
  the lock a RUNNING job of the market has no live run — it is FAILED interrupted
  (``시간 초과/중단(실행 사라짐 …)``, :func:`recover_running`) and takes the same retry. A pre-fetch
  that could not run is logged and the batch still assembles from what the lakes hold (each
  section names what it lacks); the exit is 2. KR then asks the broker-report discovery (Naver
  search index → the official research PDFs, into the inbox) for each stored name whose consensus
  is empty — what the retired Python producer asked; advisory, its failure logged.

The surface projection of the job states is left to ``surface_refresh``.

Exit: 0 = every run succeeded or nothing was due · 1 = the env file or the assembler binary is
missing · 2 = at least one analysis failed (its job carries the reason), or the pre-fetch did not
run · 5 = fenced.
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import time
from collections.abc import Callable
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any, NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_PROVIDER,
    EXIT_USAGE,
    JobLog,
    add_common_arguments,
    enter_cwd,
    producer_settings,
    redact,
    run_job,
)
from _refdata import timed_out_lines

JOB = "company_analysis"
ACTOR = "data_jobs"
#: Refresh analyses per market and trading date (all runs together). Measured 2026-10-01..03: one
#: analysis takes 11-30 s (8 per run in 1.5-4 min), so 300 is ~1.5 h of producer time a day per
#: market; the steady population (holdings + live candidates + desk demand + watchlist daily, the
#: coverage set and the rest every 5 days) fits in it once the retired backlog is through.
DEFAULT_DAILY_BUDGET = 300
DEFAULT_COVERAGE_MAX_AGE_HOURS = 120.0
DEFAULT_US_COVERAGE = 500
#: The assembler: ``stock-analysis company-<m>`` (the binary the scorer also is).
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
#: The pre-fetch's collector (KR runs it, US's ``ownership.py`` passes it on).
DEFAULT_FILINGS_BIN = r"C:\stock\bin\stock-filings.exe"
#: Each market's assembler command — its words in a job's detail.
ASSEMBLER = {"KR": "company-kr", "US": "company-us"}
#: The US pre-fetch: the ownership job, fetch steps only, over the batch's names.
OWNERSHIP_JOB = Path(__file__).resolve().parent / "ownership.py"
#: The pre-fetch's request budget per name: US per fetch step (``analysis_requests``'s US budget),
#: KR the 12 originals and the audit opinion with a spare.
PREFETCH_CALLS_PER_NAME = {"KR": 14, "US": 300}
#: Wall-time bounds of the two steps. Each producer is told to stop before its bound
#: (``--deadline-ns`` = the bound less the margin below): the US pre-fetch ``ownership.py`` ends its
#: own steps by then (no step outlives it — 10-24 17:43:18 the killed ownership.py left its
#: ``sec-documents`` child writing for 14 min into the assembly), the assemblers stop between names.
#: The KR ``dart-documents`` takes no deadline (bounded by its call budget). The assemblers read the
#: lakes only; their bound is measured — 100 names took 824-1126 s 10-19..10-21, then 14-29 s a name
#: (median, lake commit instants) 10-22..10-24, so the 1,800 s bound cut 13 batches of 18 short.
PREFETCH_TIMEOUT_SECONDS = {"KR": 3600, "US": 3600}
ASSEMBLE_TIMEOUT_SECONDS = {"KR": 3600, "US": 3600}
#: How long before its bound the pre-fetch is told to stop (its steps' own commits and summaries).
PREFETCH_MARGIN_S = 300
#: How long before its bound an assembler starts no further name: one name's longest time measured
#: (298.7 s, US 10-23 13:27 batch) with room — the name in hand finishes before the kill.
ASSEMBLE_MARGIN_S = 360
#: The pre-fetch exits a batch accepts: ``ownership.py`` 0 = done, 3 = partial (stopped at its
#: deadline or a name failed); ``dart-documents`` 0 = done, 2 = partial (a fetch failed or DART
#: stopped the run) — what was fetched stays and the next run continues.
PREFETCH_OK = {"KR": frozenset({0, 2}), "US": frozenset({0, 3})}
#: The receipt words of a stored document (``stock-analysis company-<m> --json`` ``written``).
STORED = frozenset({"added", "unchanged"})
#: The job detail of a name its assembler did not answer before it was cut off (module doc).
INTERRUPTED = tuple(f"ANALYSIS_FAILED: {command} 시간 초과/중단(" for command in ASSEMBLER.values())
#: The cause in that detail when the assembler stopped itself at its deadline (its receipt's
#: ``stopped`` line) rather than being killed.
DEADLINE_STOP = "마감 전 정지"
#: Attempts a name gets per market trading date while its batch is cut off (the first id is the
#: day's, then ``-a2``, ``-a3``): a name the assembler cannot get past does not hold every run of
#: the day.
MAX_ATTEMPTS_PER_DAY = 3
#: The cause in the interrupted detail of a job whose run died before closing it (no exit code).
RUN_GONE = "실행 사라짐"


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
            f"{DEFAULT_COVERAGE_MAX_AGE_HOURS:g}); holdings, runner candidates, desk demand and the "
            "watchlist use --max-age-hours"
        ),
    )
    parser.add_argument(
        "--us-coverage", type=int, default=DEFAULT_US_COVERAGE,
        help=f"US coverage = this many common stocks by 20-session turnover (default {DEFAULT_US_COVERAGE})",
    )
    parser.add_argument("--compute-bin", default=DEFAULT_COMPUTE_BIN,
                        help="the assembler, stock-analysis (company-kr · company-us)")
    parser.add_argument("--filings-bin", default=DEFAULT_FILINGS_BIN,
                        help="the pre-fetch collector, stock-filings (KR dart-documents; US through ownership.py)")
    parser.add_argument("--runtime-state", action="append", default=[],
                        help="Rust runner state directory (runtime.sqlite, read-only) — paired with --shadow-config")
    parser.add_argument("--shadow-config", action="append", default=[],
                        help="that runner's shadow_config.v1 (instrument → market, symbol)")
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
            "financials are not the SEC companyfacts canon (Finnhub fallback or none; the Rust "
            "assembler's lake_fundamental_periods(sec_edgar_companyfacts) periods count as SEC), "
            "oldest first, within --limit. Give the date the SEC cik fix was deployed: an analysis "
            "produced after it that is still not SEC is a real gap (foreign filer, IFRS, no 10-K), "
            "not a re-run"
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


def request_id_for(market: str, symbol: str, trading_date: str, attempt: int = 1) -> str:
    """The day's request id of ``symbol`` — attempt 2+ (after an interrupted one) adds ``-a<n>``
    before the date, so the day's budget count (``refresh_runs_today``) still sees it."""
    safe = re.sub(r"[^A-Za-z0-9_-]", "_", symbol)
    tag = f"-a{attempt}" if attempt > 1 else ""
    return f"data-analyze-{market.lower()}-{safe}{tag}-{trading_date.replace('-', '')}"[:128]


def is_interrupted(job) -> bool:
    """FAILED because its batch was cut off before the assembler answered it (:data:`INTERRUPTED`)."""
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStatus

    return job.status is AnalyzeSymbolJobStatus.FAILED and (job.detail or "").startswith(INTERRUPTED)


def todays_request(store, market: str, symbol: str, trading_date: str):
    """``(request_id, job or None)`` of ``symbol``'s current attempt today: the day's id, or past each
    interrupted attempt the next one, at most :data:`MAX_ATTEMPTS_PER_DAY` (the last is final)."""
    for attempt in range(1, MAX_ATTEMPTS_PER_DAY + 1):
        request_id = request_id_for(market, symbol, trading_date, attempt)
        job = store.load(request_id)
        if job is None or not is_interrupted(job) or attempt == MAX_ATTEMPTS_PER_DAY:
            return request_id, job
    raise AssertionError("unreachable")  # pragma: no cover


def recover_running(store, jobs, market: str, *, now: datetime, log) -> int:
    """Every RUNNING job of ``market`` in ``jobs`` → FAILED interrupted; the number closed.

    Only for a caller holding the market's lock (``main``'s ``run_job`` lock
    ``company_analysis-<m>``): :func:`run_batch` — the one place a job is started — runs under that
    lock, so a RUNNING job of the market then belongs to a run that died before its receipt (any
    actor's job). Its detail starts with the assembler's :data:`INTERRUPTED` prefix, so the day's
    retry takes the name (:func:`interrupted_today`, :func:`todays_request`)."""
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobError, AnalyzeSymbolJobStatus

    assembler = ASSEMBLER[market]
    closed = 0
    for job in jobs:
        if job.market != market or job.status is not AnalyzeSymbolJobStatus.RUNNING:
            continue
        detail = (f"ANALYSIS_FAILED: {assembler} 시간 초과/중단({RUN_GONE} — {job.started_at} 시작, "
                  "시장 잠금을 쥔 실행 없음)")  # fmt: skip
        try:
            store.fail(job.request_id, completed_at=now.isoformat(), detail=detail[:300])
        except (AnalyzeSymbolJobError, ValueError) as exc:
            log(f"[{JOB}] {job.request_id} RUNNING with no live run, not closed — {exc}")
            continue
        closed += 1
        log(f"[{JOB}] {job.request_id} ({job.actor} {market}:{job.symbol}) RUNNING since "
            f"{job.started_at} with no live run — interrupted, asked for again today")  # fmt: skip
    return closed


def interrupted_today(jobs, market: str, trading_date: str) -> list[str]:
    """Symbols of ``market`` whose job (any actor) was interrupted on ``trading_date`` (its market
    trading date of completion), in completion order — the next run asks for them first."""
    from stockbot.shared.utils.time_utils import market_trading_date

    found: list[tuple[str, str]] = []
    for job in jobs:
        if job.market != market or not is_interrupted(job):
            continue
        done = _parse_iso(job.completed_at)
        if done is not None and market_trading_date(market, done) == trading_date:
            found.append((job.completed_at or "", job.symbol))
    return list(dict.fromkeys(symbol for _done, symbol in sorted(found)))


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


#: The fundamentals evidence source of an analysis whose financials came from SEC companyfacts —
#: the Python producer's (a call per analysis).
SEC_FUNDAMENTALS_SOURCE = "sec_edgar_companyfacts"
#: The Rust assembler's (``stock-analysis company-us``, ``company_us/fundamentals.rs`` ``SOURCE``): the
#: SEC periods of the lake's ``fundamental_periods.v1``. The same source names its failure (BROKEN,
#: with a ``blank_reason``), so it counts as SEC only without one.
LAKE_SEC_FUNDAMENTALS_SOURCE = "lake_fundamental_periods(sec_edgar_companyfacts)"


def _is_sec_fundamentals(section: dict) -> bool:
    source = section.get("source")
    if source == SEC_FUNDAMENTALS_SOURCE:
        return True
    return source == LAKE_SEC_FUNDAMENTALS_SOURCE and not section.get("blank_reason")


def non_sec_fundamentals_symbols(observe_dir: Path, market: str, before: str) -> list[str]:
    """Stored analyses of ``market`` produced before ``before`` (UTC ``YYYY-MM-DD``) whose
    fundamentals section is not SEC companyfacts, oldest ``pit_cutoff`` first (read only).

    Until 2026-09-27 the SEC parser refused a ``cik`` SEC sends as a zero-padded string, so those
    companies fell back to Finnhub ratios and the desk showed no revenue / operating income / net
    income. A stored analysis keeps its old financials until it is produced again; this names them.
    SEC = :data:`SEC_FUNDAMENTALS_SOURCE` or a :data:`LAKE_SEC_FUNDAMENTALS_SOURCE` section that read
    periods (``_is_sec_fundamentals``).
    """
    from stockbot.shared import analysis_lake
    from stockbot.shared.paths import analysis_lake_dir

    found: list[tuple[str, str]] = []
    # The analyses' sections only — the documents stay in the lake's reader (memory inventory
    # §2 #1·#2: every current US document is 564 MB of text).
    for row in analysis_lake.deep_states(analysis_lake_dir(observe_dir), market):
        sections = row.get("sections")
        if sections is None:
            continue
        if any(
            section.get("section") == "fundamentals" and _is_sec_fundamentals(section)
            for section in sections
        ):
            continue
        cutoff = _parse_iso(row.get("pit_cutoff"))
        if cutoff is not None and cutoff.astimezone(UTC).date().isoformat() >= before:
            continue  # produced by the fixed parser: a remaining gap is real, not a re-run
        found.append((str(row.get("pit_cutoff") or ""), str(row["symbol"])))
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
    """The refresh state of every stored analysis of ``market`` — read from the analyses'
    sections in the lake's reader, never the documents (the US plan held 564 MB of text twice,
    its 1.1 GB peak, memory inventory §2 #1·#2)."""
    from stockbot.analysis.analysis_refresh_universe import stored_states_of
    from stockbot.shared import analysis_lake
    from stockbot.shared.paths import analysis_lake_dir

    return stored_states_of(analysis_lake.deep_states(analysis_lake_dir(observe_dir), market))


def refresh_sources(
    args: argparse.Namespace, settings: Any, market: str, *, state_dir: Path, observe_dir: Path,
    now: datetime,
) -> tuple[dict[str, list[str]], list[str], str | None]:
    """The refresh population by tier (``analysis_refresh_universe`` docstring), the notes of every
    source that could not be read (logged — an unreadable source is never an empty one silently), and
    the as-of of the runner statement the first two tiers came from (``None`` = not read / unknown)."""
    from stockbot.analysis import analysis_refresh_universe as universe
    from stockbot.analysis.holding_events import read_runner_interest
    from stockbot.shared.utils.atomic_json import read_json_or_none

    sources: dict[str, list[str]] = {}
    notes: list[str] = []

    def read(tier: str, reader) -> None:
        try:
            sources[tier] = list(reader())
        except Exception as exc:  # one unreadable source must not stop the others
            notes.append(f"{tier} 읽지 못함 — {type(exc).__name__}: {str(exc)[:160]}")

    runner_as_of: str | None = None
    if len(args.runtime_state) != len(args.shadow_config):
        notes.append("--runtime-state 와 --shadow-config 의 수가 다르다 — 러너 보유·후보 없이 진행")
    else:
        interest = read_runner_interest(
            [(Path(s), (Path(c),)) for s, c in zip(args.runtime_state, args.shadow_config, strict=True)],
            market,
        )
        sources["HOLDING"], sources["RUNNER_CANDIDATE"] = list(interest.held), list(interest.candidates)
        notes.append(interest.describe())
        runner_as_of = interest.as_of_utc
    read("DESK_DEMAND", lambda: universe.desk_demand_symbols(
        Path(state_dir) / "analysis_requests.sqlite", market, now=now,
    ))
    read("WATCHLIST", lambda: watchlist_symbols(settings, market))
    canonical = Path(args.canonical_root) if args.canonical_root else Path(observe_dir).parent / "lake" / "canonical"
    try:
        if market == "KR":
            members, label = universe.kr_index_constituents(canonical, now=now)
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
    return sources, notes, runner_as_of


# ── The Rust assemblers, one batch per run (module doc) ─────────────────────────────────────────


#: ``prefetch(symbols_file, names) -> exit`` · ``assemble(symbols_file, receipt) -> exit`` — a market's
#: two steps (:func:`live_steps`; tests inject their own).
Prefetch = Callable[[Path, int], int]
Assemble = Callable[[Path, Path], int]
#: ``discover(symbol, company_name) -> outcomes`` — KR's broker-report discovery (:func:`report_discovery`).
Discover = Callable[[str, str], Any]


class Batch(NamedTuple):
    """One batch's answer: jobs closed SUCCEEDED / FAILED (``interrupted`` of the failed: no row in a
    receipt cut off — asked for again the same day; ``not_analyzed``: KR class shares without their
    issuer's filings, FAILED with that reason but not a failure of the run), and the two steps' exits
    (``None`` = not run: nothing to assemble)."""

    succeeded: int
    failed: int
    prefetch_exit: int | None
    assemble_exit: int | None
    interrupted: int = 0
    not_analyzed: int = 0
    market: str = "US"

    @property
    def prefetch_failed(self) -> bool:
        return self.prefetch_exit is not None and self.prefetch_exit not in PREFETCH_OK[self.market]


def run_step(command: list[str], *, label: str, timeout: float, log, echo: bool = True) -> int:
    """One subprocess: its lines into the log under ``label`` (``echo``), its exit (-1 = timeout / not
    started). A step killed at ``timeout`` still leaves what it printed until then (``echo``) ahead of
    the timeout line — 10-20..10-24 only ``timeout (1800s)`` reached this log, the assembler's lines
    went with the kill."""
    started = time.monotonic()
    try:
        proc = subprocess.run(
            command, capture_output=True, text=True, encoding="utf-8", errors="replace",
            check=False, timeout=timeout,
        )
    except subprocess.TimeoutExpired as exc:
        if echo:
            for line in timed_out_lines(exc):
                if line.strip():
                    log(f"{label}: {redact(line)}")
        log(f"{label}: timeout ({timeout:g}s)")
        return -1
    except OSError as exc:
        log(f"{label}: not started — {type(exc).__name__}")
        return -1
    if echo:
        for line in (proc.stdout + proc.stderr).splitlines():
            if line.strip():
                log(f"{label}: {redact(line)}")
    log(f"{label}: exit={proc.returncode} ({time.monotonic() - started:.1f}s)")
    return proc.returncode


def deadline_after(seconds: float) -> int:
    """The instant ``seconds`` from now, UTC ns (a ``--deadline-ns`` value)."""
    return time.time_ns() + int(seconds * 1_000_000_000)


def prefetch_command(
    market: str, target: list[str], *, names: int, env_file: str | Path, data_root: Path,
    filings_bin: str | Path, deadline_ns: int | None = None,
) -> list[str]:
    """The pre-fetch of ``target`` (``--symbols-file <f>``; US also ``--symbol <S>``): US =
    ``ownership.py`` fetch steps only (Form 4, the 10-K, the filing documents and Schedule 13D/G
    the assembler reads), ended by ``deadline_ns`` when given; KR = ``stock-filings dart-documents``
    (the originals of the disclosures section's riskiest filings and the audit opinion of the latest
    annual report; no deadline flag) — ``names`` x :data:`PREFETCH_CALLS_PER_NAME` requests at most
    (per fetch step, US)."""
    calls = str(PREFETCH_CALLS_PER_NAME[market] * max(names, 1))
    if market == "KR":
        return [
            str(filings_bin), "dart-documents", "--data-root", str(data_root), "--env-file",
            str(env_file), *target, "--max-calls", calls,
        ]
    command = [
        sys.executable, str(OWNERSHIP_JOB), "--market", "US", *target, "--fetch-only",
        "--env-file", str(env_file), "--data-root", str(data_root), "--filings-bin", str(filings_bin),
        "--max-calls", calls,
    ]
    if deadline_ns is not None:
        command += ["--deadline-ns", str(deadline_ns)]
    return command


def assemble_command(
    market: str, compute_bin: str | Path, target: list[str], *, data_root: Path, observe_dir: Path,
    receipt: Path, deadline_ns: int | None = None,
) -> list[str]:
    """``stock-analysis company-<m>`` for ``target``, committing into the analysis lake the desk reads
    (``analysis_lake_dir`` — the scorer's ``--lake-root``), its receipt at ``receipt``; with
    ``deadline_ns`` it starts no name past that instant (the receipt's ``stopped`` line names the
    rest). No ``--as-of-ns``: the cutoff is the assembler's own ``now``, after the pre-fetch."""
    from stockbot.shared.paths import analysis_lake_dir

    command = [
        str(compute_bin), ASSEMBLER[market], "--market", market, *target, "--data-root",
        str(data_root), "--lake-root", str(analysis_lake_dir(observe_dir)),
    ]
    if deadline_ns is not None:
        command += ["--deadline-ns", str(deadline_ns)]
    return [*command, "--mode", "commit", "--json", str(receipt)]


class Receipt(NamedTuple):
    """A ``company-<m> --json`` receipt as read: the rows by symbol, whether its ``done`` line was
    written (every name answered), what could not be read (``None`` = nothing), and whether the
    assembler stopped itself at its deadline (its ``stopped`` line: the names without a row were not
    started)."""

    rows: dict[str, dict[str, Any]]
    done: bool
    note: str | None = None
    stopped: bool = False


def read_receipt(path: Path) -> Receipt:
    """The JSON lines of a ``company-<m> --json`` receipt (``analysis_receipt.rs``). A line that does
    not parse (the last one, cut by a kill) is skipped and counted; no file = no rows, not done; a
    ``stopped`` line = the assembler's deadline stop (not done)."""
    try:
        text = path.read_text(encoding="utf-8")
    except FileNotFoundError:
        return Receipt({}, False, "wrote no receipt")
    except OSError as exc:
        return Receipt({}, False, f"receipt unreadable ({type(exc).__name__})")
    rows: dict[str, dict[str, Any]] = {}
    done = stopped = False
    skipped = 0
    for line in text.splitlines():
        if not line.strip():
            continue
        try:
            entry = json.loads(line)
        except ValueError:
            skipped += 1
            continue
        if not isinstance(entry, dict):
            skipped += 1
        elif entry.get("kind") == "document":
            rows[str(entry.get("symbol"))] = entry
        elif entry.get("kind") == "done":
            done = True
        elif entry.get("kind") == "stopped":
            stopped = True
    return Receipt(rows, done, f"{skipped} receipt lines unreadable" if skipped else None, stopped)


def answer(receipt: Receipt, symbol: str, exit_code: int) -> tuple[dict[str, str] | None, str, bool]:
    """``symbol``'s answer in ``receipt``: (the stored identity, "", False) · (None, why it is not
    stored, False) for a row or a finished receipt without one · (None, ``시간 초과/중단(<exit>)``,
    True) for a name the assembler did not reach before it was cut off, or ``시간 초과/중단(마감 전
    정지)`` before its deadline stop (both interrupted)."""
    row = receipt.rows.get(symbol)
    if row is not None:
        identity, reason = outcome(row)
        return identity, reason or "", False
    if receipt.done:
        return None, "no receipt row", False
    return None, f"시간 초과/중단({DEADLINE_STOP if receipt.stopped else exit_code})", True


def outcome(row: dict[str, Any] | None) -> tuple[dict[str, str] | None, str | None]:
    """A receipt row → (the stored document's ``analysis_id`` / ``analysis_revision`` /
    ``evidence_set_id``, ``None``) or (``None``, why it is not stored: the assembler's error, a KR
    class share not analyzed, its ``written`` answer — ``not stored: not assembled …`` ·
    ``refused: …`` — or a missing field)."""
    if row is None:
        return None, "no receipt row"
    if row.get("error"):
        return None, str(row["error"])
    if row.get("not_analyzed"):
        return None, f"not analyzed — {row['not_analyzed']}"
    written = str(row.get("written") or "")
    if written not in STORED:
        return None, written or "no written answer"
    identity = {name: row.get(name) for name in ("analysis_id", "analysis_revision", "evidence_set_id")}
    missing = [name for name, value in identity.items() if not isinstance(value, str) or not value]
    if missing:
        return None, f"stored row without {', '.join(missing)}"
    return {name: str(value) for name, value in identity.items()}, None


def consensus_empty(row: dict[str, Any] | None) -> bool:
    """A stored KR row whose ``consensus`` section is EMPTY — the retired producer then asked the
    broker-report discovery (``analyze_stock.analyze_once``)."""
    health = (row or {}).get("health") or []
    return any(
        isinstance(item, list) and len(item) == 2 and item == ["consensus", "EMPTY"] for item in health
    )


def run_batch(
    market: str, request_ids: list[str], *, store, state_dir: Path, observe_dir: Path,
    prefetch: Prefetch, assemble: Assemble, log, discover: Discover | None = None,
    clock: Callable[[], datetime] = lambda: datetime.now(UTC),
) -> Batch:
    """A market's batch (module doc): RUNNING → pre-fetch → assemble → each job closed from its row;
    KR then asks ``discover`` for the broker reports of each stored name whose consensus is empty
    (advisory: a failure is logged, the job stays SUCCEEDED)."""
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobError, AnalyzeSymbolJobStatus
    from stockbot.shared.paths import surface_snapshot_path

    succeeded = failed = 0
    running = []
    for request_id in request_ids:
        try:
            job = store.load(request_id)
        except (AnalyzeSymbolJobError, ValueError) as exc:
            failed += 1
            log(f"[{JOB}] {request_id} unreadable — {exc}")
            continue
        if job is None:
            failed += 1
            log(f"[{JOB}] {request_id} not found")
            continue
        if job.status is AnalyzeSymbolJobStatus.SUCCEEDED:
            succeeded += 1
            continue
        if job.status is AnalyzeSymbolJobStatus.FAILED:
            failed += 1
            log(f"[{JOB}] {request_id} is terminal FAILED")
            continue
        running.append(store.start(request_id, started_at=clock().isoformat()))
    if not running:
        return Batch(succeeded, failed, None, None, market=market)
    symbols = list(dict.fromkeys(job.symbol for job in running))
    work = Path(state_dir) / JOB
    work.mkdir(parents=True, exist_ok=True)
    tag = market.lower()
    symbols_file = work / f"{tag}_batch.txt"
    symbols_file.write_text("".join(f"{symbol}\n" for symbol in symbols), encoding="utf-8")
    receipt = work / f"{tag}_batch.receipt.json"
    receipt.unlink(missing_ok=True)  # never close today's jobs from an earlier run's receipt
    fetched = prefetch(symbols_file, len(symbols))
    if fetched not in PREFETCH_OK[market]:
        log(f"[{JOB}] {market} pre-fetch did not run through (exit {fetched}) — assembling from what the lakes hold")
    assembled = assemble(symbols_file, receipt)
    read = read_receipt(receipt)
    if read.note:
        log(f"[{JOB}] {market} receipt: {read.note}")
    if read.stopped:
        log(f"[{JOB}] {market} {ASSEMBLER[market]} stopped at its deadline: {len(read.rows)} of "
            f"{len(symbols)} names answered — the rest are asked for again today")  # fmt: skip
    elif not read.done:
        log(f"[{JOB}] {market} receipt has no done line (exit {assembled}): {len(read.rows)} of "
            f"{len(symbols)} names answered — the rest are asked for again today")  # fmt: skip
    snapshot = str(surface_snapshot_path(observe_dir))
    interrupted = not_analyzed = 0
    assembler = ASSEMBLER[market]
    for job in running:
        identity, reason, cut_off = answer(read, job.symbol, assembled)
        done = clock().isoformat()
        if identity is not None:
            store.succeed(job.request_id, completed_at=done, surface_snapshot=snapshot, **identity)
            succeeded += 1
            row = read.rows.get(job.symbol)
            if discover is not None and consensus_empty(row):
                name = str((row or {}).get("name") or job.fallback_name or job.symbol)
                try:
                    found = discover(job.symbol, name)
                    log(f"[{JOB}] {job.symbol} broker-report discovery: {len(found)} found")
                except Exception as exc:  # advisory: the stored analysis stands
                    log(f"[{JOB}] {job.symbol} broker-report discovery failed — {type(exc).__name__}")
            continue
        row = read.rows.get(job.symbol) or {}
        if row.get("not_analyzed"):
            # A class share is not a provider failure: FAILED with the reason (its issuer's filings
            # are not linked), the run's exit stays 0 for it.
            store.fail(job.request_id, completed_at=done,
                       detail=f"ANALYSIS_FAILED: PreferredShareNotAnalyzed; {row['not_analyzed']}"[:300])
            not_analyzed += 1
            log(f"[{JOB}] {job.request_id} not analysed — {row['not_analyzed']}")
            continue
        detail = f"ANALYSIS_FAILED: {assembler} {reason}"[:300]
        store.fail(job.request_id, completed_at=done, detail=detail)
        failed += 1
        interrupted += cut_off
        log(f"[{JOB}] {job.request_id} failed — {assembler} {reason}")
    return Batch(succeeded, failed, fetched, assembled, interrupted, not_analyzed, market)


def report_discovery(settings: Any) -> Discover | None:
    """KR broker-report discovery (``naver_report_discovery``): the official-domain research PDFs a
    Naver search indexes, into the inbox — what the retired producer asked when the KIS consensus
    was empty; ``None`` without the Naver credentials."""
    client_id = settings.get("NAVER_CLIENT_ID") or ""
    client_secret = settings.get("NAVER_CLIENT_SECRET") or ""
    if not client_id or not client_secret:
        return None
    from stockbot.analysis.discover_broker_reports import discover_and_intake_naver_reports
    from stockbot.shared.paths import resolve_inbox_dir, resolve_observe_dir

    def discover(symbol: str, company_name: str):
        return discover_and_intake_naver_reports(
            symbol, company_name, client_id=client_id, client_secret=client_secret,
            inbox_dir=resolve_inbox_dir(settings), observe_dir=resolve_observe_dir(settings),
            master_names={symbol: company_name},
        )

    return discover


def live_steps(market: str, args: argparse.Namespace, *, data_root: Path, observe_dir: Path, log) -> tuple[Prefetch, Assemble]:
    """A market's two steps as subprocesses: the pre-fetch (US ``ownership.py`` — its lines are in the
    ownership job's log; KR ``stock-filings dart-documents`` — its summary line into this log) and
    ``stock-analysis company-<m>`` (its lines into this log)."""

    def prefetch(symbols_file: Path, names: int) -> int:
        command = prefetch_command(
            market, ["--symbols-file", str(symbols_file)], names=names, env_file=args.env_file,
            data_root=data_root, filings_bin=args.filings_bin,
            deadline_ns=deadline_after(PREFETCH_TIMEOUT_SECONDS[market] - PREFETCH_MARGIN_S),
        )
        label = ("US pre-fetch (ownership.py --fetch-only)" if market == "US"
                 else "KR pre-fetch (stock-filings dart-documents)")  # fmt: skip
        return run_step(command, label=f"[{JOB}] {label}", timeout=PREFETCH_TIMEOUT_SECONDS[market],
                        log=log, echo=market == "KR")

    def assemble(symbols_file: Path, receipt: Path) -> int:
        command = assemble_command(
            market, args.compute_bin, ["--symbols-file", str(symbols_file)], data_root=data_root,
            observe_dir=observe_dir, receipt=receipt,
            deadline_ns=deadline_after(ASSEMBLE_TIMEOUT_SECONDS[market] - ASSEMBLE_MARGIN_S),
        )
        return run_step(command, label=f"[{JOB}] {market} {ASSEMBLER[market]}",
                        timeout=ASSEMBLE_TIMEOUT_SECONDS[market], log=log)

    return prefetch, assemble


def main(
    argv: list[str] | None = None, *, now: datetime | None = None,
    prefetch: Prefetch | None = None, assemble: Assemble | None = None,
    discover: Discover | None = None,
) -> int:
    """``prefetch`` / ``assemble`` = the batch's two steps (:class:`Batch`), ``discover`` = KR's
    broker-report discovery — by default the live ones."""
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
        # A given `now` is the run's time throughout (the day's interrupted names are found by
        # their completion's trading date).
        clock = (lambda: moment) if now is not None else (lambda: datetime.now(UTC))
        if prefetch is not None and assemble is not None:
            steps_of: tuple[Prefetch, Assemble] = (prefetch, assemble)
            discovery = discover
        else:
            if missing:
                key = "SEC_USER_AGENT" if market == "US" else "DART_API_KEY"
                log(f"[{JOB}] {missing} — the {market} pre-fetch needs it ({key})")
                return EXIT_USAGE
            if not Path(args.compute_bin).is_file():
                log(f"[{JOB}] {market} assembler not installed: {args.compute_bin}")
                return EXIT_USAGE
            steps_of = live_steps(
                market, args, data_root=Path(observe_dir).parent, observe_dir=Path(observe_dir), log=log,
            )
            discovery = report_discovery(settings) if market == "KR" else None
        store = AnalyzeSymbolJobStore(state_dir)
        jobs = store.load_all().jobs  # one read: the pending desk requests and today's interrupted
        # This body runs under the market lock (run_job below): a RUNNING job of the market is a
        # dead run's — interrupted, so the day's retry takes it (module doc).
        if recover_running(store, jobs, market, now=clock(), log=log):
            jobs = store.load_all().jobs
        queue: list[str] = []
        if not args.no_drain:
            pending = sorted(
                (job for job in jobs
                 if job.market == market and job.status is AnalyzeSymbolJobStatus.PENDING),
                key=lambda job: (job.requested_at, job.request_id),
            )  # fmt: skip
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

        sources, notes, runner_as_of = refresh_sources(
            args, settings, market, state_dir=state_dir, observe_dir=observe_dir, now=moment,
        )
        for note in notes:
            log(f"[{JOB}] {market} source: {note}")
        plan = refresh_plan(
            sources, stored_analysis_states(observe_dir, market),
            now=moment, max_age=timedelta(hours=args.max_age_hours),
            long_max_age=timedelta(hours=args.coverage_max_age_hours), normalize=normalize,
        )
        # A name a cut-off batch did not answer today is asked for again first (module doc).
        due: list[tuple[str, str]] = [
            (symbol, "RETRY/INTERRUPTED") for symbol in interrupted_today(jobs, market, trading_date)
        ]
        due.extend((item.symbol, f"{item.tier}/{item.reason}") for item in plan.due)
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
            request_id, job = todays_request(store, market, symbol, trading_date)
            job = job or submit_analyze_symbol(
                state_dir,
                symbol=symbol,
                fallback_name=symbol,
                actor=ACTOR,
                market=market,
                request_id=request_id,
                requested_at=moment.isoformat(),
            )
            # Today's request already ran (SUCCEEDED, or FAILED with its reason): not again today
            # (an interrupted attempt is not an answer: todays_request gave the next one). No job
            # of the market is RUNNING here (recover_running closed a dead run's).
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
            _request_id, job = todays_request(store, market, symbol, trading_date)
            if job is None or job.status in (
                AnalyzeSymbolJobStatus.PENDING, AnalyzeSymbolJobStatus.RUNNING,
            ):
                left += 1
        refill = sum(n for why, n in picked.items() if why.startswith("SEC_REFILL"))
        retried = picked.get("RETRY/INTERRUPTED", 0)
        fresh = sum(plan.fresh.values())
        log(
            f"[{JOB}] {market} plan "
            + " ".join(f"{tier}={plan.seen.get(tier, 0)}(fresh {plan.fresh.get(tier, 0)})"
                       for tier in TIERS if plan.seen.get(tier))
            + f" · due={len({s for s, _ in due})} · today ran={used} budget={args.daily_budget}"
            + " · picked " + (", ".join(f"{why}={n}" for why, n in sorted(picked.items())) or "none")
        )
        batch = run_batch(
            market, queue[: args.limit], store=store, state_dir=Path(state_dir),
            observe_dir=Path(observe_dir), prefetch=steps_of[0], assemble=steps_of[1], log=log,
            discover=discovery, clock=clock,
        )
        succeeded, failed, preferred = batch.succeeded, batch.failed, batch.not_analyzed
        prefetch_failed = batch.prefetch_failed
        steps = (f" retried={retried} interrupted={batch.interrupted}"
                 f" prefetch_exit={batch.prefetch_exit} assemble_exit={batch.assemble_exit}")  # fmt: skip
        # left = due names this run did not reach (budget or --limit), plus queued requests past
        # --limit; already-run-today names are not "left" (they ran).
        log(
            f"[{JOB}] {market} runner_as_of={runner_as_of} fresh={fresh} sec_refill={refill} "
            f"drained={drained} ran={succeeded + failed + preferred} succeeded={succeeded} "
            f"failed={failed} preferred_not_analysed={preferred} "
            f"already_ran_today={terminal_today}{steps} "
            # left= stays the line's last field (the population test reads it there)
            f"left={left + max(len(queue) - args.limit, 0)}"
        )
        return EXIT_PROVIDER if failed or prefetch_failed else EXIT_OK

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



if __name__ == "__main__":
    raise SystemExit(main())
