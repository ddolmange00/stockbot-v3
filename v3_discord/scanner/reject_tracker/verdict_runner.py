"""Track2 forward verdict 실행기 — reject cohort + forward 데이터 → P0 over-filter report.

EOD 1차(이번 단위): reject 거래일의 일봉 high/low를 forward로 사용. premarket reject(KST
08:30)는 당일 일봉(09:00~15:30)이 전부 reject_time 이후 → EOD look-ahead 약점이 거의 없는
깨끗한 forward. 분봉 2차(MISSED 후보 정밀, verdict_source MINUTE)는 A-1-3 분봉 라이브 검증 후.

baseline(universe/accepted hit율)은 accepted forward snapshot 별도 영속이 필요 → PHASES Track2
③로 defer. 현재는 rejected MISSED율 + blocked_gate별 분해로 1차 over-filter 진단(baseline=None).

실행 시점: reject 다음 거래일(forward 일봉이 완성된 뒤). CLI = `python -m
v3_discord.scanner.reject_tracker.verdict_runner --reject-file <jsonl> [--git-sha <sha>]`.
"""
from __future__ import annotations

import argparse
import json
from collections.abc import Callable, Sequence
from datetime import datetime
from typing import Any, Protocol, runtime_checkable

from common.utils.logging import configure_logging, get_logger
from common.utils.provenance import current_git_sha
from common.utils.time_utils import market_trading_date
from v3_discord.scanner.candidate_ranker import SELECTION_POLICY
from v3_discord.scanner.krx_ohlcv import fetch_ohlcv_history
from v3_discord.scanner.reject_tracker.forward import compute_eod
from v3_discord.scanner.reject_tracker.loader import load_reject_records
from v3_discord.scanner.reject_tracker.models import (
    RejectRecord,
    RejectVerdict,
    VerdictParams,
)
from v3_discord.scanner.reject_tracker.report import build_report
from v3_discord.scanner.reject_tracker.verdict import judge

log = get_logger(__name__)

_UNKNOWN_GIT_SHA = "unknown"


@runtime_checkable
class DailyForwardProvider(Protocol):
    """reject 거래일 일봉 (high, low) seam. 없으면 None(verdict UNKNOWN)."""

    def get_daily_high_low(
        self, symbol: str, date_yyyymmdd: str
    ) -> tuple[float, float] | None:
        ...


class KrxDailyForwardProvider:
    """KRX(keyless naver OHLCV) 일봉 high/low forward provider.

    fetch_ohlcv_history(date, date, ticker) 재사용 — 단일 거래일 1봉. 미존재(거래정지/미래
    날짜)/조회 실패 → None(fail-soft, verdict UNKNOWN). fetch_fn 주입 시 무네트워크 테스트.
    """

    def __init__(self, fetch_fn: Callable[..., Any] | None = None) -> None:
        self._fetch_fn = fetch_fn

    def get_daily_high_low(
        self, symbol: str, date_yyyymmdd: str
    ) -> tuple[float, float] | None:
        try:
            bars = fetch_ohlcv_history(
                date_yyyymmdd, date_yyyymmdd, symbol, fetch_fn=self._fetch_fn
            )
        except Exception as exc:
            log.warning(
                "forward: ohlcv fetch failed for %s@%s: %s", symbol, date_yyyymmdd, exc
            )
            return None
        if not bars:
            return None
        bar = bars[-1]
        return (bar.high, bar.low)


def _kst_trade_date(reject_time: str, market: str) -> str:
    """reject_time(tz-aware ISO) → 거래소 로컬(KST) 거래일 YYYYMMDD.

    reject_time은 UTC(utc_now_iso)일 수 있어 KST로 변환해야 당일 일봉과 일치(08:30 KST scan은
    23:30 UTC 전일 → UTC 날짜 사용 시 어긋남). naive면 raise(provenance 보장).
    """
    dt = datetime.fromisoformat(reject_time)
    if dt.tzinfo is None:
        raise ValueError(f"reject_time must be tz-aware, got naive {reject_time!r}")
    return market_trading_date(market, dt).replace("-", "")


def run_eod_verdicts(
    records: Sequence[RejectRecord],
    forward_provider: DailyForwardProvider,
    params: VerdictParams,
    *,
    market: str = "KR",
) -> list[tuple[RejectRecord, RejectVerdict]]:
    """reject records + forward provider → [(RejectRecord, RejectVerdict)].

    EOD-only: minute_available=False → eod 있으면 EOD verdict(source=DEGRADED, 분봉 미배선
    표시), 없으면 UNKNOWN. 분봉 2차가 붙으면 windows를 채워 MINUTE source로 승격.
    """
    pairs: list[tuple[RejectRecord, RejectVerdict]] = []
    for rec in records:
        date = _kst_trade_date(rec.reject_time, market)
        hl = forward_provider.get_daily_high_low(rec.symbol, date)
        eod = compute_eod(rec.reference_price, hl[0], hl[1]) if hl is not None else None
        v = judge(
            rec.symbol, rec.reject_time, windows=(), params=params,
            eod=eod, minute_available=False,
        )
        pairs.append((rec, v))
    return pairs


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Track2 forward verdict (EOD 1차)")
    p.add_argument("--reject-file", required=True, help="reject jsonl 경로")
    p.add_argument(
        "--git-sha", default=None,
        help="분석 대상 cohort의 git_sha(미지정=현재 HEAD). 다른 코드버전 reject는 제외",
    )
    p.add_argument("--selection-policy", default=SELECTION_POLICY)
    p.add_argument("--market", default="KR")
    p.add_argument("--log-json", action="store_true")
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    configure_logging(level="INFO", json_output=args.log_json)

    git_sha = args.git_sha or current_git_sha()
    if not git_sha or git_sha == _UNKNOWN_GIT_SHA:
        log.error("cannot determine git_sha (pass --git-sha for a specific cohort)")
        return 1

    loaded = load_reject_records(
        args.reject_file,
        expected_git_sha=git_sha,
        expected_selection_policy=args.selection_policy,
    )
    log.info(
        "reject_loaded",
        extra={
            "loaded": loaded.loaded_count,
            "contaminated": loaded.excluded_contaminated,
            "duplicate": loaded.excluded_duplicate,
            "parse_error": loaded.excluded_parse_error,
            "git_sha": git_sha,
            "selection_policy": args.selection_policy,
        },
    )

    params = VerdictParams()
    provider = KrxDailyForwardProvider()
    pairs = run_eod_verdicts(loaded.records, provider, params, market=args.market)
    report = build_report(f"{args.market}_eod_{git_sha[:7]}", pairs, params)
    print(json.dumps(report.to_dict(), ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
