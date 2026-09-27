#!/usr/bin/env python3
"""태그 edge 리포트 — EOD 판정 슬롯의 태그·edge 층만 떼어 낸 독립 작업.

    python scripts/ops/data_jobs/tag_edge.py --market KR [--date YYYY-MM-DD] [--bars-archive PATH]

국장: 분석 워커 16:00 슬롯이 `scripts/run_eod_verdict.py` 안에서 부르던 것과 **같은 호출**
(`stockbot.learning.measurement.reject_tracker.tag_verdict.main`) — 최근 후보 파일 30개
(`observe/candidates/KR_*.json`, 이름순) · 봉 = 로컬 봉 아카이브(SQLite, 같은 기본 경로) · 순비용 KR 왕복비용 →
`learning/verdict_reports/KR_tag_verdict_<날짜>.json` + `KR_edge_<날짜>.json`(데스크 §17 `tag_edge`). 판정
규칙·FDR·룩어헤드 게이트(장 시작 전 스캔만 · 끝난 세션만 · 아카이브 as-of 밖은 PENDING)는 그 모듈 그대로다.
reject 판정(`KR_eod_*`)은 이 작업의 몫이 아니다.

⚠️ 입력 = legacy 스캔 후보 파일의 ``engine_votes`` 태그. 전환 뒤 legacy 스캔이 멈추면 새 코호트가 없다 —
리포트는 마지막 후보까지의 판정으로 남는다(러너 후보 기록에는 태그 목록이 없다: 백엔드 계약 공백).

미장(``--market US``)은 **만들지 않는다**: `tag_verdict` 가 국장 규칙에 묶여 있다 —
세션 마감 판정이 15:30(`_KR_SESSION_CLOSE`, 미장은 16:00 ET) · 순비용이 KR 왕복비용
(`DEFAULT_ROUND_TRIP_PCT`)·원화 거래대금 · forward 스냅샷이 국장 하위시장(`KR_SUBMARKETS`)뿐이다. 미장 후보
파일에는 ``engine_votes`` 가 있지만, 미장 비용·마감·아카이브 날짜 규약을 정하지 않고 돌리면 "측정"이 아니라
다른 시장의 규칙으로 잰 숫자가 된다. 종료 1 + 사유(데스크 사유 줄 그대로 남는다).

권장 일정: 국장 16:30 KST(장마감·아카이브 수집 뒤, 분석 워커 슬롯 16:00 의 대체).
"""

from __future__ import annotations

import argparse
import sys
from datetime import UTC, datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd

JOB = "tag_edge"
LOOKBACK_FILES = 30  # scripts/run_eod_verdict.py::_TAG_LOOKBACK_FILES 와 같은 값
US_REFUSAL = (
    "미장 태그 edge 미생산 — tag_verdict 가 국장 규칙(마감 15:30 · KR 왕복비용 · 원화 거래대금 · 국장 하위시장 "
    "스냅샷)에 묶여 있어 미장 후보를 재면 다른 시장 규칙의 숫자가 된다. 미장 비용·마감·아카이브 날짜 규약이 정해져야 함"
)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="태그 edge 리포트(국장)")
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--date", default=None, help="리포트 날짜 YYYY-MM-DD(기본 = 그 시장 오늘)")
    parser.add_argument("--bars-archive", default=None, help="로컬 봉 아카이브(기본 = run_eod_verdict 와 같은 경로)")
    return parser


def main(argv: list[str] | None = None, *, now: datetime | None = None) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    log = rd.JobLog(data_root, JOB, args.market, moment)
    if args.market == "US":
        log(US_REFUSAL)
        return rd.EXIT_USAGE
    from stockbot.learning.measurement.reject_tracker.tag_verdict import main as tag_verdict_main
    from stockbot.markets.kr.sources.archive_daily_source import DEFAULT_ARCHIVE_DB

    date_str = args.date or rd.local_date("KR", moment)
    candidates = sorted((data_root / "observe" / "candidates").glob("KR_*.json"))[-LOOKBACK_FILES:]
    if not candidates:
        log("후보 파일 없음 — 태그 층 건너뜀")
        return rd.EXIT_SOURCE
    out_dir = data_root / "learning" / "verdict_reports"
    out_dir.mkdir(parents=True, exist_ok=True)
    rc = tag_verdict_main([
        "--candidates-file", *[str(path) for path in candidates],
        "--bars-archive", args.bars_archive or str(DEFAULT_ARCHIVE_DB),
        "--market", "KR",
        "--out", str(out_dir / f"KR_tag_verdict_{date_str}.json"),
        "--edge-out", str(out_dir / f"KR_edge_{date_str}.json"),
        "--log-json",
    ])
    log(f"tag_verdict rc={rc} 후보 파일 {len(candidates)}({candidates[0].name}…{candidates[-1].name})")
    return rd.EXIT_OK if rc == 0 else rd.EXIT_SOURCE


if __name__ == "__main__":
    raise SystemExit(main())
