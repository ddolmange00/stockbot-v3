#!/usr/bin/env python3
"""Open/free sources (DAT-24 second half, observe-only, trading weight 0) — one phase of
``stockbot_io.jobs.ingest_open_data``.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\open_data.py --phase <phase>
        [--env-file env\\trade.env] [--canonical-root data\\lake\\canonical] [--features-root data\\lake\\features]
        [--symbol-master data\\lake\\canonical] [--state-dir data\\state] [--us-state-dir data\\us\\state]
        [--period 2026q2] [--dry-run]

| phase | collector | names loaded from --env-file | proposed slot (registration = operator) |
|---|---|---|---|
| ``us_trackers`` | ``luxalgo_mt`` all bundles, last 3 ingestion days | — | daily 02:10 KST (dump CI ≈ 15:15 UTC) |
| ``us_cot`` | ``cftc_cot`` last 4 report weeks | — | Sat 08:20 KST (Fri 15:30 ET release + margin) |
| ``us_shint`` | ``finra_shint`` last 45 settlement days | ``FINRA_API_CLIENT_ID/SECRET`` (optional) | daily 07:45 KST |
| ``us_cboe`` | ``cboe`` index history + P/C archive, last 10 days | — | Tue-Sat 07:50 KST |
| ``us_av_est`` | ``av_estimates`` holdings → candidates → watchlist → US universe | ``ALPHA_VANTAGE_API_KEY`` | daily 09:40 KST (after the 00:00 UTC budget reset) |
| ``us_fsds`` | ``sec_fsds`` previous calendar quarter (or ``--period``) | ``SEC_USER_AGENT`` | 10th of each month 03:30 KST |
| ``us_nport`` | ``sec_nport`` previous calendar quarter (or ``--period``) | ``SEC_USER_AGENT`` | 12th of Mar/Jun/Sep/Dec 03:30 KST |
| ``us_relations`` | ``sampoq_sc`` then ``hp_tnic3`` then ``hp_vtnic10`` | ``SEC_USER_AGENT`` (for a ``--gvkey-map`` with CIKs) | 5th of each month 04:00 KST |
| ``kr_kofia`` | ``kofia`` credit + market funds, last 7 days | ``DATA_GO_KR_API_KEY`` (else ``CUSTOMS_API_KEY`` — same portal key, separate 15094809 application) | weekdays 08:05 KST |
| ``kr_ksd_slb`` | ``ksd_slb`` rank (5 days) + per-ISIN history | ``DATA_GO_KR_API_KEY``/``CUSTOMS_API_KEY`` · ``KRX_OPENAPI_KEY`` | weekdays 19:50 KST |

None of these touch the KIS quote key, so no runner-window restriction applies; lake contention is the only
constraint: phases writing ``events`` ``market=US`` (``us_trackers``, ``us_av_est``) take the same lock as
``kr_events --phase kis_us_rights`` (``kr_events-US``); the others hold ``open_data-<phase>``.

Alpha Vantage budget: the collector never calls without the existing ledger
(``stockbot.markets.us.sources.alpha_vantage.reserve_call``/``settle_call``, ``<us-state>/alpha_vantage_budget.json``,
free tier 25/day, the same file and lock as the legacy news/put-call cycle). This phase reserves with a cap of
``--av-daily-cap`` (default 20) so up to 5 calls stay for that cycle when it runs first on the same UTC day.

Credentials: only the names listed are loaded (existing loader, trading names dropped) and handed to the
collector's ``environ``; nothing enters ``os.environ`` and no value is printed.
"""

from __future__ import annotations

import argparse
import sys
from datetime import UTC, date, datetime
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_USAGE,
    JobLog,
    add_common_arguments,
    call_collector,
    enter_cwd,
    run_job,
)

JOB = "open_data"
#: phase -> (collector sources in order, credential names, lock name)
PHASES: dict[str, tuple[tuple[str, ...], tuple[str, ...], str]] = {
    "us_trackers": (("luxalgo_mt",), (), "kr_events-US"),
    "us_cot": (("cftc_cot",), (), "open_data-us_cot"),
    "us_shint": (
        ("finra_shint",),
        ("FINRA_API_CLIENT_ID", "FINRA_API_CLIENT_SECRET"),
        "open_data-us_shint",
    ),
    "us_cboe": (("cboe",), (), "open_data-us_cboe"),
    "us_av_est": (("av_estimates",), ("ALPHA_VANTAGE_API_KEY",), "kr_events-US"),
    "us_fsds": (("sec_fsds",), ("SEC_USER_AGENT",), "open_data-us_fsds"),
    "us_nport": (("sec_nport",), ("SEC_USER_AGENT",), "open_data-us_nport"),
    "us_relations": (
        ("sampoq_sc", "hp_tnic3", "hp_vtnic10"),
        ("SEC_USER_AGENT",),
        "open_data-us_relations",
    ),
    "kr_kofia": (("kofia",), ("DATA_GO_KR_API_KEY", "CUSTOMS_API_KEY"), "open_data-kr_kofia"),
    "kr_ksd_slb": (
        ("ksd_slb",),
        ("DATA_GO_KR_API_KEY", "CUSTOMS_API_KEY", "KRX_OPENAPI_KEY"),
        "open_data-kr_ksd_slb",
    ),
}
LOCK_WAIT_S = 900.0
DEFAULT_AV_CAP = 20


def load_names(env_file: str | Path, names: tuple[str, ...]) -> dict[str, str]:
    from stockbot.shared.utils.env_loader import load_env

    settings = load_env(env_file)
    return {name: settings.get(name) or "" for name in names if name in settings}


def previous_quarter(today: date) -> str:
    """오늘이 속한 분기의 바로 앞 분기(``2026q2``) — SEC 분기 데이터셋은 분기가 끝난 뒤 게시된다."""
    quarter = (today.month - 1) // 3 + 1
    year, quarter = (today.year, quarter - 1) if quarter > 1 else (today.year - 1, 4)
    return f"{year}q{quarter}"


def priority_symbols(
    state_dir: Path, us_state_dir: Path, data_root: Path
) -> tuple[list[str], dict[str, int]]:
    """보유 → 후보 → 관심 → 패키지 US 유니버스(중복 제거, 순서 유지). 파일은 읽기만, 심볼 칸만."""
    ops = Path(__file__).resolve().parents[1]
    if str(ops) not in sys.path:
        sys.path.insert(0, str(ops))
    from backfill_minute_bars import candidate_symbols, holding_symbols, watchlist_symbols
    from stockbot_io.universe import US_DEFAULT_UNIVERSE, load_universe

    groups: list[tuple[str, list[str]]] = []
    for name in ("external_broker_snapshot.json", "manual_positions.json"):
        for folder in (state_dir, us_state_dir):
            path = folder / name
            if path.is_file():
                groups.append(("holdings", holding_symbols(path, "US")))
    candidates_dir = data_root / "us" / "observe" / "candidates"
    if candidates_dir.is_dir():
        groups.append(("candidates", candidate_symbols(candidates_dir, "US")[0]))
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
    return out, counts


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
        argv += ["--period", args.period or previous_quarter(datetime.now(UTC).date())]
    if source.startswith("hp_") and args.gvkey_map:
        argv += ["--gvkey-map", args.gvkey_map]
    if extra.get("symbols"):
        argv += ["--symbols", ",".join(extra["symbols"])]
    argv.append("--dry-run" if args.dry_run else "--commit")
    return argv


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
    parser.add_argument("--data-root", default="data")
    parser.add_argument(
        "--period", default=None, help="us_fsds/us_nport quarter (default: previous quarter)"
    )
    parser.add_argument(
        "--gvkey-map", default=None, help="us_relations: gvkey crosswalk CSV (operator supplied)"
    )
    parser.add_argument("--av-daily-cap", type=int, default=DEFAULT_AV_CAP)
    parser.add_argument("--dry-run", action="store_true", help="collector dry-run (no commit)")
    return parser


def main(argv: list[str] | None = None, *, collector=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    state_dir = Path(args.state_dir)
    sources, names, lock = PHASES[args.phase]

    def body(log: JobLog) -> int:
        environ: dict[str, str] = {}
        if names:
            if not Path(args.env_file).is_file():
                log(f"[{JOB}] {args.phase}: credential file not found — {args.env_file}")
                return EXIT_USAGE
            environ = load_names(args.env_file, names)
            log(f"[{JOB}] {args.phase}: names loaded {sorted(k for k, v in environ.items() if v)}")
        run = collector
        if run is None:
            from stockbot_io.jobs.ingest_open_data import main as run
        worst = EXIT_OK
        for source in sources:
            kwargs: dict[str, Any] = {"environ": environ}
            extra: dict[str, Any] = {}
            if source == "av_estimates":
                symbols, counts = priority_symbols(
                    state_dir, Path(args.us_state_dir), Path(args.data_root)
                )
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

    return run_job(JOB, state_dir, body, lock_name=lock, lock_wait_s=LOCK_WAIT_S)


if __name__ == "__main__":
    raise SystemExit(main())
