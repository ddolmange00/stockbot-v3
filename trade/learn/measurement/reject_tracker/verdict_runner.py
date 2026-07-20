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
trade.learn.measurement.reject_tracker.verdict_runner --reject-file <jsonl> --env-file <env>
[--kis-env-file <trader-env>] [--git-sha <sha>]`. by_ticker forward는 KRX MDC 로그인 게이트 →
--env-file(KRX_ID/PW) 필수. KIS quote-only 폴백은 --kis-env-file 지정 시에만 활성화한다.
"""
from __future__ import annotations

import argparse
import collections
import contextlib
import io
import json
import math
from collections.abc import Callable, Sequence
from datetime import datetime, timedelta
from typing import Any, Protocol, runtime_checkable
from zoneinfo import ZoneInfo

from trade.learn.measurement.reject_tracker.baseline import SymbolForward, compute_baseline
from trade.learn.measurement.reject_tracker.forward import compute_eod
from trade.learn.measurement.reject_tracker.loader import load_reject_records
from trade.learn.measurement.reject_tracker.models import (
    RejectRecord,
    RejectVerdict,
    UniverseBaseline,
    VerdictParams,
    resolve_turnover_krw,
)
from trade.learn.measurement.reject_tracker.report import build_report
from trade.learn.measurement.reject_tracker.verdict import judge
from trade.observe.providers.krx_ohlcv import (
    OhlcvSnapshotRow,
    fetch_ohlcv_by_ticker,
    fetch_ohlcv_history,
)
from trade.observe.providers.krx_session import authenticate_krx
from trade.shared.market_session import KR_CONTINUOUS_OPEN, KST
from trade.shared.quant.cost_model import DEFAULT_ROUND_TRIP_PCT
from trade.shared.utils.atomic_json import read_json_or_none, read_jsonl, write_json
from trade.shared.utils.env_loader import load_env
from trade.shared.utils.logging import configure_logging, get_logger
from trade.shared.utils.provenance import current_git_sha
from trade.shared.utils.time_utils import MARKET_TIMEZONES, market_trading_date
from trade.strategy.ranking.candidate_ranker import SELECTION_POLICY

log = get_logger(__name__)

_UNKNOWN_GIT_SHA = "unknown"

# KRX 정규장 시작(09:00 KST). same-day EOD forward는 이 시각 '이전' reject만 look-ahead-clean.
_KR_SESSION_OPEN = KR_CONTINUOUS_OPEN  # canonical SSOT(market_session.py) — 리터럴 금지


class ForwardFetchError(RuntimeError):
    """forward 데이터 fetch가 전부 실패 = 측정 무효(빈 결과를 '기회 없음'으로 위장 금지)."""


@runtime_checkable
class DailyForwardProvider(Protocol):
    """reject 거래일 일봉 (high, low) seam. 없으면 None(verdict UNKNOWN)."""

    def get_daily_high_low(
        self, symbol: str, date_yyyymmdd: str
    ) -> tuple[float, float] | None:
        ...


class ForwardSource(DailyForwardProvider, Protocol):
    """verdict/tag snapshot과 improvement history가 공유하는 forward source 계약."""

    def get_snapshot(self, date_yyyymmdd: str) -> dict[str, OhlcvSnapshotRow]:
        ...

    def get_daily_history(self, start: str, end: str, symbol: str):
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


def _fetch_merged_by_ticker(
    date_yyyymmdd: str,
    markets: Sequence[str],
    fetch_fn: Callable[[str, str], Any] | None,
) -> tuple[dict[str, OhlcvSnapshotRow], int]:
    """markets별 by_ticker를 1회씩 fetch해 머지 — (merged, 성공한 market 수).

    market별 try/except(실패=log.warning + 생략). 성공 카운트를 반환해 호출자가 fail-loud
    (forward) vs fail-soft(reference probe)를 분기하게 한다.
    """
    merged: dict[str, OhlcvSnapshotRow] = {}
    succeeded = 0
    for market in markets:
        try:
            rows = fetch_ohlcv_by_ticker(date_yyyymmdd, market, fetch_fn=fetch_fn)
        except Exception as exc:
            log.warning(
                "by_ticker fetch failed for %s@%s: %s", market, date_yyyymmdd, exc
            )
            continue
        if not rows:
            log.warning(
                "by_ticker fetch returned no rows for %s@%s", market, date_yyyymmdd
            )
            continue
        succeeded += 1
        merged.update(rows)
    return merged, succeeded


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
        *,
        history_fetch_fn: Callable[..., Any] | None = None,
        require_all_markets: bool = False,
    ) -> None:
        self._markets = tuple(markets)
        self._fetch_fn = fetch_fn
        self._history_fetch_fn = history_fetch_fn
        self._require_all_markets = require_all_markets
        self._cache: dict[str, dict[str, OhlcvSnapshotRow]] = {}

    def _snapshot(self, date_yyyymmdd: str) -> dict[str, OhlcvSnapshotRow]:
        cached = self._cache.get(date_yyyymmdd)
        if cached is not None:
            return cached
        merged, succeeded = _fetch_merged_by_ticker(
            date_yyyymmdd, self._markets, self._fetch_fn
        )
        if succeeded == 0:
            # 전 market 실패 = forward 데이터 자체를 못 받음 → 측정 무효. 빈 스냅샷을
            # "기회 없음"으로 캐시·위장하지 않고 fail-loud(미캐시 → 재시도 가능).
            raise ForwardFetchError(
                f"all forward markets failed for {date_yyyymmdd} "
                f"({list(self._markets)}); cannot judge this cohort"
            )
        if self._require_all_markets and succeeded != len(self._markets):
            raise ForwardFetchError(
                f"forward market coverage failed for {date_yyyymmdd} "
                f"({succeeded}/{len(self._markets)} from {list(self._markets)}); "
                "cannot judge this cohort"
            )
        # 성공한 머지만 캐시(실패 market은 캐시에 'missing'으로 남아 재시도 시 재fetch 가능).
        self._cache[date_yyyymmdd] = merged
        return merged

    def get_snapshot(self, date_yyyymmdd: str) -> dict[str, OhlcvSnapshotRow]:
        return dict(self._snapshot(date_yyyymmdd))

    def get_daily_history(self, start: str, end: str, symbol: str):
        try:
            bars = fetch_ohlcv_history(
                start, end, symbol, fetch_fn=self._history_fetch_fn
            )
        except Exception as exc:
            raise ForwardFetchError(
                f"KRX history failed for {symbol} [{start}..{end}]: {exc}"
            ) from exc
        if not bars:
            raise ForwardFetchError(
                f"KRX returned no history rows for {symbol} [{start}..{end}]"
            )
        return bars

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


class KisDailyForwardProvider:
    """KIS merged-KR snapshot backend를 ``DailyForwardProvider``로 노출하는 얇은 어댑터."""

    def __init__(self, backend: Any) -> None:
        self._backend = backend

    def get_snapshot(self, date_yyyymmdd: str) -> dict[str, OhlcvSnapshotRow]:
        rows = self._backend.by_ticker(date_yyyymmdd, "KR")
        if not self._backend.sweep_complete:
            raise ForwardFetchError(
                f"KIS fallback returned a partial universe for {date_yyyymmdd}"
            )
        if not rows:
            raise ForwardFetchError(
                f"KIS fallback returned no forward rows for {date_yyyymmdd}"
            )
        return rows

    def get_daily_history(self, start: str, end: str, symbol: str):
        return self._backend.history(start, end, symbol)

    def get_daily_high_low(
        self, symbol: str, date_yyyymmdd: str
    ) -> tuple[float, float] | None:
        row = self.get_snapshot(date_yyyymmdd).get(symbol)
        if row is None:
            return None
        if not _finite_pos(row.high) or not _finite_pos(row.low) or row.high < row.low:
            return None
        return (row.high, row.low)


class KrxFirstKisForwardSource:
    """KRX를 우선하고 KRX source 실패 시에만 opt-in KIS source를 사용하는 공용 seam."""

    def __init__(
        self,
        krx_source: Any,
        kis_source: Any | None,
        *,
        kis_source_factory: Callable[[], Any] | None = None,
    ) -> None:
        self._krx = krx_source
        self._kis = kis_source
        self._kis_source_factory = kis_source_factory

    def _get_kis(self) -> Any | None:
        if self._kis is None and self._kis_source_factory is not None:
            self._kis = self._kis_source_factory()
            self._kis_source_factory = None
        return self._kis

    def _fallback(self, method: str, *args: Any):
        try:
            return getattr(self._krx, method)(*args)
        except ForwardFetchError:
            kis = self._get_kis()
            if kis is None:
                raise
            log.warning("KRX forward source failed; activating KIS fallback")
            return getattr(kis, method)(*args)

    def get_daily_high_low(
        self, symbol: str, date_yyyymmdd: str
    ) -> tuple[float, float] | None:
        return self._fallback("get_daily_high_low", symbol, date_yyyymmdd)

    def get_snapshot(self, date_yyyymmdd: str) -> dict[str, OhlcvSnapshotRow]:
        return self._fallback("get_snapshot", date_yyyymmdd)

    def get_daily_history(self, start: str, end: str, symbol: str):
        return self._fallback("get_daily_history", start, end, symbol)


def build_forward_source(
    *,
    kis_env_file: str | None,
    today_yyyymmdd: str,
    krx_by_ticker_fetch_fn: Callable[[str, str], Any] | None = None,
    krx_history_fetch_fn: Callable[..., Any] | None = None,
    kis_source_factory: Callable[[str, str], Any] | None = None,
) -> ForwardSource:
    """공용 KRX-first forward source를 조립한다. KIS는 env 경로가 있을 때만 생성한다."""
    krx = BatchedKrxDailyForwardProvider(
        fetch_fn=krx_by_ticker_fetch_fn,
        history_fetch_fn=krx_history_fetch_fn,
        require_all_markets=bool(kis_env_file),
    )
    if not kis_env_file:
        return krx

    if kis_source_factory is not None:
        return KrxFirstKisForwardSource(
            krx,
            None,
            kis_source_factory=lambda: kis_source_factory(
                kis_env_file, today_yyyymmdd
            ),
        )

    from trade.observe.providers.kis_krx_fallback import KisKrxFallbackBackend
    from trade.observe.providers.kis_quote_feed import build_quote_client
    from trade.shared.paths import (
        index_history_cache_path,
        market_ohlcv_cache_dir,
        resolve_state_dir,
    )
    from trade.shared.utils.env_loader import TraderEnvGuard

    kis_settings = load_env(kis_env_file)
    TraderEnvGuard.check(kis_settings)
    state_dir = resolve_state_dir(kis_settings)

    def _build_kis_source() -> KisDailyForwardProvider:
        client = build_quote_client(kis_settings, probe_auth=True)
        backend = KisKrxFallbackBackend(
            client,
            cache_dir=market_ohlcv_cache_dir(state_dir),
            index_cache_path=index_history_cache_path("KOSPI", state_dir),
            today_yyyymmdd=today_yyyymmdd,
        )
        return KisDailyForwardProvider(backend)

    return KrxFirstKisForwardSource(
        krx, None, kis_source_factory=_build_kis_source
    )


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


# ── universe baseline (분모) ──────────────────────────────────────────────────
# rejected MISSED율은 분모(그날 universe 전체의 +5% 도달률) 없이는 over-filter 판정 불가.
# universe baseline = forward 거래일 전종목에 (직전 거래일 종가 → 당일 고가) forward verdict를
# 매겨 compute_baseline. reference=직전 거래일 종가(스캔 reference 관행과 동일 basis).

_MIN_TRADING_DAY_SYMBOLS = 100  # by_ticker 스냅샷이 실거래일인지 판정하는 floor
# (휴장/주말 by_ticker는 0-close 다수행 함정 → 유효 종가 수로 거래일 식별)


def _count_valid_closes(snapshot: dict[str, OhlcvSnapshotRow]) -> int:
    return sum(1 for r in snapshot.values() if _finite_pos(r.close))


def _full_coverage_snapshot(
    date_yyyymmdd: str,
    markets: Sequence[str],
    fetch_fn: Callable[[str, str], Any] | None,
    *,
    snapshot_provider: Callable[[str], dict[str, OhlcvSnapshotRow]] | None = None,
) -> dict[str, OhlcvSnapshotRow] | None:
    """요청한 markets **전부** fetch 성공한 경우에만 머지 스냅샷, 아니면 None.

    baseline 분모는 KR universe(KOSPI+KOSDAQ) 전체 coverage가 전제 — 한 market만 성공한 partial
    스냅샷을 "전체시장"으로 쓰면 분모가 조용히 한 시장으로 줄어 over/under-filter 판정이 왜곡된다.
    """
    if snapshot_provider is not None:
        return snapshot_provider(date_yyyymmdd)
    merged, succeeded = _fetch_merged_by_ticker(date_yyyymmdd, markets, fetch_fn)
    if succeeded != len(markets):
        log.warning(
            "baseline: incomplete market coverage for %s (%d/%d) — skip",
            date_yyyymmdd, succeeded, len(markets),
        )
        return None
    return merged


# KR 최장 연휴(설/추석 + 주말 인접) 후 첫 거래일도 직전 거래일을 찾도록 14일 후방. 진짜
# 거래일 캘린더(KrxBarProvider 공유)는 인프라 부재로 defer — row-count probe가 calendar-free 우회.
_MAX_REFERENCE_BACK_DAYS = 14


def _resolve_reference_snapshot(
    forward_date: str,
    markets: Sequence[str],
    fetch_fn: Callable[[str, str], Any] | None,
    *,
    max_back: int = _MAX_REFERENCE_BACK_DAYS,
    min_symbols: int = _MIN_TRADING_DAY_SYMBOLS,
    snapshot_provider: Callable[[str], dict[str, OhlcvSnapshotRow]] | None = None,
) -> tuple[str, dict[str, OhlcvSnapshotRow]] | None:
    """forward_date 직전의 실거래일과 그 **전 market** 전종목 스냅샷을 후방 probe.

    휴장/주말(빈 스냅샷 또는 0-close 다수행)은 유효 종가 수 < floor로 식별해 skip. partial market
    coverage도 skip(전체시장 baseline 전제). max_back일 내 거래일을 못 찾으면 None(fail-soft).
    KR 거래일 캘린더 인프라 부재의 우회(_MAX_REFERENCE_BACK_DAYS가 최장 연휴 커버).
    """
    d = datetime.strptime(forward_date, "%Y%m%d").date()
    for _ in range(max_back):
        d = d - timedelta(days=1)
        cand = d.strftime("%Y%m%d")
        try:
            snap = _full_coverage_snapshot(
                cand, markets, fetch_fn, snapshot_provider=snapshot_provider
            )
        except ForwardFetchError:
            continue
        if snap is not None and _count_valid_closes(snap) >= min_symbols:
            return cand, snap
    return None


def _unknown_forward(symbol: str, accepted: bool, params: VerdictParams) -> SymbolForward:
    """측정 불가(forward/reference 결손) 종목 → UNKNOWN SymbolForward(조용한 제외 금지)."""
    v = judge(symbol, "", windows=(), params=params, eod=None, minute_available=False)
    return SymbolForward(symbol, accepted=accepted, verdict=v)


def compute_universe_baseline(
    forward_dates: Sequence[str],
    accepted_symbols: set[str],
    params: VerdictParams,
    *,
    markets: Sequence[str] = ("KOSPI", "KOSDAQ"),
    fetch_fn: Callable[[str, str], Any] | None = None,
    min_reference_symbols: int = _MIN_TRADING_DAY_SYMBOLS,
    snapshot_provider: Callable[[str], dict[str, OhlcvSnapshotRow]] | None = None,
) -> UniverseBaseline | None:
    """universe 전체 기저율 스냅샷(분모). 각 forward 거래일의 전종목에 (직전 거래일 종가 → 당일
    고가) forward verdict를 매겨 compute_baseline에 위임 → universe_hit(전체 중 +5%↑) +
    accepted_hit(채택 종목 중 +5%↑).

    forward·reference 둘 다 **전 market full coverage** 자체 fetch(partial이면 그 날 skip — 전체
    시장 분모 전제). reference=직전 거래일 종가(스캔 reference와 동일 basis). reference 못 찾거나
    forward coverage 불완전 → 그 날 skip(log). 표본 0이면 None.

    **accepted 정직성**: forward에 있는 종목 중 reference 종가 없는 신규상장은 기저율 표본에서
    제외(reference 정의 불가)하되, **accepted_symbols는 measurable 여부와 무관하게 전원 표현**
    (미측정→UNKNOWN)해 accepted_count가 조용히 줄지 않게 한다. reject_time은 baseline 표본엔
    무의미해 "".

    ⚠️ accepted_symbols는 호출자가 cohort에 맞는 candidate 파일에서 로드(provenance 일치는 호출자
    책임). multi-date 코호트면 날짜별 분리가 필요하나 premarket 코호트=단일 거래일이라 단일 set.
    """
    forwards: list[SymbolForward] = []
    measured: set[str] = set()
    for fdate in sorted(set(forward_dates)):
        fsnap = _full_coverage_snapshot(
            fdate, markets, fetch_fn, snapshot_provider=snapshot_provider
        )
        if fsnap is None:
            continue  # forward coverage 불완전(_full_coverage_snapshot이 log)
        resolved = _resolve_reference_snapshot(
            fdate,
            markets,
            fetch_fn,
            min_symbols=min_reference_symbols,
            snapshot_provider=snapshot_provider,
        )
        if resolved is None:
            log.warning("baseline: no reference trading day before %s; skip", fdate)
            continue
        _rdate, rsnap = resolved
        for sym, frow in fsnap.items():
            rrow = rsnap.get(sym)
            if rrow is None or not _finite_pos(rrow.close):
                continue  # reference 종가 없음(신규상장) → 기저율 표본 제외(reference 정의불가)
            if (
                not _finite_pos(frow.high)
                or not _finite_pos(frow.low)
                or frow.high < frow.low
            ):
                continue  # 깨진/inverted forward → 제외
            eod = compute_eod(rrow.close, frow.high, frow.low)
            # reject 경로와 동일 basis로 size-aware 비용 — universe도 net-of-cost를 같은 cost 모델로
            # 적용해야 (reject MISSED율 vs universe 기회율) 비교가 일관(편향 방지). reference-day(=직전
            # 거래일, scan reference와 동일 시점) = 의사결정시 유동성(look-ahead-safe). reject 경로와
            # 동일하게 공식 거래대금(rrow.turnover_krw) 우선 → 무효면 close*volume proxy(resolve_turnover_krw).
            turnover = resolve_turnover_krw(rrow.turnover_krw, rrow.close, rrow.volume)
            cost_pct = params.round_trip_for(turnover)
            v = judge(
                sym, "", windows=(), params=params, eod=eod,
                minute_available=False, cost_pct=cost_pct,
            )
            forwards.append(
                SymbolForward(sym, accepted=sym in accepted_symbols, verdict=v)
            )
            measured.add(sym)
    if not forwards:
        return None
    # accepted 종목 중 측정 불가(거래정지·forward/reference 결손)는 UNKNOWN으로 표현 →
    # accepted_count가 실제 채택 수와 일치(accepted_hit_rate 분모 왜곡 방지).
    unmeasured_accepted = sorted(accepted_symbols - measured)
    if unmeasured_accepted:
        log.warning(
            "baseline: %d accepted symbol(s) unmeasurable (no forward/reference) → "
            "UNKNOWN: %s", len(unmeasured_accepted), unmeasured_accepted,
        )
    for asym in unmeasured_accepted:
        forwards.append(_unknown_forward(asym, accepted=True, params=params))
    return compute_baseline(forwards, params)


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
        # 종목별 size-aware 왕복비용 — scan-time turnover(look-ahead-safe)를 denominator로.
        # turnover 미상(구record) → round_trip_for가 flat fallback.
        cost_pct = params.round_trip_for(rec.turnover_krw)
        v = judge(
            rec.symbol, rec.reject_time, windows=(), params=params,
            eod=eod, minute_available=False, cost_pct=cost_pct,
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
        "--kis-env-file",
        default=None,
        help="KRX forward 실패 시 KIS quote-only 폴백용 trader env. 미지정=KRX-only",
    )
    p.add_argument(
        "--git-sha", default=None,
        help="분석 대상 cohort의 git_sha(미지정=현재 HEAD). 다른 코드버전 reject는 제외",
    )
    p.add_argument(
        "--infer-git-sha", action="store_true",
        help="reject 파일의 premarket 코호트 git_sha를 자동 추론(launchd 자동화용; 아침 스캔 후 "
             "커밋해도 그날 코호트 정확 분석). 지정 시 --git-sha 무시",
    )
    p.add_argument("--selection-policy", default=SELECTION_POLICY)
    p.add_argument("--market", default="KR")
    p.add_argument(
        "--candidates-file", default=None,
        help="해당 스캔의 accepted candidate JSON(accepted_hit_rate 산출용). 미지정 시 "
             "accepted 표본 0 → accepted_hit_rate=null",
    )
    p.add_argument("--log-json", action="store_true")
    p.add_argument(
        "--out", default=None,
        help="리포트 JSON 출력 파일(atomic). 미지정=stdout. 로그는 stdout이므로 "
             "깨끗한 아티팩트는 --out 권장",
    )
    return p.parse_args(argv)


def _load_accepted_symbols(candidates_file: str | None, *, market: str) -> set[str]:
    """candidate JSON → accepted symbol 집합. 미지정/부재/깨짐 → 빈 집합(baseline accepted=0).

    cohort 정합: 파일의 market이 reject cohort market과 다르면 fail-closed(빈 집합) — 엉뚱한
    스캔의 accepted를 분모에 섞지 않는다. trading_date는 로그로 표면화(호출자가 단일 거래일
    코호트에 맞는 파일을 주는 책임; per-scan_id 검증은 candidate 스키마가 symbol별 scan_id를
    안 실어 defer).
    """
    if not candidates_file:
        return set()
    data = read_json_or_none(candidates_file)
    if not data:
        log.warning("candidates file missing/unreadable: %s", candidates_file)
        return set()
    file_market = data.get("market")
    if file_market and file_market != market:
        log.error(
            "candidates file market %r != cohort market %r — ignoring accepted set",
            file_market, market,
        )
        return set()
    log.info(
        "accepted_from_candidates",
        extra={"trading_date": data.get("trading_date"), "market": file_market},
    )
    return {
        str(c["symbol"])
        for c in data.get("candidates", [])
        if isinstance(c, dict) and c.get("symbol")
    }


def _infer_premarket_git_sha(reject_file: str, market: str) -> str | None:
    """reject 파일의 **premarket reject들** 중 dominant git_sha. 자동화(launchd)가 코호트 git_sha를
    HEAD 대신 파일에서 추론 — 아침 스캔 후 코드를 커밋해도 그날 코호트를 정확히 분석한다. 한 파일에
    premarket+intraday가 섞여도(다른 git_sha) premarket만 집계. premarket 없으면 None.
    """
    counts: collections.Counter[str] = collections.Counter()
    for raw in read_jsonl(reject_file):
        rt = raw.get("reject_time")
        ctx = raw.get("reject_context") or {}
        sha = ctx.get("git_sha")
        if not rt or not sha:
            continue
        try:
            if _is_premarket_eod_eligible(rt, market):
                counts[sha] += 1
        except ValueError:
            continue  # naive reject_time(손상) → skip
    return counts.most_common(1)[0][0] if counts else None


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

    if args.infer_git_sha:
        git_sha = _infer_premarket_git_sha(args.reject_file, args.market)
        if not git_sha:
            log.error(
                "--infer-git-sha: no premarket reject with git_sha in %s "
                "(holiday/empty cohort?)", args.reject_file,
            )
            return 1
        log.info("inferred_git_sha", extra={"git_sha": git_sha})
    else:
        git_sha = args.git_sha or current_git_sha()
        if not git_sha or git_sha == _UNKNOWN_GIT_SHA:
            log.error("cannot determine git_sha (pass --git-sha for a specific cohort)")
            return 1

    # KRX 인증 — by_ticker forward는 MDC 로그인 게이트. KIS는 별도 opt-in env가 있을 때만
    # build_forward_source 내부에서 TraderEnvGuard + account-less quote client로 조립한다.
    settings = load_env(args.env_file)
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

    # 생산 verdict/baseline은 net-of-cost: gross upside에서 KR 왕복비용 차감(tag_verdict와 동일 기준).
    params = VerdictParams(round_trip_cost_pct=DEFAULT_ROUND_TRIP_PCT)
    provider = build_forward_source(
        kis_env_file=args.kis_env_file,
        today_yyyymmdd=datetime.now(KST).strftime("%Y%m%d"),
    )
    pairs = run_eod_verdicts(premarket, provider, params, market=args.market)

    # universe baseline(분모) — premarket reject들의 forward 거래일에 대해 전종목 기저율.
    # baseline은 forward·reference 둘 다 full-coverage 자체 fetch(partial 분모 왜곡 방지).
    forward_dates = {_kst_trade_date(r.reject_time, args.market) for r in premarket}
    accepted_symbols = _load_accepted_symbols(args.candidates_file, market=args.market)
    baseline = compute_universe_baseline(
        sorted(forward_dates),
        accepted_symbols,
        params,
        snapshot_provider=(
            provider.get_snapshot if args.kis_env_file else None
        ),
    )
    if baseline is None:
        log.warning("baseline not computed (no reference/forward data) — rates null")

    report = build_report(
        f"{args.market}_eod_{git_sha[:7]}", pairs, params, baseline=baseline
    )
    out = report.to_dict()
    out["eod_premarket_only"] = True
    out["excluded_intraday"] = excluded_intraday
    if baseline is not None:
        out["baseline"] = baseline.to_dict()
    if args.out:
        write_json(args.out, out)
        log.info("report_written", extra={"path": args.out, "rejects": len(pairs)})
    else:
        # stdout은 로그와 공유 → 깨끗한 아티팩트는 --out. interactive 표시용 fallback.
        print(json.dumps(out, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
