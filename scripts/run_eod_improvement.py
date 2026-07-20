#!/usr/bin/env python3
"""장마감 후 누적 PREMARKET 후보로 improvement loop를 실행하는 얇은 EOD 래퍼."""
from __future__ import annotations

import argparse
import sys
from datetime import datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from trade.learn.measurement.reject_tracker.improvement_loop import (  # noqa: E402
    main as improvement_main,
)
from trade.shared.market_session import KST as _KST  # noqa: E402
from trade.shared.paths import candidates_dir, improvement_dir  # noqa: E402

_MARKET = "KR"
_LOOKBACK_FILES = 30


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="EOD improvement loop 래퍼")
    p.add_argument(
        "--date",
        default=None,
        help="대상 거래일 YYYY-MM-DD(미지정=오늘 KST)",
    )
    p.add_argument("--env-file", default=str(_REPO / "env" / "discord.env"))
    p.add_argument(
        "--kis-env-file",
        default=None,
        help="KRX forward 실패 시 KIS quote-only 폴백용 trader env. 미지정=KRX-only",
    )
    args = p.parse_args(argv)

    date_str = args.date or datetime.now(_KST).strftime("%Y-%m-%d")
    candidate_root = _REPO / candidates_dir()
    daily_input = candidate_root / f"{_MARKET}_PREMARKET_{date_str}.json"
    if not daily_input.exists():
        print(f"no premarket candidates for {date_str} ({daily_input}) — holiday/weekend? skip")
        return 0

    candidate_files = [
        path
        for path in sorted(candidate_root.glob(f"{_MARKET}_PREMARKET_*.json"))
        if path.stem.removeprefix(f"{_MARKET}_PREMARKET_") <= date_str
    ][-_LOOKBACK_FILES:]

    out_dir = _REPO / improvement_dir()
    out_dir.mkdir(parents=True, exist_ok=True)
    out_file = out_dir / f"{_MARKET}_improvement_{date_str}.json"
    core_argv = [
        "--env-file",
        args.env_file,
        "--candidates-file",
        *[str(path) for path in candidate_files],
        "--market",
        _MARKET,
        "--out",
        str(out_file),
        "--log-json",
    ]
    if args.kis_env_file:
        core_argv.extend(["--kis-env-file", args.kis_env_file])
    return improvement_main(core_argv)


if __name__ == "__main__":
    raise SystemExit(main())
