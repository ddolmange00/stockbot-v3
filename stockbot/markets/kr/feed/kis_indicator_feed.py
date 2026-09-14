"""KisIndicatorFeed — IndicatorFeed (rvol/atr) over KIS daily bars (5D-2b-3 indicator slice).

The live entry gate needs two derived indicators a single price snapshot cannot carry:

  - ATR(14)  -> the risk sizer's initial stop distance.
  - RVOL     -> the activation engine's RVOL band.

Both are computed from COMPLETED daily bars (KIS inquire-daily-itemchartprice / FHKST03010100,
output2). Per the design decision (대표님, indicator slice):

  * The daily baseline (ATR14 + the 20-day average volume) is a once-per-day value, so it is
    fetched ONCE per (symbol, KR trading date) and cached. Ticks reuse the cache — no per-tick
    daily refetch, which keeps the call count inside KIS rate limits.
  * Today's volume (the RVOL numerator) is the LIVE inquire-price ``acml_vol`` — the same
    already-live-confirmed field KisDataFeed reads — NOT the daily endpoint's last (today) row,
    whose intraday inclusion in paper is unverified. The loop already pulls a PriceSnapshot each
    tick, so it injects ``today_volume`` and the feed makes no extra quote call; when None is
    passed (e.g. an isolated caller), the feed sources it itself.

Today's partial bar is EXCLUDED from the baseline window: if the daily endpoint returns a row
dated today, it is dropped before ATR/avg-volume so the baseline is strictly prior-day. This is
robust whether or not paper includes the partial bar.

Session-elapsed RVOL normalization (``session_normalize``, default on): today's volume is a
partial accumulation while the baseline is a full prior-day average, so within the KR session the
RVOL is divided by the fraction of the session elapsed — converting partial volume to a full-day
pace so the band is not biased low early / high late. Outside the session (pre-open, post-close,
weekend) the raw ratio is used. See the _SESSION_* constants (V2 surge_monitor parity).

DATA_STALE (entry-side freshness): if the newest COMPLETED bar is older than
``max_bar_staleness_days`` calendar days (a halted/delisted symbol or a stale feed), the baseline
is treated as unusable (atr/rvol -> None = no entry) and a one-shot alert fires. A stale-but-present
baseline must never silently size a live entry.

Honest-None throughout: any gap (KIS error, empty/short history, non-finite math, staleness)
yields None, which the loop maps to the no-entry path — never a fabricated indicator.
"""
from __future__ import annotations

import logging
import math
from collections.abc import Callable
from dataclasses import dataclass
from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

from stockbot.market_data.indicators import avg_volume, wilder_atr, wilder_rsi
from stockbot.markets.kr.calendar.market_session import (
    KR_CONTINUOUS_OPEN,
    KR_SESSION_COMPLETE,
    TradingDayCalendar,
)

# kis_daily_records / kis_feed are NOT yet promoted to stockbot.shared.kis (R5 후속) — keep the shim.
from stockbot.markets.kr.feed.kis_daily_records import parse_daily_bars
from stockbot.markets.kr.feed.kis_feed import _PRICE_PATH
from stockbot.markets.kr.feed.kis_minute_records import MinuteBar, confirmed_minute_bars
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.kis.client import KisApiError, KisReadOnlyClient
from stockbot.shared.kis.order_records import _finite_or_none, _to_float
from stockbot.shared.utils.time_utils import MARKET_TIMEZONES, market_trading_date, utc_now

logger = logging.getLogger(__name__)

_DAILY_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice"

# Calendar days of history to request. The baseline needs ~20 (avg vol) + 14 (ATR seed) + 1
# completed trading days ~= 35 sessions; at ~5 sessions/week that is ~50 calendar days. 80 gives
# a holiday/suspension safety margin without pulling an unbounded history.
_FETCH_CALENDAR_DAYS = 80

# Session-elapsed RVOL normalization (KR). Today's acml_vol is a PARTIAL accumulation, but the
# baseline is a FULL prior-day average — comparing them un-normalized makes RVOL read low early in
# the session and high late. Dividing by the fraction of the session elapsed converts the partial
# volume to a full-day PACE ("is today's volume running hot vs a normal day at this hour"). V2
# surge_monitor.py:1111-1114. The KR regular session (09:00-15:30 KST, acml_vol's final cutoff
# includes the closing call auction) is 390 minutes — the same length as the US session V2 used.
_KST = ZoneInfo(MARKET_TIMEZONES["KR"])
_SESSION_OPEN = KR_CONTINUOUS_OPEN    # canonical SSOT(market_session.py) — 리터럴 금지
_SESSION_CLOSE = KR_SESSION_COMPLETE  # acml_vol's final daily cutoff (closing auction included)
_SESSION_MINUTES = 390.0
# Floor on the elapsed fraction: just after the open elapsed/390 is tiny, so without a floor a
# trickle of volume would explode to a huge RVOL. V2's 0.05 caps the early-session amplification.
_ELAPSED_FRAC_FLOOR = 0.05

# Failed-baseline retry (audit 2026-06-10 M3, mirrors KospiRegimeFeed): a failed fetch must not be
# day-cached — one 09:00 transient used to suppress a symbol's atr/rvol (no entry) all session.
_RETRY_COOLDOWN_S = 60.0      # per-(symbol, date) retry cadence after a failed fetch
_RETRY_COOLDOWN_MAX_S = 600.0  # per-key exponential-backoff ceiling
# Feed-wide gate after ANY failed fetch (deep-review MAJOR: a timeout-mode KIS outage costs ~46s
# of BLOCKING tick time per attempt; with K candidates expiring together one tick would stack
# K x 46s and delay the synthetic-stop cadence by minutes). While the gate is up, uncached
# baselines return the honest-None placeholder WITHOUT fetching — at most ~1 failed attempt per
# gate window across ALL symbols, and a healthy feed clears it on the next success.
_GLOBAL_FAIL_GATE_S = 20.0
_FAIL_ALERT_THRESHOLD = 3     # consecutive failures before the one-shot per-key escalation


# W3-T5: 당일 분봉 버퍼의 무결성 사유(문자열 — 자체 enum 금지·공용 bar-integrity 커널이 어휘 소유).
#   FETCH_FAILED     — KIS 예외로 이번 fetch 가 실패(버퍼는 직전 캐시이거나 None).
#   SERIES_TRUNCATED — 페이지네이터가 요청한 floor 에 못 닿고 멈춤(그 아래 구간 결손).
#   MERGE_GAP        — 증분 병합 이음매(캐시 마지막 봉 ↔ 새 fetch 첫 봉) 사이에 빠진 분이 있음.
#   EMPTY_SERIES     — 봉이 하나도 없음(무거래 종목과 구분 불가).
INTEGRITY_FETCH_FAILED = "FETCH_FAILED"
INTEGRITY_SERIES_TRUNCATED = "SERIES_TRUNCATED"
INTEGRITY_MERGE_GAP = "MERGE_GAP"
INTEGRITY_EMPTY_SERIES = "EMPTY_SERIES"

# 확증(진입) 을 막아야 하는 사유 = **결손이 확정된 것만**. MERGE_GAP·EMPTY_SERIES 는 막지 않는다:
# 실측(2026-08~09 chart_series 1m 355 시리즈)에서 KR 세션의 119/125 가 내부 결손을 갖고 중앙값이
# 10분(종가 단일가 구간)이라, 빠진 분을 데이터 손실로 취급하면 정상 종목 대부분을 차단한다. 반면
# 예외(FETCH_FAILED)와 floor 미도달(SERIES_TRUNCATED)은 "우리가 못 받은 것"이 확정된 사건이다.
_BLOCKING_INTEGRITY_REASONS = frozenset({INTEGRITY_FETCH_FAILED, INTEGRITY_SERIES_TRUNCATED})


@dataclass(frozen=True)
class IntradayBarIntegrity:
    """당일 분봉 버퍼가 **무엇을 못 받았는지**(조용한 None 대체물).

    구 거동: fetch 예외 → ``bars=None`` → 소비자가 다시 ``except: return None`` → 주문 경로(C1c 리테스트
    확증·rescue 스톱/가격)가 "세션 스칼라 근사 폴백"으로 조용히 강등. 실패와 "분봉 미지원 feed" 가 호출부에서
    **구분 불가**했다. 이제 실패·절단·구멍은 이 레코드로 실려 나가고, 소비자는 근사 폴백을 쓸지 판단할 수 있다.

    ``ok`` = 확정된 결손이 없음(``_BLOCKING_INTEGRITY_REASONS`` 부재). ``reasons`` 는 관측된 전부를 담으므로
    ``MERGE_GAP``/``EMPTY_SERIES`` 만 있으면 ``ok`` 는 True 다 — 정직하게 기록하되 과차단하지 않는다.
    ``stale_minutes`` = fetch 시도 벽시계와 버퍼 최신 봉 사이의 분 수(무거래로도 커질 수 있어 자체로는
    차단 사유가 아니다 — 소비자가 판정 창(hold_n)과 비교해 쓴다).
    """

    fetched_at: datetime
    reasons: tuple[str, ...] = ()
    truncated_at: str | None = None
    truncation_reason: str | None = None
    pages_fetched: int = 0
    merge_gap_bars: int = 0
    gap_from: str | None = None
    gap_to: str | None = None
    last_bar_at: str | None = None
    stale_minutes: int | None = None
    error: str | None = None

    @property
    def ok(self) -> bool:
        return not any(r in _BLOCKING_INTEGRITY_REASONS for r in self.reasons)

    def as_dict(self) -> dict[str, object]:
        """원장/로그용 평면 dict(소비자가 사유를 그대로 실어 나른다)."""
        return {
            "reasons": list(self.reasons),
            "truncated_at": self.truncated_at,
            "truncation_reason": self.truncation_reason,
            "pages_fetched": self.pages_fetched,
            "merge_gap_bars": self.merge_gap_bars,
            "gap_from": self.gap_from,
            "gap_to": self.gap_to,
            "last_bar_at": self.last_bar_at,
            "stale_minutes": self.stale_minutes,
            "error": self.error,
        }


@dataclass(frozen=True)
class _Baseline:
    """A symbol's once-per-day indicator baseline (cached per trading date)."""

    atr: float | None
    avg_volume: float | None
    last_completed_date: str | None  # YYYYMMDD of newest completed bar, or None if empty
    stale: bool                      # newest completed bar older than the staleness window
    # ②모멘텀 축(exit-forecast) piggyback: 같은 완료봉에서 Wilder RSI 를 계산해 retain — 추가 fetch 0.
    # 바 부족(period+1 미만)/stale/empty → None(honest·기존 _Baseline(...) 3-arg 생성자는 default None 유지).
    rsi: float | None = None
    # P-RS: 패턴 재판정용 완료 일봉(같은 fetch piggyback·추가 API 0). stale/empty → None.
    completed_bars: tuple[DailyBar, ...] | None = None


class KisIndicatorFeed:
    """IndicatorFeed over KIS daily bars + live inquire-price volume.

    Shares the read-only client (and thus its token manager / http) with KisDataFeed.
    ``now_fn`` and the cache make this deterministic under test.
    """

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        now_fn: Callable[[], datetime] = utc_now,
        atr_period: int = 14,
        rsi_period: int = 14,
        vol_window: int = 20,
        max_bar_staleness_days: int = 6,
        session_normalize: bool = True,
        retry_cooldown_s: float = _RETRY_COOLDOWN_S,
        fail_alert_threshold: int = _FAIL_ALERT_THRESHOLD,
        fail_global_gate_s: float = _GLOBAL_FAIL_GATE_S,
        alert: Callable[[str], None] | None = None,
        calendar: TradingDayCalendar | None = None,
    ) -> None:
        self._client = client
        self._now_fn = now_fn
        self._atr_period = atr_period
        self._rsi_period = rsi_period
        self._vol_window = vol_window
        self._max_staleness = max_bar_staleness_days
        self._session_normalize = session_normalize
        self._retry_cooldown_s = retry_cooldown_s
        self._fail_alert_threshold = fail_alert_threshold
        self._fail_global_gate_s = fail_global_gate_s
        self._fail_gate_until: datetime | None = None  # feed-wide, set on any failed fetch
        self._alert = alert
        # 거래일 캘린더(선택) — RVOL 세션 정규화가 확정 휴장일을 인지하게 한다. 미주입(None)이면
        # 요일-only 폴백으로 기존 거동과 byte-identical. 러너는 이미 구성해 둔 합성 캘린더
        # (KIS CTCA0903R 1차 + XKRX 로컬 폴백)를 그대로 넘긴다 — 캘린더를 여기서 새로 만들지 않는다.
        self._calendar = calendar
        self._tr_daily = client.config.tr_ids.daily_chart
        self._tr_price = client.config.tr_ids.price
        self._cache: dict[tuple[str, str], _Baseline] = {}
        self._stale_alerted: set[tuple[str, str]] = set()  # one-shot per (symbol, date)
        self._fail_alerted: set[tuple[str, str]] = set()   # one-shot per (symbol, date)
        self._fail_count: dict[tuple[str, str], int] = {}
        self._fail_retry_at: dict[tuple[str, str], datetime] = {}
        # P-RS-day-b / W1-C6: 당일 분봉 원시 버퍼 캐시 — symbol → (fetched_at, bars). TTL 로 rate 절약.
        # swing_low(manage) 와 confirmed-bars(C1c 리테스트 확증)가 **동일 fetch 공유**(추가 KIS 콜 0).
        self._bars_cache: dict[str, tuple[datetime, tuple[MinuteBar, ...] | None]] = {}
        # W3-T5: 같은 fetch 의 무결성 사유(symbol → IntradayBarIntegrity). 버퍼와 수명 동일(TTL 재사용 시
        # 그 버퍼를 설명하는 레코드가 그대로 유효). 소비자는 ``get_intraday_bar_integrity`` 로 읽는다.
        self._bars_integrity: dict[str, IntradayBarIntegrity] = {}
        # F-4: TTL 만료 = 풀 재페이지가 아니라 **증분 fetch**(마지막 캐시 봉 이후만·_intraday_bars).
        # 따라서 이 값은 "몇 초마다 13콜을 다시 내나"가 아니라 "분봉 신선도 갱신 주기"이며, 틱 길이가
        # 이를 초과해도 비용은 틱당 ~1콜/포지션에 머문다(자기무력화 루프 해소·PLAN §6-1 F-4).
        self._swing_ttl_s: float = 90.0
        # W1-C6: 확정 분봉 버퍼 상한(메모리 bound). 리테스트 홀드(N봉)·pin-bar 판정에 최근 몇 봉이면 충분.
        self._bars_buffer_cap: int = 30

    # -- public IndicatorFeed seam -------------------------------------------------

    def get_atr(self, symbol: str) -> float | None:
        return self._baseline(symbol).atr

    def get_rsi(self, symbol: str) -> float | None:
        """②모멘텀 축(exit-forecast): 완료봉 Wilder RSI([0,100]). 바 부족/stale → None. 추가 fetch 0
        (get_atr 와 동일 캐시 baseline piggyback)."""
        return self._baseline(symbol).rsi

    def get_completed_bars(self, symbol: str) -> tuple[DailyBar, ...] | None:
        """P-RS 패턴 재판정용 완료 일봉. get_atr/rsi 와 동일 캐시·추가 fetch 0. stale/empty → None."""
        return self._baseline(symbol).completed_bars

    def _intraday_bars(self, symbol: str) -> tuple[datetime, tuple[MinuteBar, ...] | None]:
        """당일 분봉(원시·09:00 페이지백) TTL 캐시 fetch — swing_low·confirmed-bars 공유 소스(fetch 1콜).

        반환 = ``(fetched_at, bars)``. **fetched_at = 확정 판정의 시간 기준**(W1-C6 S3): TTL 캐시 재사용 시
        호출-시점(now) 기준으로 확정을 판정하면 fetch 시점에 forming(미완성)이던 봉이 분 경계를 넘으며
        확정으로 "승격"돼 stale-partial close 를 확정봉으로 소비한다 — 확정 필터는 fetch 시점에 고정.
        fail-soft: KIS/빈봉 → ``(fetched_at, None)``(캐시에도 None 기록해 TTL 창 내 재fetch 억제). 원시
        버퍼는 forming 봉을 포함할 수 있다 — 확정봉 필터는 소비자(``get_intraday_confirmed_bars``)가 적용.

        W3-T5: fail-soft 는 유지하되 **왜 실패/부족했는지는 버리지 않는다** — 예외·절단·증분 이음매 구멍을
        :class:`IntradayBarIntegrity` 로 각인하고(``get_intraday_bar_integrity``), 소비자가 근사 폴백을
        조용히 쓰지 않도록 한다. 버퍼 자체의 반환 계약은 바꾸지 않는다(주문 루프 배선 무변경).
        """
        now = self._now_fn()
        hit = self._bars_cache.get(symbol)
        if hit is not None:
            ts, val = hit
            if (now - ts).total_seconds() < self._swing_ttl_s:
                return ts, val  # 무결성 레코드도 이 버퍼를 설명하는 그대로 유효(재계산 없음)
        now_kst = now.astimezone(_KST)
        # F-4(PLAN §6-1): TTL 만료여도 **당일 캐시가 있으면 증분 fetch** — 마지막 캐시 봉 시각을
        # stop_at 으로 주면 그 이후 페이지만 받는다(대개 1콜=30봉). 구 코드는 만료마다 09:00 소급
        # 풀 페이지백(~13콜)이라, 틱 길이 > TTL 이면 매 틱 13N 콜을 상각 0 으로 지불 → 틱이 더
        # 길어지는 자기무력화 루프였다(N>=2 상시 미스). 증분이면 콜 수가 틱 길이와 무관해진다.
        # 풀 페이지백 = 첫 fetch·직전 실패(캐시 None)·날짜 넘김(어제 봉을 오늘 시리즈에 병합 금지)만.
        cached: tuple[MinuteBar, ...] | None = hit[1] if hit is not None else None
        incremental_from: tuple[MinuteBar, ...] | None = (
            cached
            if cached and cached[-1].timestamp.astimezone(_KST).date() == now_kst.date()
            else None
        )
        bars: tuple[MinuteBar, ...] | None
        reasons: list[str] = []
        gap_bars = 0
        gap_from: str | None = None
        gap_to: str | None = None
        truncated_at: str | None = None
        truncation_reason: str | None = None
        pages_fetched = 0
        error: str | None = None
        try:
            from stockbot.markets.kr.sources.kis_quote_feed import fetch_intraday_minute_series

            anchor = now_kst.strftime("%H%M%S")
            stop_at = (
                incremental_from[-1].timestamp.astimezone(_KST).strftime("%H%M%S")
                if incremental_from is not None
                else "090000"
            )
            series = fetch_intraday_minute_series(
                self._client,
                symbol,
                anchor_hhmmss=anchor,
                stop_at_hhmmss=stop_at,
            )
            fetched = series.bars
            pages_fetched = series.pages_fetched
            truncation_reason = series.truncation_reason
            truncated_at = series.truncated_at
            if truncation_reason is not None and fetched:
                # 봉을 받긴 했는데 요청 floor 에 못 닿음 = 그 아래 결손 확정. 봉이 아예 없는 경우
                # (fetched 빈손)는 무거래와 구분 불가라 EMPTY_SERIES 로만 남긴다(과차단 금지).
                reasons.append(INTEGRITY_SERIES_TRUNCATED)
            if incremental_from is not None:
                # 병합: timestamp 키 dedup — **신규 우선**(마지막 캐시 봉이 fetch 당시 forming 이었으면
                # 새 fetch 가 완성본·구 stale-partial close 정정).
                merged = {b.timestamp: b for b in incremental_from}
                merged.update({b.timestamp: b for b in fetched})
                bars = tuple(sorted(merged.values(), key=lambda b: b.timestamp)) or None
                # 이음매 구멍: 캐시 마지막 봉과 새 fetch 첫 봉 사이에 빠진 분. 정상 증분은 stop_at floor
                # 규칙상 마지막 캐시 봉을 재전송하므로 0 이다. 표시 없이 이어붙이면 "연속 N봉" 판정이
                # 실제로는 벽시계 몇 십 분을 건너뛴 봉들 위에서 내려진다.
                if fetched:
                    _oldest_new = min(b.timestamp for b in fetched)
                    _gap = int(
                        (_oldest_new - incremental_from[-1].timestamp).total_seconds() // 60
                    ) - 1
                    if _gap > 0:
                        gap_bars = _gap
                        gap_from = (
                            incremental_from[-1].timestamp + timedelta(minutes=1)
                        ).astimezone(_KST).strftime("%H%M%S")
                        gap_to = (_oldest_new - timedelta(minutes=1)).astimezone(
                            _KST
                        ).strftime("%H%M%S")
                        reasons.append(INTEGRITY_MERGE_GAP)
                # 확정 기준 시각(fetched_at)은 **마지막 캐시 봉이 재전송·정정됐을 때만** now 로 전진
                # (검수 MAJOR #4). 정상 증분은 stop_at floor 규칙상 그 봉을 반드시 재전송하지만,
                # transient 빈 응답(예외 아닌 `[]`)은 재전송이 없다 — 그때 fetched_at 을 전진시키면
                # fetch 당시 forming 이던 마지막 캐시 봉이 새 시각 기준으로 확정 "승격"돼 stale-partial
                # close 가 confirmed 로 샌다(C1c 리테스트 확증 오염). 구 시각 유지 = TTL 관점 계속
                # 만료 → 다음 호출이 재시도(증분 1콜·저렴) — 성공할 때까지 확정 기준이 안 움직인다.
                _last_ts = incremental_from[-1].timestamp
                fetched_at = (
                    now if any(b.timestamp == _last_ts for b in fetched) else hit[0]  # type: ignore[index]
                )
            else:
                bars = tuple(fetched) if fetched else None
                fetched_at = now
        except Exception as exc:  # fail-soft: manage/entry 분봉 실패가 청산/관리/진입 전체를 죽이지 않음
            logger.warning("intraday_bars_fetch_failed for %s: %s", symbol, exc)
            bars = None
            fetched_at = now
            reasons.append(INTEGRITY_FETCH_FAILED)
            error = repr(exc)
        if not bars:
            reasons.append(INTEGRITY_EMPTY_SERIES)
        last_bar_at: str | None = None
        stale_minutes: int | None = None
        if bars:
            _last = bars[-1].timestamp
            last_bar_at = _last.astimezone(_KST).strftime("%H%M%S")
            # 최신 봉이 얼마나 오래됐나 = fetch **시도 시각**(now) 기준(캐시 유지로 fetched_at 이 과거에
            # 고정된 경우까지 정직하게 잰다). 무거래로도 커지므로 자체 차단 사유는 아니다.
            stale_minutes = max(0, int((now - _last).total_seconds() // 60) - 1)
        self._bars_cache[symbol] = (fetched_at, bars)
        self._bars_integrity[symbol] = IntradayBarIntegrity(
            fetched_at=fetched_at,
            reasons=tuple(reasons),
            truncated_at=truncated_at,
            truncation_reason=truncation_reason,
            pages_fetched=pages_fetched,
            merge_gap_bars=gap_bars,
            gap_from=gap_from,
            gap_to=gap_to,
            last_bar_at=last_bar_at,
            stale_minutes=stale_minutes,
            error=error,
        )
        return fetched_at, bars

    def get_intraday_bar_integrity(self, symbol: str) -> IntradayBarIntegrity | None:
        """마지막 분봉 fetch 의 무결성 사유(``None`` = 이 심볼을 아직 한 번도 fetch 하지 않음).

        ``get_intraday_swing_low``/``get_intraday_confirmed_bars`` 와 **같은 fetch** 를 설명한다(추가 콜 0).
        주문 경로 소비자는 버퍼를 쓰기 전에 이것을 읽어 ``ok`` 가 False 면 근사 폴백으로 조용히 내려가지 말고
        사유를 원장에 남기고 보류해야 한다(W3-T5). 값 자체는 판정하지 않는다 — 정책은 소비자 소유.
        """
        return self._bars_integrity.get(symbol)

    def get_intraday_swing_low(self, symbol: str) -> float | None:
        """P-RS 단타축: 당일 분봉 확인 스윙 저(``compute_intraday_swing_low``).

        보유 종목 manage 틱용. **TTL 캐시**(기본 90s)로 분봉 페이지네이션 비용 절약(``_intraday_bars`` 공유).
        fail-soft: KIS/빈봉/스윙 부재 → None(당일 축은 day/vwap/ORB 로 degrade). **None 의 사유**는
        ``get_intraday_bar_integrity`` 가 소유한다 — rescue 스톱 재산출처럼 None 을 근사로 대체하는 소비자는
        그것을 읽고 실패/절단이면 재산출 자체를 보류해야 한다(W3-T5).
        """
        _fetched_at, bars = self._intraday_bars(symbol)
        if not bars:
            return None
        try:
            from stockbot.strategies.signals.specialists.intraday_signals import (
                compute_intraday_swing_low,
            )

            lo = compute_intraday_swing_low(bars)
            if lo is not None and not (math.isfinite(lo) and lo > 0):
                lo = None
        except Exception as exc:  # fail-soft: swing 계산 실패가 manage 전체를 죽이지 않음
            logger.warning("intraday_swing_low_compute_failed for %s: %s", symbol, exc)
            lo = None
        return lo

    def get_intraday_confirmed_bars(self, symbol: str) -> tuple[MinuteBar, ...] | None:
        """W1-C6(A-3): 당일 **확정** 분봉 버퍼(forming/partial 봉 drop) — C1c 리테스트 확증 소비용.

        ``get_intraday_swing_low`` 와 **동일 fetch/TTL 캐시 공유**(``_intraday_bars`` — 추가 KIS 콜 0·
        rate-limit 예산 존중). 미완성(forming) 분봉은 lookahead 방지로 제거 — 확정 판정 기준은 **fetch 시점**
        (``bar_minute < fetch_시점_분``·S3): 호출 시점(now) 기준이면 TTL 캐시 재사용 중 forming 봉이 분 경계를
        넘어 확정으로 승격돼 stale-partial close 를 소비한다. 상한(``_bars_buffer_cap``)으로 메모리 bound.
        fail-soft: KIS/빈봉/확정봉 부재 → None. **주의**: None 은 "분봉 미지원/무거래"와 "fetch 실패·절단"을
        구분하지 못한다 — 후자에서 세션 스칼라 근사로 내려가면 확증 못 한 리테스트가 확증처럼 소비된다.
        소비자는 ``get_intraday_bar_integrity(symbol).ok`` 를 함께 읽어 판단한다(W3-T5)."""
        fetched_at, bars = self._intraday_bars(symbol)
        if not bars:
            return None
        confirmed = confirmed_minute_bars(bars, fetched_at=fetched_at, market="KR")
        if not confirmed:
            return None
        return confirmed[-self._bars_buffer_cap:]

    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None:
        baseline = self._baseline(symbol)
        if baseline.avg_volume is None or baseline.avg_volume <= 0.0:
            return None
        vol = today_volume
        if vol is None:
            vol = self._fetch_today_volume(symbol)
        if vol is None or not math.isfinite(vol) or vol < 0.0:
            return None
        rvol = vol / baseline.avg_volume
        if self._session_normalize:
            # 생성자에서 받은 거래일 캘린더를 그대로 넘긴다(DK-7 잔여): 이 인자가 비어 있던 동안
            # ``_session_elapsed_frac`` 의 휴장 분기는 도달 불가한 dead 게이트였고, 휴장 평일
            # 09:00-15:30 에도 "세션 경과분"으로 나눠 RVOL 을 최대 20배(1/floor)까지 부풀렸다.
            frac = self._session_elapsed_frac(calendar=self._calendar)
            if frac is not None:  # in-session: convert partial volume to a full-day pace
                rvol = rvol / max(_ELAPSED_FRAC_FLOOR, frac)
        return rvol if math.isfinite(rvol) else None

    def _session_elapsed_frac(self, *, calendar: TradingDayCalendar | None = None) -> float | None:
        """Fraction of the KR regular session elapsed now, or None outside it (raw RVOL).

        None on weekends and before the open / at-or-after the close means "do not normalize"
        — outside continuous trading the partial-vs-full mismatch the normalization corrects
        does not apply (and entries are session-gated anyway). Within the session the fraction is
        ``min(1.0, elapsed_minutes / 390)``; the divide-side floor (_ELAPSED_FRAC_FLOOR) caps the
        early-session amplification.

        ``calendar`` (default None = 요일-only, byte-identical): 제공 시 확정 휴장일(is_open_day
        False)이면 None. is_open_day None(모름)은 기존 요일-only 동작으로 fallback(날조 금지).
        호출부(:meth:`get_rvol`)는 생성자에서 받은 캘린더를 넘긴다 — 미주입이면 여전히 요일-only.
        조회 예외는 모름과 동급으로 흡수한다: 이 경로는 진입 게이트(activation RVOL 밴드)에 있어
        캘린더 결함이 예외로 전파되면 지표 하나 때문에 틱이 죽는다(honest-None 규율과 동형).
        """
        now_kst = self._now_fn().astimezone(_KST)
        if now_kst.weekday() >= 5:  # weekend
            return None
        if calendar is not None:
            try:
                if calendar.is_open_day(now_kst.strftime("%Y%m%d")) is False:
                    return None
            except Exception as exc:  # fail-soft: 캘린더 결함이 RVOL 을 죽이지 않는다
                logger.warning("trading_day_calendar_lookup_failed: %r", exc)
        if not (_SESSION_OPEN <= now_kst.time() < _SESSION_CLOSE):
            return None
        # Minutes since the regular-session open (_SESSION_OPEN = KR_CONTINUOUS_OPEN SSOT, not a
        # hard-coded 9 — self-consistency with the session bounds above; parity with intraday_signals).
        open_min = _SESSION_OPEN.hour * 60 + _SESSION_OPEN.minute
        now_min = now_kst.hour * 60 + now_kst.minute
        elapsed_min = max(1.0, now_min - open_min)
        return min(1.0, elapsed_min / _SESSION_MINUTES)

    # -- baseline cache ------------------------------------------------------------

    def _trading_date(self) -> str:
        return market_trading_date("KR", self._now_fn())  # YYYY-MM-DD

    def _baseline(self, symbol: str) -> _Baseline:
        """The symbol's per-trading-date baseline. Only a USABLE (or deterministically stale)
        fetch is day-cached; a failed fetch (KIS transient / empty payload) returns honest-None
        indicators now and retries after ``retry_cooldown_s`` (audit 2026-06-10 M3: a single
        09:00 transient used to pin atr/rvol=None for the symbol all session, silently). After
        ``fail_alert_threshold`` consecutive failures a one-shot per-key alert escalates."""
        key = (symbol, self._trading_date())
        cached = self._cache.get(key)
        if cached is not None:
            return cached
        now = self._now_fn()
        retry_at = self._fail_retry_at.get(key)
        if retry_at is not None and now < retry_at:
            return _Baseline(None, None, None, stale=False)  # cooling down — NOT cached
        if self._fail_gate_until is not None and now < self._fail_gate_until:
            # Feed-wide failure gate: a fetch JUST failed — do not stack more blocking attempts
            # in the same tick window (each timeout-mode attempt blocks the order tick ~46s).
            return _Baseline(None, None, None, stale=False)
        baseline = self._fetch_baseline(symbol, key[1])
        usable = baseline.atr is not None or baseline.avg_volume is not None
        if usable or baseline.stale:
            # Deterministic outcome for the date: cache it. A stale baseline cannot get fresher
            # intraday (newest COMPLETED bar is fixed until tomorrow) and already alerts below.
            self._cache[key] = baseline
            self._fail_count.pop(key, None)
            self._fail_retry_at.pop(key, None)
            self._fail_gate_until = None  # feed healthy again — lift the gate
            if baseline.stale:
                self._emit_stale_alert(key, baseline.last_completed_date)
            return baseline
        n = self._fail_count.get(key, 0) + 1
        self._fail_count[key] = n
        # Per-key exponential backoff (60s, 120s, ... capped) + the feed-wide gate above.
        cooldown = min(self._retry_cooldown_s * (2.0 ** (n - 1)), _RETRY_COOLDOWN_MAX_S)
        self._fail_retry_at[key] = now + timedelta(seconds=cooldown)
        self._fail_gate_until = now + timedelta(seconds=self._fail_global_gate_s)
        if n >= self._fail_alert_threshold:
            self._emit_fail_alert(key, n)
        return baseline

    def _fetch_baseline(self, symbol: str, trading_date: str) -> _Baseline:
        td = trading_date.replace("-", "")  # YYYY-MM-DD -> YYYYMMDD (KIS param format)
        try:
            start = datetime.strptime(td, "%Y%m%d") - timedelta(days=_FETCH_CALENDAR_DAYS)
        except ValueError:
            return _Baseline(None, None, None, stale=False)
        params = {
            "FID_COND_MRKT_DIV_CODE": "J",
            "FID_INPUT_ISCD": symbol,
            "FID_INPUT_DATE_1": start.strftime("%Y%m%d"),
            "FID_INPUT_DATE_2": td,
            "FID_PERIOD_DIV_CODE": "D",
            "FID_ORG_ADJ_PRC": "0",
        }
        try:
            payload = self._client.query(tr_id=self._tr_daily, path=_DAILY_PATH, params=params)
        except KisApiError as exc:
            logger.warning("kis daily chart query failed for %s: %s", symbol, exc)
            return _Baseline(None, None, None, stale=False)

        bars = parse_daily_bars(payload)
        completed = _drop_todays_bar(bars, td)
        if not completed:
            return _Baseline(None, None, None, stale=False)

        last_date = completed[-1].date
        stale = self._is_stale(last_date, td)
        if stale:
            # Do not size an entry off a stale baseline; surface it rather than fabricate.
            return _Baseline(None, None, last_date, stale=True)

        return _Baseline(
            atr=wilder_atr(completed, self._atr_period),
            avg_volume=avg_volume(completed, self._vol_window),
            rsi=wilder_rsi([b.close for b in completed], self._rsi_period),
            last_completed_date=last_date,
            stale=False,
            completed_bars=tuple(completed),
        )

    def _is_stale(self, last_completed_date: str, trading_date_yyyymmdd: str) -> bool:
        try:
            last = datetime.strptime(last_completed_date, "%Y%m%d")
            today = datetime.strptime(trading_date_yyyymmdd, "%Y%m%d")
        except ValueError:
            return True  # unparseable date -> treat as stale (fail closed)
        return (today - last).days > self._max_staleness

    def _emit_fail_alert(self, key: tuple[str, str], fail_count: int) -> None:
        if key in self._fail_alerted:
            return
        self._fail_alerted.add(key)
        msg = (
            f"indicator baseline FAILING for {key[0]}: {fail_count} consecutive failed daily-bar "
            f"fetches on {key[1]} — atr/rvol stay None (no entry for this symbol) until the feed "
            f"recovers. Retrying every {self._retry_cooldown_s:.0f}s."
        )
        logger.critical(msg)
        if self._alert is not None:
            self._alert(msg)

    def _emit_stale_alert(self, key: tuple[str, str], last_date: str | None) -> None:
        if key in self._stale_alerted:
            return
        self._stale_alerted.add(key)
        msg = (
            f"DATA_STALE indicator baseline for {key[0]}: newest completed daily bar "
            f"{last_date or 'NONE'} older than {self._max_staleness}d as of {key[1]} — "
            f"entry indicators suppressed (no entry)"
        )
        logger.warning(msg)
        if self._alert is not None:
            self._alert(msg)

    # -- today's volume (RVOL numerator) ------------------------------------------

    def _fetch_today_volume(self, symbol: str) -> float | None:
        params = {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": symbol}
        try:
            payload = self._client.query(tr_id=self._tr_price, path=_PRICE_PATH, params=params)
        except KisApiError as exc:
            logger.warning("kis price query (rvol volume) failed for %s: %s", symbol, exc)
            return None
        out = payload.get("output")
        if not isinstance(out, dict):
            return None
        return _finite_or_none(_to_float(out.get("acml_vol")))


def _drop_todays_bar(bars: list[DailyBar], trading_date_yyyymmdd: str) -> list[DailyBar]:
    """Exclude a bar dated today so the baseline is strictly completed (prior-day) bars.

    Robust to whether or not the paper daily endpoint includes today's partial bar: present ->
    dropped; absent -> no-op. ``bars`` is chronological (parse_daily_bars sorts ascending).
    """
    if bars and bars[-1].date == trading_date_yyyymmdd:
        return bars[:-1]
    return bars
