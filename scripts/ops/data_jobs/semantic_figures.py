#!/usr/bin/env python3
"""People/institution posts job (KR + US) — the desk's 인물 section, outside the legacy slots.

    <python> scripts/ops/data_jobs/semantic_figures.py --state-dir data/state \\
        --observe-dir data/observe [--registry config/public_figure_sources.json] \\
        [--max-llm 2] [--max-reactions 2] [--no-collect] [--no-llm]

Collects the verified registry's official feeds into the post store, reads each desk-relevant
post's original document (feed hosts only), asks the local LLM for the schema-forced digest,
observes the declared confirmation assets' reactions (completed bars only), attributes each post to
the markets its registry entry declares, and writes ``<observe>/semantic/figure_semantic.json``
atomically (``stockbot.analysis.semantic.figures``). No credentials. Authority: none.

New sources (KR: 한국은행 · 금융위원회 · 기획재정부 · 정책브리핑; US: Treasury · White House) are listed
in ``config/public_figure_sources.candidates.json`` and are NOT read by this job until a live probe
has confirmed the feed URL, the item-link host and the ownership evidence and the entry has been
moved into the registry.

Run with the desk interpreter outside the repository venv; log ``<state>/logs/semantic_figures/``.
Exit: 0 done · 1 usage/lock/registry · 2 no input · 4 partial (feed errors / LLM unavailable /
transient document or reaction failures).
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
from stockbot.analysis.semantic import figures  # noqa: E402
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

JOB = "semantic_figures"


def _anchored(value: str) -> Path:
    path = Path(value)
    return path if path.is_absolute() else _REPO / path


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--observe-dir", default="data/observe")
    parser.add_argument("--registry", default="config/public_figure_sources.json")
    parser.add_argument("--max-llm", type=int, default=2)
    parser.add_argument("--max-reactions", type=int, default=2)
    parser.add_argument("--model", default=DEFAULT_LOCAL_LLM_MODEL)
    parser.add_argument("--no-collect", action="store_true", help="skip the feed poll (store only)")
    parser.add_argument("--no-llm", action="store_true")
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
                log(f"[{JOB}] 로컬 LLM 사용 불가 — {llm.reason} (원문 AI 해석 칸은 사유로 남는다)")
            result = figures.run(
                state_dir=state_dir, observe_dir=_anchored(args.observe_dir),
                registry_path=_anchored(args.registry), now=now(), llm=llm,
                collect=not args.no_collect, max_llm=args.max_llm,
                max_reactions=args.max_reactions, log=log,
                chat_fn=session.chat,
            )
    except (RuntimeError, ValueError, OSError) as exc:
        log(f"[{JOB}] {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    if result.no_input:
        log(f"[{JOB}] 입력 없음 — 피드 수집 실패이고 저장소도 비어 있음")
        return EXIT_NO_INPUT
    return EXIT_PARTIAL if result.partial else EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
