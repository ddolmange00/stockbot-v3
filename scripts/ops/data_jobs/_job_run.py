"""One data job's last run for the desk's status board (FIX-1025 E14, ``job_run.v1``).

``data-job.cmd`` calls this twice around every job it runs::

    python _job_run.py start <job> [job arguments]
    python _job_run.py end <exit code> <job> [job arguments]

and the record ``<state>/health/jobs/<key>.json`` is replaced whole each time (a temp file whose
name does not end in ``.json``, then a rename), so the desk never reads half a record:

    {"schema_version": "job_run.v1", "task": "open_data.us_av_est",
     "label": "공개 자료 수집 · 미장 애널리스트 추정치", "started_at": "2026-10-25T07:00:00+09:00",
     "finished_at": null, "exit_code": null}

``task`` (and the file name) is the job and the variant its arguments pick (``--phase`` /
``--mode`` / ``--part``, ``--market``) — the wrapper is not told the scheduler's task name, and one
task can run several jobs (``kr-morning-chain.cmd``); each job run is its own row. ``label`` is the
Korean name the board shows (:data:`LABELS`, :data:`VARIANTS`). At start ``finished_at`` and
``exit_code`` are null; at end both are set and ``started_at`` is the start record's (when that
record is missing or unreadable, the end instant).

A job holds its own lock: an overlapping launch is a logged skip (exit 0) and replaces the record
with its own short run — the board then shows the skip, the running job's log shows the run.

This file writes nothing else and never fails the job: any error here is printed to stderr and the
exit is 0 (the wrapper keeps the job's own exit code). The state directory is ``STOCK_STATE_DIR``
(``data-job.cmd`` sets it), else ``C:\\stock\\state``.
"""
from __future__ import annotations

import datetime as _dt
import json
import os
import re
import sys
import time
from pathlib import Path

SCHEMA = "job_run.v1"
DEFAULT_STATE = r"C:\stock\state"

#: The job's Korean name (``scripts/ops/data_jobs/<job>.py``).
LABELS: dict[str, str] = {
    "ai_measure": "AI 선정 성과 측정",
    "analysis_requests": "종목 분석 요청 처리",
    "analysis_scores": "종목 분석 점수",
    "analysis_universe": "분석 대상 종목 목록",
    "business_reports": "사업보고서 수집",
    "company_analysis": "기업 분석",
    "core_screen": "회사 순위 스크린",
    "corporate_actions": "기업 행사(분할·병합) 수집",
    "dart_annual_backfill": "공시 연간 자료 채우기",
    "data_completeness": "자료 완결성 점검",
    "desk_prepare": "데스크 장전 계산(종목 계획·전망·시나리오)",
    "desk_sections": "데스크 화면 자료 만들기",
    "desk_sections_seed": "데스크 화면 자료 첫 채우기",
    "finnhub": "미장 실적·뉴스 수집",
    "index_cache_revise": "지수 보관 자료 고침",
    "investor_flow": "투자자별 수급 수집",
    "kr_company_news": "국장 기업 뉴스 수집",
    "kr_daily_match": "국장 일봉 일치 검증",
    "kr_events": "국장 이벤트 수집",
    "kr_index_membership": "국장 지수 구성 종목",
    "kr_sector_indexes": "국장 업종 지수",
    "krx_cap_backfill": "거래소 시가총액 채우기",
    "market_brief": "시장 브리핑",
    "market_context": "시장 상황 자료",
    "mover_capture": "급등락 종목 기록",
    "open_data": "공개 자료 수집",
    "open_gap_forecast": "시가 갭 예보",
    "open_gap_series": "시가 갭 기록",
    "options_chain": "옵션 체인 수집",
    "outlook_summaries": "전망 설명 쓰기(로컬 모델)",
    "owner_requests": "정민님 요청 처리",
    "ownership": "지분 변동 수집",
    "probe_kr_rank": "국장 순위 점검",
    "probe_price_limits": "가격 제한 점검",
    "probe_sector_intraday": "업종 장중 점검",
    "reference_etfs": "기준 ETF 자료",
    "runner_inputs": "러너 입력 자료",
    "screen_inputs": "스크린 입력 자료",
    "sector_etf_holdings": "업종 ETF 구성 종목",
    "sector_flow": "업종 흐름",
    "semantic_calendar": "일정 해석(로컬 모델)",
    "semantic_disclosures": "공시 해석(로컬 모델)",
    "semantic_figures": "인물 발언 해석(로컬 모델)",
    "semantic_news": "뉴스 해석(로컬 모델)",
    "setup_facts": "셋업 판정 자료",
    "statements": "재무제표 수집",
    "surface_refresh": "데스크 화면 갱신",
    "symbol_dictionary": "종목 사전",
    "symbol_features": "종목 지표 수집",
    "tag_edge": "태그 성과 집계",
    "us_market_daily": "미장 일간 시장 자료",
}

#: The Korean name of a variant (``--phase`` / ``--mode`` / ``--part`` value).
VARIANTS: dict[str, str] = {
    # open_data
    "us_trackers": "미장 추적 지표",
    "us_cot": "미장 선물 포지션",
    "us_shint": "미장 공매도 잔고",
    "us_regsho": "미장 공매도 거래",
    "us_official": "미장 공식 기록",
    "us_treasury": "미 국채 금리",
    "us_macro": "미 거시 지표",
    "us_av_est": "미장 애널리스트 추정치",
    "us_fsds": "미장 재무제표 묶음",
    "us_nport": "미 펀드 보유 내역",
    "us_13f": "미 기관 보유 내역",
    "us_ftd": "미장 결제 불이행",
    "us_filings": "미장 공시",
    "us_relations": "미장 기업 관계",
    "kr_filings": "국장 공시",
    "kr_kofia": "국장 금융투자협회 자료",
    "kr_ksd_slb": "국장 대차 잔고",
    # kr_events
    "dart_ds005": "공시 상세",
    "kis_ksd": "예탁원 일정",
    "kis_vi": "변동성 완화장치",
    "kis_us_rights": "미장 권리 일정",
    # runner_inputs
    "fomc_schedule": "연준 회의 일정",
    "macro_schedule": "거시 발표 일정",
    "disclosures_kr": "국장 공시 입력",
    "disclosures_us": "미장 공시 입력",
    "sec_filings_us": "미장 공시 전체 기록",
    # symbol_features
    "kr_est": "국장 추정치",
    "kr_flow": "국장 프로그램·거래량",
    "kr_short": "국장 공매도·대차",
    "us_rank": "미장 순위",
    "kr_status": "국장 종목 상태",
    "kr_status_hot": "국장 종목 상태(보유·후보)",
    # market_brief / investor_flow
    "pre": "장 전",
    "intraday": "장중",
    "close": "장 마감",
    # market_context
    "daily": "일간",
    "krx": "거래소 판",
    "ecos": "한국은행 지표",
    "preopen": "개장 전",
    "kis_obs_kr": "국장 지수 관측",
    "kis_obs_us": "미장 지수 관측",
    "kr_breadth": "국장 등락 폭",
    "session": "세션",
    # corporate_actions / options_chain / index_cache_revise / probe_sector_intraday
    "commit": "반영",
    "backfill": "과거 채우기",
    "check": "점검",
    "write": "쓰기",
    "industry": "업종",
    "bulk": "일괄",
    "both": "업종·일괄",
    "label": "이름 붙이기",
}

MARKETS = {"KR": "국장", "US": "미장"}
_VARIANT_FLAGS = ("--phase", "--mode", "--part")


def _flag(args: list[str], name: str) -> str | None:
    for i, arg in enumerate(args):
        if arg == name and i + 1 < len(args):
            return args[i + 1]
        if arg.startswith(name + "="):
            return arg.split("=", 1)[1]
    return None


def identity(job: str, args: list[str]) -> tuple[str, str]:
    """The record's key (its file name and ``task``) and its Korean label."""
    variant = next((v for v in (_flag(args, f) for f in _VARIANT_FLAGS) if v), None)
    market = _flag(args, "--market")
    parts = [job] + [p for p in (variant, market) if p]
    key = re.sub(r"[^A-Za-z0-9_.-]", "_", ".".join(parts))
    label = LABELS.get(job, f"{job} 작업")
    words = []
    if market in MARKETS and not (variant and VARIANTS.get(variant, "").startswith(MARKETS[market])):
        words.append(MARKETS[market])
    if variant:
        words.append(VARIANTS.get(variant, "이름 없는 단계"))
    if words:
        label = f"{label} · {' '.join(words)}"
    return key, label


def _now() -> str:
    return _dt.datetime.now().astimezone().isoformat(timespec="seconds")


def _write(path: Path, record: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    tmp.write_text(json.dumps(record, ensure_ascii=False), encoding="utf-8")
    for attempt in range(5):
        try:
            os.replace(tmp, path)
            return
        except PermissionError:
            # A reader holds the old record open without delete sharing: retry shortly.
            if attempt == 4:
                tmp.unlink(missing_ok=True)
                raise
            time.sleep(0.2)


def main(argv: list[str]) -> int:
    if len(argv) < 2 or argv[0] not in ("start", "end") or (argv[0] == "end" and len(argv) < 3):
        print("usage: _job_run.py start <job> [args] | end <exit code> <job> [args]", file=sys.stderr)
        return 0
    state = Path(os.environ.get("STOCK_STATE_DIR") or DEFAULT_STATE)
    if argv[0] == "start":
        job, args, code = argv[1], argv[2:], None
    else:
        try:
            code = int(argv[1])
        except ValueError:
            print(f"_job_run.py: exit code {argv[1]!r} is not an integer", file=sys.stderr)
            return 0
        job, args = argv[2], argv[3:]
    key, label = identity(job, args)
    path = state / "health" / "jobs" / f"{key}.json"
    now = _now()
    record = {"schema_version": SCHEMA, "task": key, "label": label,
              "started_at": now, "finished_at": None, "exit_code": None}
    if code is not None:
        try:
            previous = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            previous = {}
        started = previous.get("started_at") if previous.get("task") == key else None
        record.update(started_at=started or now, finished_at=now, exit_code=code)
    try:
        _write(path, record)
    except OSError as error:
        print(f"_job_run.py: could not write {path}: {error}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
