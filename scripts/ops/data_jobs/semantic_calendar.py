#!/usr/bin/env python3
"""Calendar semantic job (KR + US) — declared importance, expectation sources, release reading.

    <python> scripts/ops/data_jobs/semantic_calendar.py --state-dir data/state \\
        --observe-dir data/observe [--release-days 14] [--max-llm 4] [--no-llm]
        [--runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json ...]

Reads the US econ/earnings calendar, the KR MODS release schedule, the KR earnings calendar (its rows
picked by the runner's KR interest - held, then open candidates - over the --runtime-state /
--shadow-config pairs, holding_events.read_runner_interest; without them no KR earnings row) and the
macro release ledger (SQLite, opened read-only), stamps each row's importance from the declared
tier table, says where each expectation comes from (or why there is none), and — for US releases
already out — reads actual vs a *pre-release* consensus vs previous plus the observed +5/+30-minute
reactions, with an AI explanation over exactly those facts. Writes
``<observe>/semantic/calendar_semantic.json`` atomically (``stockbot.analysis.semantic.calendar``).
No credentials, no network except the local LLM. Authority: none.

Run with the desk interpreter outside the repository venv; log ``<state>/logs/semantic_calendar/``.
Exit: 0 done · 1 usage/lock · 2 no input · 4 partial (LLM unavailable).
"""
from __future__ import annotations

import argparse
import sys
import time
from datetime import UTC, datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parents[3]
for _path in (_REPO, _REPO / "python"):
    if str(_path) not in sys.path:
        sys.path.insert(0, str(_path))

from stockbot.analysis import llm_runtime  # noqa: E402
from stockbot.analysis.semantic import calendar  # noqa: E402
from stockbot.analysis.semantic.job_runtime import (  # noqa: E402
    EXIT_NO_INPUT,
    EXIT_OK,
    EXIT_PARTIAL,
    EXIT_USAGE,
    JobLog,
    run_lock,
)
from stockbot.analysis.semantic.llm import LlmAvailability, probe  # noqa: E402
from stockbot.shared.local_llm import DEFAULT_LOCAL_LLM_MODEL  # noqa: E402

JOB = "semantic_calendar"


def _anchored(value: str) -> Path:
    path = Path(value)
    return path if path.is_absolute() else _REPO / path


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--observe-dir", default="data/observe")
    parser.add_argument("--release-days", type=int, default=14)
    parser.add_argument("--max-llm", type=int, default=4)
    parser.add_argument("--model", default=DEFAULT_LOCAL_LLM_MODEL)
    parser.add_argument("--no-llm", action="store_true")
    # The runner's deployments (pairs, in order): its holdings and open candidates pick the KR
    # earnings rows (kr_earnings_calendar.v2 holds every KR instrument).
    parser.add_argument("--runtime-state", action="append", default=[])
    parser.add_argument("--shadow-config", action="append", default=[])
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    state_dir = _anchored(args.state_dir)
    now = lambda: datetime.now(UTC)  # noqa: E731
    log = JobLog(state_dir, JOB, now)
    try:
        # One on-demand generation batch: the model is loaded at the first call (under the
        # machine-wide lock) and unloaded when the job leaves the session.
        with (
            run_lock(state_dir / "locks" / f"{JOB}.lock", time.time),
            llm_runtime.OllamaSession(args.model) as session,
        ):
            llm = (LlmAvailability("UNAVAILABLE", args.model, "--no-llm 로 LLM 을 끈 실행")
                   if args.no_llm else probe(args.model))
            if not llm.available:
                log(f"[{JOB}] 로컬 LLM 사용 불가 — {llm.reason} (발표 해석 칸은 사유로 남는다)")
            if len(args.runtime_state) != len(args.shadow_config):
                log(f"[{JOB}] --runtime-state 와 --shadow-config 의 수가 다르다 — 러너 보유·후보 없이 진행")
                deployments: list[tuple[Path, tuple[Path, ...]]] = []
            else:
                deployments = [(Path(s), (Path(c),)) for s, c in zip(args.runtime_state, args.shadow_config, strict=True)]
            result = calendar.run(
                state_dir=state_dir, observe_dir=_anchored(args.observe_dir), now=now(), llm=llm,
                release_days=args.release_days, max_llm=args.max_llm, log=log,
                chat_fn=session.chat, deployments=deployments,
            )
    except RuntimeError as exc:
        log(f"[{JOB}] {exc}")
        return EXIT_USAGE
    if result.no_input:
        log(f"[{JOB}] 입력 없음 — 미장 일정·국장 일정·실적 일정·발표 원장이 모두 없음/판독 불가")
        return EXIT_NO_INPUT
    return EXIT_PARTIAL if result.partial else EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
