"""KOSPI market-regime feed over KIS index daily bars (slice 2 — kospi_trend_ok data).

Fetches the KOSPI index daily chart (inquire-daily-indexchartprice / FHKUP03500100) once per
KR trading date, drops today's partial bar, and computes the KospiRegime NUMBERS (price / ma20 /
20-day return / realized vol) plus the canonical KospiRegimeState cohort LABEL. The
kospi_trend_ok activation GATE was permanently removed 2026-06-15 (regime is a cohort label +
conviction sizing-context input, not a gate — see kospi_regime.py). Nothing here blocks an entry.

The LABEL is the canonical 5-factor+ADX trend classifier (classify_kospi_state → compute_trend_state,
D3-4), which needs the FULL ~264-bar trend history — so this feed requests ~420 calendar days of
index bars (vs the 21 the NUMBERS need). Below the 264-bar warmup floor the LABEL is honest-None
while the NUMBERS still come through.

Mirrors KisIndicatorFeed's discipline:
  * once-per-trading-date cache (one index fetch per day, not per tick / per candidate),
  * today's partial bar EXCLUDED (regime math uses completed bars only),
  * staleness guard (newest completed bar older than N calendar days -> None + one-shot alert),
  * honest-None on KIS error / short history / non-finite (never a fabricated regime).

Unlike KisIndicatorFeed this is MARKET-WIDE: a single regime for the whole market, so there is
no per-symbol key — the loop computes one regime per tick and injects it into every candidate's
signals (kospi_price / kospi_ma20 / kospi_return_20d_pct).
"""
from __future__ import annotations

import logging
from collections.abc import Callable, Sequence
from dataclasses import replace
from datetime import datetime, timedelta

from stockbot.markets.kr.market_context.kis_index_records import parse_index_daily_bars
from stockbot.markets.kr.market_context.kospi_regime import (
    KospiRegime,
    classify_kospi_state,
    compute_kospi_regime,
)
from stockbot.shared.kis.client import KisApiError, KisReadOnlyClient
from stockbot.shared.utils.time_utils import market_trading_date, utc_now

logger = logging.getLogger(__name__)

_INDEX_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-indexchartprice"
_KOSPI_ISCD = "0001"          # KOSPI composite index (FID_INPUT_ISCD) — 2026-06-03 paper probe 라이브 확정
# KOSDAQ composite index (FID_INPUT_ISCD, MRKT_DIV="U") — **라이브 확정(2026-07-22 probe)**:
# `scripts/probe_kis_krx_replacement.py` 가 FID_INPUT_ISCD="1001" 로 rt_cd=0 + 20260721 종가 753.34
# (코스닥 종합지수 실제값)를 받았고, SH-8.11 이 같은 코드로 코스닥 결손 5거래일을 메웠다.
# ⚠️ pykrx 지수티커(1001=KOSPI/2001=KOSDAQ)와는 **다른 코드계**다 — 이 값은 KIS 코드계 기준.
# 안전장치는 그대로 유지: KOSDAQ regime feed 는 명시적으로 index_iscd 를 받아야 구성되며
# (observe/order main 이 env KOSDAQ_INDEX_ISCD 를 주입할 때만), 미주입이면 feed=None → board
# 라우팅이 KOSPI 로 폴백. 코드는 확정됐으므로 이 게이트 해제는 이제 배선 결정이지 미확인 문제가
# 아니다(소유 = SH-8.12).
_KOSDAQ_ISCD_PRIOR = "1001"   # KIS 코드계 실측 확정 — env KOSDAQ_INDEX_ISCD 로 오버라이드 가능
# The canonical LABEL classifier needs >= 264 completed trading bars (SMA200 + 63-bar return +
# 20-bar SMA200 slope anchor). 264 trading days ≈ 264 * 7/5 ≈ 370 cal days; +holiday clusters +
# the dropped partial → 420 cal days (~290 trading bars) gives comfortable margin.
# ⚠️ PROBE-GATED (no KIS creds in this worktree, 원칙 A): if the KIS index-chart endpoint caps rows
# per call (some KIS daily endpoints return ~100), fewer than 264 bars arrive and the LABEL stays
# honest-None (regime damping inert) while the NUMBERS still compute — a live probe of the returned
# row count must confirm >= 264 before relying on the canonical LABEL in production.
_FETCH_CALENDAR_DAYS = 420    # target >= 264 completed trading bars for the canonical trend LABEL
_MA_WINDOW = 20
_RETRY_COOLDOWN_S = 60.0      # failed-fetch retry cadence (bounded KIS load, not per-tick)
_RETRY_COOLDOWN_MAX_S = 600.0  # exponential-backoff ceiling (deep-review MAJOR: a timeout-mode
#                                outage costs ~46s of BLOCKING tick time per attempt — fixed 60s
#                                retries would stall the stop-check cadence all session; backoff
#                                bounds the steady-state stall to ~1 attempt / 10 min)
_FAIL_ALERT_THRESHOLD = 3     # consecutive failures before the one-shot per-date escalation


class KospiRegimeFeed:
    """Live KOSPI regime (price / ma20 / 20d return), cached once per KR trading date.

    Only a COMPUTED regime is day-cached. A failed fetch (KIS transient, short/empty payload,
    stale history) is NEVER cached for the trading date — it returns honest-None now and retries
    after ``retry_cooldown_s`` (audit 2026-06-10 M3: a single 09:00 ConnectTimeout used to pin
    regime=None for the whole session -> kospi_trend_ok NA -> zero entries all day, silently).
    After ``fail_alert_threshold`` consecutive failures a one-shot per-date alert escalates so
    the operator can tell "feed is down" apart from "regime genuinely FAIL".
    """

    def __init__(
        self,
        client: KisReadOnlyClient | None = None,
        *,
        bar_source: Callable[[str], Sequence] | None = None,
        index_iscd: str = _KOSPI_ISCD,
        ma_window: int = _MA_WINDOW,
        max_bar_staleness_days: int = 11,
        retry_cooldown_s: float = _RETRY_COOLDOWN_S,
        fail_alert_threshold: int = _FAIL_ALERT_THRESHOLD,
        now_fn: Callable[[], datetime] = utc_now,
        alert: Callable[[str], None] | None = None,
        calendar: object | None = None,  # KrTradingCalendar duck-type (B-1-6①); None = 11일 근사만
        max_missed_open_days: int = 1,
        board: str = "KOSPI",  # trend x vol: compute_volatility_state 절대값 fallback 프로파일(KOSDAQ 인스턴스는 "KOSDAQ")
    ) -> None:
        # I4b-2 bar-source seam: 정확히 하나 — client(KIS 지수차트·기존 기본) XOR bar_source(주입·KRX
        # 백필 등). bar_source(td_yyyymmdd)→완료봉 Sequence(.date/.open/.high/.low/.close 구조). 나머지
        # (완료봉 필터·staleness·compute·label)는 소스 무관 동일(이원화 0). KIS 경로 = byte-identical.
        if (client is None) == (bar_source is None):
            raise ValueError("KospiRegimeFeed requires exactly one of client / bar_source")
        self._client = client
        self._board = board
        self._bar_source = bar_source
        self._iscd = index_iscd
        self._window = ma_window
        self._max_staleness = max_bar_staleness_days
        self._calendar = calendar
        self._max_missed_open = max_missed_open_days
        self._retry_cooldown_s = retry_cooldown_s
        self._fail_alert_threshold = fail_alert_threshold
        self._warned_insufficient_bars = False
        self._now_fn = now_fn
        self._alert = alert
        self._tr = client.config.tr_ids.index_chart if client is not None else None
        self._cache: dict[str, KospiRegime] = {}  # successes ONLY (failures retry, never pinned)
        self._stale_alerted: set[str] = set()  # one-shot per trading date
        self._stale_reason: str | None = None  # 마지막 stale 판정 사유(alert 문구 정확화)
        self._fail_alerted: set[str] = set()   # one-shot per trading date (transient escalation)
        self._fail_date: str | None = None
        self._fail_count = 0
        self._retry_at: datetime | None = None

    def get_regime(self) -> KospiRegime | None:
        """The current KOSPI regime, or None if uncomputable (success cached per trading date)."""
        td = self._trading_date()  # YYYY-MM-DD
        cached = self._cache.get(td)
        if cached is not None:
            return cached
        if self._fail_date is not None and self._fail_date != td:
            # Trading-date rollover: yesterday's failure streak must not gate or alert today.
            self._fail_date = None
            self._fail_count = 0
            self._retry_at = None
        now = self._now_fn()
        if self._retry_at is not None and now < self._retry_at:
            return None  # cooling down after a failed fetch — honest-None, retried soon
        regime = self._fetch_regime(td)
        if regime is None:
            self._fail_date = td
            self._fail_count += 1
            # Exponential backoff: 60s, 120s, 240s, ... capped at 600s. A failed fetch BLOCKS the
            # single-threaded order tick (timeout-mode ~46s) — a fixed cadence would re-stall the
            # synthetic-stop checks every minute for the outage's whole duration.
            cooldown = min(
                self._retry_cooldown_s * (2.0 ** (self._fail_count - 1)), _RETRY_COOLDOWN_MAX_S
            )
            self._retry_at = now + timedelta(seconds=cooldown)
            if self._fail_count >= self._fail_alert_threshold:
                self._emit_unavailable_alert(td)
            return None
        self._fail_date = None
        self._fail_count = 0
        self._retry_at = None
        self._cache[td] = regime
        return regime

    def _trading_date(self) -> str:
        return market_trading_date("KR", self._now_fn())  # YYYY-MM-DD

    def _fetch_bars(self, td: str) -> Sequence | None:
        """완료 후보봉(.date/.open/.high/.low/.close) 소스 — bar_source(주입·KRX) XOR KIS 지수차트(기본).

        I4b-2 seam: 소스만 갈리고 이후 처리(완료봉 필터·staleness·compute·label)는 동일. KIS 경로는
        기존과 byte-identical. 예외는 honest-None(regime 안전 degrade·거동 무변).
        """
        if self._bar_source is not None:
            try:
                return self._bar_source(td)
            except Exception as exc:  # 주입 소스 실패 = honest-None(regime None·거동 안전)
                logger.warning("kospi regime bar_source failed: %s", type(exc).__name__)
                return None
        try:
            start = datetime.strptime(td, "%Y%m%d") - timedelta(days=_FETCH_CALENDAR_DAYS)
        except ValueError:
            return None
        params = {
            "FID_COND_MRKT_DIV_CODE": "U",   # U = 업종/지수
            "FID_INPUT_ISCD": self._iscd,
            "FID_INPUT_DATE_1": start.strftime("%Y%m%d"),
            "FID_INPUT_DATE_2": td,
            "FID_PERIOD_DIV_CODE": "D",
        }
        try:
            payload = self._client.query(tr_id=self._tr, path=_INDEX_PATH, params=params)
        except KisApiError as exc:
            logger.warning("kis index chart query failed: %s", exc)
            return None
        return parse_index_daily_bars(payload)

    def _fetch_regime(self, trading_date: str) -> KospiRegime | None:
        td = trading_date.replace("-", "")  # YYYY-MM-DD -> YYYYMMDD
        bars = self._fetch_bars(td)
        if bars is None:
            return None
        # Keep only COMPLETED bars = strictly BEFORE today (b.date < td, lexicographic on YYYYMMDD).
        # This drops today's partial intraday bar AND any FUTURE-dated bar (clock skew / bad data)
        # that ``!= td`` would have let through as the "latest" close — a look-ahead leak into both
        # the regime numbers and the 3-state label (deep-review). On a holiday no today/future row
        # exists -> nothing dropped.
        completed = [b for b in bars if b.date < td]
        if len(completed) < self._window + 1:
            return None

        last_date = completed[-1].date
        if self._is_stale(last_date, td):
            # Do not gate entries off a stale regime; surface it rather than fabricate.
            self._emit_stale_alert(td, last_date)
            return None

        closes = [b.close for b in completed]
        regime = compute_kospi_regime(closes, window=self._window)
        if regime is None:
            return None
        # P5-1 (RG-M3): attach the canonical 3-state LABEL from the completed OHLC bars
        # (observability/cohort axis + conviction sizing-context, NOT a gate). state None (short
        # warmup < 264 bars, or a capped payload) is fine — the regime NUMBERS still come through.
        # Defensive try (deep-review): the label is a non-essential overlay — a classify exception
        # must NEVER drop the whole regime report, so degrade to state=None, never propagate.
        try:
            state = classify_kospi_state(completed)
        except Exception:  # label is best-effort; must never crash the regime/gate path
            logger.warning("kospi regime state classify failed — label omitted this tick")
            state = None
        # trend x vol 결합(owner 2026-07-19): 같은 완료봉으로 변동성 분류(best-effort — label 동형
        # 방어). manage 주입 직전 effective_manage_regime 이 소비(bull ∧ elevated/panic = +여유 중립화).
        vol_state: str | None = None
        try:
            from stockbot.market_data.market_regime import compute_volatility_state

            _vr = compute_volatility_state(completed, board=self._board)
            if _vr is not None:
                vol_state = _vr[0]
        except Exception:
            logger.warning("kospi regime volatility classify failed — vol omitted this tick")
        if state is None and len(completed) < 264 and not self._warned_insufficient_bars:
            # S3-SL2 검수 S2-1: row-cap/불충분 이력으로 canonical label 이 영구 None(감쇠 inert)이면
            # 침묵하지 않는다 — 1회성 경보(재기동 probe 게이트와 짝).
            logger.warning(
                "kospi regime label inert: only %d completed bars (<264 needed) — check KIS row cap",
                len(completed),
            )
            self._warned_insufficient_bars = True
        return replace(regime, state=state, volatility_state=vol_state)

    def _is_stale(self, last_completed_date: str, trading_date_yyyymmdd: str) -> bool:
        # B-1-6① 거래일-인지 stale 판정(우선): KR 거래일 캘린더(KIS CTCA0903R, prod quote 키)가
        # 가용하면 "마지막 완료봉과 오늘 사이에 놓친 개장일 수"로 정확 판정 — 주말/연휴는 0이라
        # fresh, 정작 개장일 봉이 2일+ 비면 stale(기존 11캘린더일 근사는 이 케이스를 최대 11일간
        # 침묵 통과 = dead-feed regime이 진입을 게이팅). tolerance 1일 = 아침 발행 지연 허용.
        # 캘린더 미가용(paper 키 EGW02006/장애 → None)이면 아래 캘린더일 근사로 honest fallback.
        if self._calendar is not None:
            missed = self._calendar.open_days_between(last_completed_date, trading_date_yyyymmdd)
            if missed is not None:
                stale = missed > self._max_missed_open
                if stale:
                    # alert 문구 정확화(Codex MEDIUM): 캘린더 경로가 판정했으면 "11캘린더일" 레거시
                    # 문구가 아니라 실제 사유(놓친 개장일 수)를 운영자에게 말한다.
                    self._stale_reason = (
                        f"{missed} open trading day(s) have no bar "
                        f"(> tolerance {self._max_missed_open}, KIS holiday calendar)"
                    )
                return stale
        # ⚠️ CALENDAR-DAY approximation fallback. The default (11) covers KR long-holiday
        # clusters (Chuseok/Seollal + adjacent weekend + temp holiday ran ~8-10 cal days in 2025)
        # so the first session back isn't falsely starved of a regime LABEL. Beyond the window we
        # still fail to None (stale -> no regime label this pass; the label is a cohort axis, NOT a
        # gate, so a stale feed costs a cohort-stratification gap, never an entry block).
        try:
            last = datetime.strptime(last_completed_date, "%Y%m%d")
            ref = datetime.strptime(trading_date_yyyymmdd, "%Y%m%d")
        except ValueError:
            return False
        stale = (ref - last).days > self._max_staleness
        if stale:
            self._stale_reason = f"more than {self._max_staleness} calendar days (approximation)"
        return stale

    def _emit_unavailable_alert(self, trading_date: str) -> None:
        if trading_date in self._fail_alerted:
            return
        self._fail_alerted.add(trading_date)
        msg = (
            f"KOSPI regime feed FAILING: {self._fail_count} consecutive failed fetches on "
            f"{trading_date} — the BULL/SIDEWAYS/BEAR cohort LABEL is missing (measurement gap, NOT "
            f"an entry block) until the feed recovers. "
            f"Retrying every {self._retry_cooldown_s:.0f}s; operator: check KIS connectivity."
        )
        logger.critical(msg)
        if self._alert is not None:
            self._alert(msg)

    def _emit_stale_alert(self, trading_date_yyyymmdd: str, last_date: str) -> None:
        if trading_date_yyyymmdd in self._stale_alerted:
            return
        self._stale_alerted.add(trading_date_yyyymmdd)
        # 사유는 stale을 판정한 경로(_is_stale)가 기록한 그대로 — 캘린더 판정인데 "11캘린더일"이라고
        # 거짓 설명하던 문구 정정(Codex MEDIUM). 미기록(이론상 불가) 시 보수적 일반 문구.
        reason = self._stale_reason or "stale relative to the trading date"
        msg = (
            f"KOSPI regime stale: newest completed index bar {last_date} vs "
            f"{trading_date_yyyymmdd} — {reason}"
        )
        logger.warning(msg)
        if self._alert is not None:
            self._alert(msg)
