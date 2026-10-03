#!/usr/bin/env python3
"""core(장기 편입) 횡단면 스크린 — 두 시장 독립 작업(전환 뒤에도 돈다).

    python scripts/ops/data_jobs/core_screen.py --market KR [--refresh-prices --env-file env/trade.env]
    python scripts/ops/data_jobs/core_screen.py --market US [--skip-facts]

무엇을 부르나(새 스크린 규칙 없음 — 기존 진입점을 그대로 부른다):

* 국장 = `scripts/run_core_screen.py`(SC-2) — 밸류 마스터(`state/kis_value_master.json`) × 업종 분류
  (`state/kis_sector_master.json`) × 일봉 캐시(`state/market_ohlcv_history/`) → `observe/core_screen/KR_<날짜>.json`
  + forward 측정(`learning/core_screen_forward.json`). **이 스크립트를 부르는 슬롯이 없어서**(분석 워커는 미장만
  돌렸다) 국장 파일이 한 번도 없었다. 밸류·업종 마스터는 `symbol_dictionary` 작업이 같은 함수로 갱신한다.
  ``--refresh-prices`` 는 먼저 일봉 캐시 백필 CLI(`python -m stockbot.markets.kr.sources.krx_ohlcv_cache
  --env-file …` — 분석 워커 슬롯이 부르던 것과 같은 진입점, `KRX_OPENAPI_KEY` + 로컬 아카이브)를 한 번 돈다.
  가격 캐시가 밸류 기준일보다 뒤처지면 스크립트 자신이 거부한다(F2 신선도 게이트 — 섞지 않는다).
* 미장 = 분석 워커의 두 슬롯 순서 그대로: SEC companyfacts 수집(`python -m stockbot.markets.us.sources.
  sec_facts_store` — 완주해야 exit 0) → 완주한 날에만 `scripts/run_us_core_screen.py`
  (→ `us/observe/core_screen/US_<날짜>.json`, 일봉 = lake `bars/market=US/tf=D1`). 수집이 예산에 걸려 끝나지 않으면 스크린을 건너뛴다(절반의
  재무로 순위를 세우지 않는 기존 규칙). ``--skip-facts`` = 오늘 수집이 이미 끝났을 때.

네트워크: 국장 스크린 0(가격 백필만 KRX Open API) · 미장 SEC 공개 XBRL(무키). 주문·계좌 0.
권장 일정: 국장 장마감 뒤 18:40 KST(가격 캐시 백필 뒤) · 미장 장마감 뒤 20:00 ET.
"""

from __future__ import annotations

import argparse
import importlib.util
import sys
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd

JOB = "core_screen"
FACTS_MAX_SECONDS = 5400


def _script_main(name: str) -> Callable[[list[str]], int]:
    path = rd.REPO / "scripts" / f"{name}.py"
    spec = importlib.util.spec_from_file_location(f"_refdata_{name}", path)
    if spec is None or spec.loader is None:
        raise ImportError(path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.main


def run_kr(args: argparse.Namespace, data_root: Path, log: Callable[[str], None]) -> int:
    if args.refresh_prices:
        if not args.env_file:
            log("--refresh-prices 에는 --env-file 이 필요하다(KRX_OPENAPI_KEY)")
            return rd.EXIT_USAGE
        from stockbot.markets.kr.sources.krx_ohlcv_cache import main as backfill_main

        rc = backfill_main([
            "--env-file", args.env_file,
            "--cache-dir", str(data_root / "state" / "market_ohlcv_history"),
            "--log-json",
        ])
        log(f"일봉 캐시 백필 rc={rc}")
        if rc != 0:
            return rd.EXIT_SOURCE
    rc = _script_main("run_core_screen")([
        "--state-dir", str(data_root / "state"),
        "--observe-dir", str(data_root / "observe"),
        "--learning-dir", str(data_root / "learning"),
        "--market", "KR",
        "--print-top", "0",
    ])
    log(f"run_core_screen rc={rc}")
    return rd.EXIT_OK if rc == 0 else rd.EXIT_SOURCE


def run_us(args: argparse.Namespace, data_root: Path, now: datetime, log: Callable[[str], None]) -> int:
    us_state = data_root / "us" / "state"
    us_observe = data_root / "us" / "observe"
    if not args.skip_facts:
        from stockbot.markets.us.sources.sec_facts_store import main as facts_main

        rc = facts_main([
            "--observe-dir", str(us_observe),
            "--us-state-dir", str(us_state),
            "--refresh-date", rd.local_date("KR", now),
            "--max-seconds", str(FACTS_MAX_SECONDS),
        ])
        log(f"SEC facts 수집 rc={rc}")
        if rc != 0:
            log("재무 수집이 끝나지 않았다 — 스크린 건너뜀(다음 실행이 이어서 수집)")
            return rd.EXIT_PARTIAL
    rc = _script_main("run_us_core_screen")([
        "--state-dir", str(data_root / "state"),
        "--lake-root", str(data_root / "lake" / "canonical"),
        "--observe-dir", str(us_observe),
        "--learning-dir", str(data_root / "us" / "learning"),
        "--print-top", "0",
    ])
    log(f"run_us_core_screen rc={rc}")
    return rd.EXIT_OK if rc == 0 else rd.EXIT_SOURCE


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="core 횡단면 스크린(국장·미장)")
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--env-file", default=None)
    parser.add_argument("--refresh-prices", action="store_true", help="국장 일봉 캐시 백필 먼저")
    parser.add_argument("--skip-facts", action="store_true", help="미장 SEC 재무 수집 생략")
    return parser


def main(argv: list[str] | None = None, *, now: datetime | None = None) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    log = rd.JobLog(data_root, JOB, args.market, moment)
    log(f"start market={args.market}")
    try:
        return run_kr(args, data_root, log) if args.market == "KR" else run_us(args, data_root, moment, log)
    except Exception as exc:
        log(f"실패 {type(exc).__name__}: {str(exc)[:200]}")
        return rd.EXIT_SOURCE


if __name__ == "__main__":
    raise SystemExit(main())
