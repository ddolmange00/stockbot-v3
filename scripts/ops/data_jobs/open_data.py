#!/usr/bin/env python3
"""Open/free sources (DAT-24 second half, observe-only, trading weight 0) — one phase of
``stockbot_io.jobs.ingest_open_data``.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\open_data.py --phase <phase>
        [--env-file env\\trade.env] [--canonical-root data\\lake\\canonical] [--features-root data\\lake\\features]
        [--symbol-master data\\lake\\canonical] [--state-dir data\\state] [--us-state-dir data\\us\\state]
        [--runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json ...]
        [--period 2026q2 | --backfill-quarters N --max-quarters N] [--dry-run]

| phase | collector | names (required ones marked *) | proposed slot (registration = operator) |
|---|---|---|---|
| ``us_trackers`` | ``luxalgo_mt`` all bundles, last 3 ingestion days | — | daily 02:10 KST (dump CI ≈ 15:15 UTC) |
| ``us_cot`` | ``cftc_cot`` last 4 report weeks | — | Sat 08:20 KST (Fri 15:30 ET release + margin) |
| ``us_shint`` | ``stock-filings finra-shint`` (Rust): FINRA public settlement-date files, last 45 days | — | daily 07:45 KST |
| ``us_official`` | ``stock-filings official-records`` (Rust): ClinicalTrials.gov · openFDA · USAspending records of the US company-analysis coverage, a week apart per ticker and source | ``SEC_USER_AGENT`` * (the User-Agent) | daily 06:40 KST |
| ``us_regsho`` | ``stock-filings finra-regsho`` (Rust): FINRA Reg SHO consolidated NMS daily files, the weekdays of the last 14 New York days | — | daily 08:10 KST (the evening's file posted; before the KR session) |
| ``us_treasury`` | ``stock-filings treasury-yields`` (Rust): the U.S. Treasury daily par yield curve CSV of the current year, 13 tenors 1 Mo-30 Yr → ``features`` ``MKT:US`` ``us_rate_ust_<tenor>`` | — | Tue-Sat 07:20 KST (the curve is posted after the New York close) |
| ``us_macro`` | ``stock-filings public-macro`` (Rust): public-domain Fed H.10 dollar indices and EUR/JPY/CNY/KRW, EIA WTI and Brent spot → ``features`` ``MKT:US`` ``us_macro_*`` (FRED is not used: its terms forbid storing its content) | — | daily 07:25 KST |
| ``us_av_est`` | ``av_estimates`` holdings → the runner's US interest → watchlist → US universe, minus symbols fetched within ``--fresh-days`` | ``ALPHA_VANTAGE_API_KEY`` * | daily 09:40 KST (after the 00:00 UTC budget reset) |
| ``us_fsds`` | ``sec_fsds`` latest quarter on the SEC list + not-yet-received earlier ones (ledger), or ``--period`` | ``SEC_USER_AGENT`` * | 10th of each month 03:30 KST |
| ``us_nport`` | ``stock-filings sec-nport`` (Rust): latest quarter on the SEC list + not-yet-received earlier ones (ledger), or ``--period`` | ``SEC_USER_AGENT`` * | registered: Sun 05:00 KST weekly |
| ``us_13f`` | ``stock-filings sec-13f`` (Rust): the ``--windows`` newest Form 13F filing windows on the SEC list the analysis lake lacks | ``SEC_USER_AGENT`` * | Sun 05:30 KST weekly (a window is published quarterly) |
| ``us_ftd`` | ``stock-filings sec-ftd`` (Rust): the ``--halves`` newest fails-to-deliver half months on the SEC list the analysis lake lacks | ``SEC_USER_AGENT`` * | Sun 06:30 KST weekly (published twice a month) |
| ``us_filings`` | ``stock-filings sec-filings`` (Rust): every US filer's SEC submissions → analysis ``sec_filings.v1`` (every filing, all forms) + ``sec_filers.v1`` (the read: SIC, coverage) — the filers with a filing in the last ten days' daily form index since their last read, never read (the first run = the 24-month backfill, ≈ 5,900 filers), not yet held back 731 days, or read a week ago; stops itself 5 min before its ``FILINGS_PHASES`` timeout | ``SEC_USER_AGENT`` * | Tue-Sat 19:10 KST (the New York day's daily index is posted; before ``STOCK Data screen_inputs US``) |
| ``us_relations`` | ``sampoq_sc`` then ``hp_tnic3`` then ``hp_vtnic10`` | ``SEC_USER_AGENT`` (for a ``--gvkey-map`` with CIKs) | 5th of each month 04:00 KST |
| ``kr_filings`` | ``stock-filings dart-filings`` (Rust): the KR filings list — OpenDART ``list.json`` of every listed company, all filing types, a receipt day and class at a time, the last 450 Seoul days not yet read whole and settled (the first run = the backfill, ≈ 2,000 calls); stops itself 5 min before its ``FILINGS_PHASES`` timeout | ``DART_API_KEY`` * | daily 19:55 KST (19:40 is dart_ds005 on the same key) |
| ``kr_kofia`` | ``kofia`` credit + market funds, last 7 days | ``DATA_GO_KR_API_KEY`` or ``CUSTOMS_API_KEY`` * (same portal key, separate 15094809 application) | weekdays 08:05 KST |
| ``kr_ksd_slb`` | ``ksd_slb`` rank (5 days) + per-ISIN history | ``DATA_GO_KR_API_KEY`` or ``CUSTOMS_API_KEY`` * (15157426 application) · ``KRX_OPENAPI_KEY`` | weekdays 19:50 KST |

``us_av_est``'s second group is the Rust runner's US interest — its held lots, then its open candidates
(``stockbot.analysis.holding_events.read_runner_interest`` over the ``--runtime-state``/``--shadow-config``
pairs, ``runtime.sqlite`` read-only; a stopped runner's last statement, its as-of logged). The legacy scan's
``US_*.json`` candidate files are not read (lead 6e 2026-10-14). Without the pairs the group is empty and the log
says NOT_CONFIGURED.

None of these touch the KIS quote key, so no runner-window restriction applies; lake contention is the only
constraint: phases writing ``events`` ``market=US`` (``us_trackers``, ``us_av_est``) take the same lock as
``kr_events --phase kis_us_rights`` (``kr_events-US``); the others hold ``open_data-<phase>``.

Alpha Vantage budget: the collector never calls without the existing ledger
(``stockbot.markets.us.sources.alpha_vantage.reserve_call``/``settle_call``, ``<us-state>/alpha_vantage_budget.json``,
free tier 25/day, the same file and lock as the legacy news/put-call cycle). This phase reserves with a cap of
``--av-daily-cap`` (default 20) so up to 5 calls stay for that cycle when it runs first on the same UTC day. Calls are
2 s apart; the per-second refusal text waits and retries the same symbol, the daily-limit text stops the day (recorded,
so a second run that UTC day calls nothing), and the progress file (``<state>/open_data/av_estimates/progress.json``)
lets the next run continue with the symbols not fetched within ``--fresh-days``.

N-PORT (lead 6e 2026-10-15): ``us_nport`` runs the Rust producer ``stock-filings sec-nport`` (``--filings-bin``,
default ``C:\\stock\\bin\\stock-filings.exe``) as a child process over ``--data-root`` (its ``lake/canonical`` and
``state``) — the Python provider held every holding as an object (6.4 GB on 2026-10-11). The child gets this process's
environment with ``SEC_USER_AGENT`` set to the loaded value (never on its command line); its JSON line goes to the log;
its exit code is the phase's. Edges go to ``relations source=sec_nport/period=<filing quarter>``; the producer refuses
until ``stock-filings nport-quarters migrate`` moved the year partitions, so the phase runs that move first
(DESK-1101-RUN P0-7, 11-03: it was refused 11-01 ``NPORT_QUARTER_MIGRATION_PENDING`` and every reader reads only the
quarter partitions — none existed): a no-op once its record covers every year; a move not proven stops the phase with
its code (``NPORT_QUARTER_MIGRATION_FAILED``). ``retire`` (the year partitions' delete through the lake GC) is never
run here — the owner's.

FINRA short interest (company_analysis US port, 8f handover 2026-10-15): ``us_shint`` runs ``stock-filings finra-shint``
the same way (no names; ``--data-root``, ``--dry-run``) — the same ``features`` ``us_shint`` rows the retired Python
collector wrote, a job manifest per partition in ``<data-root>/lake/jobs``. ``us_regsho`` runs ``stock-filings
finra-regsho`` alike: the Reg SHO daily short-sale volume into ``features`` ``us_regsho`` (the market-trackers dump that
was to carry it as ``us_shvol`` never reached the lake — measured 2026-10-15).

**Both FINRA phases are stopped (lead 2026-10-18)**: FINRA's terms allow its files and API only under an entitled account
(a free Public account is the owner's decision). The task 'STOCK Data open_data us_shint' is disabled and ``us_regsho`` is
not registered at install; stored rows keep being read, and the readers say 원천 정지 — 약관, Public 자격 계정 대기.

13F and FTD (lead 6e 2026-10-15): ``us_13f`` / ``us_ftd`` run ``stock-filings sec-13f`` / ``sec-ftd`` the same way into the
analysis lake (``lake/analysis``: ``sec_13f_filings.v1`` + ``sec_13f_holdings.v1``, ``sec_ftd_balances.v1``), replacing the
manual ``scripts/ingest_sec_13f.py`` / ``ingest_sec_ftd.py`` and their SQLite indexes (``data/observe/sec_13f`` read on 2026-08-13,
``data/observe/sec_ftd`` to ``cnsfails202608b`` on 2026-09-16, neither scheduled). A window or half month the lake holds is not
downloaded again.

SEC quarters (DAT-24d): the 2026-10-03 run handed ``--period 2026q3`` (the quarter before today) three days after the
quarter ended and both zips were HTTP 404 — not yet published (SEC posted 2025q4/2026q1/2026q2 1-7 weeks after the quarter
end). Without ``--period`` the collector now reads the SEC data-set page, takes the newest listed quarter plus the earlier
ones within ``--backfill-quarters`` that ``<state>/open_data/sec_quarters/<source>.json`` does not list as done, at most
``--max-quarters`` per run, and records an ended-but-unlisted quarter as a skip reason (exit 0).

Credentials: only the names the phase lists reach the collector's ``environ``. Each is read from ``--env-file``
(existing loader) and, when the file does not carry it, from this process's environment — the existing SEC
collectors run the same way (``SEC_USER_AGENT`` is a user environment variable on the desk PC, not a ``trade.env``
line: the first run on 2026-10-03 handed ``us_fsds``/``us_nport`` no name at all). The log says which names came from
where; no value is printed and nothing is written to ``os.environ``. A phase whose required name is in neither stops
before the collector, naming it.
"""

from __future__ import annotations

import argparse
import os
import subprocess
import sys
import time
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_PROVIDER,
    EXIT_USAGE,
    JobLog,
    add_common_arguments,
    call_collector,
    enter_cwd,
    run_job,
)
from _refdata import timed_out_lines

JOB = "open_data"
#: phase -> (collector sources in order, credential names, lock name)
PHASES: dict[str, tuple[tuple[str, ...], tuple[str, ...], str]] = {
    "us_trackers": (("luxalgo_mt",), (), "kr_events-US"),
    "us_cot": (("cftc_cot",), (), "open_data-us_cot"),
    "us_shint": (("finra_shint",), (), "open_data-us_shint"),
    "us_regsho": (("finra_regsho",), (), "open_data-us_regsho"),
    "us_official": (("official_records",), ("SEC_USER_AGENT",), "open_data-us_official"),
    "us_treasury": (("treasury",), (), "open_data-us_treasury"),
    "us_macro": (("public_macro",), (), "open_data-us_macro"),
    "us_av_est": (("av_estimates",), ("ALPHA_VANTAGE_API_KEY",), "kr_events-US"),
    "us_fsds": (("sec_fsds",), ("SEC_USER_AGENT",), "open_data-us_fsds"),
    "us_nport": (("sec_nport",), ("SEC_USER_AGENT",), "open_data-us_nport"),
    "us_13f": (("sec_13f",), ("SEC_USER_AGENT",), "open_data-us_13f"),
    "us_ftd": (("sec_ftd",), ("SEC_USER_AGENT",), "open_data-us_ftd"),
    "us_filings": (("sec_filings",), ("SEC_USER_AGENT",), "open_data-us_filings"),
    "us_relations": (
        ("sampoq_sc", "hp_tnic3", "hp_vtnic10"),
        ("SEC_USER_AGENT",),
        "open_data-us_relations",
    ),
    "kr_filings": (("dart_filings",), ("DART_API_KEY",), "open_data-kr_filings"),
    "kr_kofia": (("kofia",), ("DATA_GO_KR_API_KEY", "CUSTOMS_API_KEY"), "open_data-kr_kofia"),
    "kr_ksd_slb": (
        ("ksd_slb",),
        ("DATA_GO_KR_API_KEY", "CUSTOMS_API_KEY", "KRX_OPENAPI_KEY"),
        "open_data-kr_ksd_slb",
    ),
}
#: phase -> name groups the collector cannot run without (one name of each group).
REQUIRED: dict[str, tuple[tuple[str, ...], ...]] = {
    "us_av_est": (("ALPHA_VANTAGE_API_KEY",),),
    "us_fsds": (("SEC_USER_AGENT",),),
    "us_nport": (("SEC_USER_AGENT",),),
    "us_official": (("SEC_USER_AGENT",),),
    "us_13f": (("SEC_USER_AGENT",),),
    "us_ftd": (("SEC_USER_AGENT",),),
    "us_filings": (("SEC_USER_AGENT",),),
    "kr_filings": (("DART_API_KEY",),),
    "kr_kofia": (("DATA_GO_KR_API_KEY", "CUSTOMS_API_KEY"),),
    "kr_ksd_slb": (("DATA_GO_KR_API_KEY", "CUSTOMS_API_KEY"),),
}
LOCK_WAIT_S = 900.0
#: How long before its timeout a self-stopping producer (:data:`SELF_STOPPING`) is told to stop.
FILINGS_MARGIN_S = 300.0
#: The phases whose producer is given ``--deadline-ns`` (the job's timeout less :data:`FILINGS_MARGIN_S`): it stops,
#: commits what it read and prints its summary instead of being killed. kr_filings 10-19..10-24 was killed at 3,600 s
#: every run — the reads after its last 20-day commit and its closing summary were lost.
SELF_STOPPING = ("us_filings", "kr_filings")
DEFAULT_AV_CAP = 20
#: us_nport's producer (Rust) and how long a run may take (up to 5 quarters of ~460 MB zips).
DEFAULT_FILINGS_BIN = r"C:\stock\bin\stock-filings.exe"
NPORT_TIMEOUT_S = 7200.0
#: The one-time move of the year partitions (2,983,689 rows in the 11-01 dry run); a no-op once recorded.
NPORT_MIGRATE_TIMEOUT_S = 3600.0
#: The Rust SEC bulk producers: phase -> (command, timeout). 13F: up to 4 windows of ~95 MB zips, ~3.5 M lines each.
FILINGS_PHASES: dict[str, tuple[str, float]] = {
    "us_nport": ("sec-nport", NPORT_TIMEOUT_S),
    "us_13f": ("sec-13f", 7200.0),
    "us_ftd": ("sec-ftd", 1800.0),
    # The US filings list (FINAL-FORM T4.3, FLOW-1018 §1-1): the first run reads ≈ 5,900 submissions and the older
    # pages of the heavy filers (the 24-month backfill, ≈ 1 h at SEC's pace); a daily run ≈ 2,000 requests.
    "us_filings": ("sec-filings", 5400.0),
    # FINRA (company_analysis US port, 8f 2026-10-15): four ~3 MB settlement files · ten small daily files.
    "us_shint": ("finra-shint", 900.0),
    "us_regsho": ("finra-regsho", 900.0),
    # The official-sector records (company_analysis US port): ~1 request a second, a week apart per name.
    "us_official": ("official-records", 1800.0),
    # The KR filings list (company_analysis KR port, lead 6e 2026-10-15): ≈ 2,000 list pages the first run (the
    # 450-day backfill, a request each 150 ms plus DART's answer), tens a day after.
    "kr_filings": ("dart-filings", 3600.0),
    # The desk's macro panel (f1 2026-10-18, DESK-1018 §5.5): one Treasury CSV of the year · two H.10 CSVs and two EIA pages.
    "us_treasury": ("treasury-yields", 300.0),
    "us_macro": ("public-macro", 600.0),
}


def load_names(
    env_file: str | Path | None, names: tuple[str, ...], process_env: Mapping[str, str]
) -> tuple[dict[str, str], list[str], list[str]]:
    """Only ``names``: the file's value when it has one, else this process's environment.

    Returns (values, names taken from the file, names taken from the process environment).
    """
    from_file: dict[str, str] = {}
    if env_file is not None:
        from stockbot.shared.utils.env_loader import load_env

        settings = load_env(env_file)
        from_file = {n: settings.get(n) or "" for n in names if (settings.get(n) or "").strip()}
    environ = dict(from_file)
    from_process = []
    for name in names:
        if name not in environ and (process_env.get(name) or "").strip():
            environ[name] = process_env[name]
            from_process.append(name)
    return environ, sorted(from_file), sorted(from_process)


def priority_symbols(
    state_dir: Path, us_state_dir: Path, deployments: Sequence[tuple[Path, Sequence[Path]]] = (),
) -> tuple[list[str], dict[str, int], list[str]]:
    """보유 → 러너 US 관심(보유 → 열린 후보) → 관심종목 → 패키지 US 유니버스(중복 제거, 순서 유지). 파일은
    읽기만, 심볼 칸만.

    보유 = Toss 계좌(``<state>/toss_account.sqlite``, 읽기 전용 — ``scripts/ops/toss_holdings.py``) + 수동
    ``manual_positions.json``. 러너 관심 = ``holding_events.read_runner_interest(deployments, "US")``. 세 번째
    값 = 계좌·러너를 읽은 결과 줄(NOT_READY·NOT_CONFIGURED 면 사유, 러너 as-of) — 호출자가 로그에 남긴다.
    """
    ops = Path(__file__).resolve().parents[1]
    if str(ops) not in sys.path:
        sys.path.insert(0, str(ops))
    from backfill_minute_bars import holding_symbols, watchlist_symbols
    from stockbot_io.universe import US_DEFAULT_UNIVERSE, load_universe
    from toss_holdings import read_toss_holdings

    from stockbot.analysis.holding_events import read_runner_interest

    groups: list[tuple[str, list[str]]] = []
    held = read_toss_holdings(state_dir / "toss_account.sqlite")
    groups.append(("holdings", sorted(held.symbols["US"])))
    for folder in (state_dir, us_state_dir):
        path = folder / "manual_positions.json"
        if path.is_file():
            groups.append(("holdings", holding_symbols(path, "US")))
    runner = read_runner_interest(deployments, "US")
    groups.append(("runner", list(runner.symbols)))
    for folder in (us_state_dir, state_dir):
        path = folder / "watchlist.json"
        if path.is_file():
            groups.append(("watchlist", watchlist_symbols(path, "US")))
    groups.append(("universe", [m.symbol for m in load_universe(US_DEFAULT_UNIVERSE).members]))
    out: list[str] = []
    counts: dict[str, int] = {}
    for label, symbols in groups:
        for symbol in symbols:
            if symbol not in out:
                out.append(symbol)
                counts[label] = counts.get(label, 0) + 1
    return out, counts, [held.describe(), runner.describe()]


class AvLedger:
    """기존 Alpha Vantage 예산 원장(``reserve_call``/``settle_call``)을 collector 의 원장 계약으로."""

    def __init__(self, us_state_dir: Path, cap: int) -> None:
        from stockbot.markets.us.sources import alpha_vantage as av

        self._av = av
        self._state = us_state_dir
        self._cap = cap

    def reserve(self, function: str) -> tuple[bool, str | None]:
        decision = self._av.reserve_call(self._state, function=function, daily_cap=self._cap)
        return (
            decision.allowed,
            None if decision.allowed else f"{decision.reason} {decision.used}/{decision.cap}",
        )

    def settle(self, function: str, outcome: str) -> None:
        self._av.settle_call(self._state, function=function, outcome=outcome)


def collector_argv(
    source: str, args: argparse.Namespace, environ: dict[str, str], **extra: Any
) -> list[str]:
    argv = [
        "--source",
        source,
        "--canonical-root",
        args.canonical_root,
        "--features-root",
        args.features_root,
        "--symbol-master",
        args.symbol_master,
        "--state-dir",
        args.state_dir,
    ]
    if source in ("kofia", "ksd_slb"):
        key_env = "DATA_GO_KR_API_KEY" if environ.get("DATA_GO_KR_API_KEY") else "CUSTOMS_API_KEY"
        argv += ["--api-key-env", key_env]
    if source == "ksd_slb" and environ.get("KRX_OPENAPI_KEY"):
        argv.append("--krx-isin")
    if source in ("sec_fsds", "sec_nport"):
        # 기간 생략 = collector 가 SEC 게시 목록 + 받은 분기 원장으로 정한다(오늘 날짜로 분기를 짐작하지 않는다).
        if args.period:
            argv += ["--period", args.period]
        if args.backfill_quarters is not None:
            argv += ["--backfill-quarters", str(args.backfill_quarters)]
        if args.max_quarters is not None:
            argv += ["--max-quarters", str(args.max_quarters)]
    if source.startswith("hp_") and args.gvkey_map:
        argv += ["--gvkey-map", args.gvkey_map]
    if extra.get("symbols"):
        argv += ["--symbols", ",".join(extra["symbols"])]
    if source == "av_estimates" and args.fresh_days is not None:
        argv += ["--fresh-days", str(args.fresh_days)]
    argv.append("--dry-run" if args.dry_run else "--commit")
    return argv


def nport_argv(args: argparse.Namespace) -> list[str]:
    """``stock-filings sec-nport`` for this run — the quarter rule is the producer's (no ``--period`` = the SEC list
    and the received-quarter ledger)."""
    argv = [args.filings_bin, "sec-nport", "--data-root", args.data_root]
    if args.period:
        argv += ["--period", args.period]
    if args.backfill_quarters is not None:
        argv += ["--backfill-quarters", str(args.backfill_quarters)]
    if args.max_quarters is not None:
        argv += ["--max-quarters", str(args.max_quarters)]
    if args.dry_run:
        argv.append("--dry-run")
    return argv


def nport_migrate_argv(args: argparse.Namespace) -> list[str]:
    """``stock-filings nport-quarters migrate`` before the producer (module doc, N-PORT): additive — the quarter
    partitions are written and the record kept; the year partitions stay (every reader reads only the quarter
    partitions, ``stock_analysis::nport::quarter_partitions``) until ``retire``, which is the owner's (it leads to
    the lake GC's delete) and never run here."""
    argv = [args.filings_bin, "nport-quarters", "migrate", "--data-root", args.data_root]
    if args.dry_run:
        argv.append("--dry-run")
    return argv


def filings_argv(args: argparse.Namespace) -> list[str]:
    """The phase's ``stock-filings`` command line — the source rule is the producer's."""
    if args.phase == "us_nport":
        return nport_argv(args)
    command, _ = FILINGS_PHASES[args.phase]
    argv = [args.filings_bin, command, "--data-root", args.data_root]
    if args.phase == "us_13f" and args.windows is not None:
        argv += ["--windows", str(args.windows)]
    if args.phase == "us_ftd" and args.halves is not None:
        argv += ["--halves", str(args.halves)]
    if args.phase in SELF_STOPPING:
        # The producer stops itself (and commits what it read) before the job's timeout kills it.
        _, timeout_s = FILINGS_PHASES[args.phase]
        deadline = time.time_ns() + int((timeout_s - FILINGS_MARGIN_S) * 1_000_000_000)
        argv += ["--deadline-ns", str(deadline)]
    if args.dry_run:
        argv.append("--dry-run")
    return argv


def run_binary(argv: list[str], env: Mapping[str, str], timeout_s: float) -> tuple[int, str]:
    """One child process: (exit code, its output). A timeout = (-1, what it printed until then + why) — a killed
    child's failure lines reach the job log (10-19..10-24 every kr_filings run lost its ``*_TRANSPORT kind=…`` text
    this way: only ``timed out after 3600s`` was logged); a start failure = (-1, why)."""
    try:
        proc = subprocess.run(
            argv,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            env=dict(env),
            timeout=timeout_s,
            check=False,
        )
    except subprocess.TimeoutExpired as exc:
        said = timed_out_lines(exc)
        return -1, "\n".join([*said, f"timed out after {timeout_s:.0f}s"])
    except OSError as exc:
        return -1, f"could not start: {exc}"
    return proc.returncode, proc.stdout + proc.stderr


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--phase", required=True, choices=sorted(PHASES))
    parser.add_argument("--canonical-root", default="data/lake/canonical")
    parser.add_argument("--features-root", default="data/lake/features")
    parser.add_argument("--symbol-master", default="data/lake/canonical")
    parser.add_argument("--state-dir", default="data/state", help="cache · logs · lock")
    parser.add_argument(
        "--us-state-dir", default="data/us/state", help="Alpha Vantage budget ledger · US watchlist"
    )
    parser.add_argument(
        "--runtime-state", action="append", default=[],
        help="us_av_est: Rust runner state directory (runtime.sqlite, read-only) — paired in order with --shadow-config",
    )
    parser.add_argument(
        "--shadow-config", action="append", default=[],
        help="us_av_est: that deployment's shadow_config.v1 (instrument -> market, symbol)",
    )
    parser.add_argument(
        "--period",
        default=None,
        help="us_fsds/us_nport quarter (default: decided by the collector from the SEC list + ledger)",
    )
    parser.add_argument(
        "--backfill-quarters",
        type=int,
        default=None,
        help="us_fsds/us_nport: quarters before the newest listed one (collector default fsds 8 · nport 4)",
    )
    parser.add_argument(
        "--max-quarters",
        type=int,
        default=None,
        help="us_fsds/us_nport: quarters per run (collector default fsds 9 · nport 5 = the whole default range on the first run)",
    )
    parser.add_argument(
        "--gvkey-map", default=None, help="us_relations: gvkey crosswalk CSV (operator supplied)"
    )
    parser.add_argument("--av-daily-cap", type=int, default=DEFAULT_AV_CAP)
    parser.add_argument(
        "--fresh-days",
        type=int,
        default=None,
        help="us_av_est: skip symbols fetched within this many days (collector default 7)",
    )
    parser.add_argument(
        "--windows", type=int, default=None,
        help="us_13f: the newest SEC filing windows kept current (producer default 4)",
    )
    parser.add_argument(
        "--halves", type=int, default=None,
        help="us_ftd: the newest SEC half months kept current (producer default 24)",
    )
    parser.add_argument(
        "--data-root", default="data",
        help="us_nport/us_13f/us_ftd/us_shint/us_regsho: the producer's data root (lake/canonical, lake/analysis, lake/features, state)",
    )
    parser.add_argument(
        "--filings-bin", default=DEFAULT_FILINGS_BIN,
        help="us_nport/us_13f/us_ftd/us_shint/us_regsho: the stock-filings executable",
    )
    parser.add_argument("--dry-run", action="store_true", help="collector dry-run (no commit)")
    return parser


def main(
    argv: list[str] | None = None,
    *,
    collector=None,
    binary=None,
    process_env: Mapping[str, str] | None = None,
) -> int:
    args = build_parser().parse_args(argv)
    if len(args.runtime_state) != len(args.shadow_config):
        print("--runtime-state and --shadow-config must be given in pairs", file=sys.stderr)
        return EXIT_USAGE
    enter_cwd(args.cwd)
    deployments = tuple(
        (Path(state), (Path(config),))
        for state, config in zip(args.runtime_state, args.shadow_config, strict=True)
    )
    state_dir = Path(args.state_dir)
    sources, names, lock = PHASES[args.phase]
    process = os.environ if process_env is None else process_env

    def body(log: JobLog) -> int:
        environ: dict[str, str] = {}
        if names:
            env_file = args.env_file if Path(args.env_file).is_file() else None
            if env_file is None:
                log(
                    f"[{JOB}] {args.phase}: credential file not found — {args.env_file} "
                    "(process environment only)"
                )
            environ, from_file, from_process = load_names(env_file, names, process)
            log(
                f"[{JOB}] {args.phase}: names loaded {sorted(environ)} "
                f"(env-file {from_file} · process env {from_process})"
            )
        missing = [
            group
            for group in REQUIRED.get(args.phase, ())
            if not any(environ.get(name) for name in group)
        ]
        if missing:
            wanted = "; ".join(" or ".join(group) for group in missing)
            log(
                f"[{JOB}] {args.phase}: required name missing — {wanted} "
                "(neither --env-file nor the process environment has it)"
            )
            return EXIT_USAGE
        if args.phase in FILINGS_PHASES:
            return run_filings(log, environ)
        run = collector
        if run is None:
            from stockbot_io.jobs.ingest_open_data import main as run
        worst = EXIT_OK
        for source in sources:
            kwargs: dict[str, Any] = {"environ": environ}
            extra: dict[str, Any] = {}
            if source == "av_estimates":
                symbols, counts, sources_read = priority_symbols(
                    state_dir, Path(args.us_state_dir), deployments
                )
                for line in sources_read:
                    log(f"[{JOB}] {args.phase}: {line}")
                log(f"[{JOB}] {args.phase}: priority {counts}")
                extra["symbols"] = symbols
                kwargs["ledger"] = AvLedger(Path(args.us_state_dir), args.av_daily_cap)
            code = call_collector(
                log,
                f"[{JOB}] {args.phase}/{source}:",
                run,
                collector_argv(source, args, environ, **extra),
                **kwargs,
            )
            worst = max(worst, code)
        return worst

    def run_filings(log: JobLog, environ: dict[str, str]) -> int:
        _command, timeout_s = FILINGS_PHASES[args.phase]
        prefix = f"[{JOB}] {args.phase}/{sources[0]}:"
        if binary is None and not Path(args.filings_bin).is_file():
            log(f"{prefix} executable not found — {args.filings_bin} (not installed: nothing read)")
            return EXIT_PROVIDER
        child = dict(process)
        child.update(environ)
        if args.phase == "us_nport":
            # The year partitions move to filing quarters first (a no-op once the record covers them); a move that
            # fails or is not proven stops the phase with its own code — the producer would refuse anyway.
            margv = nport_migrate_argv(args)
            mcode, moutput = (binary or run_binary)(margv, child, NPORT_MIGRATE_TIMEOUT_S)
            for line in moutput.splitlines():
                if line.strip():
                    log(f"{prefix} {line}")
            log(f"{prefix} {Path(margv[0]).name} nport-quarters migrate exit={mcode}")
            if mcode != 0:
                log(
                    f"{prefix} NPORT_QUARTER_MIGRATION_FAILED: exit={mcode} — sec-nport not run "
                    "(2 = undated rows or parity not proven, 3 = lake)"
                )
                return mcode if mcode > 0 else EXIT_PROVIDER
        argv = filings_argv(args)
        code, output = (binary or run_binary)(argv, child, timeout_s)
        for line in output.splitlines():
            if line.strip():
                log(f"{prefix} {line}")
        log(f"{prefix} {Path(argv[0]).name} {argv[1]} exit={code}")
        return code if code >= 0 else EXIT_PROVIDER

    return run_job(JOB, state_dir, body, lock_name=lock, lock_wait_s=LOCK_WAIT_S)


if __name__ == "__main__":
    raise SystemExit(main())
