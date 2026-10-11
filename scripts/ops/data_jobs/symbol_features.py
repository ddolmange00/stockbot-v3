#!/usr/bin/env python3
"""Observe-only instrument-scope KIS features (DAT-24) — one phase of
``stockbot_io.jobs.ingest_symbol_features``.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\symbol_features.py
        --phase kr_est|kr_flow|kr_short|us_rank [--env-file env\\trade.env] [--lake-root data\\lake\\features]
        [--symbol-master data\\lake\\canonical] [--universe data\\state\\kis_sector_master.json]
        [--state-dir data\\state] [--max-calls N] [--symbols 088260,950130] [--dry-run]

| phase | collector call | proposed slot (registration = operator) |
|---|---|---|
| ``kr_est`` | ``--set kr_est`` (HHKST668300C0 종목추정실적, one call per ordinary share ≈ 2,700 · ≈ 7 min) | KR 20:10 KST weekdays — a daily snapshot is the estimate revision history |
| ``kr_flow`` | ``--set kr_pgm_stk --set kr_trdvol`` (FHPPG04650201 · FHKST03010800, two calls per share ≈ 14 min) | KR 20:30 KST weekdays (after the 18:30 settle margin) |
| ``kr_short`` | ``--set kr_loan --set kr_ssts`` (HHPST074500C0 daily lending · FHPST04830000 daily short sales, two calls per share ≈ 14 min; lending rows settle at 07:00 KST the next day) | KR 20:50 KST weekdays (after ``kr_flow``, before ``screen_inputs`` 21:30) — DAT-27 short-surge proxy input |
| ``us_rank`` | ``--set us_rank --set us_ind`` (5 rankings × NAS/NYS/AMS + industry members) | 07:00 KST Tue-Sat (after the US close + margin, before the KR pre-open window) |
| ``kr_status`` | ``--set kr_status`` (FHKST01010100 inquire-price status fields, one call per ordinary share ≈ 2,700 · ≈ 7 min) | KR 07:40 KST weekdays (before the 08:30 pre-open window; KRX designations announced the evening before are in force) |
| ``kr_status_hot`` | ``--set kr_status --hot-demand <runner state>/hot_demand.v1.json --allow-market-hours`` (held · pending · scenario-ready only, ≤ 60 calls) | every 15 min 09:00-15:30 KST weekdays (intraday 거래정지 · 지정 changes) |

The collector writes ``data/lake/features/features/market=<M>/scope=INSTRUMENT/set=<set>/period=<UTC
month>`` keyed by the symbol-master id, so nothing is committed for a symbol the master cannot
resolve. No decision reads these rows (observe-only, trading weight 0). The quote key is the
runner's: the collector refuses the KR/US regular-session windows and paces at 0.15 s; a phase's
``--max-calls`` default caps one run (KIS budget ≈ 6.7 calls/s).

Credentials: only ``KIS_QUOTE_*`` (plus the quote namespace's forbidden names so the provider's own
firewall still fires) are loaded from ``--env-file`` and handed to the collector's ``environ``. Each
market takes one lock (``symbol_features-<M>``): the KR phases share none of their partitions but
share the quote budget, so they run one after the other.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import EXIT_USAGE, JobLog, add_common_arguments, call_collector, enter_cwd, run_job

JOB = "symbol_features"
KIS_QUOTE_NAMES = (
    "KIS_QUOTE_APP_KEY",
    "KIS_QUOTE_APP_SECRET",
    "KIS_QUOTE_ENV",
    "KIS_QUOTE_BASE_URL",
)
#: phase -> (sets, market, per-symbol universe needed, default max calls, lock wait seconds)
PHASES: dict[str, tuple[tuple[str, ...], str, bool, int, float]] = {
    "kr_est": (("kr_est",), "KR", True, 3_000, 1_800.0),
    "kr_flow": (("kr_pgm_stk", "kr_trdvol"), "KR", True, 6_000, 1_800.0),
    "kr_short": (("kr_loan", "kr_ssts"), "KR", True, 6_000, 1_800.0),
    "us_rank": (("us_rank", "us_ind"), "US", False, 1_000, 900.0),
    "kr_status": (("kr_status",), "KR", True, 3_000, 1_800.0),
    "kr_status_hot": (("kr_status",), "KR", True, 60, 120.0),
}


def credential_names() -> tuple[str, ...]:
    from stockbot_io.providers.kis import FORBIDDEN_QUOTE_VARS

    return (*KIS_QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS)


def load_names(env_file: str | Path, names: tuple[str, ...]) -> dict[str, str]:
    from stockbot.shared.utils.env_loader import load_env

    settings = load_env(env_file)
    return {name: settings.get(name) or "" for name in names if name in settings}


def collector_argv(
    phase: str,
    *,
    lake_root: str,
    symbol_master: str,
    universe: str,
    state_dir: str,
    dry_run: bool,
    max_calls: int | None = None,
    hot_demand: str | None = None,
    history_sessions: int | None = None,
    symbols: str | None = None,
) -> list[str]:
    sets, _market, per_symbol, default_calls, _wait = PHASES[phase]
    argv: list[str] = []
    for name in sets:
        argv += ["--set", name]
    argv += ["--lake-root", lake_root, "--symbol-master", symbol_master]
    argv += ["--token-cache-dir", state_dir, "--max-calls", str(max_calls or default_calls)]
    if phase == "kr_status_hot":
        if not hot_demand:
            raise ValueError("kr_status_hot needs --hot-demand (the runner's hot_demand.v1.json)")
        if symbols:
            raise ValueError("kr_status_hot reads its targets from --hot-demand, not --symbols")
        # Inside the session on purpose: ≤ 60 inquire-price calls on the shared quote key, once per run.
        argv += ["--hot-demand", hot_demand, "--allow-market-hours"]
    elif per_symbol and symbols:
        # A named sample instead of the universe file — e.g. a dry-run that checks a security kind the
        # universe does not list yet (lead 2026-10-11: kr_status on REIT · fund · KDR · foreign shares).
        argv += ["--symbols", symbols]
    elif per_symbol:
        argv += ["--universe", universe]
        if phase == "kr_status":
            # The runner's KR universe beyond the ordinary shares (REIT · fund · KDR · foreign shares,
            # readiness follow-up ② 2026-10-11): the symbol_dictionary job's master of every KIS kind.
            argv += ["--status-dictionary", str(Path(state_dir) / "symbol_dictionary.json")]
    if history_sessions is not None:
        # A one-time backfill of the history sets (the daily slot keeps the collector default).
        argv += ["--history-sessions", str(history_sessions)]
    argv.append("--dry-run" if dry_run else "--commit")
    return argv


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--phase", required=True, choices=sorted(PHASES))
    parser.add_argument("--lake-root", default="data/lake/features")
    parser.add_argument("--symbol-master", default="data/lake/canonical")
    parser.add_argument("--universe", default="data/state/kis_sector_master.json")
    parser.add_argument("--state-dir", default="data/state", help="token cache · logs · lock")
    parser.add_argument("--max-calls", type=int, default=None)
    parser.add_argument("--hot-demand", default=None, help="kr_status_hot: the runner's hot_demand.v1.json")
    parser.add_argument(
        "--history-sessions", type=int, default=None, help="history sets: sessions back (backfill)"
    )
    parser.add_argument(
        "--symbols", default=None,
        help="per-symbol phases: comma-separated codes instead of --universe (a sample run)",
    )
    parser.add_argument("--dry-run", action="store_true", help="collector dry-run (no commit)")
    return parser


def main(argv: list[str] | None = None, *, collector=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    state_dir = Path(args.state_dir)
    _sets, market, _per_symbol, _calls, wait = PHASES[args.phase]

    def body(log: JobLog) -> int:
        if not Path(args.env_file).is_file():
            log(f"[{JOB}] {args.phase}: credential file not found — {args.env_file}")
            return EXIT_USAGE
        environ = load_names(args.env_file, credential_names())
        log(f"[{JOB}] {args.phase}: names loaded {sorted(environ)}")
        run = collector
        if run is None:
            from stockbot_io.jobs.ingest_symbol_features import main as run
        return call_collector(
            log,
            f"[{JOB}] {args.phase}:",
            run,
            collector_argv(
                args.phase,
                lake_root=args.lake_root,
                symbol_master=args.symbol_master,
                universe=args.universe,
                state_dir=str(state_dir),
                dry_run=args.dry_run,
                max_calls=args.max_calls,
                hot_demand=args.hot_demand,
                history_sessions=args.history_sessions,
                symbols=args.symbols,
            ),
            environ=environ,
        )

    return run_job(JOB, state_dir, body, lock_name=f"{JOB}-{market}", lock_wait_s=wait)


if __name__ == "__main__":
    raise SystemExit(main())
