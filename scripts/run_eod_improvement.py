#!/usr/bin/env python3
"""장마감 후 누적 PREMARKET 후보로 improvement loop를 실행하는 얇은 EOD 래퍼.

봉 소스 = ``--bars-archive`` 하나(DK-18 S8-c 이후 ``improvement_loop`` 의 required 인자).
구 KRX MDC 로그인용 ``--env-file``(KRX_ID/PW)은 코어에서 삭제돼 이 래퍼에서도 사라졌다.

호출자(DK-18 S12-a2 현행):
- **분석 워커 슬롯**(``scripts/ops/stock_analysis_worker.py`` ``_EOD_IMPROVEMENT_BATCH``) — 현행 실행
  경로. 평일·비휴장 ∧ 16:40 KST(env ``EOD_IMPROVEMENT_SLOT_KST``) ∧ 그날 PREMARKET 후보 파일 존재
  시 KST 날짜당 1회, **자식 프로세스로** 부른다(다른 EOD 배치처럼 in-process 로 부르지 않는다 —
  아래 실행 상한이 프로세스 전역 수단이라 워커 메인 스레드를 끊고 다른 슬롯의 HTTP 상한까지
  갈아끼운다).
- macOS launchd 잡(``scripts/launchd/com.stockbot.v3.trader.improvement.plist``) — 구 배포 환경 전용.
"""
from __future__ import annotations

import _thread
import argparse
import signal
import socket
import sys
import threading
import time
from datetime import datetime
from pathlib import Path

import requests

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.learning.measurement.reject_tracker.improvement_loop import (  # noqa: E402
    main as improvement_main,
)
from stockbot.markets.kr.calendar.market_session import KST as _KST  # noqa: E402
from stockbot.markets.kr.sources.archive_daily_source import (  # noqa: E402
    DEFAULT_ARCHIVE_DB,
)
from stockbot.shared.paths import candidates_dir, improvement_dir  # noqa: E402

_MARKET = "KR"
_LOOKBACK_FILES = 30


class _RuntimeDeadlineExceeded(BaseException):
    """Hard wall-clock deadline that nested ``except Exception`` blocks cannot swallow.

    프로세스 전역 수단(POSIX=SIGALRM · 그 외=``_thread.interrupt_main``)이라 이 래퍼는 **자기
    프로세스를 소유할 때만** 안전하다. 상주 워커가 이 ``main()`` 을 in-process 로 부르면 상한
    만료가 워커 메인 스레드를 끊는다 — 그래서 워커 슬롯은 자식 프로세스로만 부른다.
    """


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="EOD improvement loop 래퍼")
    p.add_argument(
        "--date",
        default=None,
        help="대상 거래일 YYYY-MM-DD(미지정=오늘 KST)",
    )
    p.add_argument(
        "--bars-archive",
        default=str(DEFAULT_ARCHIVE_DB),
        help="로컬 봉 아카이브(SQLite) 경로 — improvement_loop 의 스냅샷·일봉·캘린더 단일 소스. "
             "워커 슬롯도 launchd 잡도 이 인자를 주지 않으므로 경로 SSOT"
             "(archive_daily_source.DEFAULT_ARCHIVE_DB)를 기본값으로 쓴다.",
    )
    p.add_argument(
        "--kis-env-file",
        default=None,
        help="KRX forward 실패 시 KIS quote-only 폴백용 trader env. 미지정=KRX-only",
    )
    p.add_argument(
        "--network-timeout-sec",
        type=float,
        default=30.0,
        help="모든 KRX/KIS socket 연결·읽기 상한(초, 기본 30)",
    )
    p.add_argument(
        "--max-runtime-sec",
        type=float,
        default=1800.0,
        help="EOD improvement 전체 실행 상한(초, 기본 1800)",
    )
    args = p.parse_args(argv)
    if not 0 < args.network_timeout_sec <= 300:
        print("--network-timeout-sec must be > 0 and <= 300")
        return 2
    if not 0 < args.max_runtime_sec <= 7200:
        print("--max-runtime-sec must be > 0 and <= 7200")
        return 2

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
        "--bars-archive",
        args.bars_archive,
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
    prior_timeout = socket.getdefaulttimeout()
    prior_requests_request = requests.sessions.Session.request
    has_posix_timer = all(
        hasattr(signal, name) for name in ("SIGALRM", "ITIMER_REAL", "getitimer", "setitimer")
    )
    prior_handler = signal.getsignal(signal.SIGALRM) if has_posix_timer else None
    prior_timer = signal.getitimer(signal.ITIMER_REAL) if has_posix_timer else (0.0, 0.0)
    started = time.monotonic()
    deadline_expired = threading.Event()
    deadline_timer: threading.Timer | None = None

    def _deadline_reached(_signum, _frame):
        raise _RuntimeDeadlineExceeded(
            f"EOD improvement exceeded {args.max_runtime_sec:.0f}s"
        )

    def _interrupt_for_deadline() -> None:
        deadline_expired.set()
        _thread.interrupt_main()

    def _bounded_requests_request(session, method, url, **kwargs):
        if kwargs.get("timeout") is None:
            kwargs["timeout"] = args.network_timeout_sec
        return prior_requests_request(session, method, url, **kwargs)

    socket.setdefaulttimeout(args.network_timeout_sec)
    requests.sessions.Session.request = _bounded_requests_request
    try:
        if has_posix_timer:
            signal.signal(signal.SIGALRM, _deadline_reached)
            signal.setitimer(signal.ITIMER_REAL, args.max_runtime_sec)
        else:
            deadline_timer = threading.Timer(args.max_runtime_sec, _interrupt_for_deadline)
            deadline_timer.daemon = True
            deadline_timer.start()
        try:
            return improvement_main(core_argv)
        except _RuntimeDeadlineExceeded as exc:
            print(str(exc))
            return 1
        except KeyboardInterrupt:
            if not deadline_expired.is_set():
                raise
            print(f"EOD improvement exceeded {args.max_runtime_sec:.0f}s")
            return 1
    finally:
        if has_posix_timer:
            signal.setitimer(signal.ITIMER_REAL, 0.0)
            signal.signal(signal.SIGALRM, prior_handler)
            if prior_timer[0] > 0:
                remaining = max(1e-6, prior_timer[0] - (time.monotonic() - started))
                signal.setitimer(signal.ITIMER_REAL, remaining, prior_timer[1])
        elif deadline_timer is not None:
            deadline_timer.cancel()
        socket.setdefaulttimeout(prior_timeout)
        requests.sessions.Session.request = prior_requests_request


if __name__ == "__main__":
    raise SystemExit(main())
