#!/usr/bin/env python3
"""STR-8 주간 회고 — 수동 배치 래퍼(러너 일요일 슬롯과 **같은 producer**).

정규 실행은 trade 러너의 일요일 10:00 슬롯(``stockbot.app.runner`` ``_SCAN_SLOTS`` 의
``weekly_review``)이고, 이 스크립트는 ①러너가 꺼져 있던 주를 메우거나 ②지난 주를 다시 뽑을 때
쓰는 수동 진입점이다. 조립·영속·판정은 전부
``stockbot.learning.measurement.weekly_review.refresh_weekly_review`` 가 소유한다 — 여기서
사본 로직을 만들지 않는다(같은 회고가 두 규칙으로 나오지 않게).

입력은 이미 디스크에 있는 원장 + 이 호스트 데스크 표면(``stock-surface``)의 보유 이벤트
(루프백 GET) + 러너 ``runtime.sqlite``(``--runtime-state``·``--shadow-config`` 짝, 읽기 전용 — 다음 주
관심종목 = 러너의 KR 관심과 그 as-of)이고 외부 네트워크·LLM 호출이 0이다. 표면이 꺼져 있으면 보유
이벤트 절은 ABSENT + 사유, 러너 배포를 주지 않으면 관심종목 절은 NOT_CONFIGURED + 사유. 텔레그램 fan-out 은 러너 슬롯이 소유한다(이 래퍼는 표준출력 요약만 낸다 — 수동 실행이 운영자 알림을 재발송하지 않게).

수동 1회(이번 주):
  .venv/bin/python scripts/run_weekly_review.py
지난 주 재산출:
  .venv/bin/python scripts/run_weekly_review.py --date 2026-09-13
"""
from __future__ import annotations

import argparse
import sys
from datetime import datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.learning.measurement.weekly_review import (  # noqa: E402
    DEFAULT_SURFACE_URL,
    format_weekly_review_message,
    refresh_weekly_review,
    weekly_review_dir,
)
from stockbot.markets.kr.calendar.market_session import KST as _KST  # noqa: E402
from stockbot.shared.paths import (  # noqa: E402
    DATA_LEARNING_DIR,
    DATA_LEDGER_DIR,
)
from stockbot.shared.utils.atomic_json import write_json  # noqa: E402


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="STR-8 주간 회고(일요일) 수동 산출")
    p.add_argument(
        "--date", default=None,
        help="대상 주에 속한 날짜 YYYY-MM-DD(미지정=오늘 KST). 회고 구간은 그 날짜의 ISO 주(월~일)",
    )
    p.add_argument(
        "--mode", default="counterfactual",
        help="ledger 파티션(기본 counterfactual=shadow — 다른 EOD 래퍼와 동형)",
    )
    p.add_argument("--log-root", default=str(_REPO / DATA_LEDGER_DIR), help="ledger 계층 루트")
    p.add_argument("--learning-dir", default=str(_REPO / DATA_LEARNING_DIR))
    p.add_argument(
        "--surface-url", default=DEFAULT_SURFACE_URL,
        help="보유 이벤트를 읽을 stock-surface 주소(ui.runtime_holding_events.v1)",
    )
    p.add_argument(
        "--runtime-state", action="append", default=[],
        help="Rust 러너 상태 폴더(runtime.sqlite, 읽기 전용) — --shadow-config 와 순서대로 짝(반복)",
    )
    p.add_argument(
        "--shadow-config", action="append", default=[],
        help="그 배포의 shadow_config.v1(종목 → 시장·종목코드)",
    )
    args = p.parse_args(argv)
    if len(args.runtime_state) != len(args.shadow_config):
        print("--runtime-state 와 --shadow-config 는 짝으로 준다", file=sys.stderr)
        return 1

    moment = (
        datetime.fromisoformat(args.date) if args.date else datetime.now(_KST)
    )
    partition = Path(args.log_root) / args.mode
    if not partition.is_dir():
        print(f"no ledger partition for {args.mode} ({partition}) — 봇 미가동? skip")
        return 0
    review = refresh_weekly_review(
        learning_dir=args.learning_dir,
        ledger_partition_dir=partition,
        surface_url=args.surface_url,
        runtime_deployments=tuple(
            (Path(state), (Path(config),))
            for state, config in zip(args.runtime_state, args.shadow_config, strict=True)
        ),
        now=moment,
    )
    if args.date:
        # 과거 재산출은 **as-of 를 지원하지 않는다**: 회고가 읽는 절 중 자본 뷰(최신 스냅샷)·보유
        # 이벤트 캘린더(오늘 자 1건)·다음 주 관심종목(러너 DB 의 지금 진술)은 "지금"을 읽으므로, 지난
        # 주 회고에 이번 주 상태가 섞인다. 그 사실을 산출물에 각인해 소비자가 섞인 절을 안다.
        review = {**review, "as_of_mismatch": True, "as_of_requested": args.date}
        dest = weekly_review_dir(Path(args.learning_dir)) / f"{review['period']['end']}.json"
        write_json(dest, review)
        print(
            f"⚠️ --date {args.date} 재산출: 자본·보유 이벤트·관심종목 절은 "
            "as-of 미지원(현재 상태)입니다 — as_of_mismatch=true 로 각인했습니다.",
            file=sys.stderr,
        )
    print(format_weekly_review_message(review))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
