#!/usr/bin/env python3
"""DAT-0 데이터 완결성 리포트 — 요구 입력표 × 최근 N 거래일 실산출물(읽기 전용 배치).

`PLAN.md` BP-2 의 완성 기준("완결성 리포트 결손 0")을 사람이 문서로 세지 않고 코드가 세게 하는
자리다. 조립·판정은 전부
``stockbot.learning.measurement.data_completeness.build_data_completeness`` 가 소유한다 —
여기서 사본 로직을 만들지 않는다.

입력은 전부 이미 디스크에 있는 산출물이고 네트워크·LLM 호출이 0 이다. 어떤 판정도 바꾸지
않는다(측정 부산물).

KR/US 는 **서로 다른 데이터 루트**를 쓴다(`data/observe` vs `data/us/observe`) — market 인자가
그 분기를 소유한다. 같은 루트를 훑으면 US 전 축이 거짓 결손으로 나온다.

일 1회(시장별 1회씩):
  .venv/bin/python scripts/run_data_completeness.py --market KR
  .venv/bin/python scripts/run_data_completeness.py --market US
산출 없이 표준출력만(실데이터 스모크):
  .venv/bin/python scripts/run_data_completeness.py --dry-run
"""
from __future__ import annotations

import argparse
import sys
from datetime import datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.learning.measurement.data_completeness import (  # noqa: E402
    DEFAULT_SESSIONS,
    build_data_completeness,
    format_completeness_summary,
)
from stockbot.markets.kr.calendar.market_session import KST as _KST  # noqa: E402
from stockbot.shared.paths import (  # noqa: E402
    DATA_LEDGER_DIR,
    candidates_dir,
    data_completeness_dir,
    resolve_learning_dir,
    resolve_observe_dir,
)
from stockbot.shared.us_paths import (  # noqa: E402
    US_DATA_LEARNING_DIR,
    US_DATA_LEDGER_DIR,
    US_DATA_OBSERVE_DIR,
)
from stockbot.shared.utils.atomic_json import write_json  # noqa: E402
from stockbot.shared.utils.env_loader import Settings, load_env  # noqa: E402


def _settings() -> Settings:
    """저장소 ``.env`` 가 있으면 로드, 없으면 기본값 — 데스크·다른 배치 래퍼와 같은 규약."""
    env_path = _REPO / ".env"
    return load_env(env_path) if env_path.exists() else Settings({}, source="<defaults>")


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="DAT-0 요구 입력 채움률 리포트")
    p.add_argument("--market", default="KR", choices=("KR", "US"))
    p.add_argument(
        "--sessions", type=int, default=DEFAULT_SESSIONS,
        help=f"관측 창(거래일, 기본 {DEFAULT_SESSIONS}). 후보 파일이 적으면 있는 만큼만 본다",
    )
    p.add_argument(
        "--mode", default="counterfactual",
        help="ledger 파티션(기본 counterfactual=shadow — 다른 EOD 래퍼와 동형)",
    )
    p.add_argument("--log-root", default=None, help="ledger 계층 루트(미지정=시장별 기본)")
    p.add_argument("--learning-dir", default=None, help="미지정=env 해석(시장별 기본)")
    p.add_argument("--observe-dir", default=None, help="미지정=env 해석(시장별 기본)")
    p.add_argument(
        "--out-dir", default=None,
        help="산출 디렉터리 오버라이드(미지정=<learning>/data_completeness)",
    )
    p.add_argument("--dry-run", action="store_true", help="파일을 쓰지 않고 요약만 출력")
    args = p.parse_args(argv)

    # 시장별 데이터 루트. KR 은 env 오버라이드를 존중하고(러너와 같은 해석), US 는 별 계층이라
    # 고정 루트다 — 두 시장을 같은 루트로 훑으면 US 전 축이 거짓 결손으로 나온다.
    settings = _settings()
    if args.market == "US":
        observe_dir = args.observe_dir or str(_REPO / US_DATA_OBSERVE_DIR)
        learning_dir = args.learning_dir or str(_REPO / US_DATA_LEARNING_DIR)
        log_root = args.log_root or str(_REPO / US_DATA_LEDGER_DIR)
    else:
        observe_dir = args.observe_dir or str(resolve_observe_dir(settings))
        learning_dir = args.learning_dir or str(resolve_learning_dir(settings))
        log_root = args.log_root or str(_REPO / DATA_LEDGER_DIR)

    report = build_data_completeness(
        candidates_dir=candidates_dir(observe_dir),
        ledger_partition_dir=Path(log_root) / args.mode,
        market=args.market,
        sessions=args.sessions,
    )
    if not args.dry_run:
        root = Path(args.out_dir) if args.out_dir else data_completeness_dir(learning_dir)
        stamp = datetime.now(_KST).strftime("%Y-%m-%d")
        write_json(root / f"{args.market}_{stamp}.json", report)
    print(format_completeness_summary(report))
    # 결손이 있어도 exit 0 이다 — 이 배치는 **측정**이고, 결손은 산출물이지 실행 실패가 아니다.
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
