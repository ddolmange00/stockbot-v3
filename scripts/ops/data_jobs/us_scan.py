#!/usr/bin/env python3
"""US scan candidates — one display-only pass (replaces the worker's ``desk-us-scan``).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\us_scan.py
        [--env-file env\\trade.env]

Writes ``data/us/observe/candidates/US_<PREMARKET|INTRADAY|CLOSE>_<date>.json`` (the file
``stock-surface`` reads as ``us_candidates`` and ``/api/v1/discover?market=US`` shows as the scan
block) plus the scan's own observation ledgers (intraday evidence, daily OHLCV history, breadth).
It is the legacy candidate export — a display/observation contract, never a buy order
(AGENTS.md §4): after the cutover nothing that decides reads it (the US shadow runner is retired;
the Rust runner has its own discovery). Checked, not assumed: ``stockbot.app.us_scan_runner``
imports no retired module and writes no fenced store (no scenario queue, no shadow book, no
thesis store); the pass runs through ``run_once`` without ``TraderEnvGuard`` (which the fence
refuses after cutover) and with the producer view of the settings (no trading name at all).

Which pass is due comes from the worker's slot table (``_us_auto_scan_slot``, ET phases of the
NYSE calendar): PRE → ``PREMARKET``; REGULAR → ``INTRADAY`` at the latest passed slot of
``US_SCAN_INTRADAY_SLOTS`` (prior 10:00 · 11:30 · 14:00 ET); AFTER and the same-day catch-up →
``CLOSE``. A pass whose artifact is already valid (and, intraday, whose slot marker exists) is
not repeated, so the task can fire every 15 minutes. The US watchlist curation the worker ran
after a scan is not done here: it edits the desk watchlist (a curation decision), not data.

Exit: 0 = scanned, nothing due, or already done · 2 = the pass failed or wrote no valid file ·
5 = fenced.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_PROVIDER,
    JobLog,
    add_common_arguments,
    enter_cwd,
    load_worker_slots,
    producer_settings,
    run_job,
)

JOB = "us_scan"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    return parser


def main(argv: list[str] | None = None, *, scan=None, now=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)

    from stockbot.shared.paths import resolve_state_dir
    from stockbot.shared.us_paths import US_DATA_OBSERVE_DIR, US_DATA_STATE_DIR
    from stockbot.shared.utils.time_utils import utc_now

    settings, missing = producer_settings(args.env_file)
    slots = load_worker_slots()

    def body(log: JobLog) -> int:
        if missing:
            log(f"[{JOB}] {missing} — the intraday minute enrichment will be unavailable")
        moment = now or utc_now()
        due = slots._us_auto_scan_slot(moment, slots=slots._us_intraday_slots(settings))
        if due is None:
            log(f"[{JOB}] nothing due (closed day, or before the first intraday slot)")
            return EXIT_OK
        mode, trading_date, slot_key = due
        observe_root = Path(
            settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR
        )
        state_root = Path(
            settings.get("US_DASHBOARD_STATE_DIR")
            or settings.get("US_DATA_STATE_DIR")
            or US_DATA_STATE_DIR
        )
        marker_dir = state_root / "scan_markers"
        marker = marker_dir / f"us_scan.{mode}.{trading_date}.done"
        slot_marker = (
            marker_dir / f"us_scan.{mode}.{trading_date}.{slot_key}.done" if slot_key else marker
        )
        artifact = observe_root / "candidates" / f"US_{mode}_{trading_date}.json"
        # PRE/CLOSE are once a day: a valid file is the gate. INTRADAY files stay valid all day,
        # so each slot also needs its own marker (the worker's rule, same file names).
        slot_done = slot_key is None or slot_marker.is_file()
        if slot_done and slots._valid_us_candidate(
            artifact, mode=mode, trading_date=trading_date, now=moment
        ):
            log(f"[{JOB}] {mode} {trading_date} {slot_key or ''} already produced — {artifact}")
            return EXIT_OK
        before = slots._artifact_digest(artifact)
        run = scan
        if run is None:
            from stockbot.app.us_scan_runner import run_once as run
        log(f"[{JOB}] scan {mode} {trading_date} slot={slot_key}")
        code = run(settings, slot=slot_key)
        if code != 0:
            log(f"[{JOB}] scan pass exit={code}")
            return EXIT_PROVIDER
        if not slots._valid_us_candidate(
            artifact, mode=mode, trading_date=trading_date, now=utc_now()
        ):
            log(f"[{JOB}] the pass wrote no valid {artifact.name}")
            return EXIT_PROVIDER
        if slot_key is not None and slots._artifact_digest(artifact) == before:
            # The pass skipped on ``.us_scan.lock`` (another scan is running): no new cut, so the
            # slot stays open for the next trigger instead of being marked done.
            log(f"[{JOB}] no new artifact for slot {slot_key} (scan lock held elsewhere)")
            return EXIT_OK
        marker_dir.mkdir(parents=True, exist_ok=True)
        marker.touch()
        slot_marker.touch()
        log(f"[{JOB}] wrote {artifact}")
        return EXIT_OK

    return run_job(JOB, resolve_state_dir(settings), body)


if __name__ == "__main__":
    raise SystemExit(main())
