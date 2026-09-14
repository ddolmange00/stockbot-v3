#!/usr/bin/env python3
"""Track2 EOD forward verdict — 장마감 후 오늘 premarket 코호트 자동 실행(배치 래퍼).

오늘(KST) reject 파일의 premarket 코호트에 forward verdict를 매겨 over-filter 리포트를 생산한다.
verdict_runner는 순수 분석기(명시 파일 입력)라, "오늘 → 파일 경로 + 휴장 가드"만 이 래퍼가 맡는다.

호출자(DK-18 S12-a 현행):
- **분석 워커 슬롯**(`scripts/ops/stock_analysis_worker.py` `_run_eod_verdict_once`) — 현행 Windows
  운영 경로. 이 `main()` 을 **in-process 로 그대로 호출**한다(subprocess·인자 재조립 없음 =
  배치 계약 1벌). 평일·비휴장 ∧ 슬롯 시각(env `EOD_VERDICT_SLOT_KST`, prior 16:00 KST) 경과 시
  KST 날짜당 1회, 실패한 날은 스탬프 없이 다음 주기 재시도.
- macOS launchd 잡(`scripts/launchd/com.stockbot.v3.discord.verdict.plist`) — 구 배포 환경 전용.

- forward(오늘 일봉 high/low)는 15:30 KST 마감 후 완성 → 두 호출자 모두 16:00 KST 슬롯.
- git_sha는 `--infer-git-sha`로 파일의 premarket 코호트에서 추론(아침 스캔 후 커밋해도 정확).
- reject 파일 부재(휴장/주말) → no-op exit 0(에러 아님).
- read-only: 로컬 봉 아카이브(SQLite) 읽기 + 리포트 파일 쓰기. ``--kis-env-file`` 지정 시
  account-less KIS quote 폴백만 사용하며 주문 client는 생성하지 않는다.
- 봉 소스 = ``--bars-archive`` 하나(DK-18 S8-c 이후 코어 CLI 의 required 인자). 구 KRX MDC
  로그인용 ``--env-file``(KRX_ID/PW)은 코어에서 삭제돼 이 래퍼에서도 사라졌다.

수동 1회:
  .venv/bin/python scripts/run_eod_verdict.py
특정 날짜:
  .venv/bin/python scripts/run_eod_verdict.py --date 2026-06-04
"""
from __future__ import annotations

import argparse
import sys
from datetime import datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
# 스크립트 경로 실행(`python scripts/run_eod_verdict.py`)은 repo root가 sys.path에 없어
# trade 패키지 import가 실패 → repo root를 선삽입(launchd가 -m 아닌 파일 경로로 호출).
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.learning.measurement.reject_tracker.tag_verdict import (  # noqa: E402
    main as tag_verdict_main,
)
from stockbot.learning.measurement.reject_tracker.verdict_runner import (  # noqa: E402
    main as verdict_main,
)
from stockbot.markets.kr.sources.archive_daily_source import (  # noqa: E402
    DEFAULT_ARCHIVE_DB,
)
from stockbot.shared.paths import (  # noqa: E402
    candidates_dir,
    reject_records_dir,
    verdict_reports_dir,
)

_MARKET = "KR"
# O-9: tag/edge 룩백 후보 파일 수(이름순 최근 — 모드x일 조합 ≈ 5~7 거래일 커버·look-ahead 게이트와
# forward-complete 필터는 tag_verdict.load_candidate_tags/partition 이 강제하므로 넉넉해도 안전).
_TAG_LOOKBACK_FILES = 30
from stockbot.markets.kr.calendar.market_session import (  # noqa: E402
    KST as _KST,
)


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="Track2 EOD verdict 배치 래퍼")
    p.add_argument(
        "--date", default=None,
        help="대상 거래일 YYYY-MM-DD(미지정=오늘 KST). reject 파일=KR_<date>.jsonl",
    )
    p.add_argument(
        "--bars-archive", default=str(DEFAULT_ARCHIVE_DB),
        help="로컬 봉 아카이브(SQLite) 경로 — verdict/tag 코어의 forward 단일 소스. launchd 는 "
             "인자를 주지 않으므로(워커 슬롯도 --date/--kis-env-file 만 넘긴다) 경로 SSOT"
             "(archive_daily_source.DEFAULT_ARCHIVE_DB)를 기본값으로 쓴다. 부재 시 코어가 "
             "FileNotFoundError 로 즉시 실패한다(빈 결과 위장 없음).",
    )
    p.add_argument(
        "--kis-env-file",
        default=None,
        help="KRX forward 실패 시 KIS quote-only 폴백용 trader env. 미지정=KRX-only",
    )
    args = p.parse_args(argv)

    date_str = args.date or datetime.now(_KST).strftime("%Y-%m-%d")
    reject_file = _REPO / reject_records_dir() / f"{_MARKET}_{date_str}.jsonl"
    cands_file = _REPO / candidates_dir() / f"{_MARKET}_PREMARKET_{date_str}.json"
    out_dir = _REPO / verdict_reports_dir()
    out_dir.mkdir(parents=True, exist_ok=True)
    out_file = out_dir / f"{_MARKET}_eod_{date_str}.json"

    if not reject_file.exists():
        print(f"no reject file for {date_str} ({reject_file}) — holiday/weekend? skip")
        return 0

    verdict_argv = [
        "--reject-file", str(reject_file),
        "--infer-git-sha",
        "--bars-archive", args.bars_archive,
        "--market", _MARKET,
        "--out", str(out_file),
        "--log-json",
    ]
    if args.kis_env_file:
        verdict_argv += ["--kis-env-file", args.kis_env_file]
    if cands_file.exists():
        verdict_argv += ["--candidates-file", str(cands_file)]
    else:
        print(f"note: no candidates file {cands_file} — accepted_hit_rate=null")

    rc = verdict_main(verdict_argv)

    # O-9(2026-07-19): 분석층 일일 자동화 — tag_verdict(per-tag lift) + edge 스위트(tag/flow/sector/
    # breadth cohort + 가설 그리드)를 같은 EOD 슬롯에서 산출. 산출물 = 대시보드 tag_verdict 패널 +
    # KR_edge_<date>.json(S12-a 대시보드 `/api/tag_edge` + O-10 prior 환류의 입력). 실패 =
    # verdict rc 무오염(fail-soft·정직 로그 — 분석층은 측정/표시 전용이라 trade-inert).
    try:
        cand_files = sorted((_REPO / candidates_dir()).glob(f"{_MARKET}_*.json"))
        cand_files = cand_files[-_TAG_LOOKBACK_FILES:]
        if cand_files:
            tag_rc = tag_verdict_main([
                "--candidates-file", *[str(f) for f in cand_files],
                "--bars-archive", args.bars_archive,
                "--market", _MARKET,
                "--out", str(out_dir / f"{_MARKET}_tag_verdict_{date_str}.json"),
                "--edge-out", str(out_dir / f"{_MARKET}_edge_{date_str}.json"),
                "--log-json",
            ])
            if tag_rc != 0:
                print(f"note: tag/edge layer rc={tag_rc} (fail-soft — verdict rc 유지)")
        else:
            print("note: no candidate files for tag/edge layer — skip")
    except Exception as exc:  # 분석층 실패가 verdict 슬롯을 죽이지 않는다(fail-soft·무음 아님)
        print(f"note: tag/edge layer failed (fail-soft): {exc!r}")

    return rc


if __name__ == "__main__":
    raise SystemExit(main())
