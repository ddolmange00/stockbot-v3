#!/usr/bin/env python3
"""Disclosure semantic job (KR OpenDART + US SEC) — one idempotent run, then exit.

    <python> scripts/ops/data_jobs/semantic_disclosures.py --state-dir data/state \\
        --observe-dir data/observe [--env-file env/trade.env] [--max-fetch 8] [--max-llm 4] \\
        [--llm-min-importance MEDIUM] [--company-analysis-days 3] [--no-llm]

Reads the watchlist receipt feed and recent company analyses, fetches each disclosure's original
document (OpenDART ``document.xml`` / SEC Archives, cached), extracts findings and facts with
spans, asks the local LLM for a schema-forced digest with a labelled direction/risk explanation,
applies the declared importance table, and writes ``<observe>/semantic/disclosure_semantic.json``
atomically (``stockbot.analysis.semantic.disclosures``). Re-running is idempotent: documents and
digests come from their caches; only new or changed documents cost a fetch or an LLM call.

Credentials: ``--env-file`` is read for ``DART_API_KEY`` only (by name; the value is never
printed). Without it only already cached DART documents are read. SEC needs no key (fair-access
User-Agent of ``sec_edgar_client``). Authority: none — explanation files only.

Run it with the desk interpreter outside the repository venv (``C:\\stock\\venv-desk``) and
``PYTHONPATH=<repo>\\python;<repo>``. Log: ``<state>/logs/semantic_disclosures/``.
Exit: 0 done · 1 usage/lock · 2 no input feed · 4 partial (LLM unavailable / fetch failures).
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

import httpx  # noqa: E402

from stockbot.analysis import llm_runtime  # noqa: E402
from stockbot.analysis.semantic import disclosures  # noqa: E402
from stockbot.analysis.semantic.job_runtime import (  # noqa: E402
    EXIT_NO_INPUT,
    EXIT_OK,
    EXIT_PARTIAL,
    EXIT_USAGE,
    JobLog,
    read_env_names,
    run_lock,
)
from stockbot.analysis.semantic.llm import LlmAvailability, probe  # noqa: E402
from stockbot.shared.local_llm import DEFAULT_LOCAL_LLM_MODEL  # noqa: E402

JOB = "semantic_disclosures"


def _anchored(value: str) -> Path:
    path = Path(value)
    return path if path.is_absolute() else _REPO / path


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--observe-dir", default="data/observe")
    parser.add_argument("--env-file")
    parser.add_argument("--max-fetch", type=int, default=8)
    parser.add_argument("--max-llm", type=int, default=4)
    parser.add_argument("--llm-min-importance", default="MEDIUM",
                        choices=["CRITICAL", "HIGH", "MEDIUM", "INFO"])
    parser.add_argument("--company-analysis-days", type=int, default=3)
    parser.add_argument("--model", default=DEFAULT_LOCAL_LLM_MODEL)
    parser.add_argument("--no-llm", action="store_true", help="skip the LLM (digests say so)")
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    state_dir = _anchored(args.state_dir)
    observe_dir = _anchored(args.observe_dir)
    now = lambda: datetime.now(UTC)  # noqa: E731
    log = JobLog(state_dir, JOB, now)
    dart_key: str | None = None
    if args.env_file:
        try:
            dart_key = read_env_names(_anchored(args.env_file), ["DART_API_KEY"]).get("DART_API_KEY") or None
        except OSError as exc:
            log(f"[{JOB}] 자격 파일을 읽지 못했다({type(exc).__name__}) — DART 원문은 캐시만 읽는다")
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
                log(f"[{JOB}] 로컬 LLM 사용 불가 — {llm.reason} (AI 요약 칸은 사유로 남는다)")
            with httpx.Client(timeout=30.0) as http:
                def dart_get_bytes(url: str, params: dict[str, str]) -> bytes:
                    response = http.get(url, params=params)
                    response.raise_for_status()
                    return response.content

                from stockbot.markets.us.sources.sec_document_cache import CACHE_FILENAME
                from stockbot.markets.us.sources.sec_edgar_client import (
                    configure_document_cache,
                    fetch_sec_document,
                )

                # 불변 SEC filing 문서는 종목분석과 같은 영구 캐시를 쓴다(같은 파일 재요청 0).
                configure_document_cache(observe_dir / CACHE_FILENAME)

                result = disclosures.run(
                    observe_dir=observe_dir, now=now(), llm=llm,
                    dart_api_key=dart_key, dart_get_bytes=dart_get_bytes if dart_key else None,
                    sec_get_bytes=fetch_sec_document,
                    max_fetch=args.max_fetch, max_llm=args.max_llm,
                    llm_min_importance=args.llm_min_importance,
                    company_analysis_days=args.company_analysis_days, log=log,
                    chat_fn=session.chat,
                )
    except RuntimeError as exc:
        log(f"[{JOB}] {exc}")
        return EXIT_USAGE
    if result.no_input:
        log(f"[{JOB}] 입력 없음 — 관심종목 공시 피드와 최근 종목분석이 모두 없음/판독 불가")
        return EXIT_NO_INPUT
    return EXIT_PARTIAL if result.partial else EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
