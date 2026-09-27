#!/usr/bin/env python3
"""News semantic job (KR + US) — article bodies, AI memo from the body, declared importance.

    <python> scripts/ops/data_jobs/semantic_news.py --state-dir data/state \\
        --us-state-dir data/us/state --observe-dir data/observe \\
        [--allowlist config/news_body_sources.json] \\
        [--max-fetch 12] [--max-llm 6] [--llm-min-importance INFO] [--company-analysis-days 3] [--no-llm]

Reads the KR market-news and US market-brief feeds (and recent company analyses' news), collects
each article body only from allowlisted hosts that robots.txt allows (cached), extracts facts with
spans, asks the local LLM for a memo from the *body*, applies the declared news importance rule,
remembers the first time each URL was seen, and writes ``<observe>/semantic/news_semantic.json`` atomically
(``stockbot.analysis.semantic.news``). No credentials. Authority: none.

Run with the desk interpreter outside the repository venv; log ``<state>/logs/semantic_news/``.
Exit: 0 done · 1 usage/lock/allowlist · 2 no input feed · 4 partial (LLM unavailable / fetch failures).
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
from stockbot.analysis.semantic import news  # noqa: E402
from stockbot.analysis.semantic.job_runtime import (  # noqa: E402
    EXIT_NO_INPUT,
    EXIT_OK,
    EXIT_PARTIAL,
    EXIT_USAGE,
    JobLog,
    run_lock,
)
from stockbot.analysis.semantic.llm import LlmAvailability, probe  # noqa: E402
from stockbot.analysis.semantic.source_fetch import default_http_get  # noqa: E402
from stockbot.shared.local_llm import DEFAULT_LOCAL_LLM_MODEL  # noqa: E402

JOB = "semantic_news"


def _anchored(value: str) -> Path:
    path = Path(value)
    return path if path.is_absolute() else _REPO / path


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--us-state-dir", default="data/us/state")
    parser.add_argument("--observe-dir", default="data/observe")
    parser.add_argument("--allowlist", default="config/news_body_sources.json")
    parser.add_argument("--max-fetch", type=int, default=12)
    parser.add_argument("--max-llm", type=int, default=6)
    parser.add_argument("--llm-min-importance", default="INFO",
                        choices=["CRITICAL", "HIGH", "MEDIUM", "INFO"])
    parser.add_argument("--company-analysis-days", type=int, default=3)
    parser.add_argument("--model", default=DEFAULT_LOCAL_LLM_MODEL)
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
                log(f"[{JOB}] 로컬 LLM 사용 불가 — {llm.reason} (AI 메모 칸은 사유로 남는다)")
            result = news.run(
                state_dir=state_dir, us_state_dir=_anchored(args.us_state_dir),
                observe_dir=_anchored(args.observe_dir),
                allowlist_path=_anchored(args.allowlist),
                now=now(), llm=llm, http_get=default_http_get,
                max_fetch=args.max_fetch, max_llm=args.max_llm,
                llm_min_importance=args.llm_min_importance,
                company_analysis_days=args.company_analysis_days, log=log,
                chat_fn=session.chat,
            )
    except (RuntimeError, ValueError, OSError) as exc:
        log(f"[{JOB}] {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    if result.no_input:
        log(f"[{JOB}] 입력 없음 — 국장·미장 뉴스 피드와 최근 종목분석이 모두 없음/판독 불가")
        return EXIT_NO_INPUT
    return EXIT_PARTIAL if result.partial else EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
