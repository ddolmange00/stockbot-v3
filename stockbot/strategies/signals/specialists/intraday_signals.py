"""Intraday minute-bar signals (SCAN-6 slice 3): ORB / VWAP / RVOL-pace.

Pure detectors over ``trade.observe.market_data.kis_minute_records.MinuteBar`` rows (tz-aware
KST + OHLCV). The data layer (slice 1+2: KisQuoteOnlyConfig + fetch_intraday_minute_bars)
is LIVE-verified (2026-06-04, UN intraday 240 bars). This module is the COMPUTE layer;
the funnel wiring (engine_votes with EMPTY family_scores = 측정후가중, intraday_provider
seam, INTRADAY_HOT capability) is slice 4.

V3 규율 (이 파일):
  - 매직넘버 0 — 전부 ``IntradayParams`` (overridable; defaults are V2-confirmed).
  - honest-None — 불충분/손상/degenerate 입력은 날조 대신 None.
  - look-ahead 금지 — 평가 시점 = 최신봉. 미래봉 미사용(opening range는 과거, 누적 VWAP은
    up-to-last). 어떤 함수도 "오늘 이후" 데이터를 보지 않는다.
  - ⚠️ UN 통합시세(KRX+NXT)는 NXT 프리(08:00-08:50)·애프터(15:40-20:00) 분봉을 포함한다.
    ORB/turnover는 **정규 연속경쟁매매(09:00-15:30 KST) 세션봉만** 써야 한다(애프터봉=정규장
    외, V2 `_slice_session_today`의 V3 등가물). ``_regular_session_bars``가 이 필터를 강제.

매핑 출처:
  ORB        — V2 pipeline/scanners/orb_breakout.py (Zarattini-Aziz 2023). 1:1.
  VWAP       — V2엔 분봉 VWAP 없음 → engine/anchored_vwap.py TP=(H+L+C)/3 공식으로 신규.
  RVOL-pace  — V2엔 세션정규화 없음 → trade.observe.feed.kis_indicator_feed.session_normalize 레퍼런스.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass
from datetime import datetime, time
from typing import Protocol
from zoneinfo import ZoneInfo

from stockbot.markets.kr.calendar.market_session import (
    KR_CONTINUOUS_CLOSE,
    KR_CONTINUOUS_OPEN,
    KR_SESSION_COMPLETE,
    TradingDayCalendar,
)
from stockbot.shared.utils.time_utils import MARKET_TIMEZONES
from stockbot.structure.producers._swings import SwingParams, detect_swings

_KST = ZoneInfo(MARKET_TIMEZONES["KR"])


class MinuteBarLike(Protocol):
    """Structural type: a 1-minute OHLCV bar with a tz-aware timestamp.

    ``trade.observe.market_data.kis_minute_records.MinuteBar`` satisfies this; the detectors
    duck-type so tests can pass any compatible row.
    """

    timestamp: datetime
    open: float
    high: float
    low: float
    close: float
    volume: float


@dataclass(frozen=True)
class IntradayParams:
    """All thresholds. Defaults = V2-confirmed (orb_breakout.py) or KR-session facts."""

    # --- premarket window (KST, S3 2026-07-14) — NXT 프리 08:00-08:50 = EVENT_GAP_FILL 갭채움 하단 ---
    premarket_open: time = time(8, 0)    # NXT 프리마켓 개시(UN 통합시세에 포함·정규장 前)
    # --- regular session window (KST) — UN after/pre bars are excluded by these bounds ---
    session_open: time = KR_CONTINUOUS_OPEN      # canonical SSOT(market_session.py)
    session_close: time = KR_SESSION_COMPLETE    # full-day cutoff for turnover/VWAP (closing auction included)
    continuous_close: time = KR_CONTINUOUS_CLOSE  # 15:20 접속매매 종료 SSOT(market_session.py)
    orb_range_end: time = time(9, 15)    # V2 _RANGE_END_HHMM="09:15": first 15 min = opening range

    # --- ORB (V2 orb_breakout.py) ---
    orb_vol_lookback: int = 14           # V2 _VOL_LOOKBACK
    orb_vol_surge_mult: float = 2.0      # V2 _VOL_SURGE_MULT
    orb_min_turnover_krw: float = 5_000_000_000.0  # V2 _MIN_TURNOVER_KRW (50억원)

    # --- RVOL intraday pace (kis_indicator_feed.session_normalize parity) ---
    session_minutes: float = 390.0       # 09:00-15:30 KST
    elapsed_frac_floor: float = 0.05     # V2 surge_monitor floor (early-session cap)

    # --- entry-TF structure stop (S-U1, 2026-07-14 plan_stop_placement) ---
    # detect_swings on regular-session minute bars → entry-TF swing low for stop placement.
    # reversal_min_pct is LOWER than the daily default(0.04) so the 1-min ATR term governs; these
    # are literature/self-scaling priors — calibrate against winner MAE/stop ∈ [0.5,0.85] in S-U6.
    swing_reversal_min_pct: float = 0.015
    swing_reversal_atr_mult: float = 2.0
    swing_min_leg_bars: int = 5
    swing_atr_period: int = 14


# --------------------------------------------------------------------------- #
# session filtering
# --------------------------------------------------------------------------- #

def _bars_ohlcv_finite(bars: Sequence[MinuteBarLike]) -> bool:
    """Every bar has finite positive OHLC, non-negative volume, coherent high/low.

    A corrupt bar must make a detector return None, never a fabricated signal. Mirrors
    specialists/_util.bars_finite_valid but on the intraday (timestamp) protocol.
    """
    for b in bars:
        if not all(math.isfinite(v) for v in (b.open, b.high, b.low, b.close, b.volume)):
            return False
        if b.open <= 0 or b.high <= 0 or b.low <= 0 or b.close <= 0 or b.volume < 0:
            return False
        if b.high < b.low or b.high < b.close or b.high < b.open:
            return False
        if b.low > b.close or b.low > b.open:
            return False
    return True


def _regular_session_bars(
    bars: Sequence[MinuteBarLike], params: IntradayParams
) -> list[MinuteBarLike]:
    """Bars within the KR regular session [open, close) on the MOST RECENT session date.

    Two filters, both required because UN (KRX+NXT) feeds also carry NXT pre/after bars:
      1. time-of-day in [session_open, session_close) — drops NXT pre (08:xx) and after (15:40+).
      2. same calendar date as the latest in-window bar — drops any stray prior-day rows so a
         multi-day payload cannot blend two sessions into one opening range.
    Chronological order is preserved (caller's parser already sorts ascending).
    """
    in_window = [
        b for b in bars
        if params.session_open <= b.timestamp.astimezone(_KST).time() < params.session_close
    ]
    if not in_window:
        return []
    session_date = in_window[-1].timestamp.astimezone(_KST).date()
    return [b for b in in_window if b.timestamp.astimezone(_KST).date() == session_date]


# --------------------------------------------------------------------------- #
# 1. ORB — Opening Range Breakout (V2 orb_breakout.py 1:1)
# --------------------------------------------------------------------------- #

@dataclass(frozen=True)
class ORBSignal:
    range_high: float
    range_low: float
    range_size: float
    broken: bool                 # latest regular-session close > range_high
    vol_ratio: float | None      # latest vol / mean(prev orb_vol_lookback vols); None if too few bars
    vol_surge: bool              # vol_ratio >= orb_vol_surge_mult
    turnover_krw: float          # Σ(close*volume) over regular session
    turnover_ok: bool            # turnover_krw >= orb_min_turnover_krw
    is_orb: bool                 # broken ∧ vol_surge ∧ turnover_ok
    reasons: tuple[str, ...]     # unmet conditions (analyzable-but-not-a-signal)


def compute_orb(
    bars: Sequence[MinuteBarLike], params: IntradayParams | None = None
) -> ORBSignal | None:
    """Opening-range breakout on regular-session minute bars. None if range not formable.

    Returns None (cannot analyze) when: no regular-session bars, a corrupt session bar, the
    opening window [09:00,09:15) has not yet completed, no opening bars, no CONTINUOUS post-open
    bar (the closing call auction 15:20-15:30 is excluded from breakout evaluation — see below),
    or a degenerate range (high<=low). Otherwise returns the signal with boolean flags + reasons
    — a formable-but-unconfirmed range is informative for a high-recall funnel (precision is the
    trader's activation gate), not a None.

    Breakout / volume surge are evaluated only on CONTINUOUS-session post-open bars
    ([09:15, continuous_close=15:20)): ORB is a continuous-auction breakout strategy, so the
    closing single-price auction (15:20-15:30) must not be the breakout/volume reference
    (time_utils.is_kr_continuous_session boundary). Turnover, by contrast, is the full-day
    Σ(close*volume) over [09:00, 15:30) including the auction (V2 orb_breakout.py:116-118 =
    today's cumulative turnover). The vol_ratio basis is post-open only (not V2's last-15-bars,
    which blend opening-range volatility into the baseline) — a cleaner pre-breakout reference.

    look-ahead: the opening range is strictly earlier than the latest bar; vol_ratio and
    turnover use only bars up to (and including) the latest. No future bar is read.

    input completeness: turnover/range assume the injected bars are the full paginated session
    (slice-2 fetch_intraday_minute_bars, live-verified). A truncated feed under-counts turnover
    (conservative: biases turnover_ok False, a false-negative, not a fabricated pass) and could
    anchor a partial range. That completeness is no longer an unowned "provider responsibility"
    note: ``trade.shared.quant.bar_integrity.intraday_series_integrity`` (W3-T3) counts the
    session grid and emits GAPPED with the missing-bar count, so a truncated feed is visible as
    a fact instead of being inferred from a suppressed signal. This function still does not gate
    on it -- the integrity axis is observation-only until T4 wires a consumer.
    """
    p = params or IntradayParams()
    if not bars:
        return None
    session = _regular_session_bars(bars, p)
    if not session or not _bars_ohlcv_finite(session):
        return None

    opening = [b for b in session if b.timestamp.astimezone(_KST).time() < p.orb_range_end]
    # Breakout/volume reference: continuous-session post-open bars only (auction excluded).
    eval_bars = [
        b for b in session
        if p.orb_range_end <= b.timestamp.astimezone(_KST).time() < p.continuous_close
    ]
    if not opening or not eval_bars:
        # range window not yet complete (still inside 09:00-09:15) or no continuous post-open bar
        return None

    range_high = max(b.high for b in opening)
    range_low = min(b.low for b in opening)
    if not (range_high > range_low > 0):
        return None  # degenerate (single flat bar / inverted) — honest None, not a 0-size range
    range_size = range_high - range_low

    latest = eval_bars[-1]
    broken = latest.close > range_high

    # vol surge: latest continuous bar vol vs mean of the prior orb_vol_lookback continuous
    # post-open bars (latest excluded). Requires lookback+1 post-open bars so the baseline is
    # post-09:15 only — V2 required 15+lookback+1 total bars; this is the equivalent warm-up
    # without folding opening-range volatility into the denominator.
    vol_ratio: float | None = None
    if len(eval_bars) >= p.orb_vol_lookback + 1:
        prev = eval_bars[-(p.orb_vol_lookback + 1):-1]
        avg_vol = sum(b.volume for b in prev) / len(prev)
        if avg_vol > 0:
            vol_ratio = latest.volume / avg_vol
    vol_surge = vol_ratio is not None and vol_ratio >= p.orb_vol_surge_mult

    turnover = sum(b.close * b.volume for b in session)  # full-day, auction included (V2 parity)
    turnover_ok = turnover >= p.orb_min_turnover_krw

    reasons: list[str] = []
    if not broken:
        reasons.append("range_not_broken")
    if vol_ratio is None:
        reasons.append("insufficient_vol_history")
    elif not vol_surge:
        reasons.append("volume_not_surging")
    if not turnover_ok:
        reasons.append("turnover_below_floor")

    return ORBSignal(
        range_high=range_high, range_low=range_low, range_size=range_size,
        broken=broken, vol_ratio=vol_ratio, vol_surge=vol_surge,
        turnover_krw=turnover, turnover_ok=turnover_ok,
        is_orb=broken and vol_surge and turnover_ok,
        reasons=tuple(reasons),
    )


# --------------------------------------------------------------------------- #
# 1b. entry-TF swing low — structural stop input (S-U1, plan_stop_placement)
# --------------------------------------------------------------------------- #

def compute_intraday_swing_low(
    bars: Sequence[MinuteBarLike], params: IntradayParams | None = None
) -> float | None:
    """Nearest CONFIRMED entry-TF swing low STRICTLY BELOW the latest regular-session close.

    The structural invalidation for an intraday long: a close below the most recent minute-bar
    swing low says the entry thesis is wrong. This is the entry-TF answer to the daily-swing-low
    stop problem (plan_stop_placement §0 — daily swing lows sit -16~-37% away and produce the
    -44% stops; the intraday structure sits -2~-9%). Reuses the shared causal ``detect_swings``
    (look-ahead-safe: the trailing ACTIVE leg is never emitted, so the returned pivot is always a
    past, confirmed low) on regular-session bars only.

    Selection = the HIGHEST confirmed swing low still below the latest close = the nearest
    structural support beneath price = the tightest valid structural stop floor. Buffer / min-ATR
    floor / sizing are applied downstream (risk_sizer / _finish_plan), not here.

    Returns None (honest, never fabricated) when: no bars, fewer than two regular-session bars, a
    corrupt session bar, no confirmed swing, or no swing low below the latest close.

    S-U1: PRODUCER ONLY — trade-inert. Nothing consumes ``intraday_swing_low`` yet; S-U2 wires it
    into ``stop_source``. Swing thresholds are priors (calibrate in S-U6).
    """
    p = params or IntradayParams()
    if not bars:
        return None
    session = _regular_session_bars(bars, p)
    if len(session) < 2 or not _bars_ohlcv_finite(session):
        return None
    swing_params = SwingParams(
        atr_period=p.swing_atr_period,
        reversal_min_pct=p.swing_reversal_min_pct,
        reversal_atr_mult=p.swing_reversal_atr_mult,
        min_leg_bars=p.swing_min_leg_bars,
    )
    last_close = session[-1].close
    lows_below = [
        s.price for s in detect_swings(session, swing_params)
        if s.kind == "L" and 0.0 < s.price < last_close
    ]
    if not lows_below:
        return None
    return max(lows_below)


def compute_premarket_low(
    bars: Sequence[MinuteBarLike], params: IntradayParams | None = None
) -> float | None:
    """프리마켓 세션(``premarket_open`` <= t < ``session_open``·최근일)의 최저가 = EVENT_GAP_FILL 트리거.

    갭업 이벤트에서 가격이 프리마켓 저가로 되돌림(gap fill)하는 지점 = 1순위 진입 트리거(matrix
    ``trigger_chain=("premarket_low", "support")``). 지금까지 필드는 있으나 **생산자 부재**(krx_bar_provider
    premarket_low=None 하드)라 support 폴백만 살아 있었다(FLOW_MAP G6). 이 순수 detector 가 그 생산자다.

    honest-None(날조 0): 프리마켓 봉 없음(fetch 가 09:00~만 커버 = 현행)·손상 봉·비유한 저가 → None.
    ⚠️ **활성 게이트**: 현 intraday provider 는 09:00 부터 페이지백(``_SESSION_OPEN_HHMMSS="090000"``)이라
    프리마켓 봉을 fetch 하지 않는다 → 이 detector 는 fetch 가 08:00 까지 확장돼야 값을 낸다(비용 tradeoff
    + 평일 KIS UN NXT 프리 반환 실측 = 별도 결정). 그 전까지 fail-soft None(support 폴백 유지·거동 무변).
    """
    p = params or IntradayParams()
    if not bars:
        return None
    pre = [
        b for b in bars
        if p.premarket_open <= b.timestamp.astimezone(_KST).time() < p.session_open
    ]
    if not pre:
        return None
    # 최근일 프리마켓만(다일 페이로드 혼입 방지 — _regular_session_bars 규약과 동형).
    session_date = pre[-1].timestamp.astimezone(_KST).date()
    pre = [b for b in pre if b.timestamp.astimezone(_KST).date() == session_date]
    lows = [b.low for b in pre if math.isfinite(b.low) and b.low > 0.0]
    return min(lows) if lows else None


# --------------------------------------------------------------------------- #
# 2. VWAP — anchored cumulative VWAP (V3 신규, anchored_vwap TP 공식)
# --------------------------------------------------------------------------- #

@dataclass(frozen=True)
class VWAPSignal:
    # ⚠️ 필드명 명시 확정 (V2 vwap_dev_pct vs vwap_chg 사고 재발 방지 — design §2).
    vwap_price: float
    vwap_dev_pct: float          # (close - vwap) / vwap * 100
    above_vwap: bool             # latest close > vwap_price
    reclaimed: bool              # an earlier bar closed below its running VWAP, latest is back above
    n_bars: int                  # regular-session bars used in the accumulation


def compute_vwap(
    bars: Sequence[MinuteBarLike], params: IntradayParams | None = None
) -> VWAPSignal | None:
    """Anchored cumulative VWAP from the regular-session open through the latest bar.

    TP_i = (H_i + L_i + C_i) / 3 ; VWAP = Σ(TP_i·V_i) / Σ(V_i)  (anchored_vwap.py formula).
    None when: no regular-session bars, a corrupt session bar, Σvol == 0 (cannot weight —
    design §2), or a non-finite/non-positive VWAP. ``reclaimed`` is a true crossing: some
    earlier bar closed at-or-below the running (up-to-that-bar) VWAP and the latest close is
    back above the final VWAP — not merely "session low dipped below the final VWAP" (which
    over-counts any bar whose intrabar low pierced a level it never closed below). A flat close
    equal to its running VWAP does not count (strict below).

    look-ahead: the accumulation is up-to-last only (running VWAP_i uses bars 0..i).

    input completeness: the anchor is the first injected session bar; on the live full-day feed
    (slice 2) that is the 09:00 open. A truncated feed would anchor later. This function does not
    guard it (a no-trade opening minute legitimately shifts the first bar and is indistinguishable
    here), but the fact is now measured upstream rather than left unowned —
    ``trade.shared.quant.bar_integrity.intraday_series_integrity`` (W3-T3) reports the session
    grid coverage and the largest missing run for the same bars.
    """
    p = params or IntradayParams()
    if not bars:
        return None
    session = _regular_session_bars(bars, p)
    if not session or not _bars_ohlcv_finite(session):
        return None

    total_vol = sum(b.volume for b in session)
    if total_vol <= 0:
        return None  # all zero-volume minutes — VWAP undefined, honest None

    # Single pass: running cumulative VWAP for the crossing test, final VWAP from the totals.
    cum_tpv = 0.0
    cum_vol = 0.0
    dipped_below = False
    for b in session[:-1]:  # exclude latest; the latest's relation to final VWAP is `above`
        cum_tpv += ((b.high + b.low + b.close) / 3.0) * b.volume
        cum_vol += b.volume
        if cum_vol > 0:
            running_vwap = cum_tpv / cum_vol
            if b.close < running_vwap:  # strict: a flat close == VWAP is not "below"
                dipped_below = True
    vwap = (cum_tpv + ((session[-1].high + session[-1].low + session[-1].close) / 3.0)
            * session[-1].volume) / total_vol
    if not math.isfinite(vwap) or vwap <= 0:
        return None

    latest_close = session[-1].close
    above = latest_close > vwap
    return VWAPSignal(
        vwap_price=vwap,
        vwap_dev_pct=(latest_close - vwap) / vwap * 100.0,
        above_vwap=above,
        reclaimed=above and dipped_below,
        n_bars=len(session),
    )


# --------------------------------------------------------------------------- #
# 3. RVOL intraday pace (kis_indicator_feed.session_normalize parity)
# --------------------------------------------------------------------------- #

def session_elapsed_frac(
    now: datetime,
    params: IntradayParams | None = None,
    *,
    calendar: TradingDayCalendar | None = None,
) -> float | None:
    """Fraction of the KR regular session elapsed at ``now``, or None outside it.

    None on weekends and before the open / at-or-after the close = "do not normalize"
    (kis_indicator_feed parity). ⚠️ Outside the regular session — including NXT pre/after
    on a UN feed — this returns None, so ``compute_rvol_pace`` leaves RVOL un-normalized
    rather than dividing by a regular-session fraction that does not apply (design §3 caveat).

    ``calendar`` (default None = 요일-only, byte-identical): 제공 시 확정 휴장일(is_open_day
    False)이면 None. is_open_day None(모름)은 기존 요일-only 동작으로 fallback(날조 금지).
    """
    p = params or IntradayParams()
    now_kst = now.astimezone(_KST)
    if now_kst.weekday() >= 5:
        return None
    if calendar is not None and calendar.is_open_day(now_kst.strftime("%Y%m%d")) is False:
        return None
    if not (p.session_open <= now_kst.time() < p.session_close):
        return None
    # Minutes since session_open (use the param, not a hard-coded 09:00).
    open_min = p.session_open.hour * 60 + p.session_open.minute
    now_min = now_kst.hour * 60 + now_kst.minute
    elapsed_min = max(1.0, float(now_min - open_min))
    return min(1.0, elapsed_min / p.session_minutes)


def compute_rvol_pace(
    today_cum_vol: float,
    avg_daily_volume: float,
    session_elapsed_fraction: float | None,
    params: IntradayParams | None = None,
) -> float | None:
    """Today's partial volume as a full-day PACE vs a normal day.

    ``today_cum_vol / avg_daily_volume`` is the raw partial RVOL; dividing by the fraction
    of the session elapsed converts it to a full-day pace ("running hot vs a normal day at
    this hour"). ``session_elapsed_fraction`` is INJECTED (None = do not normalize → raw
    ratio), so the caller decides session membership (and after-hours stays raw). honest-None
    when the baseline is non-positive or any input is non-finite.
    """
    p = params or IntradayParams()
    if avg_daily_volume is None or not math.isfinite(avg_daily_volume) or avg_daily_volume <= 0:
        return None
    if today_cum_vol is None or not math.isfinite(today_cum_vol) or today_cum_vol < 0:
        return None
    rvol = today_cum_vol / avg_daily_volume
    if session_elapsed_fraction is not None:
        frac = session_elapsed_fraction
        if not math.isfinite(frac) or frac <= 0:
            return None
        # Cap at 1.0 (kis_indicator_feed parity): a >1 fraction would deflate RVOL below the raw
        # ratio, which is meaningless — the full session can elapse at most once.
        frac = min(1.0, frac)
        rvol = rvol / max(p.elapsed_frac_floor, frac)
    return rvol if math.isfinite(rvol) else None


__all__ = [
    "IntradayParams",
    "MinuteBarLike",
    "ORBSignal",
    "VWAPSignal",
    "compute_orb",
    "compute_rvol_pace",
    "compute_vwap",
    "session_elapsed_frac",
]
