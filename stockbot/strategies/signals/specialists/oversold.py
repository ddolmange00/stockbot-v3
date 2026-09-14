"""Pure Oversold-Reversal detector over daily bars (mean-reversion archetype, A-2-3).

HIGH-RECALL setup detector: surfaces a stock that is oversold AND has STARTED to turn
up at a place where a bounce is plausible — not a falling knife. It does NOT confirm
the entry trigger (trader activation does).

⚠️ This is NOT a literal port of V2 ``kr_mean_reversion_oversold`` / ``mean_reversion B1``
— both have a DOCUMENTED 1y backtest FAIL (small n) per the V2 porting matrix. The
naive "RSI low + green candle" lacked a FALLING-KNIFE filter, so it bought stocks in
free-fall. This re-design (Codex design review pattern) adds the confirmations that
distinguish a real mean-reversion bounce from a death spiral:
  1. oversold (Wilder RSI14 low; RSI2 deeply oversold as a corroborating fact),
  2. a CONFIRMED reversal candle (close > open AND close > prior close — the turn has
     started; we do not catch a still-falling bar),
  3. context: the dip is INSIDE a longer-term uptrend (close > MA200) — the falling-knife
     filter (oversold mean-reversion has a robust edge only within a secular uptrend;
     "near a recent support" is reported as a FACT but is NOT a gate, because in a steady
     downtrend every fresh low looks "near support" and cannot tell a knife from a bounce),
  4. capitulation: the sell-off that created the oversold came on elevated volume.

Same contract as the VCP detector: pure, duck-typed bars, no I/O, all thresholds in
:class:`OversoldParams` (no magic numbers — calibrated downstream), honest-None for
invalid/insufficient data, and ``is_oversold_reversal=False`` + reasons for an
analyzable non-pattern (so the forward-verdict tracker learns from rejects too).
Look-ahead safe: every series is trailing-only and the latest (completed) bar is the
reversal candle.
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.market_data.indicators.daily_indicators import avg_volume, wilder_rsi
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma


@dataclass(frozen=True)
class OversoldParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (V2 reference +
    Connors-Alvarez 2009 / Kim-Park 2014), NOT tuned cutoffs."""

    min_bars: int = 210              # need MA200 + room
    ma_long: int = 200
    rsi_period: int = 14
    rsi_fast_period: int = 2
    rsi_max: float = 35.0            # RSI14 oversold ceiling
    rsi_fast_max: float = 15.0       # RSI2 deeply-oversold corroboration
    # Connors 대안 자격: RSI(2)<10 ∧ close>MA200 (Connors 규칙 + B급 백테스트 다출처 수렴, <5=강신호).
    # 이 경로는 reversal_candle / capitulation 을 요구하지 않는다 — Connors 단기 평균회귀는 아직
    # 떨어지는 딥을 우상향(close>MA200) 안에서 매수한다(research.md 비-돌파 진입 자격 prior 2026-07-06).
    connors_rsi_fast_max: float = 10.0

    support_lookback: int = 60       # recent support (swing low) window
    support_proximity_pct: float = 0.08  # close within this % above the recent low

    avg_vol_window: int = 20
    capitulation_lookback: int = 5   # recent bars to look for the wash-out
    capitulation_vrat_min: float = 1.5  # max recent volume / 20d avg >= this


@dataclass(frozen=True)
class OversoldResult:
    is_oversold_reversal: bool

    rsi: float
    rsi_fast: float
    reversal_candle: bool

    in_uptrend: bool                 # close > MA200 (secular uptrend -> mean reversion)
    near_support: bool
    support_distance_pct: float      # (close - recent_low) / recent_low
    recent_low: float

    capitulation_vrat: float         # max recent volume / 20d avg
    ma_long: float

    reasons: list[str] = field(default_factory=list)
    via_classic: bool = False        # qualified via the RSI14 reversal-candle capitulation path
    via_connors: bool = False        # qualified via the Connors RSI(2)<10 ∧ close>MA200 alt path


def detect_oversold_reversal(
    bars: Sequence[DailyBarLike], params: OversoldParams | None = None
) -> OversoldResult | None:
    """Detect an oversold-reversal setup over COMPLETED daily ``bars`` (oldest first).

    Returns ``None`` for invalid/insufficient data; otherwise an :class:`OversoldResult`
    whose ``is_oversold_reversal`` is the verdict and whose facts feed ranking /
    calibration. See the module docstring for the falling-knife confirmation contract.
    """
    p = params or OversoldParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    closes = [b.close for b in bars]
    ma_long = sma(closes, p.ma_long)
    rsi = wilder_rsi(closes, p.rsi_period)
    rsi_fast = wilder_rsi(closes, p.rsi_fast_period)
    # capitulation baseline = volume BEFORE the recent dip (exclude the cap window) so a
    # real wash-out is measured against a PRIOR baseline, not one diluted by itself.
    vol_baseline = avg_volume(bars[: -p.capitulation_lookback], p.avg_vol_window)
    if ma_long is None or rsi is None or rsi_fast is None or vol_baseline is None:
        return None

    latest, prior = bars[-1], bars[-2]
    close = latest.close

    reversal_candle = close > latest.open and close > prior.close

    # PRIOR support = the lowest low formed BEFORE the recent dip (exclude the last
    # capitulation_lookback bars). Using the full window would count a FRESH-low free-
    # fall (close == its own new low) as "near support" and wave a falling knife through.
    support_slice = bars[-(p.support_lookback + p.capitulation_lookback): -p.capitulation_lookback]
    recent_low = min((b.low for b in support_slice), default=0.0)
    support_distance = (close - recent_low) / recent_low if recent_low > 0 else -1.0
    near_support = 0.0 <= support_distance <= p.support_proximity_pct
    in_uptrend = close > ma_long

    cap_window = bars[-p.capitulation_lookback:] if len(bars) >= p.capitulation_lookback else bars
    capitulation_vrat = max(b.volume for b in cap_window) / vol_baseline

    reasons: list[str] = []
    if rsi > p.rsi_max:
        reasons.append("not_oversold")
    if not reversal_candle:
        reasons.append("no_reversal_candle")
    if not in_uptrend:
        # the falling-knife filter the naive V2 version lacked: oversold mean-reversion
        # has a robust edge only WITHIN a secular uptrend (close > MA200). near_support is
        # kept as a reported fact, NOT a gate — in a steady downtrend every fresh low looks
        # "near support", so it cannot distinguish a knife from a bounce.
        reasons.append("falling_knife")
    if capitulation_vrat < p.capitulation_vrat_min:
        reasons.append("no_capitulation_volume")
    via_classic = not reasons
    # Connors 대안 경로(alternative qualifier): RSI(2) 극단 과매도 ∧ 우상향(close>MA200). reversal
    # candle / capitulation 을 요구하지 않으므로 classic path 의 reasons 와 독립적으로 자격을 준다.
    via_connors = rsi_fast < p.connors_rsi_fast_max and in_uptrend
    is_setup = via_classic or via_connors

    return OversoldResult(
        is_oversold_reversal=is_setup,
        rsi=rsi,
        rsi_fast=rsi_fast,
        reversal_candle=reversal_candle,
        in_uptrend=in_uptrend,
        near_support=near_support,
        support_distance_pct=support_distance,
        recent_low=recent_low,
        capitulation_vrat=capitulation_vrat,
        ma_long=ma_long,
        reasons=reasons,
        via_classic=via_classic,
        via_connors=via_connors,
    )
