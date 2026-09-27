#!/usr/bin/env python3
"""세션 브리핑 한 편(시장 × 단계)을 만든다 — 예약 작업이 부른다(`session_brief.v1`).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts/ops/data_jobs/market_brief.py \\
        --market KR|US|ALL --phase pre|intraday|close [--repo <root>] \\
        [--runtime-state <dir> --shadow-config <file> ...] [--model gemma4:12b] [--dry-run]

(``PYTHONPATH=<repo>\\python;<repo>`` — 저장소 venv 밖 인터프리터, ``C:\\stock\\bin\\ingest-daily.cmd`` 와 같은 형태.)

하는 일: ``stockbot.analysis.session_brief.produce`` 를 한 번 부른다. 그 시장·단계가 읽는 사실(국장 = KOSPI·
KOSDAQ·VKOSPI·시장 폭·업종 강도·업종 수급·국장 뉴스·공시·일정·국장 러너, 밤사이 미장은 입력 구획 · 미장 = 지수 ETF·
시장 폭·업종·CNN 공포탐욕·미장 일정·실적·뉴스·SEC 제출·미장 러너, 국장 마감은 입력 구획 · 통합 = 두 시장의 연결)을 뽑고,
로컬 LLM(Ollama, 스키마 강제)이 인용 fact_id 와 함께 해설한다. 결과 = ``data/state/session_briefs/<MARKET>/
<세션일>/<PHASE>/<순번>_<id>.json``(추가만, 원자 쓰기).

멱등: 같은 (시장·세션·단계)에 같은 사실로 이미 만든 브리핑이 있으면 LLM 을 부르지 않고 끝난다. 사실이 바뀌면 다음 순번.
LLM 이 꺼져 있으면 사실·공백만 담은 브리핑(해설 null + 사유)을 한 번 쓰고, 같은 사실로 다시 실패하면 더 쓰지 않는다.

단계 창(그 시장 현지 시각, 거래일에만): 장전 = [개장 - 3시간(미장 5시간 30분), 개장) · 장중 = [개장, 마감) ·
장마감 = [마감, 자정). 창 밖이면 쓰지 않는다(장마감을 11시에 만들면 마감이 아니다).

권장 예약(작업 등록은 lead 몫 — 이 스크립트는 등록하지 않는다):

| 시장 | 장전 | 장중 | 장마감 | 이유 |
|---|---|---|---|---|
| KR | 08:30 KST | 12:00 KST | 15:50 KST | 장전 = 일별 종가(다음 날 아침 적재)·밤사이 미장 마감 뒤 · 장중 = 오전장 흐름 · 장마감 = 15:30 마감 + 20분(마감 인쇄·수급 산출 여유) |
| ALL | 08:40 KST | 12:10 KST | 16:00 KST | 통합은 국장 세 편 뒤에 — 같은 사실을 읽되 연결을 쓴다 |
| US | 22:00 KST | 01:30 KST | 06:20 KST | 한국 시각 한 개로 서머타임 양쪽이 창 안에 든다: 장전 09:00/08:00 ET · 장중 12:30/11:30 ET · 장마감 17:20/16:20 ET(동부 시각 기준 같은 날) |

권장값 09:00·12:30·16:20 ET 를 KST 한 시각으로 옮기면 서머타임이 끝날 때 한 시간씩 당겨지므로, 두 계절 모두 창 안에 드는
KST 시각을 골랐다(장마감 16:20 ET 는 겨울에만 — 여름에는 17:20 ET 로 20분 여유가 1시간 20분이 된다).

로그 = ``<repo>/data/state/logs/market_brief/<MARKET>-<실행일>.log``(추가 쓰기, 줄마다 UTC 시각).

종료코드: 0 = 만듦·같은 사실로 이미 있음·거래일 아님 · 2 = LLM 해설 없음(사실·공백만 썼거나 이미 있음) ·
3 = 쓸 사실이 하나도 없음(공백 브리핑을 썼음) · 4 = 단계 창 밖(쓰지 않음) · 1 = 사용법·입출력·잠금 문제.
"""
from __future__ import annotations

import argparse
import sys
import time
from collections.abc import Sequence
from datetime import UTC, datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parents[3]
for _path in (_REPO / "python", _REPO):
    if str(_path) not in sys.path:
        sys.path.insert(0, str(_path))

from stockbot.analysis import session_brief  # noqa: E402
from stockbot.shared.local_llm import DEFAULT_LOCAL_LLM_MODEL  # noqa: E402

_PHASES = {"pre": "PRE", "intraday": "INTRADAY", "close": "CLOSE"}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/data_jobs/market_brief.py",
        description="시장 × 단계 세션 브리핑 한 편을 만든다(멱등)",
    )
    parser.add_argument("--market", required=True, choices=list(session_brief.MARKETS))
    parser.add_argument("--phase", required=True, choices=sorted(_PHASES))
    parser.add_argument("--repo", default=str(_REPO), help="저장소 루트(data/ 가 있는 곳)")
    parser.add_argument("--runtime-state", action="append", default=[],
                        help="Rust 러너 상태 디렉터리(runtime.sqlite) — --shadow-config 와 같은 순서로 짝")
    parser.add_argument("--shadow-config", action="append", default=[],
                        help="그 배포의 shadow_config.v1(종목의 시장 귀속을 읽는다)")
    parser.add_argument("--model", default=DEFAULT_LOCAL_LLM_MODEL)
    parser.add_argument("--now", default=None,
                        help="시험용 기준 시각(ISO-8601, 시간대 필수). 과거 시각이면 그 뒤에 알게 된 값은 읽지 않는다")
    parser.add_argument("--dry-run", action="store_true", help="쓰지 않고 결과만 출력")
    return parser


def _log(repo: Path, market: str, line: str) -> None:
    stamp = datetime.now(UTC)
    path = repo / "data" / "state" / "logs" / "market_brief" / f"{market}-{stamp.date().isoformat()}.log"
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("a", encoding="utf-8") as handle:
            handle.write(f"{stamp.isoformat()} {line}\n")
    except OSError as exc:
        print(f"로그를 쓰지 못함: {exc}", file=sys.stderr)


def main(argv: Sequence[str] | None = None) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    args = build_parser().parse_args(argv)
    repo = Path(args.repo).resolve()
    phase = _PHASES[args.phase]
    if len(args.runtime_state) != len(args.shadow_config):
        print("--runtime-state 와 --shadow-config 는 같은 수로 짝지어 준다", file=sys.stderr)
        return 1
    deployments = tuple(
        (Path(state), (Path(config),)) for state, config in zip(args.runtime_state, args.shadow_config, strict=True)
    )
    if args.now:
        at = session_brief.inputs.parse_instant(args.now)
        if at is None:
            print("--now 는 시간대가 있는 ISO-8601 이어야 한다", file=sys.stderr)
            return 1
        now_ns = at
    else:
        now_ns = time.time_ns()

    lock_path = repo / "data" / "state" / session_brief.BRIEFS_DIRNAME / f".{args.market}.lock"
    handle = None
    try:
        if not args.dry_run:
            from stockbot.shared.utils.file_lock import try_lock_exclusive

            lock_path.parent.mkdir(parents=True, exist_ok=True)
            handle = lock_path.open("a+", encoding="utf-8")
            if not try_lock_exclusive(handle):
                msg = f"{args.market} {phase}: 다른 실행이 같은 시장 브리핑을 쓰는 중 — 이번 실행 생략"
                print(msg, file=sys.stderr)
                _log(repo, args.market, msg)
                return 1
        outcome = session_brief.produce(
            repo, args.market, phase, now_ns, deployments=deployments, model=args.model,
            dry_run=args.dry_run,
        )
    except Exception as exc:
        msg = f"{args.market} {phase}: 실패 — {type(exc).__name__}: {exc}"
        print(msg, file=sys.stderr)
        if not args.dry_run:
            _log(repo, args.market, msg)
        return 1
    finally:
        if handle is not None:
            from stockbot.shared.utils.file_lock import unlock

            try:
                unlock(handle)
            finally:
                handle.close()

    brief = outcome.brief or {}
    gaps = len(brief.get("gaps") or [])
    facts = len(brief.get("facts") or [])
    msg = (
        f"{args.market} {phase}: {outcome.status}"
        f" session={brief.get('session_date')} seq={brief.get('sequence')} facts={facts} gaps={gaps}"
        f" path={outcome.path}" + (f" — {outcome.reason}" if outcome.reason else "")
    )
    print(msg)
    if not args.dry_run:
        _log(repo, args.market, msg)
    if args.dry_run and outcome.brief is not None:
        import json

        print(json.dumps(outcome.brief, ensure_ascii=False, indent=2))
    return outcome.exit_code


if __name__ == "__main__":
    raise SystemExit(main())
