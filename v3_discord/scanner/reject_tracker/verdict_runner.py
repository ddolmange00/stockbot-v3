"""Track2 forward verdict 실행기 — reject cohort + forward 데이터 → P0 over-filter report.

EOD 1차(이번 단위): reject **거래 당일(same-day)**의 일봉 high/low를 forward로 사용.
**premarket reject(KST 09:00 장 시작 이전, 예 08:30)만** EOD 판정 대상이다 — 당일 일봉
(09:00~15:30)이 전부 reject_time 이후라 look-ahead가 없다. **intraday reject(≥09:00 KST)는
same-day 고가가 reject 이전 고가를 포함**해 look-ahead로 오염되므로 EOD 판정에서 제외하고
(분봉 2차 MINUTE source로만 판정), 제외 건수를 로그로 표면화한다. 분봉 2차는 A-1-3 분봉 라이브
검증 후.

⚠️ **MISSED = upper bound(실현수익 아님)**: reference_price 대비 당일 '고가 touch' 기준이라
완벽한 intraday 타이밍을 가정한 상한이다. recoverable_missed_per_100_admitted도 상한
(downstream 미평가 + 고가 touch). 실거래 가능성(스프레드·체결)은 minute source로 분리 평가.

⚠️ **same-day 계약**: forward 날짜 = reject_time의 KST 캘린더 날짜로 고정한다. 그 날이 휴장이면
by_ticker가 0봉 → forward None → UNKNOWN(정직). 'reject 이후 첫 거래일'로 재정의하려면 KR
거래일 캘린더 인프라가 필요 → defer(PHASES). 현 계약은 same_day_eod.

baseline(universe/accepted hit율)은 accepted forward snapshot 별도 영속이 필요 → PHASES Track2
③로 defer. 현재는 rejected MISSED율 + blocked_gate별 분해로 1차 over-filter 진단(baseline=None).

실행 시점: reject 다음 거래일(forward 일봉이 완성된 뒤). CLI = `python -m
v3_discord.scanner.reject_tracker.verdict_runner --reject-file <jsonl> --env-file <env>
[--git-sha <sha>]`. by_ticker forward는 KRX MDC 로그인 게이트 → --env-file(KRX_ID/PW) 필수.
"""
from __future__ import annotations

import argparse
import contextlib
import io
import json
import math
from collections.abc import Callable, Sequence
from datetime import datetime, time
from typing import Any, Protocol, runtime_checkable
from zoneinfo import ZoneInfo

from common.utils.atomic_json import write_json
from common.utils.env_loader import DiscordEnvGuard, load_env
from common.utils.logging import configure_logging, get_logger
from common.utils.provenance import current_git_sha
from common.utils.time_utils import MARKET_TIMEZONES, market_trading_date
from v3_discord.scanner.candidate_ranker import SELECTION_POLICY
from v3_discord.scanner.krx_ohlcv import (
    OhlcvSnapshotRow,
    fetch_ohlcv_by_ticker,
    fetch_ohlcv_history,
)
from v3_discord.scanner.krx_session import authenticate_krx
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

# KRX 정규장 시작(09:00 KST). same-day EOD forward는 이 시각 '이전' reject만 look-ahead-clean.
_KR_SESSION_OPEN = time(9, 0)


class ForwardFetchError(RuntimeError):
    """forward 데이터 fetch가 전부 실패 = 측정 무효(빈 결과를 '기회 없음'으로 위장 금지)."""


@runtime_checkable
class DailyForwardProvider(Protocol):
    """reject 거래일 일봉 (high, low) seam. 없으면 None(verdict UNKNOWN)."""

    def get_daily_high_low(
        self, symbol: str, date_yyyymmdd: str
    ) -> tuple[float, float] | None:
        ...


class KrxDailyForwardProvider:
    """KRX 일봉 high/low forward provider (by_date, 종목당 1콜).

    fetch_ohlcv_history(date, date, ticker) 재사용 — 단일 거래일 1봉. 미존재(거래정지/미래
    날짜)/조회 실패 → None(fail-soft, verdict UNKNOWN). fetch_fn 주입 시 무네트워크 테스트.

    ⚠️ **basis**: get_market_ohlcv_by_date는 **수정주가(adjusted)** 기본. reject record의
    reference_price는 KrxBarProvider의 **by_ticker raw close** 출처라, 분할/배당이 reject↔forward
    사이에 끼면 이 provider의 forward와 basis가 어긋날 수 있다. 코호트 단위 정합은
    BatchedKrxDailyForwardProvider(by_ticker raw, reference_price와 동일 basis)를 쓴다. 이
    클래스는 단건 조회/테스트 호환용으로 유지(main 미사용).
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


def _finite_pos(x: float) -> bool:
    return math.isfinite(x) and x > 0


class BatchedKrxDailyForwardProvider:
    """거래일별 전종목 1회 스냅샷(by_ticker)으로 high/low 조회 — 코호트=단일 거래일이라
    종목당 fetch(코호트당 수천 콜)를 거래일당 ``len(markets)`` 콜로 축소.

    근거: 한 reject 파일의 모든 record는 같은 거래일을 forward로 본다(premarket EOD). 종목별
    ``get_market_ohlcv_by_date``(naver, 콜당 1종목)를 ``get_market_ohlcv_by_ticker``(KRX MDC,
    콜당 전종목)로 바꿔 rate-limit·시간을 제거한다. **authed KRX 세션 선행 필수**(by_ticker는
    MDC 로그인 게이트). 한 거래일 결과를 캐시(같은 날 중복 fetch 0).

    fail-soft vs fail-loud: 한 market fetch 실패 → log.warning + 그 market 생략(나머지 유효, 그
    market 종목은 None=UNKNOWN). **모든 market 실패 → raise(ForwardFetchError)** — 빈 스냅샷을
    "기회 없음"으로 위장하면 측정 전체가 silent하게 무효가 되므로 fail-loud. **실패한 fetch는
    캐시하지 않는다**(부분/전체 실패를 재시도 가능하게; 성공 머지만 캐시). 비유한/≤0/inverted
    (high<low) → None(거래정지·결손·깨진봉 위장 금지). fetch_fn 주입 시 무네트워크 테스트.
    """

    def __init__(
        self,
        markets: Sequence[str] = ("KOSPI", "KOSDAQ"),
        fetch_fn: Callable[[str, str], Any] | None = None,
    ) -> None:
        self._markets = tuple(markets)
        self._fetch_fn = fetch_fn
        self._cache: dict[str, dict[str, OhlcvSnapshotRow]] = {}

    def _snapshot(self, date_yyyymmdd: str) -> dict[str, OhlcvSnapshotRow]:
        cached = self._cache.get(date_yyyymmdd)
        if cached is not None:
            return cached
        merged: dict[str, OhlcvSnapshotRow] = {}
        succeeded = 0
        for market in self._markets:
            try:
                rows = fetch_ohlcv_by_ticker(
                    date_yyyymmdd, market, fetch_fn=self._fetch_fn
                )
            except Exception as exc:
                log.warning(
                    "forward: by_ticker fetch failed for %s@%s: %s — that market's "
                    "symbols will be UNKNOWN this date", market, date_yyyymmdd, exc,
                )
                continue
            succeeded += 1
            merged.update(rows)
        if succeeded == 0:
            # 전 market 실패 = forward 데이터 자체를 못 받음 → 측정 무효. 빈 스냅샷을
            # "기회 없음"으로 캐시·위장하지 않고 fail-loud(미캐시 → 재시도 가능).
            raise ForwardFetchError(
                f"all forward markets failed for {date_yyyymmdd} "
                f"({list(self._markets)}); cannot judge this cohort"
            )
        # 성공한 머지만 캐시(실패 market은 캐시에 'missing'으로 남아 재시도 시 재fetch 가능).
        self._cache[date_yyyymmdd] = merged
        return merged

    def get_daily_high_low(
        self, symbol: str, date_yyyymmdd: str
    ) -> tuple[float, float] | None:
        row = self._snapshot(date_yyyymmdd).get(symbol)
        if row is None:
            return None
        # 유한·양수 + OHLC 정합(high>=low). 깨진/inverted 봉으로 verdict 만들지 않음.
        if not _finite_pos(row.high) or not _finite_pos(row.low) or row.high < row.low:
            return None
        return (row.high, row.low)


def _kst_trade_date(reject_time: str, market: str) -> str:
    """reject_time(tz-aware ISO) → 거래소 로컬(KST) 거래일 YYYYMMDD.

    reject_time은 UTC(utc_now_iso)일 수 있어 KST로 변환해야 당일 일봉과 일치(08:30 KST scan은
    23:30 UTC 전일 → UTC 날짜 사용 시 어긋남). naive면 raise(provenance 보장).
    """
    dt = datetime.fromisoformat(reject_time)
    if dt.tzinfo is None:
        raise ValueError(f"reject_time must be tz-aware, got naive {reject_time!r}")
    return market_trading_date(market, dt).replace("-", "")


def _is_premarket_eod_eligible(reject_time: str, market: str) -> bool:
    """reject_time(KST 변환)이 정규장 시작(09:00) '이전'인가 = same-day EOD가 look-ahead-clean.

    intraday reject(≥09:00 KST)는 당일 고가가 reject 이전 구간을 포함 → EOD 판정 오염.
    naive면 _kst_trade_date 경로에서 raise(provenance 보장).
    """
    dt = datetime.fromisoformat(reject_time)
    if dt.tzinfo is None:
        raise ValueError(f"reject_time must be tz-aware, got naive {reject_time!r}")
    kst = dt.astimezone(ZoneInfo(MARKET_TIMEZONES[market]))
    return kst.timetz().replace(tzinfo=None) < _KR_SESSION_OPEN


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
        "--env-file", required=True,
        help="KRX 인증용 env(KRX_ID/KRX_PW). by_ticker forward는 KRX MDC 로그인 게이트",
    )
    p.add_argument(
        "--git-sha", default=None,
        help="분석 대상 cohort의 git_sha(미지정=현재 HEAD). 다른 코드버전 reject는 제외",
    )
    p.add_argument("--selection-policy", default=SELECTION_POLICY)
    p.add_argument("--market", default="KR")
    p.add_argument("--log-json", action="store_true")
    p.add_argument(
        "--out", default=None,
        help="리포트 JSON 출력 파일(atomic). 미지정=stdout. 로그는 stdout이므로 "
             "깨끗한 아티팩트는 --out 권장",
    )
    return p.parse_args(argv)


def _preimport_pykrx_quietly() -> None:
    """pykrx는 import 시 KRX 자동로그인 배너를 **stdout**에 출력한다(load_env가 os.environ에
    KRX_ID/PW를 안 넣어 auto-login 실패 메시지). 리포트 JSON(stdout)이 오염되지 않도록 pykrx를
    redirect 하에 선import해 배너를 흡수한다(모듈 캐시 → 이후 fetch import는 재출력 없음)."""
    with contextlib.redirect_stdout(io.StringIO()):
        from pykrx import stock as _stock  # noqa: F401


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    configure_logging(level="INFO", json_output=args.log_json)
    _preimport_pykrx_quietly()

    git_sha = args.git_sha or current_git_sha()
    if not git_sha or git_sha == _UNKNOWN_GIT_SHA:
        log.error("cannot determine git_sha (pass --git-sha for a specific cohort)")
        return 1

    # KRX 인증 — by_ticker forward는 MDC 로그인 게이트. discord 프로세스 경계 강제
    # (계좌/거래능력 차단)는 DiscordEnvGuard로 방어한다(이 도구는 KIS 무접촉, KRX OHLCV만).
    settings = load_env(args.env_file)
    DiscordEnvGuard.check(settings)
    authenticate_krx(settings)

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

    # same-day EOD는 premarket reject(09:00 KST 이전)만 look-ahead-clean. intraday reject는
    # 제외(분봉 2차 전용) — silent 오염 대신 건수 표면화.
    premarket = [r for r in loaded.records if _is_premarket_eod_eligible(r.reject_time, args.market)]
    excluded_intraday = loaded.loaded_count - len(premarket)
    if excluded_intraday:
        log.warning(
            "excluded %d intraday reject(s) from EOD verdict (same-day high is "
            "look-ahead-contaminated; use minute 2nd-pass)", excluded_intraday,
        )

    params = VerdictParams()
    provider = BatchedKrxDailyForwardProvider()
    pairs = run_eod_verdicts(premarket, provider, params, market=args.market)
    report = build_report(f"{args.market}_eod_{git_sha[:7]}", pairs, params)
    out = report.to_dict()
    out["eod_premarket_only"] = True
    out["excluded_intraday"] = excluded_intraday
    if args.out:
        write_json(args.out, out)
        log.info("report_written", extra={"path": args.out, "rejects": len(pairs)})
    else:
        # stdout은 로그와 공유 → 깨끗한 아티팩트는 --out. interactive 표시용 fallback.
        print(json.dumps(out, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
